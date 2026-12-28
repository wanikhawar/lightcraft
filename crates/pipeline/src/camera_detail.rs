//! Process V48 limits the low-contrast detail a fitted RAW tone curve would amplify.

use lightcraft_develop::{DevelopSettings, Process};

use crate::SourceInfo;
use crate::tone::{CameraTone, GREY};

/// Table coordinates are log2 stops relative to middle grey, as are the finish planes.
pub const MIN_EV: f32 = -10.0;
pub const SAMPLES_PER_EV: f32 = 32.0;
const N: usize = 14 * 32 + 1;
const BLACK: f64 = 0.002;

pub type Weights = [f32; N];

struct LogCurve {
    input: [f64; 32],
    output: [f64; 32],
}

impl LogCurve {
    fn new(curve: &CameraTone) -> Self {
        let knots = curve.knots();
        Self { input: knots.map(|k| f64::from(k[0]).ln()), output: knots.map(|k| (f64::from(k[1]) + BLACK).ln()) }
    }

    fn at(&self, x: f64) -> f64 {
        let i = self.input.partition_point(|&k| k < x);
        match i {
            0 => self.output[0] + (x - self.input[0]),
            32 => self.output[31] + 0.3 * (x - self.input[31]),
            _ => {
                let f = (x - self.input[i - 1]) / (self.input[i] - self.input[i - 1]);
                self.output[i - 1] + f * (self.output[i] - self.output[i - 1])
            }
        }
    }

    fn slope(&self, x: f64, radius: f64) -> f64 {
        (self.at(x + radius) - self.at(x - radius)) / (2.0 * radius)
    }
}

fn weight(final_curve: &LogCurve, before: Option<&LogCurve>, ev: f64) -> f32 {
    let x = f64::from(GREY).ln() + ev * std::f64::consts::LN_2;
    let reference = final_curve.slope(x, std::f64::consts::LN_2).max(1.0);
    let local = final_curve.slope(x, 0.12).max(0.05);
    let guard = before.map_or(1.0, |original| {
        // The same slope on an unchanged, flat portion of the curve preserves its detail.
        original.slope(x, 0.06).max(0.05) / final_curve.slope(x, 0.06).max(0.05)
    });
    (reference / local).min(guard).clamp(0.4, 1.0) as f32
}

pub(crate) fn weights(settings: &DevelopSettings, info: &SourceInfo) -> Option<Weights> {
    if settings.process.process() < Process::V48
        || !info.raw
        || info.camera_tone_rgb
        || crate::proraw::active(settings, info).is_some()
        || crate::looks::is_look_profile(&settings.profile.id)
        || crate::default_tone::for_source(settings, info).is_some()
    {
        return None;
    }
    let tone = info.camera_tone.as_ref()?;
    let original = info.tone_before_wider_repair.as_ref()?;
    let final_curve = LogCurve::new(tone);
    let before = (original.knots() != tone.knots()).then(|| LogCurve::new(original));
    let table = std::array::from_fn(|i| weight(&final_curve, before.as_ref(), f64::from(MIN_EV + i as f32 / SAMPLES_PER_EV)));
    if !table.iter().any(|&r| r < 1.0) {
        return None;
    }
    if crate::profiling() {
        let bins = table.iter().filter(|&&r| r < 1.0).count();
        let min = table.iter().copied().fold(1.0f32, f32::min);
        eprintln!("[profile] camera slope detail: {bins}/{N} active weight bins, minimum {min:.3}, wider repair guard {}", before.is_some());
    }
    Some(table)
}

/// Log-luminance delta after global sharpening, before the camera tone and any output operations.
pub(crate) fn delta(table: &Weights, blurred_ev: f32, detail: f32) -> f32 {
    let x = ((blurred_ev - MIN_EV) * SAMPLES_PER_EV).clamp(0.0, (N - 1) as f32);
    let i = (x as usize).min(N - 2);
    let strength = 1.0 - (table[i] + (table[i + 1] - table[i]) * (x - i as f32));
    -strength * detail * (1.0 - crate::finish::smooth(0.1, 0.5, detail.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lightcraft_raster::Rgb32f;

    fn tone(steep: bool) -> CameraTone {
        let mut v = 0.012f64.ln();
        CameraTone::new(std::array::from_fn(|i| {
            let x = 0.004 * 1.15f32.powi(i as i32);
            if i > 0 {
                v += 1.15f64.ln() * if steep && (15..=17).contains(&i) { 2.6 } else { 0.9 };
            }
            [x, (v.exp() - BLACK) as f32]
        }))
        .unwrap()
    }

    #[test]
    fn guard_limits_detail_where_the_wider_repair_added_slope() {
        let final_curve = tone(true);
        let before = tone(false);
        let g = f64::from((final_curve.knots()[16][0] / GREY).log2());
        let curve = LogCurve::new(&final_curve);
        assert!(weight(&curve, Some(&LogCurve::new(&before)), g) < weight(&curve, None, g));
        let constant = LogCurve::new(&before);
        assert!((-320..=128).all(|i| weight(&constant, None, f64::from(i) / 32.0) == 1.0));
    }

    #[test]
    fn detail_limiter_keeps_flat_fields_and_strong_edges() {
        let weights = [0.6; N];
        assert_eq!(delta(&weights, 0.0, 0.0), 0.0);
        assert_eq!(delta(&weights, 0.0, 1.0), 0.0);
        let damped = delta(&weights, 0.0, 0.05);
        assert!(damped < 0.0 && damped > -0.05);
        assert_eq!(delta(&weights, 0.0, -0.05), -damped);
    }

    #[test]
    fn raw_detail_is_limited_only_in_the_new_process() {
        let curve = tone(true);
        let before = tone(false);
        let center = curve.knots()[16][0];
        let mut src = Rgb32f::new(640, 48);
        for (i, pixel) in src.data.iter_mut().enumerate() {
            let ev: f32 = if i % 8 < 4 { 0.04 } else { -0.04 };
            *pixel = [center * ev.exp2(); 3];
        }
        let info = SourceInfo { raw: true, camera_tone: Some(curve), tone_before_wider_repair: Some(before), ..Default::default() };
        let req = crate::RenderRequest::fit(src.width, src.height);
        let previous = DevelopSettings { process: Process::V37.version(), ..DevelopSettings::default() };
        let current = DevelopSettings { process: Process::V48.version(), ..previous.clone() };
        let without = SourceInfo { tone_before_wider_repair: None, ..info.clone() };
        let render = |s, i| crate::render(&src, i, s, &req).image;
        let old = render(&previous, &info);
        assert_eq!(old.data, render(&previous, &without).data);
        assert_eq!(old.data, render(&current, &without).data);
        let new = render(&current, &info);
        let variation = |image: &lightcraft_raster::Rgba8| {
            image.data[24 * 640 + 112..24 * 640 + 528].windows(2).map(|w| usize::from(w[0][0].abs_diff(w[1][0]))).sum::<usize>()
        };
        assert!(variation(&new) < variation(&old), "the steep band must amplify the ripple less");
    }
}
