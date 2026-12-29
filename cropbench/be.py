import struct,sys
def tags(fn,want):
    f=open(fn,'rb'); h=f.read(8); e='<' if h[:2]==b'II' else '>'; o=struct.unpack(e+'I',h[4:])[0]; r={}
    f.seek(o); n=struct.unpack(e+'H',f.read(2))[0]; ent=f.read(12*n)
    for i in range(n):
        t,ty,c,v=struct.unpack(e+'HHII',ent[i*12:i*12+12])
        if t in want:
            sz={1:1,2:1,3:2,4:4,5:8,10:8}.get(ty,1)*c; raw=ent[i*12+8:i*12+12]
            if sz>4: f.seek(v); raw=f.read(sz)
            if ty in(5,10): q=struct.unpack(e+('%dI'if ty==5 else '%di')%(2*c),raw); r[t]=[round(a/b,4) for a,b in zip(q[::2],q[1::2])]
            elif ty in(3,4): r[t]=struct.unpack(e+('%dH'if ty==3 else '%dI')%c,raw[:sz])
    return r
if __name__=='__main__':
    for fn in sys.argv[1:]: print(fn[-9:],tags(fn,(50721,50728,50730,50714,256,257,50719,50720)))
