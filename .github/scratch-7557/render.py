import hashlib
import json
import os
from pathlib import Path
import platform
import socket
import statistics
import subprocess
import sys
import tempfile
import time

from PIL import Image

NAMES = ["IMG_3899", "IMG_3900", "IMG_3932", "IMG_3933"]
SAMPLES = Path("samples").resolve()
FILES = [SAMPLES / (name + ".CR2") for name in NAMES]


def call(port, method, **params):
    with socket.create_connection(("127.0.0.1", port), timeout=65) as sock:
        sock.sendall(json.dumps({"method": method, "params": params}).encode() + b"\n")
        reply = json.loads(sock.makefile("rb").readline())
    if not reply["ok"]:
        raise RuntimeError(f'{method}: {reply.get("error", reply)}')
    return reply["result"]


def command(port, name, **params):
    return call(port, "engine.execute", command=name, params=params)


def wait_for(port, process, predicate, seconds=100):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"LightCraft exited with code {process.returncode}")
        try:
            state = call(port, "ui.inspect")
        except (OSError, ValueError):
            time.sleep(1)
            continue
        if predicate(state):
            return state
        time.sleep(1)
    raise RuntimeError("Timed out waiting for an active, finished native render")


def sample_colour(path, image_rect=None, scale=1):
    with Image.open(path) as image:
        if image_rect:
            x, y, width, height = [number * scale for number in image_rect]
            image = image.crop(tuple(round(value) for value in (x, y, x + width, y + height)))
        image = image.convert("RGB").resize((100, 100), Image.Resampling.BOX)
        sky = list(image.crop((10, 10, 90, 35)).getdata())
        return {
            "sky_rgb_median": [statistics.median(channel) for channel in zip(*sky)],
            "sky_rgb_spread_median": statistics.median(max(pixel) - min(pixel) for pixel in sky),
            "sky_blue_minus_red_median": statistics.median(blue - red for red, _, blue in sky),
        }


def native(exe, label):
    with tempfile.TemporaryDirectory(prefix="lightcraft-7557-") as tmp:
        root = Path(tmp)
        log_path = root / "app.log"
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = os.environ | {"LIGHTCRAFT_CONFIG_DIR": str(root / "prefs"), "LIGHTCRAFT_GPU_BACKEND": "glow"}
        with log_path.open("wb") as log:
            process = subprocess.Popen(
                [str(exe.resolve()), "--library", str(root / "library"), "--no-demo",
                 "--no-update-check", "--control", str(port)],
                env=env, stdout=log, stderr=log,
            )
            try:
                wait_for(port, process, lambda state: bool(state["window"]))
                report = command(port, "library.import", paths=list(map(str, FILES)), mode="add")
                ids = report.get("imported", [])
                if len(ids) != len(NAMES) or report.get("failed"):
                    raise RuntimeError(f"Import did not produce four photos: {report}")
                for name, photo_id in zip(NAMES, ids):
                    command(port, "library.select", ids=[photo_id], active=photo_id)
                    call(port, "ui.set", view="detail", right="edit")

                    def finished(state):
                        loupe = state.get("loupe") or {}
                        if loupe.get("photo") != photo_id:
                            return False
                        if loupe.get("failed"):
                            raise RuntimeError(f"{name}: {loupe['failed']}")
                        return (loupe.get("source") in ("render", "cached") and not loupe.get("pending")
                                and not state["perf"]["renderQueue"] and not state["perf"]["rendersInFlight"]
                                and bool(state.get("imageRect")))

                    state = wait_for(port, process, finished)
                    screenshot = root / (name + ".png")
                    call(port, "ui.screenshot", path=str(screenshot))
                    log_text = log_path.read_text(errors="replace")
                    capture = "headless fallback" if "rendering headlessly" in log_text.lower() else "native"
                    call(port, "ui.widgets")
                    row = sample_colour(screenshot, state["imageRect"], state["pixelsPerPoint"])
                    print(json.dumps({"test": label, "file": name, "loupe": state["loupe"]["source"],
                                      "capture": capture, "gpu": state["perf"].get("gpu"), "main_on_gpu": state["perf"].get("mainOnGpu"),
                                      **row}), flush=True)
            finally:
                if process.poll() is None:
                    process.terminate()
                    process.wait(timeout=15)
                messages = log_path.read_text(errors="replace").splitlines()
                print("\n".join(messages[-25:]), flush=True)


def cli():
    exe = Path("source/target/debug/lightcraft-cli.exe").resolve()
    with tempfile.TemporaryDirectory(prefix="lightcraft-7557-cli-") as tmp:
        for source in FILES:
            output = Path(tmp) / (source.stem + ".png")
            subprocess.run([str(exe), "render", str(source), "-o", str(output)], check=True, timeout=150)
            print(json.dumps({"test": "main-cli", "file": source.stem, **sample_colour(output)}), flush=True)


print(platform.platform(), os.environ["TESTED_SHA"], flush=True)
for path in FILES:
    print(path.name, path.stat().st_size, hashlib.file_digest(path.open("rb"), "sha256").hexdigest(), flush=True)

baseline = next(Path("baseline").rglob("lightcraft.exe"))
checks = [
    ("v0.24.0 desktop", lambda: native(baseline, "v0.24.0-desktop")),
    ("main desktop", lambda: native(Path("source/target/debug/lightcraft.exe"), "main-desktop")),
    ("main CLI", cli),
]
if "--baseline-only" in sys.argv:
    checks = checks[:1]
elif "--desktop-only" in sys.argv:
    checks = checks[:2]
failed = []
for label, check in checks:
    try:
        check()
    except Exception as error:
        failed.append(label)
        print(f"{label}: {error}", file=sys.stderr, flush=True)
if failed:
    sys.exit("Incomplete checks: " + ", ".join(failed))
