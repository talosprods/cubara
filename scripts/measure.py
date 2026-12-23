"""The numbers of the report. python measure.py <part>"""
import sys, time
from scenes import *
SEEDS = (1000, 2000, 3000); NAMES = [k.name.split()[0]+(" "+k.ore if k.ore else "") for k in KINDS]
def far_places(sd, n, y0, y1, span=60000):
    g = np.random.default_rng(sd+7); return g.integers(-span, span, n), g.integers(y0, y1, n), g.integers(-span, span, n)
def directions():
    """Share of the boundaries' area by angle to level, from the slope of the stack's height."""
    for sd in SEEDS:
        r = Rock(sd); x, y, z = (v.astype(float) for v in far_places(sd, 60000, -2500, 60)); e = 4.0
        f = lambda a, b, c: (b*256-r.node(a, b, c)[0])/256
        g = np.stack([f(x+e, y, z)-f(x-e, y, z), f(x, y+e, z)-f(x, y-e, z), f(x, y, z+e)-f(x, y, z-e)])/(2*e)
        l = np.sqrt((g*g).sum(0)); a = np.degrees(np.arccos(np.abs(g[1])/l)); w = l/l.sum()
        print(sd, "level 0-30, slanting 30-60, upright 60-90:", [round(float(w[(a >= q) & (a < q+30.001)].sum()), 3) for q in (0, 30, 60)], "overturned", round(float(w[g[1] < 0].sum()), 3), "squeeze median, p99", np.percentile(l, [50, 99]).round(2))
def ends():
    """How often a layer is gone, and how thick layers are, along columns under a plain."""
    for sd in SEEDS:
        r = Rock(sd); n = 60; xs, _, zs = far_places(sd, n, 0, 1, 3000)
        run = []; seen = set(); 
        for x, z in zip(xs, zs):
            y = np.arange(-700, 90); lat = r.lattice((x, -700, z), (x, 90, z)); s, k, f = lat.at(np.full(len(y), x), y, np.full(len(y), z))
            c = np.flatnonzero(np.diff(k)); run += list(np.diff(c))
            # layers between the lowest and the highest met, but not met at all in this column
            a, b = k.min(), k.max(); seen.add((b-a+1, len(np.unique(k))))
        run = np.array(run); t = np.array(sorted(seen)); print(sd, "layers passed by the stack", t[:, 0].sum(), "met", t[:, 1].sum(), "-> gone at that place", round(1-t[:, 1].sum()/t[:, 0].sum(), 3), "| thickness met straight down: p10, median, p90, max", np.percentile(run, [10, 50, 90, 100]).round(0))
        # follow layers of the picture sideways: how long until it ends (tracked in the rock's own direction is dear: a level cut, component length)
def lengths():
    """How far a layer goes on in a vertical cut of 3,000 x 700 before it ends: the width of each connected piece."""
    for sd in SEEDS:
        sc = Plain(sd); lat = sc.rock.lattice((0, -620, 0), (3000, 80, 0)); X, Y = np.meshgrid(np.arange(0, 3000, 2), np.arange(-620, 80, 1)); s, k, f = lat.at(X, Y, 0*X); k = k.reshape(X.shape)
        ext = {}
        for q in np.unique(k):
            w = np.flatnonzero((k == q).any(0)); cuts = np.split(w, np.flatnonzero(np.diff(w) > 1)+1)
            for c in cuts:
                if c[0] > 0 and c[-1] < X.shape[1]-1 and len(c) > 4:
                    ys = np.flatnonzero((k[:, c] == q).any(1))
                    if ys[0] > 0 and ys[-1] < 699: ext.setdefault(q, []).append(2*len(c))
        v = np.array(sum(ext.values(), [])); print(sd, "layers in the cut", len(np.unique(k)), "| pieces that begin and end inside it", len(v), "| their width: p10, median, p90", np.percentile(v, [10, 50, 90]).round(0) if len(v) else "")
