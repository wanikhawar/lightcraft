//! The Depth Anything V2 Small dialog, built from the same parts as the SAM 3 one ([`super::sam_model`]).

use lightcraft_engine::depth::{DepthMaps, LICENSE_NAME, LICENSE_URL, MODEL_BYTES};

use super::sam_model::{model_download, sam_link};
use super::{LightcraftApp, Tokens};

/// The model installation guide.
const DEPTH_HELP: &str = "https://github.com/storytold/lightcraft/blob/main/docs/ai-masks.md#depth";

/// No depth model, no download running and nowhere to download it from.
pub(super) fn depth_by_hand(depth: &DepthMaps) -> bool {
    !depth.installed() && !depth.download_status().running && depth.mirrors().is_empty()
}

/// What the model is, its size and licence, and the download's progress.
pub(super) fn depth_model_body(app: &mut LightcraftApp, ui: &mut egui::Ui, error: Option<&str>) {
    let t = Tokens::get(ui.ctx());
    let depth = &app.session.depth_maps;
    let d = depth.download_status();
    if depth.installed() {
        ui.label(crate::i18n::tr("The depth model is installed: Depth Range masks are ready."));
        return;
    }
    ui.label(crate::i18n::tr(
        "Depth Range masks use Depth Anything V2 Small, a model that estimates how near or far each part of a photo is. It isn't part of LightCraft, and everything else works without it.",
    ));
    let dir = depth.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default();
    let mb = |b: u64| b / 1_000_000;
    ui.label(format!("{} {} MB, {} {dir}", crate::i18n::tr("A one-time download of about"), mb(MODEL_BYTES), crate::i18n::tr("saved in")));
    ui.label(egui::RichText::new(format!("{} {LICENSE_NAME}", crate::i18n::tr("Licence:"))).color(t.text_label));
    let by_hand = depth.mirrors().is_empty();
    if sam_link(ui, "link:depthLicense", "Open the model page", LICENSE_URL)
        && let Err(e) = crate::links::open(app, LICENSE_URL)
    {
        app.toast(ui.ctx(), e);
    }
    if d.running {
        ui.add_space(craft::ui::runtime::env::Env::of(ui).tokens.space.gap.row);
        let text = format!("{} / {} MB · {}", mb(d.done), mb(d.total), d.file);
        if model_download(ui, &d, text, "progress:depthDownload", "button:depthCancel") {
            app.session.depth_maps.cancel_download();
        }
        return;
    }
    let failed = error.map(str::to_string).or(d.error);
    // nothing to download from, or a download that didn't work: how to install it by hand
    if by_hand || failed.is_some() {
        ui.label(
            egui::RichText::new(crate::i18n::tr(
                "To install the model by hand, put model.safetensors from the model page in the folder above: Depth Range works as soon as it is there.",
            ))
            .color(t.text_dim),
        );
        if sam_link(ui, "link:depthHelp", "How to install the model", DEPTH_HELP)
            && let Err(e) = crate::links::open(app, DEPTH_HELP)
        {
            app.toast(ui.ctx(), e);
        }
    }
    if let Some(e) = failed {
        let shown = ui.label(egui::RichText::new(format!("{} {e}", crate::i18n::tr("The download didn't work:"))).color(t.error));
        if !super::sam_model::measuring(ui) {
            crate::widgets::announce_live(&shown);
        }
    }
}
