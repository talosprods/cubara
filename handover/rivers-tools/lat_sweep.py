import subprocess,struct,sys,time
E='$REPO/.claude/worktrees/rock/target.noindex/release/examples/map_water'
D='$LEAD/scratch/rivers'
def rd(path):
    b=open(path,'rb').read()
    return [(struct.unpack_from('<q',b,i*10)[0],b[i*10+8],b[i*10+9]) for i in range(4096)]
sites={0:[(1000,0,0),(2000,-1,0),(3000,-1,-1)],1:[(1000,0,0),(2000,-1,0),(3000,-1,-1)],2:[(1000,0,0),(2000,-2,2),(3000,-3,-1)],3:[(1000,-8,15),(2000,-16,23),(3000,-24,-8)]}
steps={0:[1,2,4,8,16],1:[1,2,4,8,16],2:[1,2,4,16],3:[1,2,4,16,128]}
for lv in sites:
    ex=[]
    for seed,rx,rz in sites[lv]:
        subprocess.run([E,'dump','ranges','exact',str(seed),str(lv),str(rx),str(rz),D+'/x.bin'],check=True,capture_output=True)
        ex.append(rd(D+'/x.bin'))
    for st in steps[lv]:
        n=diff=0; rels=[]
        t0=time.time()
        for (seed,rx,rz),e in zip(sites[lv],ex):
            subprocess.run([E,'dump','ranges','lattice',str(seed),str(lv),str(rx),str(rz),D+'/l.bin',str(st)],check=True,capture_output=True)
            l=rd(D+'/l.bin')
            for p,x in zip(l,e):
                if x[2]&33: continue
                n+=1
                if p[1]!=x[1]: diff+=1
                elif p[1]==1 and x[0]>0: rels.append(abs(p[0]-x[0])/x[0])
        rels.sort(); q=lambda f: rels[int(len(rels)*f)] if rels else 0
        print('level',lv,'lattice',st,'nodes: land',n,'state differs %.2f%%'%(100*diff/n),'q rel err median %.3f p90 %.3f p99 %.3f'%(q(.5),q(.9),q(.99)),flush=True)
