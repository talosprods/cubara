"""Three made-up grounds round the rule (the game's own maps are not used):
a plain, a range climbed through the rock, a canyon cut in a lifted plain."""
from core import *

def smooth(t): t = np.clip(t, 0.0, 1.0); return t*t*(3.0-2.0*t)
def f256(t): return np.floor(smooth(t)*256.0+0.5).astype(I)
SLOW = 6000                # the slow rise and fall comes in over this many blocks
SHUT, FADE = 24, 600        # the winding is 0 this near the shaped rock, and whole this much further

class Plain:
    name = "under a plain"
    def __init__(s, seed, p=P(), kinds=KINDS):
        s.seed = seed; s.rock = Rock(seed, p, kinds=kinds)
    def ground(s, x, z):
        return np.floor(100+16*noise2(s.seed+801, x/420.0, z/420.0)+5*noise2(s.seed+802, x/110.0, z/110.0)).astype(I)
    def soil(s, x, z): return np.full(np.shape(x), 4, I)

def fold_tilt(seed, x, z, m=1.0, age=0.5):
    """map/rock.rs, the folds of a range (no faults here)."""
    wx = x+900.0*noise2(seed+603, x/9000.0, z/9000.0); wz = z+900.0*noise2(seed+604, x/9000.0, z/9000.0)
    rx, rz = 0.8*wx-0.6*wz, 0.6*wx+0.8*wz
    return m*(0.3+0.7*age)*(1300.0*noise2(seed+605, rx/7000.0, rz/7000.0)+450.0*noise2(seed+606, wx/2800.0, wz/2800.0))

class Range:
    name = "in a mountain range"
    def __init__(s, seed, p=P(), kinds=KINDS):
        s.seed = seed; s.memo = {}
        s.rock = Rock(seed, p, tilt=s.tilt, wind=s.wind, kinds=kinds, slow=lambda x, y, z: f256((s.env(x, z)-y-SHUT)/SLOW))
    def tilt(s, x, z):
        """Corners every 16 blocks, mixed in ints, as the maps do."""
        x, z = np.asarray(x, I), np.asarray(z, I); i, j = x//16, z//16; u, v = x % 16, z % 16
        t = lambda a, b: np.floor(fold_tilt(s.seed, a*16.0, b*16.0)*256.0+0.5).astype(I)
        return ((t(i, j)*(16-u)+t(i+1, j)*u)*(16-v)+(t(i, j+1)*(16-u)+t(i+1, j+1)*u)*v+128)//256
    def ground(s, x, z):
        x, z = np.asarray(x, I), np.asarray(z, I)
        r = 1.0-np.abs(noise2(s.seed+811, x/900.0+0.3, z/1300.0))*1.7
        c = 40+430*np.maximum(r, 0.0)**2+70*noise2(s.seed+812, x/230.0, z/230.0)+18*noise2(s.seed+813, x/60.0, z/60.0)
        cost = np.floor(np.maximum(c, 0)*256).astype(I)
        return s.rock.stack.up(s.tilt(x, z), np.full(x.shape, 120*256, I), cost)//256
    def low(s, a, b):
        """The lowest ground round a corner of a lattice of 64."""
        k = np.unique(np.stack([a.ravel(), b.ravel()], 1), axis=0)
        new = np.array([q for q in map(tuple, k) if q not in s.memo], I).reshape(-1, 2)
        if len(new):
            o = np.arange(-96, 97, 16); ox, oz = (v.ravel() for v in np.meshgrid(o, o))
            g = s.ground((new[:, :1]*64+ox), (new[:, 1:]*64+oz)).min(1)
            for q, v in zip(map(tuple, new), g): s.memo[q] = float(v)
        return np.array([s.memo[q] for q in zip(a.ravel().tolist(), b.ravel().tolist())]).reshape(a.shape)
    def env(s, x, z):
        # the lowest ground, smoothed (a quadratic spline over three corners a side): never over the ground
        i, j = np.floor(x/64+0.5).astype(I), np.floor(z/64+0.5).astype(I); u, v = x/64-i, z/64-j
        w = lambda t: (0.5*(0.5-t)**2, 0.75-t*t, 0.5*(0.5+t)**2); wu, wv = w(u), w(v)
        e = sum(wu[a]*wv[b]*s.low(i+a-1, j+b-1) for a in range(3) for b in range(3))
        return e
    def wind(s, x, y, z): return f256((s.env(x, z)-y-SHUT)/FADE)
    def soil(s, x, z):
        g = lambda a, b: s.ground(x+a, z+b); d = np.maximum(np.abs(g(3, 0)-g(-3, 0)), np.abs(g(0, 3)-g(0, -3)))
        return np.where(d <= 5, 3, 0)

