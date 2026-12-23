"""Rock layers that wind through the ground, an ore in each: the rule.

A stand-alone prototype (step 1 of issue 570). Ints on the path to a block's
id; the noise is f64 with only + - * / and floor, rounded to an int once, at a
corner of the lattice, as the maps' own noise is.
Heights are in 1/256 block.
"""
import os
for v in ("OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS"):
    os.environ.setdefault(v, "2")
import numpy as np
from dataclasses import dataclass, replace

np.seterr(over="ignore")
U = np.uint64
I = np.int64

# ---------------------------------------------------------------- the hash
def hash2(salt, x, z):
    """map/hashing.rs, bit for bit."""
    x = np.asarray(x, I).astype(U); z = np.asarray(z, I).astype(U)
    s = np.asarray(salt, I).astype(U)
    a = z * U(0xA0761D6478BD642F)
    a = (a << U(32)) | (a >> U(32))
    h = (s * U(0x9E3779B97F4A7C15)) ^ (x * U(0xD6E8FEB86659FD93)) ^ a
    h ^= h >> U(32); h *= U(0xD6E8FEB86659FD93)
    h ^= h >> U(32); h *= U(0xD6E8FEB86659FD93)
    return h ^ (h >> U(32))

def hash3(salt, x, y, z):
    """The same mix with a third coordinate."""
    x = np.asarray(x, I).astype(U); y = np.asarray(y, I).astype(U); z = np.asarray(z, I).astype(U)
    a = z * U(0xA0761D6478BD642F); a = (a << U(32)) | (a >> U(32))
    b = y * U(0xE7037ED1A0B428DB); b = (b << U(17)) | (b >> U(47))
    h = (U(salt & 0xFFFFFFFFFFFFFFFF) * U(0x9E3779B97F4A7C15)) ^ (x * U(0xD6E8FEB86659FD93)) ^ a ^ b
    h ^= h >> U(32); h *= U(0xD6E8FEB86659FD93)
    h ^= h >> U(32); h *= U(0xD6E8FEB86659FD93)
    return h ^ (h >> U(32))

# ---------------------------------------------------------------- the noise
_G = np.array([(1.0,0.0),(0.9238795325,0.3826834324),(0.7071067812,0.7071067812),(0.3826834324,0.9238795325),
 (0.0,1.0),(-0.3826834324,0.9238795325),(-0.7071067812,0.7071067812),(-0.9238795325,0.3826834324),
 (-1.0,0.0),(-0.9238795325,-0.3826834324),(-0.7071067812,-0.7071067812),(-0.3826834324,-0.9238795325),
 (0.0,-1.0),(0.3826834324,-0.9238795325),(0.7071067812,-0.7071067812),(0.9238795325,-0.3826834324)])
def _fade(t): return t*t*t*(t*(t*6.0-15.0)+10.0)

def noise2(salt, x, z):
    """map/gradient.rs, the same operations."""
    x = np.asarray(x, float); z = np.asarray(z, float)
    xf, zf = np.floor(x), np.floor(z)
    xi, zi, fx, fz = xf.astype(I), zf.astype(I), x-xf, z-zf
    def c(i, j, dx, dz):
        g = _G[((hash2(salt, i, j) >> U(17)) & U(15)).astype(np.intp)]
        return g[..., 0]*dx + g[..., 1]*dz
    u, v = _fade(fx), _fade(fz)
    a, b = c(xi, zi, fx, fz), c(xi+1, zi, fx-1.0, fz)
    d, e = c(xi, zi+1, fx, fz-1.0), c(xi+1, zi+1, fx-1.0, fz-1.0)
    p = a + u*(b-a)
    return 1.41*(p + v*(d + u*(e-d) - p))

