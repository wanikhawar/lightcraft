//! Scratch measurement for LightCraft #6319. See assets/ATTRIBUTION.md for provenance and runner commands.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use lightcraft_catalog::{MediaKind, PhotoId};
use lightcraft_engine::{Session, memory};
use lightcraft_raw::{BlackLevel, Cfa, ColorData, DngCompression, DngWriteOptions, Mat3, Orientation, RawData, RawFormat, RawImage, Rect, write_dng};
use lightcraft_ui_egui::{LightcraftApp, Services, headless::Headless, panels::detail::prep_mode, render::Slot, state::RightPanel};
use serde_json::json;

const SIZES: [(usize, usize); 9] =
    [(3200, 2400), (6000, 4000), (2400, 1600), (6720, 4480), (3000, 4500), (4000, 3000), (6000, 4000), (4320, 2880), (6000, 4000)];
const FRAME: Duration = Duration::from_micros(16_667);
const SAMPLE: Duration = Duration::from_millis(1);
const TIMEOUT: Duration = Duration::from_secs(180);
const PREFETCH_FRAMES: usize = 30;
const RAPID_FRAMES: usize = 5;

fn fixture_name(index: usize) -> String {
    format!("lc6319-{index:02}.dng")
}

fn generate(dir: &Path) {
    fs::create_dir_all(dir).expect("create fixture directory");
    let cfa = Cfa::bayer("RGGB").expect("valid Bayer pattern");
    let options = DngWriteOptions { compression: DngCompression::Uncompressed, ..Default::default() };
    for (index, (width, height)) in SIZES.into_iter().enumerate() {
        // Photo-specific gradients and a checker pattern, with separate values at each Bayer site.
        let samples = (0..width * height)
            .map(|i| {
                let (x, y) = (i % width, i / width);
                let site = (y % 2) * 2 + x % 2;
                let checker = ((x / 96 + y / 96 + index) % 2) * 2400;
                (900 + site * 350 + checker + x * 4000 / width + y * 4800 / height + index * 37) as u16
            })
            .collect();
        let raw = RawImage {
            format: RawFormat::Dng,
            width,
            height,
            cpp: 1,
            data: RawData::U16(samples),
            cfa: Some(cfa.clone()),
            bits: 14,
            black: BlackLevel::uniform(256.0),
            white: vec![16000.0],
            active_area: Rect::new(0, 0, width, height),
            crop: Rect::new(0, 0, width, height),
            orientation: Orientation::Normal,
            color: ColorData {
                illuminant: [21, 0],
                color_matrix: [Some(Mat3([[0.7, 0.3, -0.1], [-0.35, 1.3, 0.1], [0.05, -0.2, 1.0]])), None],
                as_shot_neutral: Some([0.7, 1.0, 0.8]),
                ..Default::default()
            },
            wb_multipliers: None,
            linearized: false,
            pixel_aspect: 1.0,
            opcodes: Default::default(),
            metadata: Default::default(),
            lens_metadata: Default::default(),
        };
        let bytes = write_dng(&raw, &options).expect("encode Bayer DNG");
        fs::write(dir.join(fixture_name(index)), bytes).expect("write Bayer DNG");
    }
}

fn import(dir: &Path) -> (Session, Vec<PhotoId>) {
    let paths: Vec<_> = (0..SIZES.len()).map(|index| dir.join(fixture_name(index))).collect();
    let mut session = Session::new().with_fs().with_system_clock();
    let result = session.execute("library.import", &json!({"paths": paths})).expect("import Bayer DNGs");
    assert_eq!(result["imported"].as_array().map(Vec::len), Some(SIZES.len()), "{result}");
    session.execute("library.sort", &json!({"key": "fileName", "ascending": true})).expect("sort fixture names");
    let visible = session.visible_shared().1;
    assert_eq!(visible.len(), SIZES.len(), "all fixtures must be visible");
    for (index, (&id, (width, height))) in visible.iter().zip(SIZES).enumerate() {
        let photo = session.catalog.photo(id).expect("imported photo");
        assert_eq!(photo.file_name, fixture_name(index));
        assert_eq!(photo.kind, MediaKind::Raw);
        assert_eq!((photo.width as usize, photo.height as usize), (width, height));
    }
    session.execute("library.select", &json!({"ids": [visible[0].0]})).expect("select first fixture");
    (session, visible.to_vec())
}

