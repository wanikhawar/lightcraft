//! Temporary Linux GPU verification and TIFF benchmark for issue #6331. Install with instrument.py.
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use lightcraft_develop::DevelopSettings;
use lightcraft_engine::catalog::PhotoId;
use lightcraft_engine::export::{Destination, Disk, ExportOptions, PreparedExport, export_batch, export_parallelism};
use lightcraft_engine::{Session, gpu};
use lightcraft_pipeline::{RenderRequest, SourceInfo, render};
use lightcraft_raster::Rgb32f;
use serde_json::json;

const LONG_EDGE: u64 = 1024;
const CLK_TCK: f64 = 100.0;
const RUNS: usize = 3;

fn process_cpu_ticks() -> Result<u64, String> {
    let stat = std::fs::read_to_string("/proc/self/stat").map_err(|e| format!("/proc/self/stat: {e}"))?;
    // comm (field 2) can contain spaces and parentheses. The suffix starts at field 3 (state).
    let (_, suffix) = stat.rsplit_once(')').ok_or("missing comm in /proc/self/stat")?;
    let mut fields = suffix.split_whitespace();
    let user = fields.nth(11).and_then(|field| field.parse::<u64>().ok()).ok_or("missing or invalid utime in /proc/self/stat")?;
    let system = fields.next().and_then(|field| field.parse::<u64>().ok()).ok_or("missing or invalid stime in /proc/self/stat")?;
    Ok(user + system)
}

fn run_case(session: &mut Session, ids: &[PhotoId], depth: u8, expected_gpu_renders: usize) -> Result<(), String> {
    let options = ExportOptions::from_params(&json!({
        "format": "tiff",
        "bitDepth": depth,
        "longEdge": LONG_EDGE,
        "tiffCompression": "deflate",
        "hdr": false,
    }))
    .map_err(|e| e.to_string())?;
    let destination = Destination::default();
    let disk = Disk::with_exists(&|_| false);

    for run in 0..=RUNS {
        let _ = PreparedExport::bench6331_take_stats();
        let _ = gpu::bench6331_take_peak();
        let mut writes = 0;
        let mut sink_bytes = 0usize;
        let cpu_start = process_cpu_ticks()?;
        let start = Instant::now();
        let files = export_batch(
            session,
            ids,
            &options,
            &destination,
            &mut |_, bytes| {
                writes += 1;
                sink_bytes += black_box(bytes).len();
                Ok(())
            },
            disk,
        );
        let wall_ms = start.elapsed().as_secs_f64() * 1e3;
        let cpu_ticks = process_cpu_ticks()? - cpu_start;
        let (job_ns, encode_ns, gpu_renders) = PreparedExport::bench6331_take_stats();
        let peak_bytes = gpu::bench6331_take_peak();
        let files = files.map_err(|e| format!("{depth}-bit batch of {}, run {run}: {e}", ids.len()))?;
        println!(
            "{}",
            json!({
                "event": "run",
                "bit_depth": depth,
                "batch_size": ids.len(),
                "lanes": export_parallelism(ids.len()),
                "run": run,
                "warmup": run == 0,
                "wall_ms": wall_ms,
                "job_run_sum_ms": job_ns as f64 / 1e6,
                "encode_sum_ms": encode_ns as f64 / 1e6,
                "process_cpu_ms": cpu_ticks as f64 * 1e3 / CLK_TCK,
                "tracked_device_buffer_peak_mib": peak_bytes as f64 / (1 << 20) as f64,
                "gpu_renders": gpu_renders,
                "expected_gpu_renders": expected_gpu_renders,
                "sink_bytes": sink_bytes,
                "files": files,
            })
        );

        if files.len() != ids.len() || writes != ids.len() || sink_bytes == 0 {
            return Err(format!("{depth}-bit run {run}: wrote {writes} files for {} photos ({sink_bytes} bytes)", ids.len()));
        }
        if job_ns == 0 || encode_ns == 0 {
            return Err(format!("{depth}-bit run {run}: missing job or encode timings"));
        }
        for file in files {
            let w = file["width"].as_u64().unwrap_or_default();
            let h = file["height"].as_u64().unwrap_or_default();
            if w.min(h) == 0 || w.max(h) != LONG_EDGE {
                return Err(format!("{depth}-bit run {run}: unexpected output size {w}x{h} for {}", file["path"]));
            }
            if let Some(reason) = file["gpuFallback"].as_str() {
                return Err(format!("{depth}-bit run {run}: {} fell back to the CPU: {reason}", file["path"]));
            }
        }
        if gpu_renders != expected_gpu_renders {
            return Err(format!(
                "{depth}-bit run {run}: expected {expected_gpu_renders} GPU renders, observed {gpu_renders}; GPU status: {:?}",
                gpu::unavailable_reason()
            ));
        }
    }
    Ok(())
}

