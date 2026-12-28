//! Depth maps for Depth Range masks, estimated from one photo with Depth Anything V2 Small
//! (`lightcraft-depth`, cargo feature `depth`; the desktop app enables it).
//!
//! **Nothing requires the model.** It is not part of LightCraft; the user downloads it when they
//! first need it and agree to (`depth.model.download`), or puts the file in the model folder
//! themselves. A map is kept in the photo's develop settings
//! ([`lightcraft_develop::DevelopSettings::depth_map`]), so renders and exports never need the
//! model. The estimate is relative (nearer / farther), not a distance.
//!
//! The model sees the photo developed, without masks, uncropped, unflipped and without lens
//! corrections or geometry, turned as the user sees it (it works best upright); the grid it
//! gives is turned back to the source's orientation, where the map is stored. An analysis runs
//! on a thread of its own, shown in the activity stack; the model is loaded for it and dropped
//! again. With [`DepthMaps::background`] (the desktop app) commands return at once and
//! [`Session::depth_poll`] applies the result; without it (CLI, MCP, tests) they wait.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use lightcraft_catalog::PhotoId;
use lightcraft_develop::SegMask;
use lightcraft_geom::Orientation;
use lightcraft_raster::Image;
use serde_json::{Value, json};

use crate::Session;
use crate::cmd::masks::DepthMask;
use crate::segment::{DownloadStatus, Polled};

/// Side of the stored depth grid.
pub const GRID_SIDE: usize = 256;
/// Long edge of the render of the photo the model looks at.
const INPUT_EDGE: usize = 1024;
/// Download size of the model (`model.safetensors`).
pub const MODEL_BYTES: u64 = 99_173_660;
/// The model's licence: shown before downloading.
pub const LICENSE_NAME: &str = "Apache License 2.0";
pub const LICENSE_URL: &str = "https://huggingface.co/depth-anything/Depth-Anything-V2-Small-hf";
/// How errors about a missing model start (frontends decide on [`crate::ErrorKind::ModelMissing`], not on this text).
pub const NOT_INSTALLED: &str = "The depth model is not installed";
/// The model's name in the activity stack and the log.
#[cfg(all(feature = "depth", not(target_arch = "wasm32")))]
const MODEL_NAME: &str = "Depth Anything V2 Small";

/// Estimates depth from the model input (sRGB 0..1, `width × height`): a `GRID_SIDE²` grid over
/// that image, 0 nearest and 1 farthest.
pub(crate) type Estimator = Arc<dyn Fn(&[[f32; 3]], usize, usize) -> Result<Vec<f32>, String> + Send + Sync>;

/// What an analysis is for.
pub(crate) enum Want {
    /// Keep the map with the photo (`depth.analyze`).
    Map,
    /// Keep the map and add a depth range mask or component, as one step.
    Mask(Box<DepthMask>),
}

/// An analysis on its thread.
struct Running {
    photo: PhotoId,
    /// The photo's pixels when the analysis began: a map of other pixels is not kept.
    content: String,
    want: Want,
    result: mpsc::Receiver<Result<SegMask, String>>,
}

/// What `depth.model.status` reports.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// This build can analyze photos at all.
    pub available: bool,
    pub installed: bool,
    pub dir: Option<String>,
    pub busy: bool,
    pub analyzing: bool,
    pub size_bytes: u64,
    pub license: &'static str,
    pub license_url: &'static str,
    pub mirrors: usize,
    pub download: DownloadStatus,
}

/// The model's folder, its download, and the analysis in flight.
#[derive(Default)]
pub struct DepthMaps {
    /// Where `model.safetensors` lives (set by the app; `None`: photos can't be analyzed).
    pub dir: Option<PathBuf>,
    /// The user's list of download mirrors (one base URL per line), if any.
    pub mirrors_file: Option<PathBuf>,
    /// Analyze in the background and apply the result in [`Session::depth_poll`] (the desktop
    /// app); otherwise commands wait for it (CLI, MCP, tests).
    pub background: bool,
    running: Option<Running>,
    /// Stands in for the model in tests.
    #[cfg(test)]
    pub(crate) estimator: Option<Estimator>,
    #[cfg(all(feature = "depth", not(target_arch = "wasm32")))]
    download: crate::segment::download::Downloader,
}

fn other(msg: impl Into<String>) -> crate::EngineError {
    crate::EngineError::Other(msg.into())
}

