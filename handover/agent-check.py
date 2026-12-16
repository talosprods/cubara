#!/usr/bin/env python3
"""agent-check.py [--loop SECONDS]: what every running agent is doing.

The owner's rule of 2026-12-16: every 5 minutes somebody checks what an agent is doing and whether it still helps;
agents are steered, their work is kept, and nothing is done over and over.

Reads lead/scratch/status/lanes.tsv (name TAB agent id TAB worktree or -), each agent's transcript, its status file
(first line: HH:MM | doing | why it still helps | next) and the build queue. Writes the whole picture to
lead/scratch/status/digest.md and prints only what needs the lead: a printed line wakes the lead.
"""
import datetime, json, os, re, subprocess, sys, time
L = os.path.dirname(os.path.abspath(__file__)); ST = L + "/scratch/status"
TASKS = "/private/tmp/claude-501/<project>/b4e3921f-f559-450b-84aa-0a51955db8cd/tasks/"
LOCK = "/private/tmp/cubara-cargo-serial.lock.d"; QUEUE = "/private/tmp/cubara-cargo-serial.queue.d"
WAITS = re.compile(r"""(?:pgrep|pkill|grep)\s+(?:-\S+\s+)*(?:"[^"]*"|'[^']*'|\S+)""")  # a command that only waits for a run is no run
HEAVY = re.compile(r"(?:cargo-serial|gpu-serial|\bcargo)\s+[^|;&>\n]+")
CHANGES = re.compile(r"sed -i|git (merge|checkout|apply|rebase|cherry-pick|revert)|\bpatch\b|python3 - <<|cat >")
POLL = re.compile(r"\bsleep\b|\bwait|\.output|tail -f|until ")
said = {}

def read(p):
    try: return open(p, errors="replace").read()
    except OSError: return ""

def cwd(pid):
    out = subprocess.run(["lsof", "-a", "-p", str(pid), "-d", "cwd", "-Fn"], capture_output=True, text=True).stdout
    return next((l[1:] for l in out.splitlines() if l.startswith("n")), "")

def queue(now):
    """[(minutes, cwd, what, running)], the holder first."""
    rows = []
    h = read(LOCK + "/pid").strip()
    if h:
        try: age = (now - os.stat(LOCK).st_mtime) / 60
        except OSError: age = 0
        rows.append((age, cwd(h), read(LOCK + "/what").strip(), True))
    for t in sorted(os.listdir(QUEUE) if os.path.isdir(QUEUE) else []):
        pid = read(QUEUE + "/" + t).strip()
        if not pid: continue
        cmd = subprocess.run(["ps", "-o", "command=", "-p", pid], capture_output=True, text=True).stdout.strip()
        if cmd: rows.append(((now - int(t.split("-")[0])) / 60, cwd(pid), re.sub(r"^.*/(cargo|gpu)-serial ", "", cmd), False))
    return rows

def lane(name, aid, now):
    """The last activity, the last calls, polls in 5 minutes, and heavy commands repeated since the last change."""
    last, calls, polls, rep = 0, [], 0, {}  # calls[0] is when the lane began
    for line in read(TASKS + aid + ".output").splitlines():
        try: d = json.loads(line)
        except ValueError: continue
        ts = d.get("timestamp", "")
        try: t = datetime.datetime.fromisoformat(ts.replace("Z", "+00:00")).timestamp()
        except ValueError: continue
        last = max(last, t)
        body = d.get("message", {}).get("content") if isinstance(d.get("message"), dict) else None
        for c in body if isinstance(body, list) else []:
            if not isinstance(c, dict) or c.get("type") != "tool_use": continue
            i = c.get("input", {}); cmd = i.get("command", "") or ""
            calls.append((t, c["name"], (i.get("description") or i.get("file_path") or cmd or "")[:110].replace("\n", " ")))
            if now - t < 300 and (c["name"] == "Monitor" or POLL.search(cmd)): polls += 1
            changed = c["name"] in ("Edit", "Write") and "/status/" not in i.get("file_path", "")
            if changed or CHANGES.search(cmd): rep = {}
            for h in HEAVY.findall(WAITS.sub(' ', cmd)):
                k = " ".join(h.split())[:120]; rep[k] = rep.get(k, 0) + 1
    return last, calls, polls, rep

def say(key, text, now, every=900):
    if now - said.get(key, 0) >= every: said[key] = now; print(text, flush=True)

def check():
    now = time.time(); stamp = time.strftime("%H:%M"); out = ["# " + stamp]; q = queue(now)
    for age, where, what, running in q:
        out.append("- queue: %s %d min | %s | %s" % ("RUNS" if running else "waits", age, where.split("/")[-1], what[-110:]))
        if running and age > 30: say("lock", "%s the build queue has been held for %d min by %s" % (stamp, age, what[-110:]), now)
    for row in read(ST + "/lanes.tsv").splitlines():
        if not row.strip() or row.startswith("#"): continue
        name, aid, tree = (row.split("\t") + ["-", "-"])[:3]
        last, calls, polls, rep = lane(name, aid, now); idle = (now - last) / 60 if last else 999
        p = ST + "/" + name + ".md"; st = next((l.strip() for l in read(p).splitlines() if l.strip()), "(no status yet)")
        sage = (now - os.stat(p).st_mtime) / 60 if os.path.exists(p) else 999
        inq = [x for x in q if tree != "-" and x[1].endswith("/" + tree)]
        worst = max(rep.items(), key=lambda x: x[1]) if rep else ("", 0)
        out.append("- **%s**: last sign %d min ago, %d calls in 5 min (%d polls)%s | status %s: %s" % (name, idle, sum(1 for c in calls if now - c[0] < 300), polls, ", in the queue" if inq else "", "%d min" % sage if sage < 999 else "-", st[:230]))
        for c in calls[-3:]: out.append("    - %s %s %s" % (time.strftime("%H:%M:%S", time.localtime(c[0])), c[1], c[2]))
        if worst[1] >= 2: out.append("    - same run %dx without a change in between: %s" % (worst[1], worst[0]))
        if idle > 6 and not inq: say(name + "idle", "%s %s: no sign for %d min and nothing of it in the queue -- finished, or stuck?" % (stamp, name, idle), now)
        young = calls and now - calls[0][0] < 600  # a lane that just started has no status yet
        if idle <= 6 and sage > 12 and not young: say(name + "status", "%s %s: works, but its status line is %s old" % (stamp, name, "%d min" % sage if sage < 999 else "not there,"), now)
        if worst[1] >= 4: say(name + worst[0], "%s %s: the same run for the %dth time without a change: %s" % (stamp, name, worst[1], worst[0]), now)
        if polls >= 10: say(name + "poll", "%s %s: %d polls in 5 min, it is waiting instead of working" % (stamp, name, polls), now)
    open(ST + "/digest.md", "w").write("\n".join(out) + "\n")
    return out

if __name__ == "__main__":
    if "--loop" in sys.argv:
        s = int(sys.argv[sys.argv.index("--loop") + 1])
        while True:
            try: check()
            except Exception as e: print("agent-check failed: %r" % e, flush=True)
            time.sleep(s)
    else:
        print("\n".join(check()))
