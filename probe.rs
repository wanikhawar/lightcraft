use lightcraft_codecs::{NamedSpace, icc};
use lightcraft_engine::{Session, display::Display, media::SourceRef};
use lightcraft_gpu::wgpu;
use lightcraft_pipeline::StageCache;
use std::{sync::Arc, time::Instant};
/// A device made the way eframe makes the window's (adapter limits, the window's backends).
fn window_device() -> Option<(wgpu::Device, wgpu::Queue, wgpu::AdapterInfo)> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = lightcraft_gpu::backend::window_backends();
    desc.backend_options = lightcraft_gpu::backend::backend_options();
    let instance = wgpu::Instance::new(desc);
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("test window"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some((device, queue, info))
}
// CPU_CLOCK
fn main() {
    let (device, queue, info) = window_device().expect("GPU");
    println!("{}", info.name);
    lightcraft_gpu::adopt_window_device(device.clone(), queue.clone(), info).unwrap();
    let mut session = Session::with_demo();
    let id = session.visible_cloned()[0];
    let mut job = session
        .loupe_job(id, 1600, 1100, true)
        .unwrap()
        .draft()
        .with_stages(Arc::new(StageCache::default()));
    job.source = SourceRef::Loaded(Box::new(job.source.load_source().unwrap()));
    let mut times = [vec![], vec![]];
    for space in [
        NamedSpace::DisplayP3,
        NamedSpace::AdobeRgb,
        NamedSpace::DisplayP3,
        NamedSpace::AdobeRgb,
    ] {
        let d = Arc::new(Display::from_bytes("probe", &icc::write_named(space)).unwrap());
        job = job.with_display(Some(d.clone()));

        for i in 0..(if space == NamedSpace::AdobeRgb { 14 } else { 1 }) {
            Arc::make_mut(&mut job.settings).light.exposure = 0.24 + i as f64 * 0.03;
            let mut expected: Option<(Vec<[u8; 4]>, lightcraft_raster::Histogram)> = None;
            for direct in [i % 2 == 1, i % 2 == 0] {
                job.on_screen = direct;
                lightcraft_gpu::read_stats();
                let start = Instant::now();
                let cpu = cpu_ms();
                let r = job.clone().run();
                let ms = start.elapsed().as_secs_f64() * 1000.;
                let cpu = cpu_ms() - cpu;
                let (reads, bytes) = lightcraft_gpu::read_stats();
                assert_eq!(r.display, Some(d.id()));
                assert!(r.gpu_fallback.is_none());
                let image = r.rendered.unwrap();
                assert_eq!(r.frame.is_some(), direct);
                if i >= 4 {
                    times[direct as usize].push((ms, cpu, reads, bytes));
                }
                if i == 0 {
                    let pixels = if let Some(f) = r.frame {
                        assert!(image.image.data.is_empty());
                        lightcraft_gpu::read_texture(&device, &queue, &f.texture, f.width, f.height)
                            .unwrap()
                    } else {
                        image.image
                    };
                    if let Some((ref data, ref hist)) = expected {
                        assert!(data == &pixels.data);
                        assert_eq!(hist.total, image.histogram.total);
                        for (x, y) in [
                            (&hist.r, &image.histogram.r),
                            (&hist.g, &image.histogram.g),
                            (&hist.b, &image.histogram.b),
                            (&hist.luma, &image.histogram.luma),
                        ] {
                            let moved: u32 = x.iter().zip(y).map(|(a, b)| a.abs_diff(*b)).sum();
                            print!("{:.4}% ", 50. * moved as f64 / hist.total as f64);
                        }
                        println!(
                            "{space:?} {}x{} corrected pixels identical, histogram exact: {}",
                            pixels.width,
                            pixels.height,
                            hist == &image.histogram
                        );
                    } else {
                        expected = Some((pixels.data, image.histogram));
                    }
                }
            }
        }
    }
    for samples in &mut times {
        samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        let wall = samples[samples.len() / 2].0;
        samples.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (_, cpu, count, bytes) = samples[samples.len() / 2];
        println!(
            "n={} median {wall:.3} ms, CPU {cpu:.3} ms, {count} reads {bytes} bytes, range {:?}",
            samples.len(),
            samples
                .iter()
                .map(|s| s.3)
                .min()
                .zip(samples.iter().map(|s| s.3).max())
        );
    }
}
