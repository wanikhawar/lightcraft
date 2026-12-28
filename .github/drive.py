import json, os, socket, subprocess, sys, time
import numpy as np
from PIL import Image
app, work, photos = sys.argv[1], sys.argv[2], sys.argv[3:]
out = f"{work}/out"; os.makedirs(out, exist_ok=True)
env = dict(os.environ, LIGHTCRAFT_CONFIG_DIR=f"{work}/config", APPIMAGE_EXTRACT_AND_RUN="1", RUST_BACKTRACE="1")
bad = []
def check(ok, what):
    print(("PASS " if ok else "FAIL ") + what, flush=True)
    if not ok: bad.append(what)
    if what.startswith("timed out"): raise SystemExit(what)
class App:
    def __init__(s, log):
        s.log = open(f"{out}/{log}", "w")
        s.p = subprocess.Popen([app, "--control", "7980", "--library", f"{work}/library", "--no-demo", "--no-update-check"], env=env, stdout=s.log, stderr=s.log)
        for _ in range(120):
            try: s.c = socket.create_connection(("127.0.0.1", 7980), timeout=120); break
            except OSError: time.sleep(1)
        s.f = s.c.makefile("rw"); s.n = 0
    def req(s, method, soft=False, **params):
        s.n += 1; s.f.write(json.dumps({"id": s.n, "method": method, "params": params}) + "\n"); s.f.flush()
        r = json.loads(s.f.readline())
        if not r.get("ok"):
            if soft: return r
            raise RuntimeError(f"{method} {params}: {r}")
        return r.get("result")
    def cmd(s, command, **params): return s.req("engine.execute", command=command, params=params)
    def shot(s, name):
        time.sleep(1); print("shot", name, s.req("ui.screenshot", soft=True, path=f"{out}/{name}.png"), flush=True)
    def widgets(s, f): return [w["id"] for w in s.req("ui.widgets", filter=f)]
    def click(s, id): return s.req("ui.clickWidget", id=id)
    def render(s, name):
        s.req("ui.render", path=f"{out}/{name}.png", size=900); return np.asarray(Image.open(f"{out}/{name}.png").convert("RGB")).astype(float).mean(2)
    def rss(s):
        kb = 0
        for p in os.listdir("/proc"):
            if p.isdigit():
                try:
                    t = open(f"/proc/{p}/status").read()
                    if "Name:\tlightcraft" in t: kb = max(kb, int(t.split("VmHWM:")[1].split()[0]))
                except (OSError, IndexError): pass
        return kb // 1024
    def dismiss(s):
        """First-run prompts."""
        for _ in range(6):
            s.req("ui.dialog.cancel", soft=True); time.sleep(1.5)
    def quit(s):
        s.req("app.quit", soft=True)
        try: s.p.wait(60)
        except subprocess.TimeoutExpired: check(False, "the app quits"); s.p.kill()
def develop(a): return a.cmd("develop.get")
def masks(a):
    d = develop(a); d = d.get("settings", d); return d.get("masks", []), d.get("depth_map") or d.get("depthMap")
def wait(what, f, t=300):
    t0 = time.time()
    while time.time() - t0 < t:
        if f(): return time.time() - t0
        time.sleep(0.5)
    check(False, f"timed out: {what}"); return t
