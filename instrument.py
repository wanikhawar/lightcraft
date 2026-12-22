"""Trace export jobs and encoder overlap in the disposable hardware benchmark."""
import sys
from pathlib import Path
root=Path(sys.argv[1])
def patch(path,anchor,after):
    f=root/('crates/'+path)
    s=f.read_text()
    assert s.count(anchor)==1, (f,anchor)
    f.write_text(s.replace(anchor,after))
methods="""
    pub fn bench6331_take_stats() -> (u64, u64, usize) {
        use std::sync::atomic::Ordering::Relaxed;
        (JOB.swap(0,Relaxed), ENCODE.swap(0,Relaxed), RENDERS.swap(0,Relaxed))
    }
    pub(crate) fn bench6331_record_gpu_render() {
        RENDERS.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
    }
    pub(crate) fn bench6331_time<T>(render:bool,run: impl FnOnce()->T)->T {
        let epoch=EPOCH.get_or_init(std::time::Instant::now);
        let start=epoch.elapsed().as_nanos() as u64;
        let result=run();
        let end=epoch.elapsed().as_nanos() as u64;
        let (name,sum)=if render {("job",&JOB)} else {("encode",&ENCODE)};
        sum.fetch_add(end-start,std::sync::atomic::Ordering::Relaxed);
        eprintln!("LCTIME {name} {start} {end}");
        result
    }
"""
patch('engine/src/export/prepare.rs','impl PreparedExport {',"""
static JOB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ENCODE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RENDERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
impl PreparedExport {"""+methods)
patch('engine/src/media/render.rs','        self.run_checked(false)\n','        crate::export::PreparedExport::bench6331_time(true, || self.run_checked(false))\n')
anchor='match lightcraft_gpu::try_render(src, info, s, req, stages) {\n            Ok(r) => return (r, None),'
patch('engine/src/media/render.rs',anchor,anchor.replace('return (r, None),','{crate::export::PreparedExport::bench6331_record_gpu_render(); return (r,None);},'))
anchor='pub fn encode_deep(img: &DeepImage, o: &ExportOptions, meta: Option<&Metadata>) -> Result<Vec<u8>, String> {'
patch('engine/src/export/encoding.rs',anchor,anchor+"""
    super::PreparedExport::bench6331_time(false, || encode_measured(img,o,meta))
}
fn encode_measured(img: &DeepImage, o: &ExportOptions, meta: Option<&Metadata>) -> Result<Vec<u8>, String> {""")
patch('gpu/src/lib.rs','/// Device memory held by the renderer\'s buffers (zero without a device).',"""pub fn bench6331_take_peak() -> u64 { ctx::take_peak().0 }
/// Device memory held by the renderer's buffers (zero without a device).""")
patch('gpu/src/ctx.rs','let slice = staging.0.slice(..size);','eprintln!("LCREAD {size}"); let slice = staging.0.slice(..size);')
anchor='pub fn to_rgba8(&self) -> lightcraft_raster::Rgba8 {'
patch('pipeline/src/output.rs',anchor,anchor+' eprintln!("LCPREVIEW");')
(root/'crates/engine/examples/tiff6331.rs').write_bytes(Path(__file__).with_name('bench.rs').read_bytes())
