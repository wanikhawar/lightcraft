from pathlib import Path
p = Path('crates/gpu/src/ctx.rs')
s = p.read_text()
anchor = 'enc.copy_buffer_to_buffer(src.raw(), 0, &staging.0, 0, size);'
assert s.count(anchor)==1
p.write_text(s.replace(anchor,'crate::READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed); crate::BYTES.fetch_add(size, std::sync::atomic::Ordering::Relaxed); '+anchor))
with open('crates/gpu/src/lib.rs','a') as f:
    f.write("""
static READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn read_stats()->(u64,u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (READS.swap(0,Relaxed), BYTES.swap(0,Relaxed))
}
""")
p=Path('crates/engine/Cargo.toml')
p.write_text(p.read_text().replace('[dev-dependencies]','[dev-dependencies]\npollster = { workspace = true }'))
p=Path('Cargo.lock')
s=p.read_text()
i=s.index('dependencies = [',s.index('name = "lightcraft-engine"'))
j=s.index(']',i)
p.write_text(s[:i]+s[i:j].replace('dependencies = [','dependencies = [\n "pollster 1.0.1",')+s[j:])
s=Path('crates/engine/examples/render_bench.rs').read_text()
clock=s[s.index('#[allow(unsafe_code)]'):s.index('/// Minimum wall-clock')]
Path('crates/engine/examples/probe6333.rs').write_text(Path('probe.rs').read_text().replace('// CPU_CLOCK',clock))
