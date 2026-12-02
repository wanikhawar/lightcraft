//! The window's renderer and its fallback chain (crash report: on some Windows machines FXC fails
//! to compile egui's own shaders on DX12 — "The parameter is incorrect. (0x80070057)" in
//! `egui_pipeline` — and wgpu's default error handler panicked, killing the app at start-up).
//!
//! - **Windows:** each renderer of [`backend::window_renderer_order`] (DX12, Vulkan, GL, then
//!   eframe's glow) is *probed* before the window opens: a device is created with an error handler
//!   that logs instead of panicking, and egui's pipeline is built inside error scopes. The first
//!   that builds cleanly is handed to eframe as an existing device (so its error handler stays).
//! - **Everywhere:** a marker file names the renderer being started and is removed once the
//!   window's renderer is up. Left behind — the start died or panicked — the next launch tries that
//!   renderer last; [`relaunch_after_failure`] starts that next launch right away.
//! - **Everywhere:** a watchdog thread (`lc-window-watch`) waits for the window's renderer. If the
//!   graphics driver has not let it come up after `LIGHTCRAFT_WINDOW_INIT_TIMEOUT` seconds (default
//!   20, `0` = off; issue #410: a driver can block for minutes inside device creation), it writes
//!   `window-init.blocked` (the renderer and the seconds waited) and logs. It interrupts nothing.
//!   When the window does come up the file is rewritten as a slow start; the next launch reads and
//!   removes it ([`Files::take_blocked`]) and tells the user once what happened.
//! - **Windows:** a probe that has not returned by then asks the user: keep waiting, use the basic
//!   (glow) renderer, or quit. The probe runs on its own thread (`lc-window-probe`) for that.
//! - The renderer that worked is remembered (`<config>/window-renderer`, Windows only) and tried
//!   first next time. `LIGHTCRAFT_GPU_BACKEND=dx12|vulkan|gl|glow` (or `WGPU_BACKEND`) forces one.

use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupExisting};
use eframe::wgpu;
use lightcraft_engine::gpu::backend::{self, Backends, WindowRenderer};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Environment variable counting automatic relaunches after a failed start (bounds the chain).
const RETRY_VAR: &str = "LIGHTCRAFT_WINDOW_RETRY";
/// Never more relaunches than renderers to try.
const MAX_RETRIES: u32 = 4;
/// Environment variable: seconds the window's renderer may take before it is reported (0: never).
const TIMEOUT_VAR: &str = "LIGHTCRAFT_WINDOW_INIT_TIMEOUT";
/// How long the window's renderer may take to start before it is reported as blocked.
const DEFAULT_INIT_TIMEOUT: Duration = Duration::from_secs(20);

/// The window's renderer for this start.
pub struct Chosen {
    pub renderer: eframe::Renderer,
    pub wgpu_options: WgpuConfiguration,
    pub which: WindowRenderer,
    /// For the user: the last start failed with another renderer, or one failed now.
    pub notice: Option<String>,
    /// The user chose to quit while the graphics driver was starting: leave without a window.
    pub quit: bool,
}

/// A start the graphics driver held up (`window-init.blocked`), as the next launch reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    /// The renderer being started (its name; not always one [`WindowRenderer::parse`] knows).
    pub renderer: String,
    /// Seconds the driver took (came up) or had taken when the start was last seen (did not).
    pub seconds: u64,
    /// The window did come up in the end.
    pub came_up: bool,
}

/// How long the window's renderer may take, from the raw environment value: unset or unparsable is
/// the default, `0` turns the watchdog off (`None`).
pub fn init_timeout(raw: Option<&str>) -> Option<Duration> {
    match raw.map(|r| r.trim().parse::<u64>()) {
        Some(Ok(0)) => None,
        Some(Ok(seconds)) => Some(Duration::from_secs(seconds)),
        _ => Some(DEFAULT_INIT_TIMEOUT),
    }
}

/// [`init_timeout`] of `LIGHTCRAFT_WINDOW_INIT_TIMEOUT`.
pub fn init_timeout_from_env() -> Option<Duration> {
    init_timeout(std::env::var(TIMEOUT_VAR).ok().as_deref())
}

