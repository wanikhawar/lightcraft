use std::{sync::Arc, time::Instant};
use lightcraft_develop::{DevelopSettings, Mask, MaskComponent, MaskOp, MaskShape};
use lightcraft_pipeline::{Quality, RenderRequest, SourceInfo, StageCache, masks::{MatteKind, Mattes}};
use lightcraft_raster::{Image, Rgb32f};

fn main() {
    let (w, h) = (1200, 800);
    let src = Arc::new(Rgb32f::from_fn(w, h, |x,y| [x as f32/w as f32, y as f32/h as f32, 0.3]));
    let mut mattes = Mattes::default();
    mattes.push(MatteKind::Sky, Image::from_fn(w/2, h/2, |x,y| if x+y < 480 {255} else {0}));
    let info = SourceInfo { mattes: Some(Arc::new(mattes)), ..Default::default() };
    let req = RenderRequest { quality: Quality::Draft, ..RenderRequest::fit(w,h) };
    let mut s = DevelopSettings::default();
    s.masks.push(Mask { id: 1, components: vec![MaskComponent { name: None, op: MaskOp::Add, invert: false, shape: MaskShape::Sky }], ..Default::default() });
    println!("Adapter {:?}", lightcraft_gpu::adapter_name());
    let cache = StageCache::default();
    let mut ms = Vec::new();
    for i in 0..25 {
        s.masks[0].adjust.exposure = 0.1 + i as f64 * 0.02;
        let t = Instant::now();
        assert!(lightcraft_gpu::render(&src, &info, &s, &req, Some(&cache)).is_some());
        if i >= 4 { ms.push(t.elapsed().as_secs_f64()*1000.0); }
    }
    ms.sort_by(f64::total_cmp);
    println!("1200x800 warm local exposure drag, 21 frames, median {} ms, min {}, max {}",ms[10],ms[0],ms[20]);
}
