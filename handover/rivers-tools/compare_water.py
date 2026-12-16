import subprocess,struct,sys,os
E='$REPO/.claude/worktrees/rock/target.noindex/release/examples/map_water'
P='$LEAD/scratch/rivers/wm'
D='$LEAD/scratch/rivers'
SEA,BAD=1,32
def rd(path):
    b=open(path,'rb').read()
    return [(struct.unpack_from('<q',b,i*10)[0],b[i*10+8],b[i*10+9]) for i in range(4096)]
def one(seed,lv,rx,rz,kind,clim):
    subprocess.run([P,'dumpw',str(seed),str(lv),str(rx),str(rz),D+'/pw.bin'],capture_output=True,check=True,env=dict(os.environ,ENGINE='ranges',FIXES='1'))
    subprocess.run([E,'dump',kind,clim,str(seed),str(lv),str(rx),str(rz),D+'/ew.bin'],capture_output=True,check=True)
    a,b=rd(D+'/pw.bin'),rd(D+'/ew.bin')
    t=dict(n=0,wet_p=0,wet_e=0,dry_p=0,dry_e=0,same=0,statediff=0,qdiff=0,maxrel=0.0,startsp=0,startse=0)
    for p,e in zip(a,b):
        if p[2]&(SEA|BAD): continue
        t['n']+=1
        t['wet_p']+=p[1]==1; t['wet_e']+=e[1]==1; t['dry_p']+=p[1]==2; t['dry_e']+=e[1]==2
        if p[1]!=e[1]: t['statediff']+=1
        elif p[1]==1:
            if p[0]!=e[0]:
                t['qdiff']+=1; t['maxrel']=max(t['maxrel'],abs(p[0]-e[0])/max(p[0],1))
            else: t['same']+=1
    return t
sites={1000:[(0,0,0),(1,0,0),(2,0,0),(3,0,0),(0,-1,0),(1,-1,0),(2,-1,1),(3,-8,15),(0,0,0),(1,7,1),(2,59,9),(3,473,77)],
 2000:[(0,0,0),(1,0,0),(2,0,0),(3,7,0),(0,-1,0),(1,-1,0),(2,-2,2),(3,-16,23),(1,3,0),(2,30,3),(3,244,28)],
 3000:[(0,0,0),(1,0,0),(2,0,0),(3,0,0),(0,-1,-1),(1,-1,-1),(2,-3,-1),(3,-24,-8),(1,0,0),(2,7,0),(3,61,3)]}
if __name__!="__main__": raise SystemExit
kind=sys.argv[1]; clim=sys.argv[2]
agg={}
for seed,l in sites.items():
    for lv,rx,rz in l:
        t=one(seed,lv,rx,rz,kind,clim)
        a=agg.setdefault(lv,dict.fromkeys(t,0))
        for k in t: a[k]=max(a[k],t[k]) if k=='maxrel' else a[k]+t[k]
for lv in sorted(agg):
    a=agg[lv]; print(clim,'level',lv,'land',a['n'],'wet proto',a['wet_p'],'wet engine',a['wet_e'],'dry proto',a['dry_p'],'dry engine',a['dry_e'],'state differs',a['statediff'],'wet q equal',a['same'],'wet q differs',a['qdiff'],'max rel',round(a['maxrel'],3))
