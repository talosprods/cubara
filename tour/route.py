# The route of the live flight: down the valleys from the peaks to the sea.
import heapq, math, sys
S='tour/'
G=[list(map(int,l.split())) for l in open(S+'strook.txt')]
X0,Z0,ST,N=-27000,-48000,100,len(G)
SEA=20
def h(i,j): return G[j][i]
def ground(x,z):
    u=min(max((x-X0)/ST,0),N-1.001); v=min(max((z-Z0)/ST,0),N-1.001)
    i,j=int(u),int(v); a,b=u-i,v-j
    return (h(i,j)*(1-a)+h(i+1,j)*a)*(1-b)+(h(i,j+1)*(1-a)+h(i+1,j+1)*a)*b
# how far a cell stands over the lowest ground within 1.2 km: valley floors are 0
R=int(sys.argv[4]) if len(sys.argv)>4 else 12
OVER=float(sys.argv[5]) if len(sys.argv)>5 else 120
SIG=float(sys.argv[6]) if len(sys.argv)>6 else 8
WEAVE=float(sys.argv[7]) if len(sys.argv)>7 else 0
low=[[0]*N for _ in range(N)]
import collections
def slide(rows):
    out=[]
    for r in rows:
        o=[]
        for i in range(len(r)): o.append(min(r[max(0,i-R):i+R+1]))
        out.append(o)
    return out
t=slide(G); t=list(map(list,zip(*t))); t=slide(t); low=list(map(list,zip(*t)))
def cell(x,z): return int(round((x-X0)/ST)),int(round((z-Z0)/ST))
def path(a,b):
    s,e=cell(*a),cell(*b); D={s:0}; P={}; q=[(0,s)]
    while q:
        d,c=heapq.heappop(q)
        if c==e: break
        if d>D[c]: continue
        for dx in(-1,0,1):
            for dz in(-1,0,1):
                if dx==dz==0: continue
                n=(c[0]+dx,c[1]+dz)
                if not(0<=n[0]<N and 0<=n[1]<N): continue
                over=(h(*n)-low[n[1]][n[0]])/OVER
                climb=max(0,h(*n)-h(*c))/40
                w=math.hypot(dx,dz)*(1+over*over+climb)
                if d+w<D.get(n,1e18): D[n]=d+w; P[n]=c; heapq.heappush(q,(d+w,n))
    r=[e]
    while r[-1]!=s: r.append(P[r[-1]])
    return [(X0+i*ST,Z0+j*ST) for i,j in reversed(r)]
via=eval(sys.argv[1]) if len(sys.argv)>1 else [(-15500,-16500),(-12500,-25500),(-9500,-32500),(-3000,-39000),(1500,-42500)]
pts=[]
for a,b in zip(via,via[1:]): pts+=path(a,b)[(1 if pts else 0):]
def resample(p,step):
    o=[p[0]]; need=step
    for a,b in zip(p,p[1:]):
        L=math.dist(a,b); at=0
        while L-at>=need:
            at+=need; k=at/L; o.append(tuple(a[m]+(b[m]-a[m])*k for m in range(len(a)))); need=step
        need-=L-at
    return o
def smooth(p,sigma):
    n=int(3*sigma); w=[math.exp(-k*k/2/sigma/sigma) for k in range(-n,n+1)]; o=[]
    for i in range(len(p)):
        m=min(i,len(p)-1-i,n); ww=w[n-m:n+m+1]; s=sum(ww)
        o.append(tuple(sum(ww[k]*p[i-m+k][c] for k in range(2*m+1))/s for c in range(len(p[0]))))
    return o
p=resample(pts,50); p=smooth(p,SIG); p=resample(p,50)
if WEAVE:
    o=[]
    for i,(x,z) in enumerate(p):
        a,b=p[max(i-4,0)],p[min(i+4,len(p)-1)]; L=math.dist(a,b) or 1
        s=i*50; w=WEAVE*min(1,s/1500,(len(p)-1-i)*50/1500)*math.sin(2*math.pi*s/(2600+700*math.sin(s/5300)))
        o.append((x-(b[1]-a[1])/L*w,z+(b[0]-a[0])/L*w))
    p=resample(smooth(o,3),50)
print(len(p)*50/1000,'km; hoogte begin',round(ground(*p[0])),'eind',round(ground(*p[-1])))
hs=[ground(*q) for q in p]
print('laagste/hoogste grond onder de route',round(min(hs)),round(max(hs)))
for k in range(0,len(p),40): print(tuple(round(c) for c in p[k]),round(hs[k]),'wanden binnen 600:',round(max(ground(p[k][0]+600*math.cos(a/8*2*math.pi),p[k][1]+600*math.sin(a/8*2*math.pi)) for a in range(8))))
open(S+'lijn.txt','w').write('\n'.join(f'{x:.2f} {z:.2f}' for x,z in p))
# ---- the ride: height, speed, look and bank, written as one pose a tenth of a second
import subprocess
# the end: out over the sea, then a wide turn back to face the coast and the mountains
(x1,z1),(x2,z2)=p[-6],p[-1]; a=math.atan2(z2-z1,x2-x1)
q=list(p); x,z=p[-1]
for k in range(16): x+=50*math.cos(a); z+=50*math.sin(a); q.append((x,z))
side=1 if len(sys.argv)<3 else int(sys.argv[2])
for k in range(int(math.radians(250)*750/50)): a+=side*50/750; x+=50*math.cos(a); z+=50*math.sin(a); q.append((x,z))
q=resample(smooth(q,6),20)
EX='target.noindex/release/examples/tour_points'
def heights(ps):
    r=subprocess.run([EX],input='\n'.join(f'{round(x)} {round(z)}' for x,z in ps),capture_output=True,text=True).stdout.split()
    return list(map(int,r))