/// Files under the settings folder (`None` dir: write nothing — `--memory`, `LIGHTCRAFT_NO_PREFS`).
pub struct Files {
    dir: Option<PathBuf>,
}

impl Files {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }
    fn marker(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("window-init.marker"))
    }
    fn blocked_file(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("window-init.blocked"))
    }
    fn remembered(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("window-renderer"))
    }
    fn read(p: Option<PathBuf>) -> Option<WindowRenderer> {
        std::fs::read_to_string(p?).ok().as_deref().and_then(WindowRenderer::parse)
    }
    fn write(p: Option<PathBuf>, r: WindowRenderer) {
        let Some(p) = p else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        // on disk before the driver is touched: a driver fault can take the machine down with it
        let written = std::fs::File::create(&p).and_then(|mut f| {
            std::io::Write::write_all(&mut f, format!("{}\n", r.name()).as_bytes())?;
            f.sync_all()
        });
        if let Err(e) = written {
            log::warn!("window: could not write {}: {e}", p.display());
        }
    }
    /// The renderer the last start died in (marker left behind), removing the marker.
    pub fn take_failed(&self) -> Option<WindowRenderer> {
        let m = self.marker()?;
        let r = Self::read(Some(m.clone()));
        let _ = std::fs::remove_file(m);
        r
    }
    /// Before the window opens: record what is being started.
    pub fn arm(&self, r: WindowRenderer) {
        Self::write(self.marker(), r);
    }
    /// The renderer named in the marker, if one is being started.
    fn marker_name(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.marker()?).ok()?;
        Some(text.trim().to_string()).filter(|n| !n.is_empty())
    }
    /// Record that the start is held up (or came up late), flushed to disk.
    fn write_blocked(&self, b: &Blocked) {
        let Some(p) = self.blocked_file() else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let state = if b.came_up { "came_up" } else { "blocked" };
        let written = std::fs::File::create(&p).and_then(|mut f| {
            std::io::Write::write_all(&mut f, format!("{} {} {state}\n", b.renderer, b.seconds).as_bytes())?;
            f.sync_all()
        });
        if let Err(e) = written {
            log::warn!("window: could not write {}: {e}", p.display());
        }
    }
    fn read_blocked(&self) -> Option<Blocked> {
        let text = std::fs::read_to_string(self.blocked_file()?).ok()?;
        let mut parts = text.split_whitespace();
        let renderer = parts.next()?.to_string();
        let seconds = parts.next()?.parse().ok()?;
        let came_up = match parts.next()? {
            "came_up" => true,
            "blocked" => false,
            _ => return None,
        };
        Some(Blocked { renderer, seconds, came_up })
    }
    /// The last start was held up by the graphics driver (killed meanwhile, or slow), removing the
    /// record so it is told once.
    pub fn take_blocked(&self) -> Option<Blocked> {
        let p = self.blocked_file()?;
        let b = self.read_blocked();
        let _ = std::fs::remove_file(p);
        b
    }
    /// A blocked start came up after all with `renderer`, `total` after it began: the record says
    /// so. Another renderer coming up (the user chose the basic one) leaves it as blocked.
    fn settle_blocked(&self, renderer: &str, total: Duration) {
        if let Some(b) = self.read_blocked().filter(|b| b.renderer == renderer) {
            self.write_blocked(&Blocked { seconds: b.seconds.max(total.as_secs()), came_up: true, ..b });
        }
    }
    /// The window's renderer is up, `elapsed` after the start began: clear the marker, (Windows)
    /// remember the renderer, and turn a "blocked" record into a "slow start" one.
    pub fn started(&self, r: WindowRenderer, elapsed: Duration) {
        if let Some(m) = self.marker() {
            let _ = std::fs::remove_file(m);
        }
        self.settle_blocked(r.name(), elapsed);
        if cfg!(windows) {
            Self::write(self.remembered(), r);
        }
    }
    /// The marker is still there: the window never came up.
    pub fn armed(&self) -> bool {
        self.marker().is_some_and(|m| m.exists())
    }
}

