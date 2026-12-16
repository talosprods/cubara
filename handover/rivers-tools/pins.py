import subprocess,struct,os,sys
P='$LEAD/scratch/rivers/wm'
D='$LEAD/scratch/rivers'
sites={1000:[(0,0,0),(1,0,0),(2,0,0),(3,0,0),(0,-1,0),(1,-1,0),(2,-1,1),(3,-8,15),(1,7,1),(2,59,9),(3,473,77)],
 2000:[(0,0,0),(1,0,0),(2,0,0),(3,7,0),(0,-1,0),(1,-1,0),(2,-2,2),(3,-16,23),(1,3,0),(2,30,3),(3,244,28)],
 3000:[(0,0,0),(1,0,0),(2,0,0),(3,0,0),(0,-1,-1),(1,-1,-1),(2,-3,-1),(3,-24,-8),(1,0,0),(2,7,0),(3,61,3)]}
for seed,l in sites.items():
    for lv,rx,rz in l:
        subprocess.run([P,'dumpw',str(seed),str(lv),str(rx),str(rz),D+'/pw.bin'],check=True,capture_output=True,env=dict(os.environ,ENGINE='ranges',FIXES='1'))
        b=open(D+'/pw.bin','rb').read()
        h=0xcbf29ce484222325
        for i in range(4096):
            q,s,f=struct.unpack_from('<qBB',b,i*10)
            if f&33: q,s=0,0
            if s!=1: q=0
            for byte in struct.pack('<q',q)+bytes([s]):
                h^=byte; h=(h*0x100000001b3)&0xffffffffffffffff
        print(f"    ({seed}, {lv}, {rx}, {rz}, 0x{h:016x}),")