a = App("app1.log")
print(a.cmd("depth.model.status"))
a.cmd("library.import", paths=photos)
wait("import", lambda: not a.cmd("activity.list")["tasks"], 180)
ids = [p["id"] if isinstance(p, dict) else p for p in (a.cmd("library.source", kind="all") or {}).get("ids", [])] or None
print("inspect", str(a.req("ui.inspect"))[:1500])
a.dismiss(); a.cmd("library.select", ids=[1]); a.req("ui.set", view="detail"); a.cmd("panel.masking"); time.sleep(3); a.dismiss()
print("develop keys", str(develop(a))[:600])
a.shot("01-tiles")
check("maskNew:depthRange" in a.widgets("maskNew"), "the Depth tile is shown")
a.click("maskNew:depthRange"); time.sleep(1); a.shot("02-offer"); check("depthModel" in json.dumps(a.req("ui.inspect")) or "link:depthLicense" in a.widgets("depthLicense"), "the download is offered")
st = a.cmd("depth.model.status"); check(not st["download"]["running"] and not st["installed"], "nothing downloads before a yes")
a.req("ui.dialog.confirm"); time.sleep(0.4); a.shot("03-downloading")
t = wait("download", lambda: a.cmd("depth.model.status")["installed"], 120); print(f"download {t:.1f}s"); a.shot("04-installed")
base = a.render("render-plain")
t0 = time.time(); a.req("ui.dialog.confirm"); time.sleep(0.3); a.shot("05-analyzing")
wait("analysis", lambda: not a.cmd("depth.model.status")["analyzing"]); wait("mask", lambda: masks(a)[0], 20)
print(f"analysis incl. mask {time.time()-t0:.1f}s, peak memory {a.rss()} MB")
m, dm = masks(a); check(len(m) == 1 and bool(dm), "the mask and the map are there"); print(json.dumps(m)[:500])
a.shot("06-mask")
a.cmd("edit.undo"); m, dm = masks(a); check(not m and not dm, "one undo removes both"); a.cmd("edit.redo"); check(len(masks(a)[0]) == 1, "redo")
a.cmd("mask.adjust", values={"exposure": -3.0}); near = a.render("render-near-dark"); a.shot("07-near-darkened")
diff = base - near; h = diff.shape[0]; print(f"darkening: top third {diff[:h//3].mean():.1f}, bottom third {diff[-h//3:].mean():.1f}")
print("drag", a.req("ui.dragWidget", soft=True, id="slider:maskRange:0:depthFar", fx=0.5, fy=0.5, dx=-40, steps=6)); print(json.dumps(masks(a)[0][0]["components"])[:300]); a.shot("08-slider")
a.cmd("edit.undo")
def turned(cmd, k, name):
    a.cmd(cmd); r = a.render(name); want = np.rot90(near, k)
    e = np.abs(r - want).mean() if r.shape == want.shape else 1e9
    check(e < 3.0, f"{cmd}: the mask turns with the photo (mean difference {e:.2f})"); a.cmd("edit.undo")
turned("photo.rotateRight", -1, "render-right"); turned("photo.rotateLeft", 1, "render-left")
a.quit(); a = App("app2.log"); time.sleep(5); a.dismiss(); a.cmd("library.select", ids=[1])
check("renders after restart" and np.abs(a.render("render-restarted") - near).mean() < 0.5, "after a restart the photo looks the same")
# a pasted range on a photo without a map, and a photo analyzed while turned
a.req("ui.set", view="detail")
for i in range(1, len(photos)):
    a.cmd("library.select", ids=[i + 1]); time.sleep(2)
    if not a.widgets("maskNew") and not a.widgets("maskRow"): a.cmd("panel.masking"); time.sleep(2)
    if not a.widgets("mask"): a.cmd("panel.masking"); time.sleep(2)
    if i == 1:
        a.cmd("mask.add", kind="linear"); a.cmd("mask.update", component=0, shape={"kind": "depthRange", "lo": 0.0, "hi": 0.4, "feather": 0.1}); a.shot("09-no-map")
        check("button:depthAnalyze0" in a.widgets("depthAnalyze"), "a range without a map offers Analyze Depth")
        plain = a.render(f"p{i}-plain"); a.cmd("mask.adjust", values={"exposure": -3.0}); check(np.abs(a.render(f"p{i}-nomap") - plain).max() == 0, "and changes nothing")
        a.click("button:depthAnalyze0")
    else:
        a.cmd("photo.rotateRight"); a.render(f"p{i}-plain"); a.cmd("mask.add", kind="depthRange", lo=0.0, hi=0.4)
    time.sleep(0.5); wait("analysis", lambda: not a.cmd("depth.model.status")["analyzing"]); time.sleep(1)
    if i > 1: a.cmd("mask.adjust", values={"exposure": -3.0})
    a.render(f"p{i}-near-dark"); a.shot(f"1{i}-photo{i}")
    check(bool(masks(a)[1]), f"photo {i} has a map")
print("peak memory", a.rss(), "MB"); a.quit()
print("\n".join(["", "RESULT:"] + (bad or ["all passed"]))); sys.exit(bool(bad))
