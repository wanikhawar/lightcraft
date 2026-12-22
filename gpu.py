#!/usr/bin/env python3
"""Install disposable GPU export timing for LightCraft #6331."""

import argparse
from pathlib import Path
import re
import subprocess

HEAD = "0101969d28ad334b80a0cfdd575f0ddb5e2c8349"
FORK = r"(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)wanikhawar/lightcraft(?:\.git)?/?"
CTX = "crates/gpu/src/ctx.rs"
RENDER = "crates/gpu/src/render.rs"


def patch(path, source):
    def replace(before, after):
        nonlocal source
        if source.count(before) != 1:
            raise ValueError(f"{path}: expected one anchor for {before.splitlines()[0]!r}")
        source = source.replace(before, after, 1)

    if path == CTX:
        replace(
            "use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};\n",
            """use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

pub(crate) fn profile_lap(stage: &str, t: &mut Instant) {
    eprintln!("LCSTAGE {stage} {}", t.elapsed().as_nanos());
    *t = Instant::now();
}
""",
        )
        replace(
            "    pub fn upload<T: bytemuck::Pod>(&self, data: &[T]) -> Buf {\n",
            """    pub fn upload<T: bytemuck::Pod>(&self, data: &[T]) -> Buf {
        self.upload_data(data, false)
    }

    pub fn upload_source(&self, data: &[f32]) -> Buf {
        self.upload_data(data, true)
    }

    fn upload_data<T: bytemuck::Pod>(&self, data: &[T], source: bool) -> Buf {
""",
        )
        replace(
            """                // (dropping the view schedules the copy)
                drop(view);
""",
            """                // (dropping the view schedules the copy)
                drop(view);
                if source {
                    eprintln!("LCBYTES source_upload {}", size.get());
                }
""",
        )
        replace(
            """    pub fn finish_and_read<T: bytemuck::Pod>(&self, mut enc: wgpu::CommandEncoder, src: &Buf, len: usize) -> Vec<T> {
        let zeros""",
            """    #[cfg(test)]
    pub fn finish_and_read<T: bytemuck::Pod>(&self, enc: wgpu::CommandEncoder, src: &Buf, len: usize) -> Vec<T> {
        self.finish_and_read_profiled(enc, src, len, false)
    }

    pub fn finish_and_read_profiled<T: bytemuck::Pod>(&self, mut enc: wgpu::CommandEncoder, src: &Buf, len: usize, profile: bool) -> Vec<T> {
        let mut t = profile.then(Instant::now);
        let mut lap = |stage| {
            if let Some(t) = &mut t {
                profile_lap(stage, t);
            }
        };
        let zeros""",
        )
        replace(
            """        enc.copy_buffer_to_buffer(src.raw(), 0, &staging.0, 0, size);
        let Some(index) = self.submit([enc.finish()]) else {""",
            """        enc.copy_buffer_to_buffer(src.raw(), 0, &staging.0, 0, size);
        lap("gpu_readback_setup");
        let Some(index) = self.submit([enc.finish()]) else {""",
        )
        replace(
            "        let slice = staging.0.slice(..size);\n",
            """        eprintln!("LCBYTES readback {size}");
        let slice = staging.0.slice(..size);
""",
        )
        replace(
            "        let data = match slice.get_mapped_range() {\n",
            """        lap("gpu_readback_submit_map_wait");
        let data = match slice.get_mapped_range() {
""",
        )
        replace(
            "        let part_size = PART * copy_chunks_per_task(src.len());\n",
            """        let part_size = PART * copy_chunks_per_task(src.len());
        lap("gpu_readback_host_alloc");
""",
        )
        replace(
            """        drop(data);
        staging.0.unmap();
        // only a buffer""",
            """        lap("gpu_readback_memcpy");
        drop(data);
        staging.0.unmap();
        lap("gpu_readback_unmap");
        // only a buffer""",
        )
        replace(
            """        self.pool([staging]);
        out""",
            """        self.pool([staging]);
        lap("gpu_readback_recycle");
        out""",
        )
        return source

    replace(
        "use std::sync::{Arc, Mutex, Weak};\n",
        "use std::sync::{Arc, Mutex, Weak};\nuse std::time::Instant;\n",
    )
    replace(
        "use crate::ctx::{Buf, FailKind, Gpu, fail, groups1, groups2};",
        "use crate::ctx::{Buf, FailKind, Gpu, fail, groups1, groups2, profile_lap};",
    )
    replace(
        """    pub fn read<T: bytemuck::Pod>(&mut self, b: &Buf, len: usize) -> Vec<T> {
        self.pending = 0;
        let enc = self.enc.take().unwrap_or_else(|| self.gpu.encoder());
        let out = self.gpu.finish_and_read(enc, b, len);""",
        """    pub fn read<T: bytemuck::Pod>(&mut self, b: &Buf, len: usize) -> Vec<T> {
        self.read_with_profile(b, len, false)
    }

    fn read_with_profile<T: bytemuck::Pod>(&mut self, b: &Buf, len: usize, profile: bool) -> Vec<T> {
        self.pending = 0;
        let enc = self.enc.take().unwrap_or_else(|| self.gpu.encoder());
        let out = self.gpu.finish_and_read_profiled(enc, b, len, profile);""",
    )
    replace(
        """    *ON.get_or_init(|| std::env::var_os("LIGHTCRAFT_PROFILE").is_some())
}
""",
        """    *ON.get_or_init(|| std::env::var_os("LIGHTCRAFT_PROFILE").is_some_and(|value| value == "1"))
}

fn profile_wait_for_upload(gpu: &Gpu) {
    // The empty submission starts the queued staging copies before the wait.
    if let Some(index) = gpu.submit([]) {
        let _ = gpu.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: None });
    }
}
""",
    )
    replace(
        """    let mut t = profiling().then(std::time::Instant::now);
    // Each stage is submitted on its own; under `LIGHTCRAFT_PROFILE` also waited for, so the
    // timings are real.
    let lap = |what: &str, t: &mut Option<std::time::Instant>, cx: &mut Cx<'_>| match t {
        Some(t) => {
            cx.sync();
            let (peak, now) = crate::ctx::take_peak();
            eprintln!("  gpu {what}: {:.1} ms (device buffers: peak {} MB, now {} MB)", t.elapsed().as_secs_f64() * 1e3, peak >> 20, now >> 20);
            *t = std::time::Instant::now();
        }
        None => cx.flush(),
    };""",
        """    let mut t = Instant::now();
    let sync_stages = profiling();
    let submit_stage = |cx: &mut Cx<'_>| {
        if sync_stages { cx.sync() } else { cx.flush() }
    };
    // The baseline preserves normal stage submissions. The opt-in waits also charge
    // the stage for work the queue completes before returning.
    let lap = |what: &str, t: &mut Instant, cx: &mut Cx<'_>| {
        submit_stage(cx);
        profile_lap(what, t);
    };""",
    )
    replace(
        "        return banded(gpu, src, info, &plan, req, rows.min((BAND_PIXELS / w).max(1)), fault).map(Output::Image);",
        """        profile_lap("gpu_prepare", &mut t);
        return banded(gpu, src, info, &plan, req, rows.min((BAND_PIXELS / w).max(1)), fault).map(Output::Image);""",
    )
    replace('    lap("plan", &mut t, &mut cx);', '    lap("gpu_prepare", &mut t, &mut cx);')
    replace(
        """    // 1. geometry (on the CPU when the source exceeds the device's buffer limit)
    let sampled""",
        """    // 1. geometry (on the CPU when the source exceeds the device's buffer limit)
    let upload = |img: &Rgb32f, t: &mut Instant| {
        let buffer = gpu.upload_source(rgb_words(img));
        profile_lap("gpu_source_upload_host", t);
        if sync_stages {
            profile_wait_for_upload(gpu);
            profile_lap("gpu_source_upload_wait", t);
        }
        buffer
    };
    let sampled""",
    )
    replace("            let upload = || gpu.upload(rgb_words(src));", "            let mut upload = || upload(src, &mut t);")
    replace(
        """            let img = plan.frame.sample(src, w, h);
            let b = Arc::new(gpu.upload(rgb_words(&img)));""",
        """            let img = plan.frame.sample(src, w, h);
            profile_lap("gpu_sample_cpu", &mut t);
            let b = Arc::new(upload(&img, &mut t));""",
    )
    for stage, name in [("sample", "sample"), ("wb/nr", "wb_nr"), ("planes", "planes"), ("masks", "masks")]:
        replace(f'    lap("{stage}", &mut t, &mut cx);', f'    lap("gpu_{name}", &mut t, &mut cx);')
    replace(
        """    let out = finish.dispatch(&mut cx, &inputs, 0..h, fault)?;
    if finish.deep {
        let words = read_sample_words(&mut cx, &out, n, None)?;
        let samples = if req.depth == OutputDepth::U16 {
            DeepSamples::U16(words.map(|v| v as u16).collect())
        } else {
            DeepSamples::F32(words.map(f32::from_bits).collect())
        };
        let rendered = deep_output(samples, &plan, req);
        lap("finish + readback (deep)", &mut t, &mut cx);
        return rendered.map(Output::Image).map(verified);
    }""",
        """    if finish.deep {
        profile_lap("gpu_finish_setup_host", &mut t);
    }
    let out = finish.dispatch(&mut cx, &inputs, 0..h, fault)?;
    if finish.deep {
        profile_lap("gpu_finish_dispatch_host", &mut t);
        if sync_stages {
            lap("gpu_finish_shader_wait", &mut t, &mut cx);
        }
        let words = read_sample_words(&mut cx, &out, n, None)?;
        let mut t = Instant::now();
        let (stage, samples) = if req.depth == OutputDepth::U16 {
            ("gpu_convert_u16", DeepSamples::U16(words.map(|v| v as u16).collect()))
        } else {
            ("gpu_convert_f32", DeepSamples::F32(words.map(f32::from_bits).collect()))
        };
        profile_lap(stage, &mut t);
        let rendered = deep_output(samples, &plan, req);
        submit_stage(&mut cx);
        return rendered.map(Output::Image).map(verified);
    }""",
    )
    replace('    lap("finish + readback", &mut t, &mut cx);', '    lap("gpu_finish_u8", &mut t, &mut cx);')
    replace('    lap("histogram", &mut t, &mut cx);', '    lap("gpu_histogram_u8", &mut t, &mut cx);')
    replace(
        """    let words = cx.read::<u32>(out, n * 3);
    let missing = words.as_chunks::<3>().0.iter().filter(|p| p.iter().any(|v| v & DEEP_WRITTEN == 0)).count();
    written(missing, n, band)?;
""",
        """    let words = cx.read_with_profile::<u32>(out, n * 3, true);
    let mut t = Instant::now();
    let missing = words.as_chunks::<3>().0.iter().filter(|p| p.iter().any(|v| v & DEEP_WRITTEN == 0)).count();
    written(missing, n, band)?;
    profile_lap("gpu_verify_markers", &mut t);
""",
    )
    replace(
        """    let mut cx = Cx::new(gpu);
    let (w, h) = (plan.w, plan.h);
    // The mask terms""",
        """    let mut t = Instant::now();
    let mut cx = Cx::new(gpu);
    let (w, h) = (plan.w, plan.h);
    // The mask terms""",
    )
    replace(
        """    let mut finish = Finish::new(&mut cx, plan, info, req, 0., &terms, &present)?;
    #[cfg(test)]
    BAND_PREPARATIONS.set(BAND_PREPARATIONS.get() + 1);
    let p = lightcraft_pipeline::prepare_for_finish(src, info, plan, req);
""",
        """    let mut finish = Finish::new(&mut cx, plan, info, req, 0., &terms, &present)?;
    profile_lap("gpu_banded_finish_setup_host", &mut t);
    #[cfg(test)]
    BAND_PREPARATIONS.set(BAND_PREPARATIONS.get() + 1);
    let p = lightcraft_pipeline::prepare_for_finish(src, info, plan, req);
    profile_lap("gpu_banded_cpu_prepare", &mut t);
""",
    )
    replace(
        """    let mut pixels = Vec::with_capacity(if samples.is_none() { w * h } else { 0 });
    for y in (0..h).step_by(rows) {
        let height = rows.min(h - y);
        let range = y * w..(y + height) * w;
        let n = range.len();
        write_band(gpu, &lin, 0, bytemuck::cast_slice(&p.img.data[range.clone()]))?;
""",
        """    let mut pixels = Vec::with_capacity(if samples.is_none() { w * h } else { 0 });
    profile_lap("gpu_banded_buffers_host", &mut t);
    for y in (0..h).step_by(rows) {
        let mut t = Instant::now();
        let height = rows.min(h - y);
        let range = y * w..(y + height) * w;
        let n = range.len();
        let rgb: &[f32] = bytemuck::cast_slice(&p.img.data[range.clone()]);
        write_band(gpu, &lin, 0, rgb)?;
        eprintln!("LCBYTES source_upload {}", std::mem::size_of_val(rgb));
""",
    )
    replace(
        """        // Exercise the partial-result case on injected failures, after earlier bands succeeded.
        let last_fault = fault.filter(|_| y + height == h);
        let out = finish.dispatch(&mut cx, &inputs, y..y + height, last_fault)?;
        let band = Some(Band { y, rows: height, width: w, height: h });
        match &mut samples {
            Some(DeepSamples::U16(samples)) => samples.extend(read_sample_words(&mut cx, &out, n, band)?.map(|v| v as u16)),
            Some(DeepSamples::F32(samples)) => samples.extend(read_sample_words(&mut cx, &out, n, band)?.map(f32::from_bits)),
            None => pixels.extend(read_pixels(&mut cx, &out, n, band)?),
        }
""",
        """        profile_lap("gpu_banded_upload_host", &mut t);
        if finish.deep && profiling() {
            profile_wait_for_upload(gpu);
            profile_lap("gpu_banded_upload_wait", &mut t);
        }
        // Exercise the partial-result case on injected failures, after earlier bands succeeded.
        let last_fault = fault.filter(|_| y + height == h);
        let out = finish.dispatch(&mut cx, &inputs, y..y + height, last_fault)?;
        profile_lap("gpu_banded_finish_dispatch_host", &mut t);
        if finish.deep && profiling() {
            cx.sync();
            profile_lap("gpu_banded_finish_shader_wait", &mut t);
        }
        let band = Some(Band { y, rows: height, width: w, height: h });
        match &mut samples {
            Some(DeepSamples::U16(samples)) => {
                let words = read_sample_words(&mut cx, &out, n, band)?;
                let mut t = Instant::now();
                samples.extend(words.map(|v| v as u16));
                profile_lap("gpu_convert_u16", &mut t);
            }
            Some(DeepSamples::F32(samples)) => {
                let words = read_sample_words(&mut cx, &out, n, band)?;
                let mut t = Instant::now();
                samples.extend(words.map(f32::from_bits));
                profile_lap("gpu_convert_f32", &mut t);
            }
            None => pixels.extend(read_pixels(&mut cx, &out, n, band)?),
        }
""",
    )
    replace(
        """    let deep = DeepImage { width: w, height: h, space: req.space, samples };
    let deep = match plan.keep {
        Some(k) => deep.crop(k.x, k.y, k.w, k.h),
        None => deep,
    };
    let image = deep.to_rgba8();
    let histogram = Histogram::of_srgb8(&image);""",
        """    let mut t = Instant::now();
    let deep = DeepImage { width: w, height: h, space: req.space, samples };
    let deep = match plan.keep {
        Some(k) => deep.crop(k.x, k.y, k.w, k.h),
        None => deep,
    };
    profile_lap("gpu_crop", &mut t);
    let image = deep.to_rgba8();
    profile_lap("gpu_deep_to_rgba8", &mut t);
    let histogram = Histogram::of_srgb8(&image);
    profile_lap("gpu_histogram", &mut t);""",
    )
    return source