/// Watch the window's start (issue #410). After `limit` without `came_up` it writes the "blocked"
/// record and logs; it stops early when `came_up` or `gave_up` (the start ended without a window)
/// is set, and never interrupts anything. `None` limit: no watchdog. The handle is for tests.
pub fn start_watchdog(
    files: Arc<Files>,
    came_up: Arc<AtomicBool>,
    gave_up: Arc<AtomicBool>,
    limit: Option<Duration>,
) -> Option<std::thread::JoinHandle<()>> {
    let limit = limit?;
    let began = Instant::now();
    let watch = move || {
        loop {
            if came_up.load(Ordering::Relaxed) || gave_up.load(Ordering::Relaxed) {
                return;
            }
            let left = limit.saturating_sub(began.elapsed());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
        // (the marker names the renderer being started, whichever the probe is on)
        let renderer = files.marker_name().unwrap_or_else(|| "unknown".to_string());
        let waited = began.elapsed();
        log::warn!("window: the graphics driver has not let the {renderer} renderer start after {} s", waited.as_secs());
        files.write_blocked(&Blocked { renderer: renderer.clone(), seconds: waited.as_secs(), came_up: false });
        // it came up while this was written: settle the record
        if came_up.load(Ordering::Relaxed) {
            files.settle_blocked(&renderer, began.elapsed());
        }
    };
    std::thread::Builder::new()
        .name("lc-window-watch".into())
        .spawn(watch)
        .map_err(|e| log::warn!("window: could not start the start-up watchdog: {e}"))
        .ok()
}

/// What [`within`] came back with.
pub enum Within<T> {
    /// It returned in time.
    Done(T),
    /// It had not returned by the limit; the receiver gets its result if it ever does.
    Waited(std::sync::mpsc::Receiver<T>),
    /// Its thread ended without a result (it panicked).
    Lost,
}

/// Run `f` on a thread (`lc-window-probe`) and wait up to `limit` (`None`: for ever) for its result.
/// The thread is never joined: a driver stuck inside `f` is left behind. If no thread can be
/// started, `f` runs here.
pub fn within<T: Send + 'static>(limit: Option<Duration>, f: impl FnOnce() -> T + Send + 'static) -> Within<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    let slot = Arc::new(std::sync::Mutex::new(Some(f)));
    let in_thread = slot.clone();
    let spawned = std::thread::Builder::new().name("lc-window-probe".into()).spawn(move || {
        let f = in_thread.lock().ok().and_then(|mut g| g.take());
        if let Some(f) = f {
            let _ = tx.send(f());
        }
    });
    if let Err(e) = spawned {
        log::warn!("window: could not start a probe thread ({e}); probing here");
        let f = slot.lock().ok().and_then(|mut g| g.take());
        return match f {
            Some(f) => Within::Done(f()),
            None => Within::Lost,
        };
    }
    let got = match limit {
        Some(l) => rx.recv_timeout(l),
        None => rx.recv().map_err(|_| std::sync::mpsc::RecvTimeoutError::Disconnected),
    };
    match got {
        Ok(v) => Within::Done(v),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Within::Waited(rx),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Within::Lost,
    }
}

/// The user's answer when the probe is slow.
enum Wait {
    Keep,
    Basic,
    Quit,
}

/// Tell the user the graphics driver is slow to start the GPU and ask what to do. No dialog (keep
/// waiting) in unit tests or with `LIGHTCRAFT_NO_PREFS` (tests, scripts), as `startup_failed` has
/// none: a modal there would hang the run.
fn ask_to_wait(renderer: WindowRenderer, waited: Duration) -> Wait {
    if cfg!(test) || std::env::var_os("LIGHTCRAFT_NO_PREFS").is_some() {
        return Wait::Keep;
    }
    let (title, text, keep, basic, quit) = lightcraft_ui_egui::i18n::probe_slow_message(renderer.name(), waited.as_secs());
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::YesNoCancelCustom(keep, basic.clone(), quit.clone()))
        .show();
    // (without custom button labels the box answers Yes / No / Cancel in the same order)
    match answer {
        rfd::MessageDialogResult::Custom(c) if c == basic => Wait::Basic,
        rfd::MessageDialogResult::Custom(c) if c == quit => Wait::Quit,
        rfd::MessageDialogResult::No => Wait::Basic,
        rfd::MessageDialogResult::Cancel => Wait::Quit,
        _ => Wait::Keep,
    }
}

