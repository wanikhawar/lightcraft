use lightcraft_develop::{DevelopSettings, Mask, MaskComponent, MaskOp, MaskShape};
use lightcraft_geom::Point;
use lightcraft_pipeline::{Quality, RenderRequest, SourceInfo, StageCache, render_cached};
use lightcraft_raster::Rgb32f;
use std::{sync::Arc, time::Instant};
fn main() {
    let src = Arc::new(Rgb32f::from_fn(2400, 1600, |x, y| [0.1 + x as f32 / 4000., 0.1 + y as f32 / 2400., 0.3]));
    for count in [1, 3] {
        let mut s = DevelopSettings { process: lightcraft_develop::Process::V8.version(), ..Default::default() };
        for i in 0..count {
            let shape = MaskShape::Linear { start: Point::new(0.2 + i as f64 * 0.03, 0.3), end: Point::new(0.8, 0.7) };
            let mut m = Mask {
                id: i + 1,
                visible: true,
                components: vec![MaskComponent { name: None, op: MaskOp::Add, invert: false, shape }],
                ..Default::default()
            };
            m.adjust.exposure = 0.1;
            s.masks.push(m);
        }
        for refine in [0.0, 60.0] {
            for m in &mut s.masks {
                m.refine = refine;
            }
            let cache = StageCache::default();
            let mut times = Vec::new();
            for k in 0..9 {
                let mut req = RenderRequest::fit(1200, 800);
                req.quality = Quality::Draft;
                s.masks[0].adjust.exposure = 0.1 + k as f64 * 0.02;
                let start = Instant::now();
                let r = render_cached(&src, &SourceInfo::default(), &s, &req, &cache);
                let ms = start.elapsed().as_secs_f64() * 1000.;
                std::hint::black_box(&r.image);
                if k > 1 {
                    times.push(ms);
                }
            }
            times.sort_by(f64::total_cmp);
            println!("masks={count} refine={refine} median_ms={:.2} samples={times:.1?}", times[3]);
        }
    }
}
