//! Color Grading wheel commands.

use std::sync::Arc;

use lightcraft_catalog::{Op, Photo, Source};
use lightcraft_color::{REC2020, SRGB, transfer::srgb_to_linear};
use lightcraft_develop::{ColorGrading, Wheel};
use lightcraft_raster::Rgb32f;
use serde_json::json;

use crate::media::SourceLevel;
use crate::{EngineError, Selection, Session};

fn grading(s: &Session) -> ColorGrading {
    s.develop_of(s.active().unwrap()).unwrap().grading
}

fn enabled(s: &Session, id: &str) -> bool {
    s.commands().into_iter().find(|c| c.id == id).unwrap().enabled
}

/// The demo library with a distinct tint on every wheel and Blending and Balance moved.
fn tinted() -> Session {
    let mut s = Session::with_demo();
    s.execute(
        "develop.set",
        &json!({"values": {
            "grading.shadows.hue": 200, "grading.shadows.sat": 40, "grading.shadows.lum": -12,
            "grading.midtones.hue": 30, "grading.midtones.sat": 20,
            "grading.highlights.hue": 50, "grading.highlights.lum": 15,
            "grading.global.hue": 120, "grading.global.sat": 10,
            "grading.blending": 70, "grading.balance": -25,
        }}),
    )
    .unwrap();
    s
}

#[test]
fn paste_carries_a_wheel_to_another_in_one_undo_step() {
    let mut s = tinted();
    s.clipboard = Some(json!({"light": {}}));
    let before = grading(&s);
    assert!(!enabled(&s, "grading.pasteWheel"));
    let undo = s.undo.len();
    s.execute("grading.copyWheel", &json!({"wheel": "shadows"})).unwrap();
    assert!(enabled(&s, "grading.pasteWheel"));
    assert_eq!(s.undo.len(), undo);
    s.execute("grading.pasteWheel", &json!({"wheel": "highlights"})).unwrap();
    assert_eq!(grading(&s), ColorGrading { highlights: before.shadows, ..before });
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.clipboard, Some(json!({"light": {}})), "copied develop settings stay");
    // the same values again: nothing to record
    s.execute("grading.pasteWheel", &json!({"wheel": "highlights"})).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(grading(&s), before);
}

#[test]
fn replay_copies_the_wheel_before_pasting_it() {
    let mut s = tinted();
    s.execute("grading.copyWheel", &json!({"wheel": "shadows"})).unwrap();
    s.execute("grading.pasteWheel", &json!({"wheel": "highlights"})).unwrap();
    let calls = s.execute("journal.list", &json!({})).unwrap();

    let mut replay = Session::with_demo();
    for call in calls.as_array().unwrap() {
        replay.execute(call["command"].as_str().unwrap(), &call["params"]).unwrap();
    }
    assert_eq!(grading(&replay), grading(&s));
}