def ore_share(scenes=(Plain, Canyon), boxes=36):
    """Ore of all rock, and of the rock that has one, by distance to the open air."""
    B = [0, 16, 64, 128, 256, 384, 512, 700, 1500]
    for S in scenes:
        tot = np.zeros((len(B)-1, 3)); size = [[] for _ in B]; per = np.zeros((len(KINDS), 2))
        for sd in SEEDS:
            sc = S(sd); g = np.random.default_rng(sd)
            for _ in range(boxes):
                if S is Plain: x0, z0 = g.integers(-20000, 20000, 2); y0 = int(sc.ground(np.array([x0]), np.array([z0]))[0])-int(g.choice([4, 40, 90, 180, 300, 420, 600, 1200]))-48
                else: z0 = int(g.integers(-3000, 3000)); x0 = int(g.integers(-250, 850)); y0 = int(g.integers(-250, 440))
                X, Y, Z = (v.ravel() for v in np.meshgrid(np.arange(x0, x0+48), np.arange(y0, y0+48), np.arange(z0, z0+48), indexing="ij"))
                b = blocks(sc, X, Y, Z); m = Y < sc.ground(X, Z)-4
                q = np.arange(0, len(X), 41); q = q[m[q]]
                if not len(q): continue
                d = distance_to_open(sc.ground, X[q], Y[q], Z[q], cap=1500); i = np.clip(np.searchsorted(B, d, "right")-1, 0, len(B)-2)
                tot[:, 0] += np.bincount(i, minlength=len(B)-1); tot[:, 1] += np.bincount(i, sc.rock.has_ore[b["kind"][q]], len(B)-1); tot[:, 2] += np.bincount(i, b["ore"][q], len(B)-1)
                cl = b["cl"]; ci = np.clip(np.searchsorted(B, cl["d"], "right")-1, 0, len(B)-2)
                for a, r in zip(ci, cl["r"]): size[a].append(r/256)
        print(S.name); 
        for a in range(len(B)-1):
            if tot[a, 0] > 500: print(f"  {B[a]:4d}-{B[a+1]:4d}: ore of all rock {tot[a,2]/tot[a,0]*100:.2f}%  of ore-bearing rock {tot[a,2]/max(tot[a,1],1)*100:.2f}%  mean radius {np.mean(size[a]) if size[a] else 0:.2f} blocks  ({int(tot[a,0])} blocks)")
def ore_plain(): ore_share((Plain,))
def ore_canyon(): ore_share((Canyon,), 14)
def leaks():
    """Clusters: blocks in each, whether any lies in another layer, and the largest bare in a wall."""
    for sd in SEEDS:
        sc = Canyon(sd); g = np.random.default_rng(sd); face = 0; fo = 0; rs = []
        for z0 in g.integers(-3000, 3000, 14):
            y0 = int(g.integers(110, 420)); xs = np.arange(250, 700); G = sc.ground(xs, 0*xs+z0+24); hit = np.flatnonzero((G[:-1] <= y0+24) & (G[1:] > y0+24))
            if not len(hit): continue
            x0 = int(xs[hit[0]])-20; X, Y, Z = (v.ravel() for v in np.meshgrid(np.arange(x0, x0+48), np.arange(y0, y0+48), np.arange(z0, z0+48), indexing="ij"))
            b = blocks(sc, X, Y, Z); gr = sc.ground(X, Z); solid = Y < gr
            bare = solid & ((sc.ground(X-1, Z) <= Y) | (sc.ground(X+1, Z) <= Y) | (sc.ground(X, Z-1) <= Y) | (sc.ground(X, Z+1) <= Y) | (Y == gr-1))
            face += bare.sum(); fo += (bare & b["ore"]).sum(); c = b["cl"]; rs += list(c["r"][(c["d"] <= 6)]/256)
        print(sd, "a canyon's wall: ore of its bare face", f"{fo/face*100:.2f}%", "| radius of the clusters within 6 blocks of the open: mean, largest", round(np.mean(rs), 2), round(np.max(rs), 2))
def stairs(sd, places, deep=1000):
    """Straight stairs down from the grass of a plain: one down, one on, three blocks dug a step.
    Seen: the three dug, the floor, the roof and the six beside them. A stone pick breaks a block of rock in 34 ticks of 1/60 s."""
    sc = Plain(sd); g = np.random.default_rng(sd+99); n = len(KINDS); lay = np.full((places, n), np.inf); ore = lay.copy(); got = np.zeros((places, n))
    for p in range(places):
        x0, z0 = (int(v) for v in g.integers(-30000, 30000, 2)); y0 = int(sc.ground(np.array([x0]), np.array([z0]))[0])-4
        for a in range(0, deep, 50):
            t = np.arange(a, a+50); xx, yy, zz, st, dug = [], [], [], [], []
            for dy, dz, dg in [(0, 0, 1), (1, 0, 1), (2, 0, 1), (-1, 0, 0), (3, 0, 0)]+[(j, w, 0) for j in range(3) for w in (-1, 1)]:
                xx.append(x0+t); yy.append(y0-t+dy); zz.append(0*t+z0+dz); st.append(t); dug.append(0*t+dg)
            xx, yy, zz, st, dug = map(np.concatenate, (xx, yy, zz, st, dug)); b = blocks(sc, xx, yy, zz); m = yy < sc.ground(xx, zz)-4
            for q in range(n):
                h = m & (b["kind"] == q)
                if h.any() and lay[p, q] == np.inf: lay[p, q] = st[h].min()+1
                h &= b["ore"]
                if h.any() and ore[p, q] == np.inf: ore[p, q] = st[h].min()+1
                got[p, q] += h.sum()
    np.savez(f"stairs_{sd}.npz", lay=lay, ore=ore, got=got)
