"""Install CPU and codec timers only in the isolated profiling build."""
from pathlib import Path
import sys

root = Path(sys.argv[1])
def edit(name, changes):
    path = root / name
    src = path.read_text()
    for before, after in changes:
        assert src.count(before) == 1, (name, before)
        src = src.replace(before, after)
    path.write_text(src)

def timer(name, var="clock"):
    return f'eprintln!("LCSTAGE {name} {{}}", {var}.elapsed().as_nanos());'

edit("crates/pipeline/src/lib.rs", [
    ('let mut t = profiling().then(std::time::Instant::now);', 'let mut t = Some(std::time::Instant::now());'),
    ('eprintln!("  {what}: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);', timer("cpu_{what}", "t")),
    ('let prep = prepare_cpu(&src, info, &plan, req, cache, &mut t);', '''lap("plan", &mut t);
    let prep = prepare_cpu(&src, info, &plan, req, cache, &mut t);'''),
    ('let deep = finish::finish_deep(&prep, &plan, info, req);', '''let deep = finish::finish_deep(&prep, &plan, info, req);
        lap("finish", &mut t);'''),
    ('let image = deep.to_rgba8();', '''lap("crop", &mut t);
        let image = deep.to_rgba8();
        lap("preview", &mut t);'''),
    ('lap("finish (deep)", &mut t);', 'lap("histogram", &mut t);'),
])
edit("crates/engine/src/export/encoding.rs", [
    ('let img = finish_deep(img, o);', 'let clock = std::time::Instant::now();\n    let img = finish_deep(img, o);\n    '+timer('output_finish')),
])
edit("crates/codecs/src/encode.rs", [
    ('compression: TiffCompression, meta: &EncodeMeta) -> Result<Vec<u8>> {', 'compression: TiffCompression, meta: &EncodeMeta) -> Result<Vec<u8>> {\n    let clock = std::time::Instant::now();'),
    ('craft_image_codecs::encode(&ic_img, craft_image_codecs::Format::Tiff, &ic_opts).map_err(|e| Error::Encode(e.to_string()))',
     timer("tiff_prepare") + '''
    let clock = std::time::Instant::now();
    let output = craft_image_codecs::encode(&ic_img, craft_image_codecs::Format::Tiff, &ic_opts).map_err(|e| Error::Encode(e.to_string()));
    ''' + timer("tiff_codec") + '''
    output'''),
])

edit("crates/engine/src/media/render.rs", [
    ('let source = match closing() {', 'let clock = std::time::Instant::now();\n        let source = match closing() {'),
    ('match source {\n            Ok(source) => {', timer('source_load') + '\n        match source {\n            Ok(source) => {'),
])
