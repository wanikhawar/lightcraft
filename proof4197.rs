// Scratch-only verification. Original generated pixels from LightCraft's demo scene generator.
use lightcraft_engine::{
    Session,
    export::{ExportFormat, ExportOptions, export_photo},
};
use lightcraft_raw::{
    dcp::{DcpProfile, write_dcp},
    *,
};
use serde_json::json;
use std::fs;

fn add_preview(mut raw: Vec<u8>, jpeg: &[u8]) -> Vec<u8> {
    assert_eq!(&raw[..4], b"II*\0");
    let off = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
    let n = u16::from_le_bytes(raw[off..off + 2].try_into().unwrap()) as usize;
    let end = off + 2 + 12 * n;
    let start = raw.len() as u32;
    raw[end..end + 4].copy_from_slice(&start.to_le_bytes());
    raw.extend(4u16.to_le_bytes());
    for (tag, value) in [(256u16, 1152u32), (257, 768), (513, start + 54), (514, jpeg.len() as u32)] {
        raw.extend(tag.to_le_bytes());
        raw.extend(4u16.to_le_bytes());
        raw.extend(1u32.to_le_bytes());
        raw.extend(value.to_le_bytes());
    }
    raw.extend(0u32.to_le_bytes());
    raw.extend(jpeg);
    assert!(lightcraft_raw::decode(&raw).is_ok());
    assert!(lightcraft_meta::embedded(&raw).xmp.is_some());
    raw
}

fn main() {
    let dir = std::env::current_dir().unwrap().join("proof");
    fs::create_dir_all(&dir).unwrap();
    let model = "LightCraft Test Camera";
    let color = ColorData {
        illuminant: [21, 0],
        color_matrix: [Some(Mat3([[3.2406, -1.5372, -0.4986], [-0.9689, 1.8758, 0.0415], [0.0557, -0.2040, 1.0570]])), None],
        as_shot_neutral: Some([1.0; 3]),
        ..Default::default()
    };
    let profile = DcpProfile { name: "Synthetic RGB".into(), camera_model: model.into(), color: color.clone() };
    let dcp = dir.join("matrix.dcp");
    fs::write(&dcp, write_dcp(&profile).unwrap()).unwrap();
    let mut s = Session::new().with_fs();
    s.open_library(&dir.join("ref-lib"), false).unwrap();
    s.execute("app.gpu", &json!({"enabled":false})).unwrap();
    let p = s.execute("profile.import", &json!({"paths":[dcp]})).unwrap();
    let pid = p["imported"][0]["id"].as_str().unwrap();
    for (name, i, scale) in [("lake", 0, 0.28), ("dunes", 1, 0.28), ("field", 5, 0.28), ("canyon", 7, 0.28), ("coast", 8, 0.25)] {
        let (w, h) = (1152, 768);
        let scene = &lightcraft_scenes::demo_library()[i];
        let img = lightcraft_scenes::render_srgb_linear(scene.kind, scene.seed, w, h);
        let data = img.data.iter().flat_map(|p| p.map(|v| (v * scale * 65535.0).round().clamp(0., 65535.) as u16)).collect();
        let raw = RawImage {
            format: RawFormat::Dng,
            width: w,
            height: h,
            cpp: 3,
            data: RawData::U16(data),
            cfa: None,
            bits: 16,
            black: BlackLevel::uniform(0.0),
            white: vec![65535.0],
            active_area: Rect::new(0, 0, w, h),
            crop: Rect::new(0, 0, w, h),
            orientation: Orientation::Normal,
            color: color.clone(),
            wb_multipliers: None,
            linearized: true,
            pixel_aspect: 1.0,
            opcodes: OpcodeLists::default(),
            metadata: Metadata { model: Some(model.into()), make: Some("LightCraft".into()), ..Default::default() },
            lens_metadata: Default::default(),
        };
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Version="15.0" crs:CameraProfile="Adobe Standard" crs:HasSettings="True" crs:Exposure2012="+1.02" crs:Shadows2012="+66" crs:Highlights2012="-73"/></rdf:RDF></x:xmpmeta>"#;
        let dng = write_dng(&raw, &DngWriteOptions { xmp: Some(xmp.into()), ..Default::default() }).unwrap();
        let file = dir.join(format!("{name}-source.dng"));
        fs::write(&file, &dng).unwrap();
        let r = s.execute("library.import", &json!({"paths":[file]})).unwrap();
        let id = lightcraft_catalog::PhotoId(r["imported"][0].as_u64().unwrap());
        s.execute("library.select", &json!({"ids":[id.0],"active":id.0})).unwrap();
        s.execute("develop.profile", &json!({"id":pid})).unwrap();
        let dev = &s.catalog.photo(id).unwrap().develop;
        println!("{name}: {:?} {:?}", dev.light, dev.process);
        assert_eq!((dev.light.exposure, dev.light.shadows, dev.light.highlights), (1.02, 66., -73.));
        let render = |s: &mut Session, format| export_photo(s, id, &ExportOptions { format, quality: 97, ..Default::default() }, 1).unwrap().bytes;
        let jpeg = render(&mut s, ExportFormat::Jpeg);
        fs::write(dir.join(format!("{name}-reference.png")), render(&mut s, ExportFormat::Png)).unwrap();
        fs::write(dir.join(format!("{name}-preview.jpg")), &jpeg).unwrap();
        fs::write(dir.join(format!("{name}.dng")), add_preview(dng, &jpeg)).unwrap();
        let control = xmp.replace("True", "False").replace("+1.02", "0").replace("+66", "0").replace("-73", "0");
        let clean = write_dng(&raw, &DngWriteOptions { xmp: Some(control), ..Default::default() }).unwrap();
        fs::write(dir.join(format!("{name}-control.dng")), add_preview(clean, &jpeg)).unwrap();
    }
}
