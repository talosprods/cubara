import subprocess,struct,sys,os
E='$REPO/.claude/worktrees/rock/target.noindex/release/examples/map_water'
D='$LEAD/scratch/rivers'
kind=sys.argv[1]
def rd(path):
    b=open(path,'rb').read()
    return [(struct.unpack_from('<q',b,i*10)[0],b[i*10+8],b[i*10+9]) for i in range(4096)]
sites={1000:[(0,0,0),(1,0,0),(2,0,0),(3,0,0),(0,-1,0),(1,-1,0),(2,-1,1),(3,-8,15),(0,0,0),(1,7,1),(2,59,9),(3,473,77)],
 2000:[(0,0,0),(1,0,0),(2,0,0),(3,7,0),(0,-1,0),(1,-1,0),(2,-2,2),(3,-16,23),(1,3,0),(2,30,3),(3,244,28)],
 3000:[(0,0,0),(1,0,0),(2,0,0),(3,0,0),(0,-1,-1),(1,-1,-1),(2,-3,-1),(3,-24,-8),(1,0,0),(2,7,0),(3,61,3)]}

agg={}
for seed,l in sites.items():
    for lv,rx,rz in l:
        for c in ('lattice','exact'):
            subprocess.run([E,'dump',kind,c,str(seed),str(lv),str(rx),str(rz),D+'/'+c+'.bin'],check=True,capture_output=True)
        a,b=rd(D+'/lattice.bin'),rd(D+'/exact.bin')
        t=agg.setdefault(lv,dict(n=0,wet_l=0,wet_x=0,dry_l=0,dry_x=0,diff=0,rels=[]))
        for p,e in zip(a,b):
            if p[2]&33: continue
            t['n']+=1; t['wet_l']+=p[1]==1; t['wet_x']+=e[1]==1; t['dry_l']+=p[1]==2; t['dry_x']+=e[1]==2
            if p[1]!=e[1]: t['diff']+=1
            elif p[1]==1 and e[0]>0: t['rels'].append(abs(p[0]-e[0])/e[0])
for lv in sorted(agg):
    t=agg[lv]; r=sorted(t['rels']); 
    q=lambda f: r[int(len(r)*f)] if r else 0
    print('level',lv,'land',t['n'],'wet lattice',t['wet_l'],'wet exact',t['wet_x'],'dry lattice',t['dry_l'],'dry exact',t['dry_x'],'state differs',t['diff'],'rel q error median %.4f p90 %.4f p99 %.4f max %.3f'%(q(.5),q(.9),q(.99),r[-1] if r else 0))
