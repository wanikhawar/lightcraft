//! Temporary Linux full-resolution TIFF export verification for issue #6331. Install with instrument.py.
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lightcraft_engine::catalog::PhotoId;
use lightcraft_engine::export::{Destination, Disk, ExportOptions, PreparedExport, export_batch, export_parallelism};
use lightcraft_engine::{Session, gpu};
use serde_json::json;

const CLK_TCK: f64 = 100.0; // Linux /proc clock ticks per second on the target hosts.
const DEFAULT_REPEATS: usize = 3;

fn process_cpu_ticks() -> Result<u64, String> {
    let stat = std::fs::read_to_string("/proc/self/stat").map_err(|e| format!("/proc/self/stat: {e}"))?;
    // comm (field 2) can contain spaces and parentheses. The suffix starts at field 3 (state).
    let (_, suffix) = stat.rsplit_once(')').ok_or("missing comm in /proc/self/stat")?;
    let mut fields = suffix.split_whitespace();
    let user = fields.nth(11).and_then(|field| field.parse::<u64>().ok()).ok_or("missing or invalid utime in /proc/self/stat")?;
    let system = fields.next().and_then(|field| field.parse::<u64>().ok()).ok_or("missing or invalid stime in /proc/self/stat")?;
    Ok(user + system)
}

fn compression() -> &'static str {
    if std::env::var_os("LC6331_UNCOMPRESSED").is_some() { "none" } else { "deflate" }
}