n=len(q)
tan=[math.atan2(q[min(i+1,n-1)][1]-q[max(i-1,0)][1],q[min(i+1,n-1)][0]-q[max(i-1,0)][0]) for i in range(n)]
for i in range(1,n):
    while tan[i]-tan[i-1]>math.pi: tan[i]-=2*math.pi
    while tan[i]-tan[i-1]<-math.pi: tan[i]+=2*math.pi
top=[-999]*n
for off in (-40,-20,0,20,40):
    hh=heights([(q[i][0]-off*math.sin(tan[i]),q[i][1]+off*math.cos(tan[i])) for i in range(n)])
    top=[max(SEA,t,v) for t,v in zip(top,hh)]
W=9 # 180 blocks each way
env=[max(top[max(0,i-W):i+W+1]) for i in range(n)]
s1=[v[0] for v in smooth([(e,) for e in env],12)]
clear=26
y=[v+clear for v in s1]
for it in range(6): # never closer than 16 to anything within 60 blocks
    lift=[max(0,max(top[max(0,i-3):i+4])+16-y[i]) for i in range(n)]
    if max(lift)==0: break
    l=[max(lift[max(0,i-8):i+9]) for i in range(n)]; l=[v[0] for v in smooth([(e,) for e in l],6)]
    y=[a+b*1.05 for a,b in zip(y,l)]
# the last turn climbs, to look back over the land
m=int(math.radians(250)*750/20)
for i in range(n-m,n): y[i]+=170*(0.5-0.5*math.cos(math.pi*(i-(n-m))/m))
cur=[0]*n
for i in range(5,n-5): cur[i]=(tan[i+5]-tan[i-5])/200
cur=[v[0] for v in smooth([(c,) for c in cur],6)]
VMAX=float(sys.argv[3]) if len(sys.argv)>3 else 125
v=[min(VMAX,math.sqrt(34/max(abs(c),1e-6))) for c in cur]
for i in range(n): v[i]=min(v[i],18+math.sqrt(2*9*20*i)) # from a drift to full speed
for i in range(n): v[i]=min(v[i],10+math.sqrt(2*7*20*(n-1-i)))
v=[a[0] for a in smooth([(b,) for b in v],10)]
T=[0.0]
for i in range(1,n): T.append(T[-1]+20/((v[i]+v[i-1])/2))
def at(arr,t):
    lo,hi=0,n-1
    while hi-lo>1:
        mid=(lo+hi)//2
        if T[mid]<=t: lo=mid
        else: hi=mid
    k=(t-T[lo])/(T[hi]-T[lo]) if T[hi]>T[lo] else 0
    return arr[lo]+(arr[hi]-arr[lo])*min(max(k,0),1)
DT=0.1; rows=[]; t=0
xs=[c[0] for c in q]; zs=[c[1] for c in q]
while t<=T[-1]:
    f=min(t+1.7,T[-1]); ex,ey,ez=at(xs,t),at(y,t),at(zs,t)
    yaw=at(tan,f)*0.75+at(tan,t)*0.25
    d=max(20,math.hypot(at(xs,f)-ex,at(zs,f)-ez)); slope=math.atan2(at(y,f)-ey,d)
    pitch=slope*0.8-math.radians(7)
    bank=math.atan(at(v,t)**2*at(cur,t)/62)
    rows.append((ex,ey,ez,yaw,pitch,max(-0.42,min(0.42,bank)))); t+=DT
rows=smooth(rows,5)
open(S+'vlucht.txt','w').write(f'{DT}\n'+'\n'.join(' '.join(f'{c:.4f}' for c in r) for r in rows))
gap=[y[i]-top[i] for i in range(n)]
turn=sum(abs(tan[i+1]-tan[i]) for i in range(n-1)); print('samen gedraaid',round(math.degrees(turn)),'graden; scherpste bocht straal',round(1/max(abs(c) for c in cur)))
print(f'duur {T[-1]:.0f} s, {n*20/1000:.1f} km, snelheid {min(v):.0f}-{max(v):.0f}, gem {n*20/T[-1]:.0f}; boven de grond min {min(gap):.0f} mediaan {sorted(gap)[n//2]:.0f} max {max(gap):.0f}; helling max {max(abs(math.degrees(r[5])) for r in rows):.0f} graden')