fn hardware_adapter() -> Result<String, String> {
    if std::env::var_os("LIGHTCRAFT_GPU_ALLOW_SOFTWARE").is_some() {
        return Err("unset LIGHTCRAFT_GPU_ALLOW_SOFTWARE for hardware verification".into());
    }
    if gpu::available()
        && let Some(adapter) = gpu::adapter_name()
    {
        return Ok(adapter);
    }
    let reason = gpu::unavailable_reason().unwrap_or_else(|| "adapter name unavailable".into());
    Err(format!("hardware GPU unavailable: {reason}"))
}

// PARITY_CHECK_FROM_EQUIVALENCE_RS

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let parity = match args.next().as_deref() {
        None => false,
        Some("--parity") if args.next().is_none() => true,
        _ => return Err("usage: tiff6331 [--parity]".into()),
    };
    if std::env::var_os("LIGHTCRAFT_PROFILE").is_some() {
        return Err("unset LIGHTCRAFT_PROFILE so per-stage profiling neither synchronizes the renderer nor resets peak device buffers".into());
    }
    let gpu_requested = match std::env::var("LIGHTCRAFT_GPU").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => return Err("set LIGHTCRAFT_GPU=0 or LIGHTCRAFT_GPU=1".into()),
    };
    if parity && !gpu_requested {
        return Err("set LIGHTCRAFT_GPU=1 for --parity".into());
    }
    let adapter = gpu_requested.then(hardware_adapter).transpose()?;
    if parity {
        println!("{}", json!({"event": "parity_setup", "adapter": adapter}));
        check_readback();
        deep_sdr_gradients_match_at_export_depth();
        return Ok(());
    }

    let mut session = Session::with_demo();
    let ids: Vec<_> = session.visible().iter().copied().take(4).collect();
    if ids.len() != 4 {
        return Err("the demo library has fewer than four visible photos".into());
    }
    let photos: Vec<_> = ids
        .iter()
        .map(|id| {
            let photo = session.catalog.photo(*id).ok_or_else(|| format!("missing demo photo {}", id.0))?;
            Ok::<_, String>(json!({"id": id.0, "name": photo.file_name, "width": photo.width, "height": photo.height}))
        })
        .collect::<Result<_, _>>()?;
    println!(
        "{}",
        json!({
            "event": "setup",
            "gpu_requested": gpu_requested,
            "expect_full_gpu": gpu_requested,
            "adapter": adapter,
            "gpu_unavailable_reason": gpu::unavailable_reason(),
            "long_edge": LONG_EDGE,
            "compression": "deflate",
            "hdr": false,
            "clk_tck": CLK_TCK,
            "photos": photos,
        })
    );

    for depth in [16, 32] {
        for batch_size in [1, 4] {
            let batch = ids.get(..batch_size).ok_or("not enough demo photos for batch")?;
            let expected = if gpu_requested { batch.len() } else { 0 };
            run_case(&mut session, batch, depth, expected)?;
        }
    }
    Ok(())
}
fn check_readback() {
    use lightcraft_develop::DevelopSettings;
    use lightcraft_gpu::{Fallback, Fault, inject_fault, reset_failures, try_render};
    use lightcraft_pipeline::{DeepSamples, OutputDepth, RenderRequest, SourceInfo};
    use lightcraft_raster::Rgb32f;
    use std::sync::Arc;

    let src = Arc::new(Rgb32f::filled(256, 192, [0.0; 3]));
    let info = SourceInfo {
        raw: true,
        ..Default::default()
    };
    let settings = DevelopSettings::default();
    for depth in [OutputDepth::U16, OutputDepth::F32Linear] {
        let request = RenderRequest {
            depth,
            ..RenderRequest::fit(256, 192)
        };
        let render = || try_render(&src, &info, &settings, &request, None);
        inject_fault(Fault::DropWork);
        let failure = render().err();
        assert!(
            matches!(failure, Some(Fallback::Failed(ref why)) if why.contains("incomplete")),
            "{depth:?}: {failure:?}"
        );
        reset_failures();
        let deep = render()
            .expect("GPU recovered")
            .deep
            .expect("native black output");
        match (depth, deep.samples) {
            (OutputDepth::U16, DeepSamples::U16(v)) => {
                assert!(v.len() == 256 * 192 * 3 && v.iter().all(|&x| x == 0))
            }
            (OutputDepth::F32Linear, DeepSamples::F32(v)) => {
                assert!(v.len() == 256 * 192 * 3 && v.iter().all(|&x| x == 0.0))
            }
            _ => panic!("incorrect sample type"),
        }
        println!(
            "{}",
            serde_json::json!({"event":"readback","depth":format!("{depth:?}"),"dropped_work_rejected":true,"valid_black_accepted":true})
        );
    }
}
