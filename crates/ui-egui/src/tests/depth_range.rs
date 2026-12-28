//! Depth Range masks in the Masking panel. No model is downloaded or loaded.

use std::time::Duration;

use lightcraft_develop::{DevelopSettings, MaskShape, SegMask};
use serde_json::{Value, json};

use crate::headless::Headless;
use crate::state::Dialog;
use crate::{LightcraftApp, Services};

const T: Duration = Duration::from_secs(120);

/// The Masking panel over a demo photo, with a model folder that holds no depth model. Tall, so every control of a
/// range is on screen. `None` in a build without depth analysis.
fn masking() -> Option<Headless> {
    if !lightcraft_engine::depth::DepthMaps::AVAILABLE {
        return None;
    }
    let mut app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let dir = std::env::temp_dir().join(format!("lc-ui-no-depth-{}", std::process::id()));
    app.session.depth_maps.dir = Some(dir.clone());
    app.session.depth_maps.mirrors_file = Some(dir.join("none.txt"));
    let mut h = Headless::new(app, [1200.0, 1600.0], 1.0);
    request(&mut h, "ui.set", json!({"view": "detail"}));
    exec(&mut h, "panel.masking", json!({}));
    Some(h)
}

fn request(h: &mut Headless, method: &str, params: Value) {
    let r = h.request(method, params, T);
    assert_eq!(r["ok"], true, "{method}: {r}");
}

fn exec(h: &mut Headless, command: &str, params: Value) {
    request(h, "engine.execute", json!({"command": command, "params": params}));
}

fn develop(h: &Headless) -> DevelopSettings {
    let id = h.app.session.active().expect("active photo");
    (*h.app.session.develop_of(id).unwrap_or_default()).clone()
}

fn range(h: &Headless) -> (f64, f64, f64) {
    match develop(h).masks[0].components[0].shape {
        MaskShape::DepthRange { lo, hi, feather } => (lo, hi, feather),
        ref s => panic!("{s:?}"),
    }
}

/// A Depth Range mask as an import or a paste leaves it: no depth map on the photo.
fn without_a_map(h: &mut Headless, lo: f64, hi: f64, feather: f64) {
    exec(h, "mask.add", json!({"kind": "linear"}));
    exec(h, "mask.update", json!({"component": 0, "shape": {"kind": "depthRange", "lo": lo, "hi": hi, "feather": feather}}));
    h.step();
    h.step();
}

fn shown(h: &Headless, id: &str) -> bool {
    h.app.widgets.iter().any(|(w, _)| w == id)
}

fn offered(then: (&str, &str)) -> Option<Dialog> {
    Some(Dialog::DepthModel { then: Some((then.0.into(), then.1.into())), error: None })
}

#[test]
fn the_tile_offers_the_depth_model_from_the_keyboard_and_downloads_nothing_unasked() {
    let Some(mut h) = masking() else { return };
    h.step();
    let tile = craft::ui::runtime::focus::FocusTarget::Id(egui::Id::unique("maskNew:depthRange"));
    assert!(craft::ui::runtime::focus::request(&h.view.ctx, tile), "the tile is a focus stop");
    h.step();
    request(&mut h, "ui.key", json!({"key": "enter"}));
    h.step();
    assert_eq!(h.app.ui.dialog, offered(("depthRange", "new")));
    assert!(!h.app.session.depth_maps.download_status().running, "nothing downloads without a yes");
    assert!(develop(&h).masks.is_empty());
}

#[test]
fn a_range_without_a_depth_map_says_so_and_its_button_analyzes() {
    let Some(mut h) = masking() else { return };
    without_a_map(&mut h, 0.0, 0.5, 0.1);
    assert!(h.painted_text().iter().any(|t| t.contains("no depth map yet")));
    request(&mut h, "ui.clickWidget", json!({"id": "button:depthAnalyze0"}));
    // the model is missing, so the analysis it asks for is offered with its download
    assert_eq!(h.app.ui.dialog, offered(("analyze", "new")));

    h.app.ui.dialog = None;
    let id = h.app.session.active().unwrap();
    let mut d = develop(&h);
    d.depth_map = Some(SegMask::from_depth(4, &[0.5; 16]));
    h.app.session.set_develop(id, d, "Analyze Depth").unwrap();
    h.step();
    h.step();
    assert!(!h.painted_text().iter().any(|t| t.contains("no depth map yet")));
    assert!(shown(&h, "button:depthAnalyzeAgain0") && !shown(&h, "button:depthAnalyze0"));
}

#[test]
fn range_controls_change_the_range_in_one_undo_step_and_showing_one_rewrites_nothing() {
    let Some(mut h) = masking() else { return };
    // values an import can carry: outside 0..1
    without_a_map(&mut h, -0.5, 1.5, 3.0);
    let undo = h.app.session.undo.len();
    for _ in 0..3 {
        h.step();
    }
    assert_eq!((range(&h), h.app.session.undo.len()), ((-0.5, 1.5, 3.0), undo));

    exec(&mut h, "mask.update", json!({"component": 0, "shape": {"kind": "depthRange", "lo": 0.2, "hi": 0.8, "feather": 0.1}}));
    h.step();
    for (widget, fx, dx) in [("slider:maskRange:0:depthNear", 0.2, 40.0), ("depthRange:0", 0.8, -40.0)] {
        let (before, undo) = (range(&h), h.app.session.undo.len());
        request(&mut h, "ui.dragWidget", json!({"id": widget, "fx": fx, "fy": 0.5, "dx": dx, "steps": 4}));
        h.step();
        let after = range(&h);
        assert_ne!(after, before, "{widget}");
        assert!(after.0 < after.1 && after.2 == before.2, "{widget}: {after:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "{widget}: one undo step a drag");
    }

    // the sliders are named for a screen reader, near and far apart
    h.view.ctx.enable_accesskit();
    h.step();
    h.step();
    let tree = h.view.accesskit.as_ref().expect("an accessibility tree");
    for name in ["Near", "Far", "Smoothness"] {
        assert!(tree.nodes.iter().any(|(_, n)| n.label() == Some(name)), "{name}");
    }
}
