"""A cliff as a player would see it: rays marched through whole blocks."""
import sys, time
from scenes import *; from draw import *
def view(S, sd, eye, look, name, title, W=1280, H=720, fov=70, mk={}, x0=-60, x1=1100, z0=-300, z1=760, far=900):
    sc = S(sd, **mk); t = time.time()
    X, Z = np.meshgrid(np.arange(x0, x1), np.arange(z0, z1), indexing="ij"); G = sc.ground(X, Z)
    WT = sc.water(X, Z) if hasattr(sc, "water") else np.full(G.shape, -10**6)
    top = np.maximum(G, WT)
    e = np.array(eye, float)
    if len(eye) == 3 and eye[1] is None: e[1] = 0
    if eye[1] is None: e = np.array([eye[0], float(top[int(eye[0])-x0, int(eye[2])-z0])+1.7, eye[2]])
    f = np.array(look, float); f[1] = look[1]; f /= np.sqrt((f**2).sum()); r = np.cross(f, [0, 1, 0]); r /= np.sqrt((r**2).sum()); u = np.cross(r, f)
    k = np.tan(np.radians(fov/2)); px, py = np.meshgrid((np.arange(W)+0.5)/W*2-1, 1-(np.arange(H)+0.5)/H*2)
    D = f+px[..., None]*k*r+py[..., None]*k*H/W*u; D = (D/np.sqrt((D**2).sum(-1, keepdims=True))).reshape(-1, 3)
    # a walk from column to column (whole blocks, no steps missed)
    n = len(D); c = np.floor(e[[0, 2]]).astype(I)[None].repeat(n, 0); dx, dz = D[:, 0], D[:, 2]
    sx, sz = np.where(dx > 0, 1, -1), np.where(dz > 0, 1, -1); ix, iz = 1/np.maximum(np.abs(dx), 1e-9), 1/np.maximum(np.abs(dz), 1e-9)
    tx = np.where(dx > 0, c[:, 0]+1-e[0], e[0]-c[:, 0])*ix; tz = np.where(dz > 0, c[:, 1]+1-e[2], e[2]-c[:, 1])*iz
    tin = np.zeros(n); side = np.zeros(n, I); hit = np.full((n, 3), 0, I); face = np.full(n, -1); dist = np.full(n, 1e9); live = np.arange(n)
    while len(live):
        cx, cz = c[live, 0], c[live, 1]; ok = (cx >= x0) & (cx < x1) & (cz >= z0) & (cz < z1) & (tin[live] < far); live = live[ok]; cx, cz = cx[ok], cz[ok]
        if not len(live): break
        h = top[cx-x0, cz-z0]; ya = e[1]+D[live, 1]*tin[live]; tout = np.minimum(tx[live], tz[live]); yb = e[1]+D[live, 1]*tout
        a = (ya < h) & (tin[live] > 0); b = ~a & (yb < h)
        i = live[a]; hit[i] = np.stack([cx[a], np.floor(ya[a]).astype(I), cz[a]], 1); face[i] = side[i]; dist[i] = tin[i]
        i = live[b]; hit[i] = np.stack([cx[b], h[b]-1, cz[b]], 1); face[i] = 2; dist[i] = (h[b]-e[1])/D[i, 1]
        g = ~(a | b); live = live[g]; m = tx[live] < tz[live]; p, q = live[m], live[~m]
        tin[p] = tx[p]; c[p, 0] += sx[p]; tx[p] += ix[p]; side[p] = 0
        tin[q] = tz[q]; c[q, 1] += sz[q]; tz[q] += iz[q]; side[q] = 1
    im = np.empty((n, 3)); im[:] = SKY; s = np.flatnonzero(face >= 0); P3 = hit[s]
    uq, inv = np.unique(P3, axis=0, return_inverse=True); inv = inv.ravel()
    # the box is large and mostly empty: ask it in cells of 64
    col = np.zeros((len(uq), 3)); q = uq//64; key = q[:, 0]*1000003+q[:, 1]*1009+q[:, 2]
    for kk in np.unique(key): w = np.flatnonzero(key == kk); col[w] = blocks(sc, *uq[w].T)["rgb"]
    gx, gz = uq[:, 0], uq[:, 2]; g = sc.ground(gx, gz); so = sc.soil(gx, gz)
    col[(uq[:, 1] >= g-so)] = SOIL; col[(uq[:, 1] == g-1) & (so > 0)] = GRASS; col[uq[:, 1] >= g] = WATER
    # light by face, a grain per sixteenth of a block, the sky's haze
    hp = e+D[s]*dist[s][:, None]; cell = np.floor(hp*16+1e-6).astype(I); wob = ((hash3(9, *cell.T) & U(31)).astype(float)/31-0.5)*np.clip(30/dist[s], 0, 1)*0.2
    fr = hp-P3; edge = np.min(np.where(np.arange(3)[None] == np.where(face[s] == 0, 0, np.where(face[s] == 1, 2, 1))[:, None], 1.0, np.minimum(fr, 1-fr)), 1)
    light = np.array([0.80, 0.66, 1.0])[face[s]]*(1+wob)*np.where(edge < 0.03, 1-0.18*np.clip(25/dist[s], 0, 1), 1.0)
    haze = np.clip(dist[s]/far, 0, 1)[:, None]**1.5*0.55; im[s] = (col[inv]*light[:, None])*(1-haze)+np.array(SKY)*haze
    o = Image.fromarray(np.clip(im, 0, 255).astype(np.uint8).reshape(H, W, 3)); d = ImageDraw.Draw(o); d.text((12, 8), title, fill=(20, 20, 20), font=font(18)); o.save(name)
    print(name, "eye", e, round(time.time()-t, 1), "s", len(uq), "blocks")
if __name__ == "__main__":
    exec(sys.argv[1])