/// The renderer for this start: see the module docs.
pub fn choose(files: &Files, compose_window: bool) -> Chosen {
    let forced =
        backend::forced_window_renderer(std::env::var("LIGHTCRAFT_GPU_BACKEND").ok().as_deref(), std::env::var("WGPU_BACKEND").ok().as_deref());
    let failed = files.take_failed();
    let blocked = files.take_blocked();
    let remembered = if cfg!(windows) { Files::read(files.remembered()) } else { None };
    let compiled = wgpu::Instance::enabled_backend_features();
    let os = std::env::consts::OS;
    let order = backend::window_renderer_order(forced, remembered, failed, os, compiled, true);
    let mut problems = Vec::new();
    let mut quit = false;
    let chosen = if cfg!(windows) {
        pick_probed(files, &order, &mut problems, compose_window, init_timeout_from_env(), &mut quit)
    } else if forced == Some(WindowRenderer::Glow) || (forced.is_none() && failed.is_some_and(|f| f != WindowRenderer::Glow)) {
        // elsewhere eframe's own wgpu set-up stays the default; glow after a failed start
        Some((WindowRenderer::Glow, None))
    } else {
        Some((WindowRenderer::Wgpu(backend::window_backends()), None))
    };
    let (which, existing) = chosen.unwrap_or((WindowRenderer::Glow, None));
    let notice = user_notice(failed, forced, &problems, which, blocked.as_ref());
    log::info!("window: renderer {} (order {:?})", which.name(), order.iter().map(|r| r.name()).collect::<Vec<_>>());
    let mut wgpu_options = base_options();
    let renderer = match (which, existing) {
        (WindowRenderer::Glow, _) => eframe::Renderer::Glow,
        (WindowRenderer::Wgpu(_), Some(e)) => {
            wgpu_options.wgpu_setup = WgpuSetup::Existing(e);
            eframe::Renderer::Wgpu
        }
        (WindowRenderer::Wgpu(b), None) => {
            if let WgpuSetup::CreateNew(n) = &mut wgpu_options.wgpu_setup {
                n.instance_descriptor.backends = b;
            }
            eframe::Renderer::Wgpu
        }
    };
    Chosen { renderer, wgpu_options, which, notice, quit }
}

/// What to tell the user about the window's renderer. A renderer that failed its probe is skipped
/// silently (it is logged, and the one that worked is remembered): the app works, so a pop-up with
/// wgpu's error only alarms (#1624). Shown: the last start died, or the forced renderer failed.
fn user_notice(
    failed: Option<WindowRenderer>,
    forced: Option<WindowRenderer>,
    problems: &[String],
    which: WindowRenderer,
    blocked: Option<&Blocked>,
) -> Option<String> {
    // a start the driver held up says more than "could not start"
    if let Some(b) = blocked {
        return Some(lightcraft_ui_egui::i18n::window_blocked_message(&b.renderer, b.seconds, b.came_up, which.name()));
    }
    let mut notice = failed.map(|f| format!("The window could not start with its {} renderer last time.", f.name()));
    if forced.is_some() && !problems.is_empty() {
        notice = Some(format!("{} {}", notice.unwrap_or_default(), problems.join(" ")).trim().to_string());
    }
    notice.map(|n| {
        format!(
            "{n} {app} now draws its window with {}. To choose another, start {app} with {var}=dx12, vulkan, gl or glow \
             (see docs/gpu-pipeline.md → Troubleshooting).",
            which.name(),
            app = "LightCraft",
            var = "LIGHTCRAFT_GPU_BACKEND",
        )
    })
}

/// eframe's defaults with the app's backends and DX12 shader compiler (issues #136, #471).
///
/// Taken from `NativeOptions::default()`, whose surface is egui-wgpu's `LOW_LATENCY` (one frame in
/// flight; two drawables on Metal). `WgpuConfiguration::default()` is `HIGH_THROUGHPUT` instead (two
/// frames queued, three drawables): every drag, slider and crop handle reached the screen a frame
/// later than eframe's default. Live window resizing still gets three drawables from egui-wgpu.
pub fn base_options() -> WgpuConfiguration {
    let mut c = eframe::NativeOptions::default().wgpu_options;
    if let WgpuSetup::CreateNew(n) = &mut c.wgpu_setup {
        n.instance_descriptor.backends = backend::window_backends();
        n.instance_descriptor.backend_options = backend::backend_options();
        // no indirect-call validation pipeline: Intel Metal fails to compile it and the window never opens (#250)
        n.instance_descriptor.flags = backend::instance_flags_from_env(n.instance_descriptor.flags);
        // the GPU renderer may run on this device (`adopt_window_device`): it needs the adapter's
        // buffer limits (a 24 MP photo is a 275 MiB buffer), not wgpu's defaults
        let default = n.device_descriptor.clone();
        n.device_descriptor = std::sync::Arc::new(move |adapter| {
            if adapter.get_info().backend == wgpu::Backend::Gl {
                return default(adapter);
            }
            wgpu::DeviceDescriptor { label: Some("lightcraft window"), required_limits: adapter.limits(), ..Default::default() }
        });
    }
    c
}