impl DepthMaps {
    /// Whether this build can analyze photos at all.
    pub const AVAILABLE: bool = cfg!(all(feature = "depth", not(target_arch = "wasm32")));

    /// Whether the model file is in place.
    pub fn installed(&self) -> bool {
        #[cfg(all(feature = "depth", not(target_arch = "wasm32")))]
        return self.dir.as_deref().is_some_and(lightcraft_depth::is_model_dir);
        #[cfg(not(all(feature = "depth", not(target_arch = "wasm32"))))]
        false
    }

    /// The photo being analyzed, if any.
    pub fn analyzing(&self) -> Option<PhotoId> {
        self.running.as_ref().map(|r| r.photo)
    }

    /// The model download's state.
    pub fn download_status(&self) -> DownloadStatus {
        #[cfg(all(feature = "depth", not(target_arch = "wasm32")))]
        {
            let s = self.download.status();
            DownloadStatus {
                running: s.running,
                done: s.done,
                total: s.total,
                file: s.file,
                error: s.error,
                cancelled: s.cancelled,
                finished: s.finished,
            }
        }
        #[cfg(not(all(feature = "depth", not(target_arch = "wasm32"))))]
        DownloadStatus::default()
    }

    /// Where the model is downloaded from, in order (the user's mirrors first).
    pub fn mirrors(&self) -> Vec<String> {
        #[cfg(all(feature = "depth", not(target_arch = "wasm32")))]
        {
            let env = std::env::var(lightcraft_depth::fetch::MIRRORS_ENV).ok();
            lightcraft_depth::fetch::mirrors(env.as_deref(), self.mirrors_file.as_deref())
        }
        #[cfg(not(all(feature = "depth", not(target_arch = "wasm32"))))]
        Vec::new()
    }

    pub fn status(&self) -> Status {
        Status {
            available: Self::AVAILABLE,
            installed: self.installed(),
            dir: self.dir.as_ref().map(|d| d.display().to_string()),
            busy: self.running.is_some(),
            analyzing: self.running.is_some(),
            size_bytes: MODEL_BYTES,
            license: LICENSE_NAME,
            license_url: LICENSE_URL,
            mirrors: self.mirrors().len(),
            download: self.download_status(),
        }
    }

    /// The model folder, if the model is there; otherwise an error that says what to do.
    pub fn model_dir(&self) -> Result<PathBuf, String> {
        self.require_model().map_err(|e| e.to_string())
    }

    /// [`DepthMaps::model_dir`] for commands: a model that is not installed (or still downloading) is
    /// [`crate::EngineError::ModelMissing`].
    pub fn require_model(&self) -> crate::Result<PathBuf> {
        if !Self::AVAILABLE {
            return Err(other("Depth analysis is not available in this build"));
        }
        let dir = self.dir.clone().ok_or_else(|| other("no folder is set for the depth model"))?;
        if self.installed() {
            return Ok(dir);
        }
        let d = self.download_status();
        let msg = if d.running {
            let pct = d.done.saturating_mul(100).checked_div(d.total).unwrap_or(0);
            format!("{NOT_INSTALLED} yet: it is downloading ({pct} %).")
        } else {
            format!(
                "{NOT_INSTALLED}. Download it (about {} MB, {LICENSE_NAME}) with `depth.model.download {{\"acknowledged\": true}}`, or put model.safetensors in {}.",
                MODEL_BYTES / 1_000_000,
                dir.display()
            )
        };
        Err(crate::EngineError::ModelMissing { model: crate::AiModel::Depth, msg })
    }

    /// Start downloading the model (on a background thread; see `depth.model.download`).
    /// `Ok(false)` when it is installed or downloading already.
    pub fn start_download(&self, activity: &crate::activity::Activity) -> Result<bool, String> {
        if !Self::AVAILABLE {
            return Err("Depth analysis is not available in this build".into());
        }
        let dir = self.dir.clone().ok_or("no folder is set for the depth model")?;
        if self.installed() {
            return Ok(false);
        }
        #[cfg(all(feature = "depth", not(target_arch = "wasm32")))]
        {
            use lightcraft_depth::fetch;
            self.download.start(fetch::FILES, self.mirrors(), dir, fetch::Options::default(), activity, MODEL_NAME)
        }
        #[cfg(not(all(feature = "depth", not(target_arch = "wasm32"))))]
        {
            let _ = (dir, activity);
            Ok(false)
        }
    }