#[test]
fn reset_one_wheel_preserves_the_other_settings_and_is_undoable() {
    let mut s = tinted();
    let before = grading(&s);
    let undo = s.undo.len();
    s.execute("grading.resetWheel", &json!({"wheel": "midtones"})).unwrap();
    assert_eq!(grading(&s), ColorGrading { midtones: Wheel::default(), ..before });
    assert_eq!(s.undo.len(), undo + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(grading(&s), before);
}

#[test]
fn setting_and_sampling_a_wheel_color_each_take_one_undo_step() {
    // A generated, uniform sRGB patch [153, 102, 204] at hue 270° and saturation 50%.
    let mut s = Session::new();
    let id = s.catalog.alloc_photo_id();
    let photo = Photo::new(id, Source::File { path: "/photos/patch.png".into() }, "patch.png", "PNG", 16, 16, "2026-01-01T00:00:00");
    s.catalog.apply(Op::AddPhoto { photo: Box::new(photo) }).unwrap();
    s.selection = Selection::single(id);
    let patch = SRGB.to_space(&REC2020).apply_f32([0.6, 0.4, 0.8].map(srgb_to_linear));
    s.media.insert(id, SourceLevel::Thumb, Arc::new(Rgb32f::filled(16, 16, patch)));

    let mut pick = json!({"wheel": "shadows", "x": 0.5, "y": 0.5});
    let patch_color = json!({"hue": 270.0, "sat": 50.0});
    assert_eq!(s.execute("grading.pickWheelColor", &pick).unwrap(), patch_color);
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute(
        "develop.set",
        &json!({"values": {
            "grading.shadows.lum": -12,
            "grading.global.hue": 60, "grading.global.sat": 100,
            "grading.blending": 70, "grading.balance": -25,
        }}),
    )
    .unwrap();

    let before = grading(&s);
    let undo = s.undo.len();
    let mut pick_hidden = pick.clone();
    pick_hidden["hiddenWheels"] = json!([true, false, false, true]);
    for (command, params, hue, sat) in [
        ("grading.setWheelColor", json!({"wheel": "shadows", "hue": 180, "sat": 60}), 180.0, 60.0),
        ("grading.pickWheelColor", pick_hidden, 270.0, 50.0),
    ] {
        let result = s.execute(command, &params).unwrap();
        assert_eq!(result, json!({"hue": hue, "sat": sat}));
        assert_eq!(grading(&s), ColorGrading { shadows: Wheel { hue, sat, ..before.shadows }, ..before });
        assert_eq!(s.undo.len(), undo + 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(grading(&s), before);
    }
    assert_ne!(s.execute("grading.pickWheelColor", &pick).unwrap(), patch_color, "the default includes the stored tint");
    s.execute("edit.undo", &json!({})).unwrap();
    pick["hiddenWheels"] = json!([true, false, false, false]);
    assert_ne!(s.execute("grading.pickWheelColor", &pick).unwrap(), patch_color, "a wheel left visible still contributes its tint");
}

#[test]
fn reset_all_clears_the_four_wheels_and_keeps_blending_and_balance() {
    let mut s = tinted();
    let before = grading(&s);
    let undo = s.undo.len();
    let w = Wheel::default();
    for params in [json!({}), json!(null), json!({"wheel": null}), json!({"wheel": "all"})] {
        s.execute("grading.resetWheel", &params).unwrap();
        assert_eq!(grading(&s), ColorGrading { shadows: w, midtones: w, highlights: w, global: w, ..before });
        assert_eq!(s.undo.len(), undo + 1);
        s.execute("grading.resetWheel", &json!({"wheel": "midtones"})).unwrap();
        s.execute("grading.resetWheel", &json!({"wheel": "all"})).unwrap();
        assert_eq!(s.undo.len(), undo + 1);
        s.execute("edit.undo", &json!({})).unwrap();
    }
}

#[test]
fn nothing_copied_and_bad_wheel_names_are_errors() {
    let mut s = tinted();
    let before = grading(&s);
    assert!(s.execute("grading.pasteWheel", &json!({"wheel": "shadows"})).is_err(), "nothing copied yet");
    s.execute("grading.copyWheel", &json!({"wheel": "shadows"})).unwrap();
    for command in ["grading.copyWheel", "grading.pasteWheel"] {
        assert!(s.execute(command, &json!({})).is_err(), "{command}");
        assert!(s.execute(command, &json!({"wheel": "all"})).is_err(), "{command}");
    }
    for wheel in [json!("sideways"), json!(3)] {
        assert!(s.execute("grading.resetWheel", &json!({"wheel": wheel})).is_err(), "{wheel}");
    }
    for params in [json!("all"), json!(3), json!(true), json!([])] {
        assert!(matches!(s.execute("grading.resetWheel", &params), Err(EngineError::BadParams { .. })), "{params}");
    }
    assert_eq!(grading(&s), before);
}

#[test]
fn paste_and_reset_leave_a_live_wheel_drag_intact() {
    let mut s = tinted();
    let before = grading(&s);
    let undo = s.undo.len();
    s.execute("grading.copyWheel", &json!({"wheel": "midtones"})).unwrap();
    let drag = s.execute("develop.beginInteraction", &json!({"label": "Shadows"})).unwrap();
    let serial = drag["interaction"].as_u64().unwrap();
    s.execute("develop.set", &json!({"control": "grading.shadows.hue", "value": 250, "interaction": serial})).unwrap();
    let preview = grading(&s);
    assert_ne!(preview, before);

    let commands = ["grading.copyWheel", "grading.pasteWheel", "grading.resetWheel", "grading.setWheelColor", "grading.pickWheelColor"];
    for command in commands {
        assert!(!enabled(&s, command), "{command}");
        assert!(matches!(s.execute(command, &json!({"wheel": "shadows"})), Err(EngineError::Disabled(..))), "{command}");
    }
    assert_eq!(grading(&s), preview);
    assert_eq!(s.interaction_serial(), Some(serial));
    assert_eq!(s.undo.len(), undo);

    s.execute("develop.endInteraction", &json!({"interaction": serial})).unwrap();
    assert_eq!(grading(&s), preview);
    assert_eq!(s.undo.len(), undo + 1);
    for command in commands {
        assert!(enabled(&s, command), "{command}");
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(grading(&s), before);
}