class Canyon:
    name = "by the wall of a canyon"
    U, FLOOR, S = 390, 110, 3.5      # the lift, the floor's width, the wall's slope
    def __init__(s, seed, p=P(), kinds=KINDS, wave=0):
        s.seed, s.wave = seed, wave; s.rock = Rock(seed, p, tilt=s.tilt, wind=s.wind, kinds=kinds, slow=lambda x, y, z: f256((s.dist(x, y, z)-SHUT)/SLOW))
    def tilt(s, x, z):
        """0 on plain land today. `wave`: the wall's rock and its cliffs rise and fall together."""
        if not s.wave: return np.zeros(np.broadcast(x, z).shape, I)
        x, z = np.asarray(x, float), np.asarray(z, float)
        return np.floor(256*s.wave*(noise2(s.seed+831, x/520.0, z/520.0)+0.35*noise2(s.seed+832, x/170.0, z/170.0))+0.5).astype(I)
    def off(s, x, z):
        """Blocks from the river's line (it runs along z, and bends)."""
        return np.abs(x-330.0-110.0*noise2(s.seed+821, z/640.0, 0*z+0.5)-35.0*noise2(s.seed+822, z/210.0, 0*z+0.5))
    def ground(s, x, z):
        x, z = np.asarray(x, I), np.asarray(z, I)
        land = 100+14*noise2(s.seed+801, x/420.0, z/420.0)+5*noise2(s.seed+802, x/110.0, z/110.0)
        d = s.off(x, z)+9*noise2(s.seed+823, x/70.0, z/70.0)
        cost = np.floor(np.maximum(d-s.FLOOR/2, 0)*s.S*256).astype(I)
        wall = s.rock.stack.up(s.tilt(x, z), np.full(x.shape, 96*256, I), cost, cliff=True)
        g = np.minimum(wall, np.floor((land+s.U)*256).astype(I))//256
        return np.where(d < 14, g-4, g)
    def dist(s, x, y, z):
        side = np.maximum(s.off(x, z)-(s.FLOOR/2+s.U/s.S), 0.0); down = np.maximum(92.0-y, 0.0)
        return np.sqrt(side*side+down*down)
    def wind(s, x, y, z): return f256((s.dist(x, y, z)-SHUT)/FADE)
    def soil(s, x, z):
        g = lambda a, b: s.ground(x+a, z+b); d = np.maximum(np.abs(g(2, 0)-g(-2, 0)), np.abs(g(0, 2)-g(0, -2)))
        return np.where(d <= 3, 3, 0)
    def water(s, x, z): return np.where(s.ground(x, z) < 95, 95, -10**6)

SCENES = [Plain, Range, Canyon]

SKY, GRASS, SOIL, WATER = (232, 238, 244), (106, 150, 72), (124, 92, 62), (70, 120, 176)
def blocks(sc, x, y, z, lat=None, cl=None):
    """Colour of whole blocks (flat arrays), and what they are."""
    r = sc.rock; x, y, z = (np.asarray(v, I).ravel() for v in (x, y, z))
    lo = (x.min(), y.min(), z.min()); hi = (x.max(), y.max(), z.max())
    m = r.p.ccell
    if lat is None: lat = r.lattice([v-m for v in lo], [v+m for v in hi])
    if cl is None: cl = clusters(r, sc.ground, [v-m for v in lo], [v+m for v in hi], lat)
    sh, k, f = lat.at(x, y, z); looked = r.looked; kind = r.stack.kind[k]
    ore = in_clusters(r, cl, x, y, z, sh, k)
    pal = np.array([q.rgb for q in r.kinds], np.uint8); orep = np.array([q.ore_rgb or (0, 0, 0) for q in r.kinds], np.uint8)
    c = np.where(ore[:, None], orep[kind], pal[kind])
    return dict(rgb=c, k=k, kind=kind, ore=ore, s=sh, f=f, cl=cl, looked=looked)

def cut_v(sc, x0, y0, w, h, z=0):
    """A vertical cut, one pixel a block, top row first."""
    X, Y = np.meshgrid(np.arange(x0, x0+w), np.arange(y0+h-1, y0-1, -1)); Z = np.full(X.shape, z)
    b = blocks(sc, X, Y, Z); im = b["rgb"].reshape(h, w, 3).copy()
    gx = np.arange(x0, x0+w); G = sc.ground(gx, 0*gx+z)[None]; S = sc.soil(gx, 0*gx+z)[None]
    im[(Y < G) & (Y >= G-S)] = SOIL; im[(Y == G-1) & (S > 0)] = GRASS; im[Y >= G] = SKY
    if hasattr(sc, "water"): im[(Y >= G) & (Y < sc.water(gx, 0*gx+z)[None])] = WATER
    b["ground"] = G; b["Y"] = Y; return im, b
def cut_h(sc, x0, z0, w, h, y):
    X, Z = np.meshgrid(np.arange(x0, x0+w), np.arange(z0, z0+h)); b = blocks(sc, X, np.full(X.shape, y), Z)
    im = b["rgb"].reshape(h, w, 3).copy(); im[y >= sc.ground(X, Z)] = SKY; return im, b