fn vm_hwm_kib() -> u64 {
    fs::read_to_string("/proc/self/status")
        .expect("read Linux process status")
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:")?.split_ascii_whitespace().next()?.parse().ok())
        .expect("read VmHWM in KiB")
}

#[derive(Default)]
struct Neighbours {
    prefetch_asked: usize,
    prefetch_pending: usize,
    quick_ahead_pending: usize,
}

struct Drive {
    headless: Headless,
    next_frame: Instant,
    peak: Neighbours,
}

impl Drive {
    fn frame(&mut self) {
        let delay = self.next_frame.saturating_duration_since(Instant::now());
        if !delay.is_zero() {
            thread::sleep(delay);
        }
        self.next_frame = Instant::now() + FRAME;
        self.headless.step();
        let renderer = &self.headless.app.renderer;
        self.peak.prefetch_asked = self.peak.prefetch_asked.max(renderer.prefetch_slots_asked());
        self.peak.prefetch_pending = self.peak.prefetch_pending.max(renderer.prefetches_pending());
        let quick_pending = renderer.pending_slots().iter().filter(|slot| slot.starts_with("QuickAhead(")).count();
        self.peak.quick_ahead_pending = self.peak.quick_ahead_pending.max(quick_pending);
    }

    fn hold(&mut self) {
        for _ in 0..PREFETCH_FRAMES {
            self.frame();
        }
    }

    fn observe(&mut self, label: &str, photo: PhotoId, start: Instant, dwell: Option<usize>) {
        let mut sharp = None;
        let mut saw_photo = false;
        let mut frames = 0;
        loop {
            self.frame();
            let after_frame = start.elapsed();
            frames += 1;
            let app = &self.headless.app;
            saw_photo |= app.loupe_shown.is_some_and(|(id, _)| id == photo);
            if sharp.is_none()
                && app.loupe_shown == Some((photo, "render"))
                && let Some(tex) = app.renderer.textures.get(&Slot::Main)
                && tex.photo == photo
                && app.renderer.is_current(Slot::Main, tex.key)
            {
                sharp = Some((after_frame.as_secs_f64() * 1000.0, tex.size));
            }
            if dwell.map_or(sharp.is_some(), |n| frames == n) {
                break;
            }
            assert!(
                after_frame < TIMEOUT,
                "{label}: no sharp main frame for {photo:?}, loupe={:?}, failure={:?}",
                app.loupe_shown,
                app.renderer.failure_of(Slot::Main, photo)
            );
        }
        assert!(saw_photo, "{label}: loupe never drew its frame for {photo:?}");
        println!(
            "{}",
            json!({
                "event": "step", "label": label, "photo": photo.0, "frames": frames,
                "sharp_ms": sharp.map(|(ms, _)| ms), "main_texture_px": sharp.map(|(_, size)| size),
            })
        );
    }

    fn step(&mut self, label: &str, photo: PhotoId, dwell: Option<usize>) {
        let start = Instant::now();
        let result = self.headless.app.run("library.next", json!({})).expect("next photo");
        assert_eq!(result["active"].as_u64(), Some(photo.0), "{result}");
        self.observe(label, photo, start, dwell);
    }
}

