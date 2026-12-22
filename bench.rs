use std::sync::Arc;
use lightcraft_develop::{DevelopSettings, Spot};
use lightcraft_geom::Point;
use lightcraft_pipeline::{render, RenderRequest, SourceInfo};
use lightcraft_raster::{Rgb32f, Rgba8};
const MAX_LSB: u8 = 3;
const MEAN_LSB: f64 = 0.5;
fn scene(i: usize, w: usize, h: usize) -> Arc<Rgb32f> {
    Arc::new(lightcraft_scenes::demo_library()[i].render(w, h))
}

/// (mean |Δ|, max |Δ|, share of channels with |Δ| > 1).
fn diff(a: &Rgba8, b: &Rgba8) -> (f64, u8, f64) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let (mut sum, mut max, mut over) = (0u64, 0u8, 0u64);
    for (p, q) in a.data.iter().zip(&b.data) {
        for c in 0..3 {
            let d = p[c].abs_diff(q[c]);
            sum += d as u64;
            max = max.max(d);
            over += (d > 1) as u64;
        }
    }
    let n = (a.data.len() * 3) as f64;
    (sum as f64 / n, max, over as f64 / n)
}
fn typical(s: &mut DevelopSettings) {
    s.light.exposure = 0.3;
    s.light.highlights = -40.0;
    s.light.shadows = 30.0;
    s.effects.clarity = 15.0;
    s.effects.texture = 10.0;
    s.effects.dehaze = 10.0;
    s.detail.nr_luminance = 30.0;
    s.detail.nr_color = 25.0;
    s.detail.sharpen_amount = 40.0;
}

fn main() {
    use std::time::Instant;
    fn ticks() -> u64 {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        stat.rsplit_once(") ").unwrap().1.split_whitespace().skip(11).take(2).map(|n| n.parse::<u64>().unwrap()).sum()
    }
    eprintln!("Adapter {}", lightcraft_gpu::adapter_name().expect("Vulkan adapter"));
    let (w, h) = (3072, 2048);
    let src = scene(3, w, h);
    let info = SourceInfo { raw: true, ..Default::default() };
    let mut s = DevelopSettings::default();
    typical(&mut s);
    s.spots = vec![Spot { mode: lightcraft_develop::SpotMode::Fill, points: vec![Point::new(0.5, 0.5), Point::new(0.505, 0.5)], size: 0.004, ..Default::default() }];
    let req = RenderRequest::fit(w,h);
    for i in 0..3 {
        let tick = ticks();
        let start = Instant::now();
        let cpu = render(&src,&info,&s,&req).image;
        eprintln!("CPU fallback {i} {:?} {} ticks", start.elapsed(), ticks()-tick);
        let tick = ticks();
        let start = Instant::now();
        let gpu = lightcraft_gpu::render(&src,&info,&s,&req,None).expect("GPU").image;
        eprintln!("GPU {i} {:?} {} ticks", start.elapsed(), ticks()-tick);
        let (mean,max,over) = diff(&cpu,&gpu);
        eprintln!("mean {mean} max {max} over {over}");
        assert!(mean < MEAN_LSB && max <= MAX_LSB);
    }
}