fn run_case(
    session: &mut Session,
    ids: &[PhotoId],
    dimensions: &[(u64, u64)],
    depth: u8,
    expected_gpu_renders: usize,
    repeats: usize,
    warmup_path: Option<&Path>,
) -> Result<(), String> {
    let options = ExportOptions::from_params(&json!({
        "format": "tiff",
        "bitDepth": depth,
        "tiffCompression": compression(),
        "hdr": false,
    }))
    .map_err(|e| e.to_string())?;
    let destination = Destination::default();
    let disk = Disk::with_exists(&|_| false);

    for run in 0..=repeats {
        let _ = PreparedExport::bench6331_take_stats();
        let _ = gpu::bench6331_take_peak();
        let artifact_path = warmup_path.filter(|_| run == 0);
        let mut warmup_tiff = Vec::new();
        let mut writes = 0;
        let mut sink_bytes = 0usize;
        eprintln!("LCBEGIN {depth} {} {run}", ids.len());
        let cpu_start = process_cpu_ticks()?;
        let start = Instant::now();
        let files = export_batch(
            session,
            ids,
            &options,
            &destination,
            &mut |path, bytes| {
                if bytes.is_empty() {
                    return Err(format!("{path}: encoded an empty file"));
                }
                writes += 1;
                sink_bytes += black_box(bytes).len();
                if artifact_path.is_some() {
                    warmup_tiff.extend_from_slice(bytes);
                }
                Ok(())
            },
            disk,
        );
        let wall_ms = start.elapsed().as_secs_f64() * 1e3;
        let cpu_ticks = process_cpu_ticks()? - cpu_start;
        eprintln!("LCEND");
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
                "writes": writes,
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
        for (file, &(expected_w, expected_h)) in files.iter().zip(dimensions) {
            let w = file["width"].as_u64().unwrap_or_default();
            let h = file["height"].as_u64().unwrap_or_default();
            if (w, h) != (expected_w, expected_h) {
                return Err(format!("{depth}-bit run {run}: {} has size {w}x{h}, expected {expected_w}x{expected_h}", file["path"]));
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
        if let Some(path) = artifact_path {
            std::fs::write(path, &warmup_tiff).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

fn hardware_adapter() -> Result<String, String> {
    if gpu::available()
        && let Some(adapter) = gpu::adapter_name()
    {
        return Ok(adapter);
    }
    let reason = gpu::unavailable_reason().unwrap_or_else(|| "adapter name unavailable".into());
    Err(format!("hardware GPU unavailable: {reason}"))
}

fn main() -> Result<(), String> {
    if std::env::args_os().nth(1).is_some() {
        return Err("usage: tiff6331 (configure with environment variables)".into());
    }
    if std::env::var_os("LIGHTCRAFT_GPU_ALLOW_SOFTWARE").is_some() {
        return Err("unset LIGHTCRAFT_GPU_ALLOW_SOFTWARE for hardware verification".into());
    }
    let gpu_requested = match std::env::var("LIGHTCRAFT_GPU").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => return Err("set LIGHTCRAFT_GPU=0 or LIGHTCRAFT_GPU=1".into()),
    };
    let repeats = match std::env::var("LC6331_REPEATS") {
        Ok(value) => value.parse::<usize>().map_err(|e| format!("invalid LC6331_REPEATS: {e}"))?,
        Err(std::env::VarError::NotPresent) => DEFAULT_REPEATS,
        Err(e) => return Err(format!("invalid LC6331_REPEATS: {e}")),
    };
    let output_dir = std::env::var_os("LC6331_OUTPUT_DIR").map(PathBuf::from);
    let adapter = gpu_requested.then(hardware_adapter).transpose()?;

    if std::env::var_os("LC6331_CHECK").is_some() {
        check_readback();
        return Ok(());
    }
    let mut session = Session::with_demo();
    let ids: Vec<_> = session.visible().iter().copied().take(4).collect();
    if ids.len() != 4 {
        return Err("the demo library has fewer than four visible photos".into());
    }
    let mut photos = Vec::new();
    let mut dimensions = Vec::new();
    for id in &ids {
        let photo = session.catalog.photo(*id).ok_or_else(|| format!("missing demo photo {}", id.0))?;
        let (w, h) = (u64::from(photo.width), u64::from(photo.height));
        if !matches!((w, h), (6000, 4000) | (4000, 6000)) {
            return Err(format!("{} has size {w}x{h}, expected 6000x4000 or 4000x6000", photo.file_name));
        }
        dimensions.push((w, h));
        photos.push(json!({"id": id.0, "name": photo.file_name, "width": w, "height": h}));
    }
    if let Some(dir) = &output_dir {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    println!(
        "{}",
        json!({
            "event": "setup",
            "gpu_requested": gpu_requested,
            "expect_full_gpu": gpu_requested,
            "adapter": adapter,
            "gpu_unavailable_reason": gpu::unavailable_reason(),
            "full_resolution": true,
            "repeats": repeats,
            "compression": compression(),
            "hdr": false,
            "clk_tck": CLK_TCK,
            "photos": photos,
        })
    );

    let ids = ids.repeat(2);
    let dimensions = dimensions.repeat(2);
    let sizes = std::env::var("LC6331_BATCH").unwrap_or_else(|_| "1,4".to_string());
    for depth in [16, 32] {
        for batch_size in sizes.split(',').map(|n| n.parse::<usize>().unwrap()) {
            if batch_size > 1 && (std::env::var_os("LIGHTCRAFT_PROFILE").is_some() || compression() == "none") {
                continue;
            }
            let batch = &ids[..batch_size];
            let expected = if gpu_requested { batch.len() } else { 0 };
            let warmup_path = output_dir.as_ref().filter(|_| batch_size == 1).map(|dir| dir.join(format!("tiff6331-{depth}bit-warmup.tif")));
            run_case(&mut session, batch, &dimensions[..batch_size], depth, expected, repeats, warmup_path.as_deref())?;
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

    let src = Arc::new(Rgb32f::filled(513, 343, [0.0; 3]));
    let info = SourceInfo {
        raw: true,
        ..Default::default()
    };
    let settings = DevelopSettings::default();
    for depth in [OutputDepth::U16, OutputDepth::F32Linear] {
        let request = RenderRequest {
            depth,
            ..RenderRequest::fit(513, 343)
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
                assert!(v.len() == 513 * 343 * 3 && v.iter().all(|&x| x == 0))
            }
            (OutputDepth::F32Linear, DeepSamples::F32(v)) => {
                assert!(v.len() == 513 * 343 * 3 && v.iter().all(|&x| x == 0.0))
            }
            _ => panic!("incorrect sample type"),
        }
        let ramp = Arc::new(Rgb32f::from_fn(513, 343, |x, y| [x as f32 / 512.0, y as f32 / 342.0, 0.21]));
        for limit in [None, Some(1 << 20)] {
            if let Some(limit) = limit { inject_fault(Fault::Limit(limit)); }
            let gpu = try_render(&ramp,&info,&settings,&request,None).expect("ramp on GPU");
            let cpu = lightcraft_pipeline::render(&ramp,&info,&settings,&request);
            assert_eq!(gpu.image.data.len(),513*343);
            match (gpu.deep.unwrap().samples, cpu.deep.unwrap().samples) {
                (DeepSamples::U16(g),DeepSamples::U16(c)) => assert!(g.len()==c.len() && g.iter().zip(c).all(|(&x,y)|x.abs_diff(y)<=8)),
                (DeepSamples::F32(g),DeepSamples::F32(c)) => assert!(g.len()==c.len() && g.iter().zip(c).all(|(&x,y)|(x-y).abs()<=2e-6+2e-4*y.abs())),
                _ => panic!("unexpected depth")
            }
        }
        println!(
            "{}",
            serde_json::json!({"event":"readback","depth":format!("{depth:?}"),"dropped_work_rejected":true,"valid_black_accepted":true})
        );
    }
}
