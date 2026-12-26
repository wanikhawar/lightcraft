//! Scratch probe, never for a pull request: what Right does on a focused non-slider control.
use std::time::Duration;

use craft::ui::runtime::focus::{self, FocusTarget};
use serde_json::json;

use crate::headless::Headless;
use crate::{LightcraftApp, Services};

const T: Duration = Duration::from_secs(20);

fn demo() -> Headless {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 3200.0], 1.0);
    let r = h.request("ui.set", json!({"view": "detail", "right": "edit"}), T);
    assert_eq!(r["ok"], true, "{r}");
    for s in ["light", "color", "effects"] {
        if !h.app.ui.section_open(s) {
            h.app.ui.toggle_section(s);
        }
    }
    for f in ["mixer", "grading"] {
        if !h.app.ui.flyout_open(f) {
            h.app.ui.toggle_flyout(f);
        }
    }
    h.app.ui.mixer_adjust = "color".into();
    h.settle(Duration::from_secs(120));
    h
}

fn key(h: &mut Headless, name: &str) {
    let r = h.request("ui.key", json!({"key": name}), T);
    assert_eq!(r["ok"], true, "{r}");
    for _ in 0..3 {
        h.step();
    }
}

fn hit(h: &Headless, name: &str) -> egui::Id {
    h.app.widget_hits.iter().find(|(n, _)| n == name).map(|(_, hit)| hit.id).unwrap_or_else(|| panic!("no {name}"))
}

fn focused(h: &Headless) -> String {
    let Some(rec) = focus::focused_rec(&h.view.ctx) else { return "nothing".into() };
    h.app.widget_hits.iter().find(|(_, hit)| hit.id == rec.stop.id).map_or_else(|| "unnamed".into(), |(n, _)| n.clone())
}

fn on(h: &Headless, name: &str) -> bool {
    focus::focused_rec(&h.view.ctx).is_some_and(|rec| rec.stop.id == hit(h, name))
}

fn request(h: &mut Headless, name: &str) {
    let id = hit(h, name);
    assert!(focus::request(&h.view.ctx, FocusTarget::Id(id)), "{name} takes focus");
    for _ in 0..3 {
        h.step();
    }
    assert!(on(h, name), "{name}");
}

fn probe(name: &str) {
    for past_slider in [false, true] {
        let mut h = demo();
        if past_slider {
            request(&mut h, "slider:light.exposure");
            for _ in 0..300 {
                if on(&h, name) {
                    break;
                }
                key(&mut h, "Tab");
            }
        } else {
            request(&mut h, name);
        }
        assert!(on(&h, name), "reached {name}, on {}", focused(&h));
        let taken_for_slider = crate::widgets::slider_has_focus(&h.view.ctx);
        let photo = h.app.session.active();
        key(&mut h, "ArrowRight");
        println!(
            "PROBE {name} past_slider={past_slider} slider_has_focus={taken_for_slider} photo_changed={} focus_after={}",
            h.app.session.active() != photo,
            focused(&h)
        );
    }
}

#[test]
fn baseline() {
    let mut h = demo();
    let photo = h.app.session.active();
    key(&mut h, "ArrowRight");
    println!("PROBE nothing-focused photo_changed={}", h.app.session.active() != photo);
}

#[test]
fn mixer_band() {
    probe("mixerBand:red");
}

#[test]
fn vignette_style() {
    probe("button:vignetteStyle-highlightPriority");
}

#[test]
fn mixer_adjust_button() {
    probe("button:mixerAdjust-color");
}

#[test]
fn grading_tab_button() {
    probe("icon:grading-3way");
}