/// The first renderer of `order` that probes cleanly (glow is taken without a probe).
fn pick_probed(
    files: &Files,
    order: &[WindowRenderer],
    problems: &mut Vec<String>,
    compose_window: bool,
    limit: Option<Duration>,
    quit: &mut bool,
) -> Option<(WindowRenderer, Option<WgpuSetupExisting>)> {
    for &r in order {
        match r {
            WindowRenderer::Glow => return Some((r, None)),
            WindowRenderer::Wgpu(b) => {
                // name the renderer being probed before the crash-prone device
                // creation and egui pipeline compile: if the driver kills the
                // start, the marker survives so the next launch tries it last
                files.arm(r);
                let run = move || std::panic::catch_unwind(|| probe(b, compose_window)).unwrap_or_else(|_| Err("panicked".into()));
                let probed = match within(limit, run) {
                    Within::Done(p) => p,
                    Within::Lost => Err("panicked".into()),
                    // the watchdog has recorded it; the probe thread is left where it is if the user moves on
                    Within::Waited(rx) => match ask_to_wait(r, limit.unwrap_or_default()) {
                        Wait::Keep => rx.recv().unwrap_or_else(|_| Err("panicked".into())),
                        Wait::Basic => return Some((WindowRenderer::Glow, None)),
                        Wait::Quit => {
                            *quit = true;
                            return None;
                        }
                    },
                };
                match probed {
                    Ok(e) => return Some((r, Some(e))),
                    Err(e) => {
                        log::error!("window: the {} renderer failed: {e}", r.name());
                        problems.push(format!("The {} renderer failed ({e}).", r.name()));
                    }
                }
            }
        }
    }
    None
}

/// Create a device on `backends` and build egui's pipeline on it; any wgpu error is returned.
fn probe(backends: Backends, compose_window: bool) -> Result<WgpuSetupExisting, String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        flags: backend::instance_flags_from_env(wgpu::InstanceFlags::from_build_config().with_env()),
        backend_options: presentation_options(backends, compose_window),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: None,
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::HighPerformance),
        ..Default::default()
    }))
    .map_err(|e| format!("no adapter: {e}"))?;
    // (not GL: the adapter's own limits, which the GPU renderer needs when it adopts this device)
    let base = if adapter.get_info().backend == wgpu::Backend::Gl { wgpu::Limits::downlevel_webgl2_defaults() } else { adapter.limits() };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("egui wgpu device"),
        // (GL takes the conservative defaults for everything else, whose 2048 is too small for a window)
        required_limits: wgpu::Limits { max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d, ..base },
        ..Default::default()
    }))
    .map_err(|e| format!("{}: no device: {e}", adapter.get_info().name))?;
    install_error_handler(&device);
    check_pipeline(&device, |d| {
        drop(eframe::egui_wgpu::Renderer::new(d, wgpu::TextureFormat::Bgra8Unorm, eframe::egui_wgpu::RendererOptions::default()));
    })?;
    Ok(WgpuSetupExisting { instance, adapter, device, queue })
}

/// wgpu's default handler for errors outside an error scope panics ("Handling wgpu errors as
/// fatal by default"); this one logs.
pub fn install_error_handler(device: &wgpu::Device) {
    device.on_uncaptured_error(std::sync::Arc::new(|e| log::error!("window: wgpu error: {e}")));
}

