use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::{FinishParams, luminance_2020, luminance_tone};

const PLANES: [&str; 3] = ["pre-tone-y.f32le", "curve-y.f32le", "post-tone-y.f32le"];

pub(super) struct ToneTap {
    directory: PathBuf,
    files: Mutex<[File; 3]>,
    width: usize,
    height: usize,
    path: &'static str,
    written: AtomicUsize,
    failed: AtomicBool,
}

pub(super) struct ToneRow([Vec<u8>; 3]);

impl ToneTap {
    pub(super) fn open(fp: &FinishParams, width: usize, height: usize, path: &'static str) -> Option<Self> {
        let directory = PathBuf::from(std::env::var_os("LIGHTCRAFT_TONE_TAP")?);
        if fp.peak != 1.0 || fp.proraw.is_some() || fp.rgb_tone || fp.sharpen != 0.0 {
            eprintln!("[tone tap] expected an SDR luminance curve and zero sharpening");
            return None;
        }
        let file = |name| OpenOptions::new().write(true).create_new(true).open(directory.join(name));
        let files = (|| -> io::Result<[File; 3]> { Ok([file(PLANES[0])?, file(PLANES[1])?, file(PLANES[2])?]) })();
        match files {
            Ok(files) => {
                Some(Self { directory, files: Mutex::new(files), width, height, path, written: AtomicUsize::new(0), failed: AtomicBool::new(false) })
            }
            Err(error) => {
                eprintln!("[tone tap] cannot open planes: {error}");
                None
            }
        }
    }

    pub(super) fn row(&self) -> ToneRow {
        ToneRow(std::array::from_fn(|_| Vec::with_capacity(self.width * 4)))
    }

    pub(super) fn write_row(&self, y: usize, row: ToneRow) {
        let write = || -> io::Result<()> {
            let mut files = self.files.lock().map_err(|_| io::Error::other("tone plane writer poisoned"))?;
            for (file, plane) in files.iter_mut().zip(row.0) {
                if plane.len() != self.width * 4 {
                    return Err(io::Error::other("incomplete tone plane row"));
                }
                file.seek(SeekFrom::Start((y * self.width * 4) as u64))?;
                file.write_all(&plane)?;
            }
            Ok(())
        };
        match write() {
            Ok(()) => {
                self.written.fetch_add(1, Ordering::Relaxed);
            }
            Err(error) => {
                if !self.failed.swap(true, Ordering::Relaxed) {
                    eprintln!("[tone tap] cannot write plane row: {error}");
                }
            }
        }
    }

    pub(super) fn finish(&self, fp: &FinishParams) {
        if self.failed.load(Ordering::Relaxed) || self.written.load(Ordering::Relaxed) != self.height {
            return;
        }
        let frame = serde_json::json!({
            "width": self.width,
            "height": self.height,
            "output_view": fp.view,
            "row_order": "top to bottom, left to right, oriented export coordinates",
            "format": "IEEE 754 binary32 little-endian, one channel per file, no header",
            "pipeline_path": self.path,
            "exposure_ev": fp.ev,
            "global_sharpening_delta_scale": fp.sharpen,
            "planes": {
                "pre-tone-y.f32le": "working Rec.2020 linear Y immediately before the luminance-tone operator",
                "curve-y.f32le": "the same fitted ToneMap::apply evaluated at pre-tone Y, with the SDR near-black guard",
                "post-tone-y.f32le": "working Rec.2020 linear Y of the RGB returned by the luminance-tone operator, before the downstream colour and encoding stages"
            }
        });
        let write = || -> io::Result<()> {
            let mut file = OpenOptions::new().write(true).create_new(true).open(self.directory.join("frame.json"))?;
            writeln!(file, "{frame:#}")
        };
        if let Err(error) = write() {
            eprintln!("[tone tap] cannot write frame receipt: {error}");
        }
    }
}

pub(super) fn tone(fp: &FinishParams, input: [f32; 3], neutral: bool, row: &mut Option<ToneRow>) -> [f32; 3] {
    let output = luminance_tone(fp, input, neutral);
    if let Some(row) = row {
        let y = luminance_2020(input);
        let curve = if y > 1e-9 { fp.tone.apply(y) } else { 0.0 };
        for (plane, value) in row.0.iter_mut().zip([y, curve, luminance_2020(output)]) {
            plane.extend(value.to_le_bytes());
        }
    }
    output
}
