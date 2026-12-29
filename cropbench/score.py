import sys,json,csv
D=sys.path[0]+'/'
T=json.load(open(D+'truth.json'))
pub={r['scan']:r for r in csv.DictReader(open(D+'crop-to-frame-368.csv'))}
def load(p):
    o={}
    for r in csv.reader(open(p)):
        o[r[0]]=r
    return o
def err(r,t): return 1.0 if r[1]=='' else max(abs(float(a)-b) for a,b in zip(r[1:5],t))
A=load(sys.argv[1]); B=load(sys.argv[2]) if len(sys.argv)>2 and sys.argv[2]!='-' else None
def summ(E,tag):
    if '--held' in sys.argv and tag=='x': return
    for film in ('all','negative','bw','slide'):
        e=[v for k,v in E.items() if film=='all' or T[k+'.dng']['film']==film]
        print(f"{tag:8}{film:9} n={len(e):3} ret={sum(x<1 for x in e):3} 1%={sum(x<=.01 for x in e):3} 2%={sum(x<=.02 for x in e):3} 4%={sum(x<=.04 for x in e):3} wrong>4%={sum(.04<x<1 for x in e):3}")
EA={k:err(r,T[k+'.dng']['rect']) for k,r in A.items()}
summ(EA,'A')
if B:
    EB={k:err(r,T[k+'.dng']['rect']) for k,r in B.items()}; summ(EB,'B')
    for k in EA:
        a,b=EA[k],EB.get(k,1)
        if (a<=.04)!=(b<=.04) and '--held' not in sys.argv: print('GAIN' if a<=.04 else 'LOSS',k,T[k+'.dng']['film'],round(a,3),round(b,3))
summ({k:float(pub[k]['err_auto']) for k in EA},'pubauto'); summ({k:float(pub[k]['err_zap']) for k in EA},'pubzap')
if '-v' in sys.argv:
    for k,r in A.items():
        t=T[k+'.dng']
        print(k,t['film'],f"{EA[k]:.3f}",'pub',pub[k]['err_auto'],'zap',pub[k]['err_zap'],'t',' '.join(f"{x:.3f}" for x in t['rect']),'| got',' '.join(r[1:5]),r[5:9], 'ang',round(t['angle'],2))

if B:
    print('lost within 4%:',sum(EB[k]<=.04<EA[k] for k in EA),' gained:',sum(EA[k]<=.04<EB[k] for k in EA))
