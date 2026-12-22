
#[test]
fn measure_fill_6330() {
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
