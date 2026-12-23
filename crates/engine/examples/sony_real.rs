use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use lightcraft_engine::catalog::PhotoId;
use lightcraft_engine::develop::{DevelopSettings, WbMode, WbScale};
use lightcraft_engine::export::{ExportFormat, ExportOptions, export_photo};
use lightcraft_engine::pipeline::{DeepSamples, OutputDepth, RenderRequest, SourceInfo, render};
use lightcraft_engine::{Session, files, sony_test_starting_colour};
use lightcraft_raster::{Rgb32f, Rgba8};
use lightcraft_raw::{ColorData, DngCompression, DngWriteOptions, RawImage, color, decode, embedded_preview, spectral, write_dng};

const EDGE: usize = 1100;

fn output(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn write_ppm(path: &Path, image: &Rgba8) -> std::io::Result<()> {
    let mut file = BufWriter::new(fs::File::create(path)?);
    write!(file, "P6\n{} {}\n255\n", image.width, image.height)?;
    for &[r, g, b, _] in &image.data {
        file.write_all(&[r, g, b])?;
    }
    file.flush()
}

fn check_pixels(mut pixels: impl Iterator<Item = [f32; 3]>) -> Result<(), String> {
    let first = pixels.next().ok_or("empty image")?;
    let mut varied = false;
    for pixel in std::iter::once(first).chain(pixels) {
        if !pixel.iter().all(|v| v.is_finite()) {
            return Err("nonfinite pixels".into());
        }
        varied |= pixel != first;
    }
    varied.then_some(()).ok_or_else(|| "spatially flat image".into())
}

fn inspect_render(path: &Path, source: &Rgb32f, info: &SourceInfo) -> Result<(), String> {
    check_pixels(source.data.iter().copied())?;
    if !info.raw {
        return Err("load_bytes returned a rendered preview instead of raw pixels".into());
    }
    let mut settings = DevelopSettings::default();
    let request = RenderRequest { depth: OutputDepth::F32Linear, ..RenderRequest::fit(EDGE, EDGE) };
    let default = render(source, info, &settings, &request);
    let Some(DeepSamples::F32(samples)) = default.deep.as_ref().map(|image| &image.samples) else {
        return Err("missing floating-point render".into());
    };
    check_pixels(samples.as_chunks::<3>().0.iter().copied())?;
    let ppm = output(path, ".ppm");
    write_ppm(&ppm, &default.image).map_err(|e| format!("{}: {e}", ppm.display()))?;
    println!("  default sRGB PPM {} ({}x{})", ppm.display(), default.image.width, default.image.height);

    settings.wb.mode = WbMode::Custom;
    settings.wb.scale = WbScale::Kelvin;
    settings.wb.temp = 5500.;
    settings.wb.tint = 10.;
    let saved = DevelopSettings::from_json(&settings.to_json()).unwrap();
    let custom = render(source, info, &saved, &request);
    write_ppm(&output(path, ".custom.ppm"), &custom.image).unwrap();
    settings.wb.tint = info.as_shot_tint.clamp(-150., 150.);
    settings.wb.temp = (info.as_shot_temp + 50.).clamp(2000., 50000.);
    let small = render(source, info, &settings, &request);
    let delta =
        default.image.data.iter().zip(&small.image.data).map(|(a, b)| (0..3).map(|i| a[i].abs_diff(b[i]) as usize).sum::<usize>()).sum::<usize>()
            as f64
            / (3 * default.image.data.len()) as f64;
    println!("  small edit to {} / {} average absolute 8-bit channel difference {delta:.3}", settings.wb.temp, settings.wb.tint);
    settings.wb.temp = if info.as_shot_temp < 5500.0 { 7500.0 } else { 3200.0 };
    settings.wb.tint = info.as_shot_tint;
    let edited = render(source, info, &settings, &request);
    let Some(DeepSamples::F32(samples)) = edited.deep.as_ref().map(|image| &image.samples) else {
        return Err("missing floating-point WB edit render".into());
    };
    check_pixels(samples.as_chunks::<3>().0.iter().copied())?;
    let changed = default.image.data.iter().zip(&edited.image.data).filter(|(a, b)| a[..3] != b[..3]).count();
    println!(
        "  temperature edit to {} changes {changed}/{} sRGB pixels (relative scale={})",
        settings.wb.temp,
        default.image.data.len(),
        info.relative_wb
    );
    if changed == 0 {
        return Err("temperature edit did not change rendered pixels".into());
    }
    Ok(())
}

fn export_dng(path: &Path) -> Result<Vec<u8>, String> {
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    let mut session = Session::new().with_fs();
    session.lens_auto_download = false;
    let report = session.execute("library.import", &serde_json::json!({"paths": [path]})).map_err(|e| e.to_string())?;
    let id = report["imported"][0].as_u64().map(PhotoId).ok_or_else(|| format!("import failed: {report}"))?;
    let options = ExportOptions { format: ExportFormat::Dng, ..Default::default() };
    export_photo(&mut session, id, &options, 1).map(|file| file.bytes)
}

fn measured_delta(tags: &ColorData, camera: &spectral::Camera) -> Option<f64> {
    let [Some(a), Some(b)] = tags.color_matrix else { return None };
    (tags.illuminant == camera.illuminant).then(|| {
        [a, b]
            .into_iter()
            .zip(camera.color_matrix)
            .flat_map(|(a, b)| a.0.into_iter().flatten().zip(b.0.into_iter().flatten()))
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max)
    })
}