fn measure(mode: &str, dir: &Path) {
    use lightcraft_engine::prep::Mode;
    let (session, ids) = import(dir);
    let mut app = LightcraftApp::new(session, Services::default());
    app.ui.settings.gpu = false;
    app.ui.view = lightcraft_ui_egui::state::ViewMode::Detail;
    app.ui.settings.background_prep.library.previews = false;
    app.ui.settings.background_prep.library.ahead = 5;
    app.ui.settings.background_prep.develop.ahead = 2;
    app.session.prep.app = app.ui.settings.background_prep;
    app.ui.right = if mode == "develop" { RightPanel::Edit } else { RightPanel::None };
    app.ui.filmstrip = false;
    app.ui.histogram = false;
    let expected = if mode == "develop" { Mode::Develop } else { Mode::Library };
    assert_eq!(prep_mode(&app), expected);

    let mut drive = Drive { headless: Headless::new(app, [1600.0, 1000.0], 1.0), next_frame: Instant::now(), peak: Neighbours::default() };
    let before = vm_hwm_kib();
    let gate = memory::work_gate();
    let (stop, sample) = mpsc::channel();
    let sampler = thread::spawn(move || {
        let mut peak = 0;
        let mut samples = 0;
        loop {
            peak = peak.max(gate.usage().0);
            samples += 1;
            if sample.recv_timeout(SAMPLE) != Err(RecvTimeoutError::Timeout) {
                return (peak.max(gate.usage().0), samples + 1);
            }
        }
    });

    println!(
        "{}",
        json!({
            "event": "setup", "mode": mode, "photos": SIZES, "memory_env_mb": std::env::var("LIGHTCRAFT_MEMORY_MB").ok(),
            "budget_bytes": memory::budget(), "work_gate_limit_bytes": gate.usage().1, "vm_hwm_before_loupe_kib": before,
        })
    );
    drive.observe("open", ids[0], Instant::now(), None);
    drive.hold();
    let renderer = &drive.headless.app.renderer;
    let quick = (0..lightcraft_ui_egui::render::AHEAD_SLOTS).filter(|&n| renderer.quick_asked(Slot::QuickAhead(n))).count();
    let limit = drive.headless.app.session.prep_settings().ahead(expected);
    println!("First photo, requested {quick} quick neighbours with a limit of {limit}");
    if mode == "develop" {
        match std::env::var("VARIANT").as_deref() {
            Ok("before") => assert!(quick > limit, "baseline should reproduce the excess requests"),
            Ok("after") => assert!(quick <= limit, "candidate must respect Photos ahead"),
            _ => {}
        }
    }
    drive.step("after_prefetch_window", ids[1], None);
    for &photo in &ids[2..6] {
        drive.step("rapid", photo, Some(RAPID_FRAMES));
    }
    drive.step("burst_stop", ids[6], None);
    drive.hold();
    drive.step("after_burst_prefetch_window", ids[7], None);
    drive.hold();

    stop.send(()).expect("stop work-gate sampler");
    let (gate_peak, samples) = sampler.join().expect("join work-gate sampler");
    let end_pending = drive.headless.app.renderer.prefetches_pending();
    println!(
        "{}",
        json!({
            "event": "summary", "mode": mode, "vm_hwm_kib": vm_hwm_kib(),
            "work_gate_peak_sampled_bytes": gate_peak, "work_gate_samples": samples, "work_gate_sample_interval_us": SAMPLE.as_micros() as u64,
            "prefetch_slots_asked_peak": drive.peak.prefetch_asked, "prefetch_pending_peak": drive.peak.prefetch_pending,
            "quick_ahead_pending_peak": drive.peak.quick_ahead_pending, "prefetch_pending_at_end": end_pending,
        })
    );
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let action = args.next().expect("usage: lc6319_bench <generate|develop|library> FIXTURE_DIR");
    let dir = PathBuf::from(args.next().expect("fixture directory"));
    assert!(args.next().is_none(), "unexpected argument");
    match action.to_str() {
        Some("generate") => generate(&dir),
        Some(mode @ ("develop" | "library")) => measure(mode, &dir),
        _ => panic!("expected generate, develop, or library"),
    }
}