def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args], encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("--check", action="store_true", help="verify checkout and anchors without writing")
    args = parser.parse_args()

    root = args.checkout.resolve()
    try:
        if Path(git(root, "rev-parse", "--show-toplevel").strip()).resolve() != root:
            raise ValueError("give the root of the disposable checkout")
        if git(root, "rev-parse", "HEAD^").strip() != HEAD:
            raise ValueError(f"expected parent {HEAD}")
        if not re.fullmatch(FORK, git(root, "remote", "get-url", "origin").strip(), re.IGNORECASE):
            raise ValueError("expected wanikhawar/lightcraft as origin")

        pending = {}
        for path in (CTX, RENDER):
            original = git(root, "show", f"{HEAD}:{path}")
            instrumented = patch(path, original)
            local = root / path
            if local.resolve() != local:
                raise ValueError(f"{path}: refusing to follow a symlink")
            current = local.read_text(encoding="utf-8")
            if current == instrumented:
                continue
            if current != original:
                raise ValueError(f"{path}: unexpected local changes")
            pending[local] = instrumented

        for path, source in pending.items():
            if not args.check:
                path.write_text(source, encoding="utf-8")
            action = "would instrument" if args.check else "instrumented"
            print(f"{action} {path.relative_to(root)}")
        if not pending:
            print("GPU timing is already installed.")
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
