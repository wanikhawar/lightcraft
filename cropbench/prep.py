import sys,subprocess,os,numpy as np
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from be import tags
from concurrent.futures import ThreadPoolExecutor
src,out=sys.argv[1],sys.argv[2]
def one(f):
    o=os.path.join(out,f[:-4]+'.px')
    if os.path.exists(o): return
    p=os.path.join(src,f); t=tags(p,(50719,50720,50730,274,256)); ox,oy=map(int,t.get(50719,(0,0))); cw,ch=map(int,t[50720]) if 50720 in t else (0,0)
    b=subprocess.run(['dcraw_emu','-h','-w','-4','-o','1','+M','-t','0','-Z','-',p],stdout=subprocess.PIPE,check=True).stdout
    parts=b.split(b'\n',3); w,h=map(int,parts[1].split())
    a=np.frombuffer(parts[3],'>u2',count=w*h*3).reshape(h,w,3)
    if cw: a=a[oy//2:oy//2+ch//2,ox//2:ox//2+cw//2]
    k=max(1,-(-max(a.shape)//2560)); H,W=a.shape[0]//k,a.shape[1]//k
    a=a[:H*k,:W*k].astype(np.float32).reshape(H,k,W,k,3).mean((1,3))/65535*2**t.get(50730,[0])[0]
    a=np.clip(a,0,1)
    with open(o+'.t','wb') as g:
        g.write(np.array([W,H],'<u4').tobytes()); g.write(np.round(a*65535).astype('<u2').tobytes())
    os.rename(o+'.t',o); print(f,w,h,(ox,oy,cw,ch),W,H,'orient',t.get(274),flush=True)
with ThreadPoolExecutor(3) as e: list(e.map(one,sorted(x for x in os.listdir(src) if x.endswith('.dng'))))