def s1(): stairs(1000, 67)
def s2(): stairs(2000, 67)
def s3(): stairs(3000, 66)
def stairs_table():
    d = [np.load(f"stairs_{s}.npz") for s in SEEDS]; lay, ore, got = (np.concatenate([q[k] for q in d]) for k in ("lay", "ore", "got")); mn = 3*34/3600
    print(len(lay), "places; minutes of digging alone (steps down); 1000 steps =", round(1000*mn, 1), "min")
    f = lambda v: "never" if v == np.inf else f"{v*mn:5.1f} min ({int(v)})"
    for q in np.argsort([-(k.count if k.ore else -1) for k in KINDS]):
        if KINDS[q].ore: print(f"{KINDS[q].ore:10s} deck {KINDS[q].count:2d} | its rock: median {f(np.quantile(lay[:, q], .5, method='higher'))}, 9 of 10 {f(np.quantile(lay[:, q], .9, method='higher'))} | the ore: median {f(np.quantile(ore[:, q], .5, method='higher'))}, 9 of 10 {f(np.quantile(ore[:, q], .9, method='higher'))}, not in 1000 steps {np.mean(ore[:, q] == np.inf)*100:.0f}% | seen in 1000 steps {got[:, q].mean():.0f}")
    o = ore[:, [k for k, d in enumerate(KINDS) if d.ore]]; print("any ore: median", f(np.median(o.min(1))), " all seven within 1000 steps:", f"{np.mean(np.isfinite(o).all(1))*100:.0f}%")
def estimate():
    """The distance from a few columns against the distance to every column within 512 (8 apart)."""
    sc = Canyon(1000); g = np.random.default_rng(1); n = 1500; x, y, z = g.integers(300, 900, n), g.integers(-200, 470, n), g.integers(-1500, 1500, n); m = y < sc.ground(x, z); x, y, z = x[m], y[m], z[m]
    o = np.arange(-512, 513, 8); full = np.array([(a, b) for a in o for b in o if a*a+b*b <= 512*512]); near = np.array([(a, b) for a in range(-24, 25, 2) for b in range(-24, 25, 2)])
    t = distance_to_open(sc.ground, x, y, z, np.concatenate([full, near])); 
    for nm, c in (("as built", COLS), ("8 each on 7 rings", ring_columns([(0, 1)]+[(r, 8) for r in (8, 20, 48, 110, 240, 512)])), ("8 each on 4 rings", ring_columns([(0, 1)]+[(r, 8) for r in (16, 64, 200, 512)]))):
        e = distance_to_open(sc.ground, x, y, z, c); q = e-t; R = radius(sc.rock.p, e)-radius(sc.rock.p, t); print(nm, len(c), "columns: too far by, median p90 max", np.percentile(q, [50, 90, 100]).round(0), "blocks; radius too large by, p90 max", (np.percentile(R, [90, 100])/256).round(2))
def cost():
    """What a chunk of 16 asks: counts, and the share of cells that hold one layer whole."""
    for sd in SEEDS:
        sc = Plain(sd); r = sc.rock; c = 8; g = np.random.default_rng(sd); one = tot = 0; look = []; cand = []
        for _ in range(40):
            o = g.integers(-2000, 2000, 3)*8; o[1] = -g.integers(5, 200)*8; lat = r.lattice(o, o+63); X, Y, Z = (v.ravel() for v in np.meshgrid(*[np.arange(o[i], o[i]+64) for i in range(3)], indexing="ij"))
            s, k, f = lat.at(X, Y, Z); look.append(r.looked.mean()); K = k.reshape((8, 8)*3).transpose(0, 2, 4, 1, 3, 5).reshape(512, 512); same = (K == K[:, :1]).all(1); one += same.sum(); tot += 512
        print(sd, "boundaries looked at a block:", round(np.mean(look), 2), "| cells of 8 whole in one layer:", round(one/tot, 3))
def cell_error():
    """The lattice of 8 against 4 and 16: blocks in another rock."""
    for sd in SEEDS:
        g = np.random.default_rng(sd); base = None
        for c in (4, 8, 16):
            r = Rock(sd, replace(P(), cell=c)); lat = r.lattice((0, -500, 0), (999, 90, 0)); X, Y = np.meshgrid(np.arange(1000), np.arange(-500, 90)); s, k, f = lat.at(X, Y, 0*X)
            if base is None: base = k; bs = s
            else: print(sd, "corners every", c, ": other layer than with 4:", f"{(k != base).mean()*100:.2f}%", "height off by p99, max", (np.percentile(np.abs(s-bs), [99, 100])/256).round(2))
if __name__ == "__main__":
    for p in sys.argv[1:]: t = time.time(); print("==", p); globals()[p](); print("  ", round(time.time()-t, 1), "s", flush=True)
