//! `cargo run --release -p lightcraft-raw --example sony_wb -- FILE.ARW [FILE.ARW ...]`

use craft_tiff::{Tiff, tags as t};
use lightcraft_color::cct::xy_to_temp_tint;
use lightcraft_raw::{ColorData, spectral};
use std::{path::Path, process::ExitCode};

fn residual_gains(bytes: &[u8]) -> Option<[f64; 3]> {
    let tiff = Tiff::parse(bytes).ok()?;
    // Select the same image IFD as the ARW converter.
    let raw = tiff
        .all_ifds()
        .into_iter()
        .filter(|i| i.u16(t::PHOTOMETRIC) == Some(t::photometric::CFA) || i.contains(0x7010))
        .max_by_key(|i| i.u64(t::IMAGE_WIDTH).unwrap_or(0).saturating_mul(i.u64(t::IMAGE_LENGTH).unwrap_or(0)))?;
    let gains = raw.f64s(0x7039)?;
    let &[r, g, b] = gains.as_slice() else { return None };
    [r, g, b].into_iter().all(|v| v.is_finite() && v > 0.0).then(|| [r / g, 1.0, b / g])
}

fn inspect(path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let decoder = craft_raw::probe_info(&bytes).map_err(|e| format!("craft_raw: {e}"))?;
    let lc = lightcraft_raw::probe_info(&bytes).map_err(|e| format!("lightcraft_raw: {e}"))?;
    let model = lc.metadata.model.as_deref().or(decoder.camera.model.as_deref()).unwrap_or_default();
    let make = lc.metadata.make.as_deref().or(decoder.camera.make.as_deref());

    println!("{} model={model:?} cpp={}", path.display(), lc.cpp);
    println!("  craft_raw balanced_with={:?} wb_multipliers={:?}", decoder.color.balanced_with, decoder.wb_multipliers);
    println!(
        "  LightCraft balanced_with={:?} wb_multipliers={:?} analog_balance={:?}",
        lc.color.balanced_with, lc.wb_multipliers, lc.color.analog_balance
    );
    let camera = spectral::find(make, model);
    println!("  spectral row={:?}", camera.map(|c| (c.make, c.model)));

    let show = |label: &str, color: &ColorData, gains| {
        let wb = camera
            .and_then(|c| spectral::as_shot_white_through(c, color, gains))
            .map(xy_to_temp_tint)
            .map_or_else(|| "unavailable".to_owned(), |(kelvin, tint)| format!("{kelvin:.0} K, tint {tint:+.0}"));
        println!("  {label}: gains={gains:?} -> {wb}");
    };

    let full = decoder.color.balanced_with.or(if decoder.cpp == 1 { decoder.wb_multipliers } else { None });
    let residual = residual_gains(&bytes);
    let bare = ColorData::default();
    show("actual converted", &lc.color, lc.color.balanced_with.or(lc.wb_multipliers));
    show("unit", &bare, Some([1.0; 3]));
    show("full decoder", &bare, full);
    show("0x7039 alone", &bare, residual.map(|gains| gains.map(|v| v as f32)));

    if let (Some(full), Some(residual)) = (full, residual) {
        let [r, g, b] = full.map(f64::from);
        let full = [r / g, 1.0, b / g];
        let analog = std::array::from_fn(|i| full[i] / residual[i]);
        let combined: [f64; 3] = std::array::from_fn(|i| residual[i] * analog[i]);
        println!("  counterfactual analog_balance={analog:?}; residual * analog_balance={combined:?}");
        let color = ColorData { analog_balance: Some(analog), ..ColorData::default() };
        show("counterfactual split", &color, Some(residual.map(|v| v as f32)));
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut paths = std::env::args_os().skip(1).peekable();
    if paths.peek().is_none() {
        eprintln!("usage: sony_wb FILE.ARW [FILE.ARW ...]");
        return ExitCode::FAILURE;
    }

    let mut status = ExitCode::SUCCESS;
    for path in paths {
        let path = Path::new(&path);
        if let Err(e) = inspect(path) {
            eprintln!("{}: {e}", path.display());
            status = ExitCode::FAILURE;
        }
    }
    status
}