def noise3(salt, x, y, z):
    """Gradient noise in three dimensions: the twelve edge gradients (dx+-dy
    and so on), so a corner is one hash and one addition. Roughly [-1, 1]."""
    xf, yf, zf = np.floor(x), np.floor(y), np.floor(z)
    xi, yi, zi = xf.astype(I), yf.astype(I), zf.astype(I)
    fx, fy, fz = x-xf, y-yf, z-zf
    u, v, w = _fade(fx), _fade(fy), _fade(fz)
    def c(i, j, k):
        h = hash3(salt, xi+i, yi+j, zi+k) >> U(17)
        axis = (h >> U(2)) % U(3)
        dx, dy, dz = fx-i, fy-j, fz-k
        a = np.where(axis == 0, dy, dx); b = np.where(axis == 2, dy, dz)
        return np.where(h & U(1), -a, a) + np.where(h & U(2), -b, b)
    def lerp(t, a, b): return a + t*(b-a)
    return lerp(w, lerp(v, lerp(u, c(0,0,0), c(1,0,0)), lerp(u, c(0,1,0), c(1,1,0))),
                   lerp(v, lerp(u, c(0,0,1), c(1,0,1)), lerp(u, c(0,1,1), c(1,1,1))))

# ---------------------------------------------------------------- today's stack
WLO, WHI, ONE = -5000*256, 9000*256, 1 << 16
THICKNESS = [3072,3198,3328,3465,3606,3754,3907,4067,4234,4407,4587,4775,4970,5173,5385,5605,5834,6073,6322,6580,
 6849,7129,7421,7725,8041,8370,8712,9068,9439,9825,10227,10646,11081,11534,12006,12497,13008,13541,14094,14671,15271,
 15896,16546,17223,17927,18661,19424,20219,21046,21907,22803,23735,24706,25717,26769,27864,29004,30190,31425,32710,
 34048,35441,36891,38400]
def _h(salt, a, b): return int(hash2(salt, a, b))

LOG = THICKNESS
@dataclass(frozen=True)
class Kind:
    name: str; rgb: tuple; ore: str; ore_rgb: tuple; count: int; new: bool = False

# How often a rock is in a deck of 26 is the dial for rarity: PROVISIONAL.
KINDS = [
 Kind("rock_1 sage",      (153,158,133), "emerald",   ( 16,150, 72), 1),
 Kind("rock_2 terracotta",(199,107, 77), "iron",      ( 92, 36, 22), 4),
 Kind("rock_3 dark red",  (148, 77, 61), "power ore", (255, 24, 24), 2),
 Kind("rock_4 orange",    (224,145, 92), "copper",    (176, 66,  8), 3),
 Kind("rock_5 brown",     (140, 92, 77), None, None, 2),
 Kind("rock_6 cream",     (237,209,163), None, None, 2),
 Kind("rock_7 tan",       (194,153,110), None, None, 2),
 Kind("rock_8 pale",      (219,201,173), None, None, 2),
 Kind("NEW black",        ( 72, 70, 76), "coal",      (  6,  6,  8), 4, True),
 Kind("NEW yellow",       (226,178, 62), "gold",      (255,244,120), 2, True),
 Kind("NEW white-blue",   (206,222,230), "diamond",   ( 24,170,214), 2, True),
]

@dataclass(frozen=True)
class P:
    """What decides the look. Blocks, unless it says otherwise."""
    # the winding: steps (wavelength, amplitude), one after another
    steps: tuple = ((800, 520), (800, 520), (300, 110))
    roll: tuple = (12000, 4200)  # the slow rise and fall of the whole stack: without it a rock keeps one height all over a world
    cell: int = 8                # the lattice's cell
    # swelling and ending: how far a boundary moves, and over what length
    move: int = 40
    move_wave: int = 420
    bed: int = 32                # a layer of the table holds about one lens per this many blocks
    lens: tuple = (8, 40)        # what a lens is thick on average, thinnest and thickest (log-spread)
    thin: int = 200              # a layer thinner than this (1/100 block of the stack) is left out
    # clusters
    ccell: int = 16
    r0: int = 330                # radius at the surface, 1/256 block
    r1: int = 1000               # radius where it has levelled off
    far: int = 512               # distance at which it has levelled off
    flat: int = 1                # flattening across the layer
    keep: int = 160              # of 256 candidates kept