fn log_raw(label: &str, raw: &RawImage) {
    println!(
        "  {label}: wb={:?} analog_balance={:?} baseline={} cpp={} size={}x{}",
        raw.wb_multipliers, raw.color.analog_balance, raw.color.baseline_exposure, raw.cpp, raw.width, raw.height
    );
}

fn round_trip(path: &Path, input: &[u8], source: Option<&SourceInfo>) -> Result<(), String> {
    let mut measured = None;
    let raw = decode(input).map(|mut raw| {
        log_raw("raw decoder", &raw);
        measured = raw.metadata.model.as_deref().and_then(|model| spectral::find(raw.metadata.make.as_deref(), model));
        sony_test_starting_colour(&mut raw, input);
        log_raw("starting colour", &raw);
        if let Some(camera) = measured {
            println!("  starting ColorMatrix measured max error: {:?}", measured_delta(&raw.color, camera));
        }
        raw
    });
    if let Err(e) = &raw {
        eprintln!("  raw decode failed: {e}");
    }
    let (encoded, engine_error) = match export_dng(path) {
        Ok(bytes) => (bytes, None),
        Err(error) => {
            eprintln!("  engine DNG export failed: {error}; trying raw writer with starting colour");
            let options = DngWriteOptions { compression: DngCompression::Deflate { tile: 256, half: false }, ..Default::default() };
            let raw = raw.as_ref().map_err(|e| format!("raw DNG writer needs decoded input: {e}"))?;
            (write_dng(raw, &options).map_err(|e| format!("raw DNG writer: {e}"))?, Some(error))
        }
    };
    let suffix = if engine_error.is_none() { ".dng" } else { ".raw-writer.dng" };
    let decode_error = raw.err();
    let dng = output(path, suffix);
    fs::write(&dng, encoded).map_err(|e| format!("{}: {e}", dng.display()))?;
    println!("  DNG written to {}", dng.display());
    let encoded = fs::read(&dng).map_err(|e| format!("{}: {e}", dng.display()))?;
    let reloaded = decode(&encoded).map_err(|e| format!("DNG raw reload: {e}"))?;
    log_raw("DNG decoder", &reloaded);
    println!(
        "  DNG illuminants={:?} ColorMatrix={:?} ForwardMatrix={:?}",
        reloaded.color.illuminant, reloaded.color.color_matrix, reloaded.color.forward_matrix
    );
    if let Some(camera) = measured {
        println!("  measured {} {} ColorMatrix max error: {:?}", camera.make, camera.model, measured_delta(&reloaded.color, camera));
    } else {
        println!("  no measured ColorMatrix table entry");
    }
    if reloaded.format != lightcraft_raw::RawFormat::Dng || !color::has_matrix(&reloaded.color) {
        return Err("DNG raw reload did not return a DNG with a usable ColorMatrix".into());
    }
    drop(reloaded);
    let (image, info) = files::load_bytes(&encoded, EDGE).map_err(|e| format!("DNG engine reload: {e}"))?;
    check_pixels(image.data.iter().copied()).map_err(|e| format!("DNG engine reload: {e}"))?;
    println!("  DNG engine reload: {}x{} raw={} WB={:.0} K / {:+.0}", image.width, image.height, info.raw, info.as_shot_temp, info.as_shot_tint);
    if !info.raw {
        return Err("DNG engine reload returned a rendered preview".into());
    }
    if let Some(source) = source.filter(|info| info.raw) {
        println!(
            "  DNG minus original load: {:+.0} K / {:+.0} tint",
            info.as_shot_temp - source.as_shot_temp,
            info.as_shot_tint - source.as_shot_tint
        );
    }
    if let Some(e) = engine_error {
        return Err(format!("raw-writer fallback reloaded after engine export failed: {e}"));
    }
    decode_error.map_or(Ok(()), |e| Err(format!("original raw decoder failed: {e}")))
}