    /// Stop a running download (its partial file stays, to resume). False when none runs.
    pub fn cancel_download(&self) -> bool {
        #[cfg(all(feature = "depth", not(target_arch = "wasm32")))]
        return self.download.cancel();
        #[cfg(not(all(feature = "depth", not(target_arch = "wasm32"))))]
        false
    }

    /// The model (loaded for each analysis and dropped after it), or why there is none.
    fn estimator(&self) -> crate::Result<Estimator> {
        #[cfg(test)]
        if let Some(e) = &self.estimator {
            return Ok(e.clone());
        }
        let dir = self.require_model()?;
        #[cfg(all(feature = "depth", not(target_arch = "wasm32")))]
        {
            Ok(Arc::new(move |rgb: &[[f32; 3]], w: usize, h: usize| {
                let model = lightcraft_depth::DepthModel::load(&dir).map_err(|e| e.to_string())?;
                let depth = model.infer(rgb, w, h).map_err(|e| e.to_string())?;
                Ok(lightcraft_depth::relative_depth(&depth, GRID_SIDE))
            }))
        }
        #[cfg(not(all(feature = "depth", not(target_arch = "wasm32"))))]
        {
            let _ = dir;
            Err(other("Depth analysis is not available in this build"))
        }
    }
}

/// A grid over the photo as the user sees it (the source under `orientation`), turned back to
/// the source's own orientation. The grid is square, stretched over the photo, so turning it is
/// exact.
fn to_source(shown: Vec<f32>, orientation: Orientation) -> Result<Vec<f32>, String> {
    if shown.len() != GRID_SIDE * GRID_SIDE {
        return Err("the model's result could not be stored".into());
    }
    Ok(Image { width: GRID_SIDE, height: GRID_SIDE, data: shown }.oriented(orientation.inverse()).data)
}

/// Render the model's input, estimate its depth and make the map to store.
fn analyze(render: crate::media::RenderJob, orientation: Orientation, missing: Option<String>, estimate: &Estimator) -> Result<SegMask, String> {
    let image = match render.run().rendered {
        Ok(r) => r.image,
        Err(e) => {
            return Err(match missing {
                Some(path) => format!(
                    "This photo's file is missing (moved or deleted), so its depth can't be analyzed: {path}. File → Find Missing Photos… can relink it."
                ),
                None => format!("couldn't render the photo to analyze its depth: {e}"),
            });
        }
    };
    let rgb: Vec<[f32; 3]> = image.data.iter().map(|p| [f32::from(p[0]) / 255.0, f32::from(p[1]) / 255.0, f32::from(p[2]) / 255.0]).collect();
    let shown = estimate(&rgb, image.width, image.height).map_err(|e| format!("couldn't analyze the photo's depth: {e}"))?;
    Ok(SegMask::from_depth(GRID_SIDE, &to_source(shown, orientation)?))
}

impl Session {
    /// Analyze photo `id` for `want`. In background mode this returns `{pending: true}` at once
    /// and [`Session::depth_poll`] applies the result; otherwise it waits and applies it.
    pub(crate) fn depth_analyze(&mut self, id: PhotoId, want: Want) -> crate::Result<Value> {
        let estimate = self.depth_maps.estimator()?;
        if let Some(busy) = self.depth_maps.analyzing() {
            return Err(other(if busy == id {
                "This photo's depth is being analyzed already"
            } else {
                "Another photo's depth is being analyzed: wait for it to finish"
            }));
        }
        let (_, mut d) = self.segment_key(id).ok_or_else(|| other("no such photo"))?;
        // (Lens Blur would blur what the model is to look at)
        d.lens_blur = Default::default();
        d.depth_map = None;
        let p = self.catalog.photo(id).ok_or_else(|| other("no such photo"))?.clone();
        let content = crate::media::content_key(&p);
        let missing = match &p.source {
            lightcraft_catalog::Source::File { path } if !std::path::Path::new(path).exists() => Some(path.clone()),
            _ => None,
        };
        let render = self.preview_job(id, INPUT_EDGE, INPUT_EDGE, false, &d).ok_or_else(|| other("no such photo"))?;
        let orientation = d.orientation;
        let task = self.activity.start("depth", "Analyzing depth", crate::activity::Cancel::No);
        task.detail(&p.file_name);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("depth".into())
            .spawn(move || {
                let _task = task;
                let result = crate::guard::catch("the depth analysis", || analyze(render, orientation, missing, &estimate)).and_then(|r| r);
                // (the session may be gone by now: then nobody wants the result)
                let _ = tx.send(result);
            })
            .map_err(|e| other(format!("could not start the depth analysis: {e}")))?;
        if self.depth_maps.background {
            self.depth_maps.running = Some(Running { photo: id, content, want, result: rx });
            return Ok(json!({"pending": true, "photo": id.0}));
        }
        let map = rx.recv().map_err(|_| other("the depth analysis stopped unexpectedly"))?.map_err(other)?;
        self.depth_apply(id, map, want)
    }

