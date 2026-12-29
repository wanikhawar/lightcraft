use lightcraft_film::{find_frame, Format, Method};
use std::sync::{Mutex, atomic::{AtomicUsize, Ordering}};
// usage: bench <pxdir> <out.csv> [method] [margin]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m = Method::from_name(a.get(3).map_or("auto", |s| s)).unwrap();
    let margin: f32 = a.get(4).map_or(0.01, |s| s.parse().unwrap());
    let only: Option<String> = a.get(5).cloned();
    let mut files: Vec<_> = std::fs::read_dir(&a[1]).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "px")).collect();
    files.sort();
    if let Some(o) = &only { files.retain(|p| o.split(',').any(|n| p.file_stem().unwrap().to_str() == Some(n))); }
    let (next, out) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| for _ in 0..4 { s.spawn(|| loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(p) = files.get(i) else { break };
        let b = std::fs::read(p).unwrap();
        let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
        let (w, h) = (u(0), u(4));
        let px: Vec<[f32; 3]> = b[8..].chunks_exact(6).map(|c| [0, 2, 4].map(|k| f32::from(u16::from_le_bytes([c[k], c[k + 1]])) / 65535.0)).collect();
        drop(b);
        let t = std::time::Instant::now();
        let r = find_frame(&px, w, h, None, margin, None::<Format>, m);
        let ms = t.elapsed().as_millis();
        let n = p.file_stem().unwrap().to_str().unwrap().to_string();
        let l = match r {
            Ok(f) => format!("{n},{:.4},{:.4},{:.4},{:.4},{:.2},{},{},{:.2},{ms}", f.rect[0], f.rect[1], f.rect[2], f.rect[3], f.angle, f.method.name(), f.format.map_or("", |f| f.name()), f.confidence.unwrap_or(0.0)),
            Err(e) => format!("{n},,,,,,{e:?},,,{ms}"),
        };
        out.lock().unwrap().push(l);
    }); });
    let mut v = out.into_inner().unwrap(); v.sort();
    std::fs::write(&a[2], v.join("\n") + "\n").unwrap();
}