fn inspect(path: &Path) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let preview = output(path, ".camera.jpg");
    if let Ok(tiff) = craft_tiff::Tiff::parse(&bytes) {
        for ifd in tiff.all_ifds() {
            if let Some(wb) = ifd.f64s(0x7039) {
                println!("  Sony 0x7039={wb:?}");
            }
        }
    }
    match embedded_preview(&bytes) {
        Some(jpeg) if jpeg.starts_with(&[0xff, 0xd8]) => match fs::write(&preview, jpeg) {
            Ok(()) => println!("  camera JPEG {}", preview.display()),
            Err(e) => eprintln!("  camera JPEG {}: {e}", preview.display()),
        },
        _ => println!("  no embedded camera JPEG"),
    }

    let meta = lightcraft_raw::probe_info(&bytes).map_err(|e| e.to_string())?.metadata;
    let model = meta.model.unwrap();
    let mut color = ColorData::default();
    spectral::find(meta.make.as_deref(), &model).unwrap().fill(&mut color);
    let profile = lightcraft_raw::dcp::DcpProfile { name: "Measured".into(), camera_model: model, color };
    let (_, dcp) = files::load_bytes_with(&bytes, EDGE, Some(&profile))?;
    let cc = dcp.camera_color.as_ref().unwrap();
    let (k, t) = lightcraft_color::cct::xy_to_temp_tint(cc.developed_for);
    println!("  DCP As Shot={} / {} developed for={k:.0} / {t:.0}", dcp.as_shot_temp, dcp.as_shot_tint);
    let probe = files::probe_bytes(&path.to_string_lossy(), &bytes);
    let loaded = files::load_bytes(&bytes, EDGE);
    if let Ok((_, info)) = &loaded {
        println!("  load_bytes({EDGE}): raw={} WB={:.0} K / {:+.0}", info.raw, info.as_shot_temp, info.as_shot_tint);
    }
    if let Ok(probe) = &probe {
        println!("  probe WB={:?} preview_only={:?}", probe.as_shot_wb, probe.preview_only);
        if let (Some((temp, tint)), Ok((_, info))) = (probe.as_shot_wb, &loaded) {
            println!("  load minus probe: {:+.0} K / {:+.0} tint", info.as_shot_temp - temp, info.as_shot_tint - tint);
        }
    }
    let checks = [
        ("probe", probe.map(|_| ())),
        ("render", loaded.as_ref().map_err(Clone::clone).and_then(|(source, info)| inspect_render(path, source, info))),
        ("DNG", round_trip(path, &bytes, loaded.as_ref().ok().map(|(_, info)| info))),
    ];
    let errors = checks.into_iter().filter_map(|(stage, result)| result.err().map(|e| format!("{stage}: {e}"))).collect::<Vec<_>>();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n  ")) }
}

fn main() -> ExitCode {
    let mut inputs = std::env::args().skip(1).peekable();
    if inputs.peek().is_none() {
        eprintln!("usage: sony_real FILE.ARW...");
        return ExitCode::FAILURE;
    }
    let mut failed = false;
    for input in inputs {
        println!("{input}");
        match std::panic::catch_unwind(|| inspect(Path::new(&input))) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                eprintln!("  {e}");
                failed = true;
            }
            Err(_) => {
                eprintln!("  unexpected panic while processing {input}");
                failed = true;
            }
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