    /// Keep `map` with photo `id`, with the mask it was made for, as one undo step.
    fn depth_apply(&mut self, id: PhotoId, map: SegMask, want: Want) -> crate::Result<Value> {
        match want {
            Want::Map => {
                let mut d = (*self.develop_of(id).ok_or_else(|| other("no such photo"))?).clone();
                d.depth_map = Some(map);
                self.set_develop(id, d, "Analyze Depth")?;
                Ok(json!({"analyzed": true, "photo": id.0}))
            }
            Want::Mask(mask) => crate::cmd::masks::put_depth_mask(self, Some(map), *mask),
        }
    }

    /// Apply a finished background analysis. Cheap when nothing is pending: call it every frame.
    /// A result whose photo or mask is gone or changed is dropped, and said so.
    pub fn depth_poll(&mut self) -> Polled {
        let mut polled = Polled::default();
        let Some(running) = self.depth_maps.running.as_ref() else { return polled };
        // during a drag on the photo a change is only a preview: apply once the drag is over
        if self.interaction.as_ref().is_some_and(|i| i.photo == running.photo) {
            return polled;
        }
        let outcome = match running.result.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => return polled,
            Err(mpsc::TryRecvError::Disconnected) => Err("the depth analysis stopped unexpectedly".to_string()),
        };
        let Some(Running { photo, content, want, .. }) = self.depth_maps.running.take() else { return polled };
        let map = match outcome {
            Ok(map) => map,
            Err(e) => {
                polled.messages.push(e);
                return polled;
            }
        };
        let stale = match self.catalog.photo(photo).filter(|p| !p.deleted) {
            None => Some("The photo was removed before its depth was analyzed."),
            Some(p) if crate::media::content_key(p) != content => Some("The photo's file changed while its depth was analyzed; try again."),
            Some(p) => match &want {
                Want::Mask(_) if self.active() != Some(photo) => Some("The photo changed before its depth was analyzed; try again."),
                Want::Mask(m) if !m.target_unchanged(&p.develop) => Some("The mask was removed or changed before the depth was analyzed; try again."),
                _ => None,
            },
        };
        if let Some(why) = stale {
            polled.messages.push(why.into());
            return polled;
        }
        let command = match &want {
            Want::Map => "depth.analyze",
            Want::Mask(m) => m.command(),
        };
        let masked = matches!(want, Want::Mask(_));
        let left_out = self.masks_past_limit(photo).len();
        // (as a command does it: panic guard, sidecar and save)
        match self.execute_fn(command, |s| s.depth_apply(photo, map, want)) {
            Ok(_) => {
                polled.changed = true;
                if masked {
                    polled.past_limit = self.masks_past_limit(photo).len() > left_out;
                }
            }
            Err(e) => polled.messages.push(e.to_string()),
        }
        polled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turning a grid as the photo is shown and back again is the grid, for every orientation; the
    /// map is asymmetric, so a wrong direction or a lost flip shows.
    #[test]
    fn a_grid_turns_back_to_the_source_for_every_orientation() {
        let source: Vec<f32> = (0..GRID_SIDE * GRID_SIDE).map(|i| ((i % GRID_SIDE) + 3 * (i / GRID_SIDE)) as f32 / 1024.0).collect();
        for exif in 1..=8 {
            let o = Orientation::from_exif(exif);
            let shown = Image { width: GRID_SIDE, height: GRID_SIDE, data: source.clone() }.oriented(o).data;
            assert!(exif == 1 || shown != source, "{o:?}");
            assert!(to_source(shown, o).unwrap() == source, "{o:?}");
        }
        assert!(to_source(vec![0.0; 3], Orientation::Normal).is_err());
    }
}
