#[cfg(test)]
#[test]
fn measure_brush_6334() {
    use lightcraft_develop::{
        BrushStroke, LocalAdjustments, Mask, MaskComponent, MaskOp, MaskShape, Process,
    };
    use lightcraft_geom::Point;
    let gpu = crate::device().expect("require Vulkan adapter");
    let _scope = crate::ctx::RenderScope::new(gpu);
    eprintln!("adapter {:?}", crate::adapter_name());
    let (w, h) = (640, 480);
    let src = Rgb32f::filled(w, h, [0.3, 0.4, 0.5]);
    let mut cx = Cx::new(gpu);
    let lin = gpu.upload(rgb_words(&src));
    let req = RenderRequest::fit(640, 480);
    let cpu = || {
        std::fs::read_to_string("/proc/thread-self/schedstat")
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    for mode in ["plain", "constant", "varying"] {
        let mut plans = Vec::new();
        for i in 2..=17 {
            let points = (0..i)
                .map(|j| Point::new(0.1 + j as f64 * 0.045, 0.45 + 0.03 * (j as f64).sin()))
                .collect();
            let pressure = match mode {
                "plain" => vec![],
                "constant" => vec![0.75; i],
                _ => (0..i).map(|j| 0.2 + 0.05 * j as f32).collect(),
            };
            let stroke = BrushStroke {
                points,
                pressure,
                size: 0.045,
                feather: 70.,
                flow: 60.,
                ..Default::default()
            };
            let mask = Mask {
                components: vec![MaskComponent {
                    name: None,
                    op: MaskOp::Add,
                    invert: false,
                    shape: MaskShape::Brush {
                        strokes: vec![stroke],
                    },
                }],
                adjust: LocalAdjustments {
                    exposure: 1.,
                    ..Default::default()
                },
                ..Default::default()
            };
            plans.push(DevelopSettings {
                process: Process::V16.version(),
                masks: vec![mask],
                ..Default::default()
            });
        }
        let plans: Vec<_> = plans
            .iter()
            .map(|s| lightcraft_pipeline::plan(&src, &SourceInfo::default(), s, &req))
            .collect();
        let prep = prepare(&mut cx, &lin, &plans[0], &req, &mut Planes::default());
        cx.sync();
        for rep in 0..6 {
            let mut reads = 0;
            let start = std::time::Instant::now();
            let c = cpu();
            for plan in &plans {
                let mut host = Host::default();
                let alpha = masks(&mut cx, &lin, &prep, plan, &mut host)
                    .0
                    .expect("active mask");
                cx.sync();
                reads += usize::from(host.lin.is_some()) + usize::from(host.log_l.is_some());
                drop(alpha);
            }
            let micros = (cpu() - c) / 16000;
            let elapsed = start.elapsed().as_micros() / 16;
            if rep > 0 {
                eprintln!(
                    "BRUSH {mode} caller_us={micros} elapsed_us={elapsed} reads_per_mask={}",
                    reads / 16
                );
            }
        }
    }
}
