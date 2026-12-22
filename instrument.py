#!/usr/bin/env python3
"""Install temporary full-resolution issue #6331 instrumentation in a disposable fork checkout."""

import argparse
from pathlib import Path

PREPARE = "crates/engine/src/export/prepare.rs"
RENDER = "crates/engine/src/media/render.rs"
GPU = "crates/gpu/src/lib.rs"
EXAMPLE = "crates/engine/examples/tiff6331.rs"

STATS = """\
static BENCH6331_JOB_NS: AtomicU64 = AtomicU64::new(0);
static BENCH6331_ENCODE_NS: AtomicU64 = AtomicU64::new(0);
static BENCH6331_GPU_RENDERS: AtomicUsize = AtomicUsize::new(0);

fn bench6331_time<T>(sum_ns: &AtomicU64, run: impl FnOnce() -> T) -> T {
    let start = web_time::Instant::now();
    let result = run();
    sum_ns.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
    result
}
"""

METHODS = """\
    /// Take and clear the summed job and encode times (nanoseconds) and GPU render count.
    #[doc(hidden)]
    pub fn bench6331_take_stats() -> (u64, u64, usize) {
        (
            BENCH6331_JOB_NS.swap(0, Ordering::Relaxed),
            BENCH6331_ENCODE_NS.swap(0, Ordering::Relaxed),
            BENCH6331_GPU_RENDERS.swap(0, Ordering::Relaxed),
        )
    }

    pub(crate) fn bench6331_record_gpu_render() {
        BENCH6331_GPU_RENDERS.fetch_add(1, Ordering::Relaxed);
    }
"""

PEAK = """\
/// Take and reset the peak of tracked renderer device buffers (bytes).
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn bench6331_take_peak() -> u64 {
    ctx::take_peak().0
}
"""

ENCODE_BEFORE = """\
                        let hr = hj.run().rendered?;
                        let hdr = hr.deep.ok_or("the HDR render has no float samples")?;
                        encode_gain_map_with_quality(&r.image, &hdr, &opts, meta.as_ref())?
                    }
                    None => encode_rendered_with_quality(&r, &opts, meta.as_ref())?,
"""
ENCODE_AFTER = """\
                        let hr = bench6331_time(&BENCH6331_JOB_NS, || hj.run()).rendered?;
                        let hdr = hr.deep.ok_or("the HDR render has no float samples")?;
                        bench6331_time(&BENCH6331_ENCODE_NS, || encode_gain_map_with_quality(&r.image, &hdr, &opts, meta.as_ref()))?
                    }
                    None => bench6331_time(&BENCH6331_ENCODE_NS, || encode_rendered_with_quality(&r, &opts, meta.as_ref()))?,
"""

GPU_SUCCESS_BEFORE = """\
        match lightcraft_gpu::try_render(src, info, s, req, stages) {
            Ok(r) => return (r, None),
"""
GPU_SUCCESS_AFTER = """\
        match lightcraft_gpu::try_render(src, info, s, req, stages) {
            Ok(r) => {
                crate::export::PreparedExport::bench6331_record_gpu_render();
                return (r, None);
            }
"""

IMPORT_ANCHOR = "use super::batch::run_batch;\n"
ATOMIC_IMPORT = "use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};\n\n"
IMPL = "impl PreparedExport {\n"
BASE_JOB = "                let result = job.run();\n"
PEAK_ANCHOR = "/// Device memory held by the renderer's buffers (zero without a device).\n"

PATCHES = {
    PREPARE: [
        (IMPORT_ANCHOR, ATOMIC_IMPORT + IMPORT_ANCHOR),
        (IMPL, STATS + "\n" + IMPL + METHODS + "\n"),
        (BASE_JOB, "                let result = bench6331_time(&BENCH6331_JOB_NS, || job.run());\n"),
        (ENCODE_BEFORE, ENCODE_AFTER),
    ],
    RENDER: [(GPU_SUCCESS_BEFORE, GPU_SUCCESS_AFTER)],
    GPU: [(PEAK_ANCHOR, PEAK + "\n" + PEAK_ANCHOR)],
}


def apply_patch(path: str, source: str, before: str, after: str) -> str:
    if source.count(after) == 1:
        return source
    if source.count(before) != 1:
        anchor = before.splitlines()[0].strip()
        raise ValueError(f"{path}: expected exactly one occurrence of {anchor!r}")
    return source.replace(before, after, 1)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path, help="root of the disposable LightCraft fork checkout")
    parser.add_argument("--check", action="store_true", help="verify anchors without writing")
    args = parser.parse_args()

    root = args.checkout.resolve()
    pending = {}
    try:
        for name, patches in PATCHES.items():
            path = root / name
            original = path.read_text(encoding="utf-8")
            source = original
            for before, after in patches:
                source = apply_patch(name, source, before, after)
            if source != original:
                pending[path] = source

        # The normal profiler also resets the shared counter. Keep it off when running the example.
        ctx = (root / "crates/gpu/src/ctx.rs").read_text(encoding="utf-8")
        if "fn take_peak() -> (u64, u64)" not in ctx:
            raise ValueError("crates/gpu/src/ctx.rs: expected take_peak() -> (u64, u64)")
        example = root / EXAMPLE
        if not example.parent.is_dir():
            raise ValueError(f"missing example directory: {example.parent}")
        bench = Path(__file__).with_name("bench.rs").read_text(encoding="utf-8")
        if example.exists():
            if example.read_text(encoding="utf-8") != bench:
                raise ValueError(f"{example} already exists with different contents")
        else:
            pending[example] = bench

        # Validate every input before writing any file.
        for path, source in pending.items():
            if not args.check:
                path.write_text(source, encoding="utf-8")
            action = "would instrument" if args.check else "instrumented"
            print(f"{action} {path.relative_to(root)}")
        if not pending:
            print("Benchmark instrumentation is already installed.")
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
