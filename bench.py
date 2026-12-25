# Synthetic gradient and Bayer mosaic generated here for the retention experiment.
import json, socket, subprocess, time, pathlib, traceback
import numpy as np, tifffile
from PIL import Image
a = np.arange(24000000, dtype=np.uint16).reshape(4000,6000)
Image.fromarray((a>>8).astype('uint8')).convert('RGB').save('/tmp/test.jpg')
tags=[(50706,'B',4,(1,4,0,0),False),(50707,'B',4,(1,1,0,0),False),
 (50708,'s',0,'Synthetic Bayer',False),(33421,'H',2,(2,2),False),(33422,'B',4,(0,1,1,2),False),
 (50717,'I',1,65535,False),(50778,'H',1,21,False),
 (50721,'2i',9,tuple(x for v in (1,0,0,0,1,0,0,0,1) for x in (v,1)),False),
 (50728,'2I',3,(1,1,1,1,1,1),False)]
tifffile.imwrite('/tmp/test.dng',a,photometric=32803,metadata=None,extratags=tags)
del a
def run(ext,budget,port):
    path=pathlib.Path('/tmp/run.log')
    with path.open('w') as f:
        p=subprocess.Popen(['target/debug/lightcraft','--memory','--no-demo','--no-update-check','--control',str(port),'/tmp/test.'+ext],stdout=f,stderr=f)
    try:
        for i in range(300):
            if p.poll() is not None: raise RuntimeError('startup failed')
            try: s=socket.create_connection(('127.0.0.1',port),65);break
            except OSError: time.sleep(.1)
        stream=s.makefile('rb')
        def ask(method='ui.inspect',**params):
            s.sendall((json.dumps(dict(id=1,method=method,params=params))+'\n').encode())
            r=json.loads(stream.readline())
            if not r['ok']: raise RuntimeError(r)
            return r['result']
        def cmd(command,**params): return ask('engine.execute',command=command,params=params)
        def sample(label,r,ms=None):
            rss=int(pathlib.Path(f'/proc/{p.pid}/status').read_text().split('VmRSS:')[1].split()[0])/1024
            print(ext,budget,label,'RSS MiB',round(rss,1),'full',r['memory']['fullSource'],'full loads',path.read_text(errors='replace').count('BENCH_LOAD'),'region ready ms',ms,flush=True)
        for i in range(150):
            r=ask()
            if r['active'] is not None: break
            time.sleep(.1)
        if r['active'] is None: cmd('library.select',ids=[1])
        if budget: cmd('app.memoryBudget',mb=budget)
        cmd('view.detail')
        cmd('view.navigate',zoom='fit')
        time.sleep(6)
        sample('initial',ask())
        for i in range(3):
            start=time.monotonic()
            cmd('view.navigate',zoom={'percent':100},pan=[.48+i*.02,.5])
            while True:
                r=ask()
                region=(r['loupe'] or {}).get('region')
                if region and not region['pending'] and not r['perf']['rendersInFlight'] and not r['perf']['renderQueue']: break
                if time.monotonic()-start>45: raise RuntimeError((r['loupe'],r['status']))
                time.sleep(.04)
            sample('zoom'+str(i),r,round(1000*(time.monotonic()-start)))
            if i==2: cmd('view.photoGrid')
            else: cmd('view.navigate',zoom='fit')
            time.sleep(.2 if i==0 else 6)
            sample(['quick fit','settled fit','grid'][i],ask())
    finally:
        p.terminate()
        p.wait(timeout=10)
        print(path.read_text(errors='replace')[-750:])
fail=False
for i,(ext,mb) in enumerate([('jpg',0),('dng',0),('jpg',512),('dng',512)]):
    try: run(ext,mb,7980+i)
    except Exception: traceback.print_exc();fail=True
if fail: raise SystemExit(1)