class Stack:
    """map/rock.rs's table as it stands, and pages without end above and under
    it; every layer's rock from a shuffled deck."""
    PAGES = 14
    def __init__(s, seed, p=P(), kinds=KINDS):
        s.seed, s.kinds = seed, kinds
        def layer(i):
            h = _h(seed+620, i, 5); t = THICKNESS[(h & 0xffffffff) >> 26]
            cl = h >> 32; v = _h(seed+621, i, 6) & 0xffffffff
            hh = 29491+((13107*v)>>32) if cl < 0x55555555 else 52429+((26214*v)>>32) if cl < 0xAAAAAAAA else 104858+((78643*v)>>32)
            return [t, (ONE << 16)//hh, cl >= 0xAAAAAAAA]
        up, x, i = [], 0, 0
        while x < WHI: l = layer(i); x += l[0]; up.append(l); i += 1
        dn, x, i = [], 0, -1
        while x > WLO: l = layer(i); x -= l[0]; dn.append(l); i -= 1
        dn.reverse(); ls = dn+up; b0 = -sum(l[0] for l in dn)
        a = ln = sm = 0
        for k in range(len(ls)):
            ln += ls[k][0]; sm += ls[k][0]*ls[k][1]
            if ln >= 600*256 or k+1 == len(ls):
                for l in ls[a:k+1]: l[1] = min(max((l[1]*ln*ONE*2+sm)//(2*sm), 1), ONE*100//45)
                a, ln, sm = k+1, 0, 0
        b, r = [b0], [0]
        for l in ls: b.append(b[-1]+l[0]); r.append(r[-1]+l[0]*l[1])
        k = max(j for j in range(len(b)) if b[j] <= 0)
        r0 = r[k]+(0-b[k])*ls[k][1]
        s.b = np.array(b, I); s.r = np.array([v-r0 for v in r], I)
        s.inv = np.array([l[1] for l in ls], I); s.hard = np.array([l[2] for l in ls])
        # --- the pages: every page holds one deck, and the same thicknesses
        # (a log-spread set that adds up to the page), dealt anew
        n = s.deck_size = sum(k.count for k in kinds)
        t = [THICKNESS[(2*j+1)*64//(2*n)] for j in range(n)]
        s.page_h = (sum(t)//(16*256))*(16*256); t[-1] += s.page_h-sum(t)
        def page(j):   # thicknesses of page j
            o = np.argsort([_h(seed+660, j*n+q, 7) for q in range(n)], kind="stable")
            return [t[q] for q in o]
        above = [v for j in range(s.PAGES) for v in page(j)]
        below = [v for j in range(-s.PAGES, 0) for v in page(j)]
        s.i0 = -len(dn)-len(below)          # index of the lowest layer in this array
        lo = b0-np.cumsum(below[::-1])[::-1]
        hi = b[-1]+np.cumsum(above)
        T = np.concatenate([lo, s.b, hi]).astype(I)       # the table's boundaries
        idx = s.i0+np.arange(len(T)-1); kind = s.deal(idx, 662)
        # --- the lenses: thin layers inside a layer of the table, of no
        # thickness at all where the stack shapes the ground
        nl = 1 << 16; e = []       # (height, half the opening, rock, name for the hash)
        lenskind = s.deal(np.arange(4*idx[0], 4*idx[-1]+4), 663)
        for j, i in enumerate(idx):
            t = int(T[j+1]-T[j]); h = _h(seed+664, int(i), 9)
            q = min(3, (t+(h & 0xffff)*(p.bed*256) // 65536)//(p.bed*256)) if p.bed else 0
            e.append((T[j], 0, kind[j], 8*int(i)))
            for m in range(q):
                hh = _h(seed+665, 4*int(i)+m, 9)
                # in the middle half of its own share of the layer
                w = int(T[j])+t*(4*m+1)//(4*q)+((t*2//(4*q))*(hh & 0xffff) >> 16)
                o = LOG[(hh >> 16) & 63]*(p.lens[1]-p.lens[0])//(LOG[63]-LOG[0])+p.lens[0]*256-LOG[0]*(p.lens[1]-p.lens[0])//(LOG[63]-LOG[0])
                r = lenskind[4*j+m]
                if r == kind[j]: r = lenskind[4*j+3]
                if r == kind[j]: continue
                e.append((w, -o//2, r, 8*int(i)+2*m+1)); e.append((w, o//2, kind[j], 8*int(i)+2*m+2))
        s.B = np.array([v[0] for v in e]+[T[-1]], I); s.o = np.array([v[1] for v in e]+[0], I)
        s.kind = np.array([v[2] for v in e], I); s.n = len(e); s.table = np.array([v[3] % 8 == 0 for v in e])
        s.T, s.tkind = T, kind; s.reach = p.move*256+int(np.abs(s.o).max())
        h = hash2(seed+661, np.array([v[3] for v in e]+[8*int(idx[-1])+8]), 3)
        c = np.stack([((h >> U(12*j)) & U(0xfff)).astype(I)-2048 for j in range(3)])  # three weights a boundary
        q = np.abs(c).sum(0); s.c = c*1024//np.maximum(q, 1)      # their sizes add up to 1024
    def deal(s, idx, salt):
        """Rock of layer idx: page idx div n of the deck; three in a row always differ."""
        n = s.deck_size; out = np.empty(len(idx), I); cards = [k for k, d in enumerate(s.kinds) for _ in range(d.count)]
        memo = {}
        def mend(d, prev, end):
            """Swap a card that equals one of the two before it with the first
            card (of the first `end`) that leaves both places in order."""
            def bad(m): e = prev+d; m += len(prev); return e[m] in e[max(0, m-2):m]
            for i in 2*list(range(end)):          # twice: what the first round could not place, the second can
                if not bad(i): continue
                for j in range(end):
                    d[i], d[j] = d[j], d[i]
                    if not any(bad(m) for a in (i, j) for m in range(a, min(a+3, n))): break
                    d[i], d[j] = d[j], d[i]
            return d
        def raw(p):
            o = np.argsort([_h(s.seed+salt, p*n+q, 11) for q in range(n)], kind="stable")
            return mend([cards[q] for q in o], [], n)
        def dealt(p):     # the last two cards stay, so a page asks its neighbour's raw deal and no more
            if p not in memo: memo[p] = mend(raw(p), raw(p-1)[-2:], n-2)
            return memo[p]
        for j, i in enumerate(idx): out[j] = dealt(int(i)//n)[int(i) % n]
        return out
    # the climb's table (today's range only)
    def R(s, w): k = np.clip(np.searchsorted(s.b, w, "right")-1, 0, len(s.inv)-1); return s.r[k]+(w-s.b[k])*s.inv[k]
    def Rinv(s, p, cliff=False):
        k = np.clip(np.searchsorted(s.r, p, "right")-1, 0, len(s.inv)-1)
        v = s.b[k]+(p-s.r[k])//s.inv[k]
        return np.where(s.hard[k], s.b[k+1], v) if cliff else v
    def up(s, tilt, h, cost, cliff=False): return np.maximum(h, tilt+s.Rinv(s.R(h-tilt)+(cost << 16), cliff))

# ---------------------------------------------------------------- the ground's rock
class Rock:
    """`where` gives the tilt (1/256 block) of a column and how much of the
    winding a place has (0..256: 0 where the stack shapes the ground)."""
    def __init__(s, seed, p=P(), tilt=None, wind=None, kinds=KINDS, slow=None):
        s.seed, s.p, s.stack, s.kinds = seed, p, Stack(seed, p, kinds), kinds
        s.tilt = tilt or (lambda x, z: np.zeros(np.broadcast(x, z).shape, I))
        s.wind = wind or (lambda x, y, z: np.full(np.broadcast(x, y, z).shape, 256, I))
        s.slow = slow or (lambda x, y, z: 256)     # the same for the slow rise and fall
        s.nodes_made = 0; s.has_ore = np.array([k.ore is not None for k in kinds])
    def node(s, x, y, z):
        """One corner of the lattice: W, and the three slow fields that move the boundaries."""
        p = s.p; x, y, z = (np.asarray(v, float) for v in (x, y, z)); s.nodes_made += x.size
        X, Y, Z = x, y, z
        for j, (wl, am) in enumerate(p.steps):
            q = s.seed+670+10*j; a, b, c = X/wl, Y/wl, Z/wl
            X, Y, Z = X+am*noise3(q, a, b, c), Y+am*noise3(q+1, a, b, c), Z+am*noise3(q+2, a, b, c)
        f = s.wind(x, y, z)
        # places in the rock itself (X, Z), so a swelling follows its layer through a fold
        w = p.move_wave
        F = [noise3(s.seed+700+j, X/w, Y/(4*w), Z/w) for j in range(3)]
        W = np.floor((y-Y)*256.0+0.5).astype(I)
        rl, ra = p.roll
        L = np.floor(ra*noise3(s.seed+690, X/rl, Y/(2*rl), Z/rl)*256.0+0.5).astype(I) if ra else 0*W
        F = [np.clip(np.floor(v*1.6*1024.0+0.5).astype(I), -1024, 1024) for v in F]
        return np.stack([((W*f) >> 8)+((L*s.slow(x, y, z)) >> 8)]+[(v*f) >> 8 for v in F]+[f])
    def lattice(s, lo, hi):
        """Corners over a box of blocks [lo, hi]."""
        c = s.p.cell; a = [int(np.floor(v/c)) for v in lo]; b = [int(np.floor(v/c))+1 for v in hi]
        g = np.meshgrid(*[np.arange(a[i], b[i]+1)*c for i in range(3)], indexing="ij")
        return Lattice(s, a, s.node(*g))
    def edge(s, k, F, f):
        """Where the lower boundary of layer k lies at a place."""
        st = s.stack
        return st.B[k]+(st.o[k]*f >> 8)+(((st.c[0][k]*F[0]+st.c[1][k]*F[1]+st.c[2][k]*F[2]) >> 10)*(s.p.move*256) >> 10)
    def layer_of(s, sh, F, f):
        """The highest layer whose moved lower boundary lies at or under sh, but
        for a layer thinner than `thin` here: its neighbour below takes it."""
        st = s.stack; thin = s.p.thin*256//100
        k = np.clip(np.searchsorted(st.B, sh+(st.reach*f >> 8)+thin, "right")-1, 0, st.n-1); looked = np.ones(k.shape, I)
        top = st.B[k+1]                                     # the lowest boundary over the place so far
        todo = np.arange(len(k))
        while len(todo):
            kt = k[todo]; e = s.edge(kt, F[:, todo], f[todo])
            under = e <= sh[todo]; lean = under & (top[todo]-e < thin)
            go = (~under | lean) & (kt > 0)
            up = todo[~under]; top[up] = np.minimum(top[up], e[~under])
            todo = todo[go]; k[todo] -= 1; looked[todo] += 1
        s.looked = looked
        return k

class Lattice:
    def __init__(s, rock, a, v): s.rock, s.a, s.v = rock, a, v
    def at(s, x, y, z):
        """Height in the stack, the layer, for whole blocks (flat arrays)."""
        c = s.rock.p.cell; x, y, z = (np.asarray(v, I).ravel() for v in (x, y, z))
        i, j, k = x//c-s.a[0], y//c-s.a[1], z//c-s.a[2]; u, v, w = x % c, y % c, z % c
        out = np.zeros((5, len(x)), I)
        for di in (0, 1):
            for dj in (0, 1):
                for dk in (0, 1):
                    g = (u if di else c-u)*(v if dj else c-v)*(w if dk else c-w)
                    out += s.v[:, i+di, j+dj, k+dk]*g
        out = (out+c**3//2)//c**3
        sh = y*256-s.rock.tilt(x, z)-out[0]
        return sh, s.rock.layer_of(sh, out[1:4], out[4]), out[4]

# ---------------------------------------------------------------- clusters
# Columns looked at round a cluster's middle: rings, further apart further out.
RINGS = [(0, 1), (6, 8), (12, 8), (20, 8), (32, 8), (50, 16), (80, 16), (128, 16), (200, 16), (320, 16), (512, 16)]
_D16 = [(int(round(g[0]*256)), int(round(g[1]*256))) for g in _G]
def ring_columns(rings=RINGS):
    o = []
    for r, n in rings:
        for q in range(n): g = _D16[q*(16//n)]; o.append((r*g[0]//256, r*g[1]//256))
    return np.array(o, I)
COLS = ring_columns()

def distance_to_open(ground, x, y, z, cols=COLS, cap=512):
    """Blocks from a place to the open air, from the ground at a few columns; 0 in the open."""
    best = np.full(len(x), cap*cap, I)
    for dx, dz in cols:
        G = ground(x+dx, z+dz); d = np.maximum(G-y, 0); best = np.minimum(best, d*d+dx*dx+dz*dz)
    return np.floor(np.sqrt(best.astype(float))).astype(I)

def radius(p, d):
    """1/256 block: rises from r0 and levels off at `far`, twice as fast at first."""
    d = np.minimum(d, p.far); return p.r0+(p.r1-p.r0)*d*(2*p.far-d)//(p.far*p.far)

def clusters(rock, ground, lo, hi, lat):
    """Every cluster whose middle lies in the box: middle, radius, layer, height in the stack."""
    p, c, sd = rock.p, rock.p.ccell, rock.seed
    g = np.meshgrid(*[np.arange(lo[i]//c, hi[i]//c+1) for i in range(3)], indexing="ij")
    gx, gy, gz = (v.ravel() for v in g); h = hash3(sd+720, gx, gy, gz)
    on = ((h & U(255)).astype(I) < p.keep); gx, gy, gz, h = gx[on], gy[on], gz[on], h[on]
    x, y, z = (gg*c+((h >> U(sh)) % U(c)).astype(I) for gg, sh in ((gx, 8), (gy, 20), (gz, 32)))
    inb = (x >= lo[0]) & (x <= hi[0]) & (y >= lo[1]) & (y <= hi[1]) & (z >= lo[2]) & (z <= hi[2])
    x, y, z, h = x[inb], y[inb], z[inb], h[inb]
    sh, k, _ = lat.at(x, y, z)
    on = rock.has_ore[rock.stack.kind[k]] & (y < ground(x, z)); x, y, z, h, sh, k = (v[on] for v in (x, y, z, h, sh, k))
    d = distance_to_open(ground, x, y, z)
    r = radius(p, d); r = r*(192+((h >> U(44)) & U(127)).astype(I))//256     # 0.75 to 1.25 of it
    return dict(x=x, y=y, z=z, r=r, k=k, s=sh, d=d)

def in_clusters(rock, cl, x, y, z, sh, k):
    """Which of these blocks (flat arrays) are ore: in a cluster's blob and in its own layer."""
    out = np.zeros(len(x), bool); p = rock.p; c = p.ccell
    if not len(cl["x"]): return out
    # clusters by cell, one a cell
    key = lambda a, b, d: (a+(1 << 20))*(1 << 42)+(b+(1 << 20))*(1 << 21)+(d+(1 << 20))
    ck = key(cl["x"]//c, cl["y"]//c, cl["z"]//c); o = np.argsort(ck); ck = ck[o]
    rough = ((hash3(rock.seed+721, x, y, z) & U(127)).astype(I))     # an uneven edge
    for a in (-1, 0, 1):
        for b in (-1, 0, 1):
            for d in (-1, 0, 1):
                q = key(x//c+a, y//c+b, z//c+d); i = np.minimum(np.searchsorted(ck, q), len(ck)-1)
                hit = np.flatnonzero(ck[i] == q); m = o[i[hit]]
                dx, dy, dz = x[hit]-cl["x"][m], y[hit]-cl["y"][m], z[hit]-cl["z"][m]
                ds = (sh[hit]-cl["s"][m])
                e = (dx*dx+dy*dy+dz*dz)*65536+p.flat*ds*ds
                r = cl["r"][m]; e = e*(224+rough[hit]//2+0)//256
                out[hit] |= (e <= r*r) & (k[hit] == cl["k"][m])
    return out
