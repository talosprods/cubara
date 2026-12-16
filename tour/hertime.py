# The same path at another speed: `hertime.py in.txt out.txt blocks_per_second [from_km to_km]`
import sys, math
src, out, v = sys.argv[1], sys.argv[2], float(sys.argv[3])
a, b = (float(sys.argv[4]), float(sys.argv[5])) if len(sys.argv) > 5 else (0, 1e9)
L = open(src).read().split('\n'); dt = float(L[0]); R = [list(map(float, l.split())) for l in L[1:] if l.strip()]
D = [0.0]
for p, q in zip(R, R[1:]): D.append(D[-1] + math.dist(p[:3], q[:3]))
lo, hi = a * 1000, min(b * 1000, D[-1])
import bisect
def at(d):
    i = min(max(bisect.bisect_right(D, d) - 1, 0), len(D) - 2); k = (d - D[i]) / ((D[i+1] - D[i]) or 1); k = min(max(k, 0), 1)
    return [x + (y - x) * k for x, y in zip(R[i], R[i+1])]
rows = []; d = lo; s = 4.0
while d < hi - 1:
    r = at(d); r[5] = max(-0.4, min(0.4, r[5] * (0.55 + 0.45 * v / 125))); rows.append(r)
    s = min(v, s + 5 * dt, math.sqrt(2 * 5 * max(hi - d, 0)) + 2); d += s * dt
open(out, 'w').write(f'{dt}\n' + '\n'.join(' '.join(f'{c:.4f}' for c in r) for r in rows))
print(f'{len(rows)*dt:.0f} s, {(hi-lo)/1000:.1f} km')