/// Run `build` inside validation, internal and out-of-memory error scopes: the first error is
/// returned instead of reaching the uncaptured-error handler.
pub fn check_pipeline(device: &wgpu::Device, build: impl FnOnce(&wgpu::Device)) -> Result<(), String> {
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    build(device);
    let errors = [pollster::block_on(validation.pop()), pollster::block_on(internal.pop()), pollster::block_on(oom.pop())];
    match errors.into_iter().flatten().next() {
        Some(e) => Err(e.to_string()),
        None => Ok(()),
    }
}

/// The start failed (error or panic) before the window's renderer came up: start the app again,
/// which then tries the next renderer. `false`: not relaunched (it came up, nothing written to
/// disk, or the retries are used up). `before_spawn` runs once the decision to retry is made and
/// before the new process exists, so a resource the new process must own (the Nightly session
/// lease) is released first.
pub fn relaunch_after_failure(files: &Files, before_spawn: impl FnOnce()) -> bool {
    if !files.armed() {
        return false;
    }
    let tries = std::env::var(RETRY_VAR).ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    if tries >= MAX_RETRIES {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    before_spawn();
    log::warn!("window: the renderer failed to start; starting again with the next one");
    std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env(RETRY_VAR, (tries + 1).to_string())
        .spawn()
        .map_err(|e| log::error!("window: could not start again: {e}"))
        .is_ok()
}

/// Only DX12 windows use the compositor; fallback renderers retain their normal presentation.
/// Adapted from kmnkv1's PhotoCraft PR: https://github.com/storytold/photocraft/pull/7035.
pub fn composes_window(enabled: bool, renderer: WindowRenderer) -> bool {
    cfg!(target_os = "windows") && enabled && renderer == WindowRenderer::Wgpu(Backends::DX12)
}

/// Select DirectComposition for opted-in Windows DX12 windows, preserving
/// the default presentation options for other renderers.
fn presentation_options(backends: Backends, enabled: bool) -> wgpu::BackendOptions {
    let mut options = backend::backend_options();
    if composes_window(enabled, WindowRenderer::Wgpu(backends)) {
        options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    }
    options
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("app-window-gpu-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// The marker names the renderer being started; left behind, the next start reads it as the
    /// failed one (and removes it); a good start removes it and remembers the renderer (Windows).
    #[test]
    fn marker_records_the_failed_renderer() {
        let d = dir("marker");
        let f = Files::new(Some(d.clone()));
        let dx = WindowRenderer::Wgpu(Backends::DX12);
        f.arm(dx);
        assert!(f.armed());
        assert_eq!(f.take_failed(), Some(dx));
        assert!(!f.armed());
        assert_eq!(f.take_failed(), None);
        f.arm(WindowRenderer::Glow);
        f.started(WindowRenderer::Glow, Duration::ZERO);
        assert!(!f.armed());
        assert_eq!(Files::read(f.remembered()), cfg!(windows).then_some(WindowRenderer::Glow));
        // nothing written without a settings folder
        let none = Files::new(None);
        none.arm(dx);
        assert!(!none.armed() && !relaunch_after_failure(&none, || {}));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #1624: a renderer skipped by the probe (DX12 → Vulkan) is no pop-up; a died start or a
    /// failed forced renderer still is.
    #[test]
    fn probe_fallback_is_silent() {
        let (dx, vk) = (WindowRenderer::Wgpu(Backends::DX12), WindowRenderer::Wgpu(Backends::VULKAN));
        let problems = vec!["The dx12 renderer failed (Validation Error).".to_string()];
        assert_eq!(user_notice(None, None, &problems, vk, None), None);
        assert_eq!(user_notice(None, None, &[], vk, None), None);
        let forced = user_notice(None, Some(dx), &problems, vk, None).unwrap();
        assert!(forced.starts_with("The dx12 renderer failed") && forced.contains("now draws its window with vulkan"), "{forced}");
        let died = user_notice(Some(dx), None, &problems, vk, None).unwrap();
        assert!(died.contains("last time") && !died.contains("Validation Error"), "{died}");
    }

    /// #410: a start the driver held up is explained next launch, once, and more specifically than a
    /// plain failed start.
    #[test]
    fn a_blocked_start_is_explained_next_time() {
        let d = dir("blocked");
        let files = Arc::new(Files::new(Some(d.clone())));
        let dx = WindowRenderer::Wgpu(Backends::DX12);
        files.arm(dx);
        // the window never comes up
        let watch = start_watchdog(files.clone(), Arc::default(), Arc::default(), Some(Duration::from_millis(1))).unwrap();
        watch.join().unwrap();
        // killed meanwhile: the marker is still there too
        let failed = files.take_failed();
        let blocked = files.take_blocked();
        assert!(blocked.as_ref().is_some_and(|b| !b.came_up && b.renderer == dx.name()), "{blocked:?}");
        let plain = user_notice(failed, None, &[], WindowRenderer::Glow, None).unwrap();
        let explained = user_notice(failed, None, &[], WindowRenderer::Glow, blocked.as_ref()).unwrap();
        assert_ne!(plain, explained);
        assert_eq!(files.take_blocked(), None, "told once");
        // a start that came up is not reported, and no watchdog without a limit
        let up = Arc::new(AtomicBool::new(true));
        files.arm(dx);
        assert!(start_watchdog(files.clone(), up.clone(), Arc::default(), Some(Duration::from_millis(1))).unwrap().join().is_ok());
        assert_eq!(files.take_blocked(), None);
        assert!(start_watchdog(files.clone(), up, Arc::default(), None).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #410: a slow start that did come up is reported once, as slow rather than blocked.
    #[test]
    fn a_slow_start_is_reported_once() {
        let d = dir("slow");
        let files = Arc::new(Files::new(Some(d.clone())));
        files.arm(WindowRenderer::Glow);
        start_watchdog(files.clone(), Arc::default(), Arc::default(), Some(Duration::from_millis(1))).unwrap().join().unwrap();
        files.started(WindowRenderer::Glow, Duration::from_secs(90));
        let slow = files.take_blocked().unwrap();
        assert!(slow.came_up && slow.seconds >= 90, "{slow:?}");
        assert_eq!(files.take_blocked(), None);
        // nothing blocked, nothing to settle
        files.started(WindowRenderer::Glow, Duration::from_secs(1));
        assert_eq!(files.take_blocked(), None);
        // another renderer came up (the user chose the basic one): the blocked one stays blocked
        files.arm(WindowRenderer::Wgpu(Backends::DX12));
        start_watchdog(files.clone(), Arc::default(), Arc::default(), Some(Duration::from_millis(1))).unwrap().join().unwrap();
        files.started(WindowRenderer::Glow, Duration::from_secs(90));
        assert!(files.take_blocked().is_some_and(|b| !b.came_up), "the switch to the basic renderer is not a slow start");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #410: the probe's thread is given up on when it never returns, so the caller can ask the user.
    #[test]
    fn a_probe_that_never_returns_is_given_up() {
        let (hold, never) = std::sync::mpsc::channel::<()>();
        let stuck = within(Some(Duration::from_millis(20)), move || {
            let _ = never.recv();
            1
        });
        assert!(matches!(stuck, Within::Waited(_)));
        // let the stuck thread end
        drop(hold);
        assert!(matches!(within(Some(Duration::from_secs(60)), || 2), Within::Done(2)));
    }

    /// 0 turns the watchdog off; anything unreadable keeps it on.
    #[test]
    fn the_init_timeout_reads_the_environment_value() {
        assert_eq!(init_timeout(Some("0")), None);
        assert!(init_timeout(Some("garbage")).is_some());
        assert!(init_timeout(None).is_some());
    }

    /// The window keeps eframe's low-latency surface: one frame queued (two Metal drawables), not
    /// the high-throughput `WgpuConfiguration::default()`, which held input a frame longer. The
    /// probed (Windows) and forced-backend configurations are built on the same options.
    #[test]
    fn window_surface_keeps_one_frame_in_flight() {
        let surface = base_options().surface;
        assert_eq!(surface, eframe::NativeOptions::default().wgpu_options.surface);
        assert_eq!(surface, eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY);
        assert_eq!(surface.desired_maximum_frame_latency, Some(1));
        assert_eq!(surface.present_mode, wgpu::PresentMode::AutoVsync);
        assert_ne!(surface, WgpuConfiguration::default().surface, "egui-wgpu's own default is the high-throughput one");
        // what `main` hands eframe (on Windows `choose` probes the adapters first; not here)
        if !cfg!(windows) {
            assert_eq!(choose(&Files::new(None), false).wgpu_options.surface, surface);
        }
    }

    /// The crash report: a pipeline that fails validation must come back as an error, never as
    /// wgpu's default panic. Needs an adapter; skipped where there is none (CI without a GPU).
    #[test]
    fn pipeline_errors_are_captured_not_panics() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: backend::window_backends(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            lightcraft_testkit::skip!(Gpu, "no GPU adapter");
            return;
        };
        let Ok((device, _queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else {
            lightcraft_testkit::skip!(Gpu, "no GPU device");
            return;
        };
        install_error_handler(&device);
        // a shader that does not validate, then a pipeline using it (like a failed FXC compile)
        let r = check_pipeline(&device, |d| {
            let m = d.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("broken"),
                source: wgpu::ShaderSource::Wgsl("@vertex fn vs_main() -> @builtin(position) vec4<f32> { return undefined_thing; }".into()),
            });
            let _ = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("egui_pipeline"),
                layout: None,
                vertex: wgpu::VertexState { module: &m, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            });
        });
        assert!(r.is_err(), "{r:?}");
        // egui's own pipeline builds cleanly here
        check_pipeline(&device, |d| {
            drop(eframe::egui_wgpu::Renderer::new(d, wgpu::TextureFormat::Bgra8Unorm, eframe::egui_wgpu::RendererOptions::default()));
        })
        .unwrap();
        // outside a scope: logged by our handler, not a panic
        let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl("not wgsl".into()) });
    }

    /// The probed device keeps the adapter's own `max_texture_dimension_2d`, so a window
    /// ballooned past 8192 px can still configure its surface. Needs an adapter; skipped
    /// where there is none (CI without a GPU).
    #[test]
    fn probed_device_uses_adapter_max_texture_size() {
        let Ok(setup) = probe(backend::window_backends(), false) else {
            lightcraft_testkit::skip!(Gpu, "no GPU adapter");
            return;
        };
        assert_eq!(
            setup.device.limits().max_texture_dimension_2d,
            setup.adapter.limits().max_texture_dimension_2d,
            "the probed device must use the adapter's own max_texture_dimension_2d, not a fixed 8192 cap",
        );
    }

    /// The workaround is opt-in and changes presentation only for Windows DX12.
    #[test]
    fn composition_only_changes_windows_dx12_presentation() {
        let legacy: lightcraft_ui_egui::state::AppSettings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.compose_window, "existing settings keep the workaround off until opted in");
        assert!(!lightcraft_ui_egui::state::AppSettings::default().compose_window);
        let enabled: lightcraft_ui_egui::state::AppSettings = serde_json::from_str(r#"{"composeWindow":true}"#).unwrap();
        let saved = serde_json::to_value(&enabled).unwrap();
        assert_eq!(saved["composeWindow"], true);
        for backend in [Backends::DX12, Backends::VULKAN, Backends::GL] {
            let wanted = cfg!(target_os = "windows") && backend == Backends::DX12;
            assert_eq!(composes_window(true, WindowRenderer::Wgpu(backend)), wanted);
            assert_eq!(presentation_options(backend, true).dx12.presentation_system == wgpu::Dx12SwapchainKind::DxgiFromVisual, wanted);
            assert!(!composes_window(false, WindowRenderer::Wgpu(backend)));
        }
        assert!(!composes_window(true, WindowRenderer::Glow));
    }

    /// The probe builds egui's pipeline on a live device before the window opens; a driver crash
    /// there must leave the window-init marker on disk so the next launch tries another renderer.
    #[cfg(windows)]
    #[test]
    fn the_window_marker_is_written_while_the_renderer_is_probed() {
        // glow is taken without a probe, so a forced glow arms nothing here
        let forced =
            backend::forced_window_renderer(std::env::var("LIGHTCRAFT_GPU_BACKEND").ok().as_deref(), std::env::var("WGPU_BACKEND").ok().as_deref());
        if forced == Some(WindowRenderer::Glow) {
            return;
        }
        let d = dir("probe-marker");
        let f = Files::new(Some(d.clone()));
        choose(&f, false);
        assert!(f.armed(), "the window-init marker must be written while the renderer is probed");
        let _ = std::fs::remove_dir_all(&d);
    }
}
