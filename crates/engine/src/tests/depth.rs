//! Depth Range masks without the depth model: a missing model is an error that changes nothing,
//! the download command needs consent, and with a stand-in for the model (or a stored map) the
//! map and the mask land together as one undo step. No test touches the internet.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lightcraft_develop::{MaskShape, SegMask};
use lightcraft_geom::Orientation;
use serde_json::{Value, json};

use crate::depth::{DepthMaps, Estimator, GRID_SIDE};
use crate::{AiModel, ErrorKind, PhotoId, Session};

/// Stands in for the model: the darker the photo, the farther.
fn by_brightness() -> Estimator {
    Arc::new(|rgb: &[[f32; 3]], w: usize, h: usize| {
        Ok((0..GRID_SIDE * GRID_SIDE)
            .map(|i| {
                let (x, y) = ((i % GRID_SIDE) * w / GRID_SIDE, (i / GRID_SIDE) * h / GRID_SIDE);
                let p = rgb[y * w + x];
                1.0 - (p[0] + p[1] + p[2]) / 3.0
            })
            .collect())
    })
}

fn settings(s: &Session, id: PhotoId) -> lightcraft_develop::DevelopSettings {
    (*s.develop_of(id).unwrap()).clone()
}

/// Polls until the analysis is over.
fn settle(s: &mut Session) -> Vec<String> {
    let started = Instant::now();
    let mut messages = Vec::new();
    while s.depth_maps.analyzing().is_some() {
        messages.extend(s.depth_poll().messages);
        assert!(started.elapsed() < Duration::from_secs(60), "the analysis never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    messages
}

#[test]
fn a_missing_model_is_model_missing_and_changes_nothing() {
    for background in [true, false] {
        let mut s = Session::with_demo();
        s.depth_maps.background = background;
        s.depth_maps.dir = Some(std::env::temp_dir().join(format!("lc-no-depth-{}", std::process::id())));
        let id = s.active().unwrap();
        s.execute("mask.add", &json!({"kind": "radial"})).unwrap();
        let before = settings(&s, id);
        for (cmd, p) in [
            ("depth.analyze", json!({})),
            ("mask.add", json!({"kind": "depthRange"})),
            ("mask.addComponent", json!({"kind": "depthRange", "op": "intersect"})),
        ] {
            let e = s.execute(cmd, &p).unwrap_err();
            if DepthMaps::AVAILABLE {
                assert_eq!(e.kind(), ErrorKind::ModelMissing(AiModel::Depth), "{cmd} (background {background}): {e}");
            } else {
                assert_eq!(e.kind(), ErrorKind::Other, "{cmd}: {e}");
            }
            assert_eq!(settings(&s, id), before, "{cmd}");
            assert!(s.depth_maps.analyzing().is_none());
        }
    }
}

#[test]
fn downloading_needs_consent() {
    let mut s = Session::with_demo();
    s.depth_maps.dir = Some(std::env::temp_dir().join(format!("lc-no-consent-depth-{}", std::process::id())));
    for p in [json!({}), json!({"acknowledged": false}), json!({"acknowledged": "true"}), Value::Null] {
        let e = s.execute("depth.model.download", &p).unwrap_err().to_string();
        assert!(e.contains("99 MB") && e.contains(crate::depth::LICENSE_NAME) && e.contains(crate::depth::LICENSE_URL), "{e}");
        assert!(!s.depth_maps.download_status().running);
    }
}

#[test]
fn with_a_map_a_depth_mask_needs_no_model_and_is_one_undo_step() {
    let mut s = Session::with_demo();
    let id = s.active().unwrap();
    let ramp: Vec<f32> = (0..GRID_SIDE * GRID_SIDE).map(|i| (i % GRID_SIDE) as f32 / GRID_SIDE as f32).collect();
    let mut d = settings(&s, id);
    d.depth_map = Some(SegMask::from_depth(GRID_SIDE, &ramp));
    s.set_develop(id, d, "Map").unwrap();
    assert_eq!(s.execute("depth.analyze", &json!({})).unwrap()["analyzed"], false, "it has a map: no model needed");
    let before = settings(&s, id);
    let plain = s.render_now(id, 160, 160).unwrap().image;

    s.execute("mask.add", &json!({"kind": "depthRange", "lo": 0.0, "hi": 0.4})).unwrap();
    assert!(matches!(settings(&s, id).masks[0].components[0].shape, MaskShape::DepthRange { .. }));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(settings(&s, id), before);
    s.execute("edit.redo", &json!({})).unwrap();

    s.execute("mask.adjust", &json!({"values": {"exposure": 2.0}})).unwrap();
    assert_ne!(s.render_now(id, 160, 160).unwrap().image.data, plain.data);
}

#[test]
fn hostile_ranges_are_refused_or_held_to_the_scale() {
    let mut s = Session::with_demo();
    s.depth_maps.estimator = Some(by_brightness());
    let id = s.active().unwrap();
    let before = settings(&s, id);
    for p in [
        json!({"kind": "depthRange", "lo": "NaN"}),
        json!({"kind": "depthRange", "hi": [1]}),
        json!({"kind": "depthRange", "feather": "0.1"}),
        json!({"kind": "depthRange", "lo": 0.8, "hi": 0.2}),
        json!({"kind": "depthRange", "lo": 0.7}),
    ] {
        assert_eq!(s.execute("mask.add", &p).unwrap_err().kind(), ErrorKind::BadParams, "{p}");
        assert_eq!(settings(&s, id), before, "{p}");
    }
    s.execute("mask.add", &json!({"kind": "depthRange", "lo": -1e300, "hi": 1e300, "feather": -5})).unwrap();
    assert_eq!(settings(&s, id).masks[0].components[0].shape, MaskShape::DepthRange { lo: 0.0, hi: 1.0, feather: 0.0 });
}

#[test]
fn an_analysis_lands_with_its_mask_as_one_undo_step() {
    for background in [false, true] {
        let mut s = Session::with_demo();
        s.depth_maps.estimator = Some(by_brightness());
        s.depth_maps.background = background;
        let id = s.active().unwrap();
        let before = settings(&s, id);
        let r = s.execute("mask.add", &json!({"kind": "depthRange"})).unwrap();
        assert_eq!(r["pending"] == true, background, "{r}");
        assert!(settle(&mut s).is_empty());
        let d = settings(&s, id);
        assert!(d.depth_map.is_some() && d.masks.len() == 1, "background {background}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(settings(&s, id), before, "background {background}");
    }
}

#[test]
fn a_stale_or_failed_analysis_leaves_nothing() {
    let mut s = Session::with_demo();
    s.depth_maps.estimator = Some(by_brightness());
    s.depth_maps.background = true;
    let id = s.active().unwrap();
    let next = s.visible().iter().copied().find(|p| *p != id).unwrap();
    s.execute("mask.add", &json!({"kind": "radial"})).unwrap();

    // the mask the component was for is deleted meanwhile
    s.execute("mask.addComponent", &json!({"kind": "depthRange"})).unwrap();
    assert!(s.execute("depth.analyze", &json!({})).is_err(), "one analysis at a time");
    s.execute("mask.delete", &json!({})).unwrap();
    let before = settings(&s, id);
    assert_eq!(settle(&mut s).len(), 1);
    assert_eq!(settings(&s, id), before);

    // another photo is shown meanwhile
    s.execute("mask.add", &json!({"kind": "depthRange"})).unwrap();
    s.execute("library.select", &json!({"ids": [next.0]})).unwrap();
    assert_eq!(settle(&mut s).len(), 1);
    assert_eq!(settings(&s, id), before);
    assert!(settings(&s, next).depth_map.is_none() && settings(&s, next).masks.is_empty());

    // the model fails, or panics
    for estimator in [
        Arc::new(|_: &[[f32; 3]], _: usize, _: usize| Err("broken".to_string())) as Estimator,
        Arc::new(|_: &[[f32; 3]], _: usize, _: usize| -> Result<Vec<f32>, String> { panic!("boom") }) as Estimator,
    ] {
        s.depth_maps.estimator = Some(estimator);
        let kept = settings(&s, next);
        s.execute("mask.add", &json!({"kind": "depthRange"})).unwrap();
        assert_eq!(settle(&mut s).len(), 1);
        assert_eq!(settings(&s, next), kept);
    }
}

/// The model sees the photo as the user turned it; the stored map is in the source's
/// orientation, so it comes out the same however the photo is turned.
#[test]
fn the_stored_map_does_not_depend_on_the_users_orientation() {
    let mut s = Session::with_demo();
    s.depth_maps.estimator = Some(by_brightness());
    let id = s.active().unwrap();
    let map_at = |s: &mut Session, o: Orientation| {
        let mut d = settings(s, id);
        d.orientation = o;
        // (a flip of the crop is not the orientation's: the model's render ignores it)
        d.crop.flip_h = o == Orientation::Rotate90;
        s.set_develop(id, d, "Turn").unwrap();
        s.execute("depth.analyze", &json!({"force": true})).unwrap();
        settings(s, id).depth_map.unwrap().depth().unwrap()
    };
    let difference = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / a.len() as f32;
    let upright = map_at(&mut s, Orientation::Normal);
    let turned = lightcraft_raster::Image { width: GRID_SIDE, height: GRID_SIDE, data: upright.clone() }.oriented(Orientation::Rotate180);
    let asymmetry = difference(&upright, &turned.data);
    assert!(asymmetry > 0.02, "the scene must tell orientations apart: {asymmetry}");
    for exif in 2..=8 {
        let o = Orientation::from_exif(exif);
        let got = difference(&upright, &map_at(&mut s, o));
        assert!(got < asymmetry / 4.0, "{o:?}: {got} against {asymmetry}");
    }
}
