//! RSOverlay's design, shared by the RS family: tokens, Inter, Tabler
//! icons, cards, page titles.

#![allow(dead_code)]

use egui::{Color32, RichText};

// ── Tokens (RSOverlay's theme.rs) ─────────────────────────────────────

/// AMOLED-true black.
pub const BG_ROOT: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
/// Cards, sidebar, panels.
pub const BG_CARD: Color32 = Color32::from_rgb(0x12, 0x12, 0x14);
/// Controls on a card.
pub const BG_RAISED: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x1F);
pub const BG_HOVER: Color32 = Color32::from_rgb(0x27, 0x27, 0x2B);
pub const BG_ACTIVE: Color32 = Color32::from_rgb(0x32, 0x32, 0x37);
/// Hairline border on every surface.
pub const STROKE_CARD: Color32 = Color32::from_rgb(0x25, 0x25, 0x29);
/// Edge of controls (checkboxes, buttons): a step brighter than cards.
pub const STROKE_CONTROL: Color32 = Color32::from_rgb(0x3E, 0x3E, 0x45);
pub const FG_PRIMARY: Color32 = Color32::from_rgb(0xF2, 0xF2, 0xF4);
pub const FG_MUTED: Color32 = Color32::from_rgb(0x9C, 0x9C, 0xA6);
pub const FG_FAINT: Color32 = Color32::from_rgb(0x5A, 0x5A, 0x62);
/// Rose: marks where you are, never decoration.
pub const ACCENT: Color32 = Color32::from_rgb(0xE8, 0x8F, 0xA2);
/// Problems only (RSOverlay's warning red).
pub const DANGER: Color32 = Color32::from_rgb(0xE5, 0x53, 0x4B);

pub(crate) const RADIUS_CARD: f32 = 14.0;
pub(crate) const RADIUS_CONTROL: f32 = 10.0;
pub(crate) const PAD_CARD_H: f32 = 20.0;
pub(crate) const PAD_CARD_V: f32 = 18.0;
pub(crate) const GUTTER: f32 = 14.0;
pub(crate) const SIZE_CARD_TITLE: f32 = 16.0;
pub(crate) const SIZE_BODY: f32 = 15.0;
pub(crate) const SIZE_CAPTION: f32 = 12.0;
pub(crate) const RAIL_WIDTH: f32 = 200.0;
pub(crate) const NAV_ITEM_H: f32 = 40.0;

pub(crate) fn medium(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("medium".into()))
}

pub(crate) fn body_muted(text: &str) -> RichText {
    RichText::new(text).size(SIZE_BODY).color(FG_MUTED)
}

pub(crate) fn caption(text: &str) -> RichText {
    RichText::new(text).size(SIZE_CAPTION + 1.0).color(FG_MUTED)
}

/// Inter, like RSOverlay: regular for text, medium for titles.
pub(crate) fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        ("inter", &include_bytes!("../fonts/Inter-Regular.ttf")[..]),
        (
            "inter-medium",
            &include_bytes!("../fonts/Inter-Medium.ttf")[..],
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_static(bytes));
    }
    // egui's own fonts stay on as fallbacks (symbols).
    let fallback = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Some(p) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        p.insert(0, "inter".into());
    }
    let mut chain = vec!["inter-medium".to_string()];
    chain.extend(fallback);
    fonts
        .families
        .insert(egui::FontFamily::Name("medium".into()), chain);
    // Last: the system's fonts for other scripts.
    for f in crate::sysfonts::fallbacks() {
        let mut data = egui::FontData::from_static(f.bytes);
        data.index = f.index;
        fonts.font_data.insert(f.name.clone(), data);
        for family in fonts.families.values_mut() {
            family.push(f.name.clone());
        }
    }
    ctx.set_fonts(fonts);
}

/// RSOverlay's base style.
pub fn install_style(ctx: &egui::Context) {
    install_fonts(ctx);
    egui_extras::install_image_loaders(ctx);
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.override_text_color = Some(FG_PRIMARY);
    style.visuals.panel_fill = BG_ROOT;
    style.visuals.window_fill = BG_RAISED;
    style.visuals.window_stroke = egui::Stroke::new(1.0_f32, STROKE_CARD);
    style.visuals.window_rounding = egui::Rounding::same(RADIUS_CONTROL);
    // Hairlines carry depth, as in the other apps.
    style.visuals.popup_shadow = egui::epaint::Shadow::NONE;
    style.visuals.window_shadow = egui::epaint::Shadow::NONE;
    style.visuals.extreme_bg_color = BG_RAISED;
    style.visuals.selection.bg_fill = ACCENT;
    style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, ACCENT);
    style.visuals.widgets.noninteractive.bg_fill = BG_CARD;
    style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, STROKE_CARD);
    style.spacing.item_spacing = egui::vec2(GUTTER, 8.0);
    style.spacing.scroll.bar_width = 10.0;
    style.spacing.scroll.bar_inner_margin = 4.0;
    style.spacing.scroll.bar_outer_margin = 2.0;
    style.spacing.scroll.handle_min_length = 32.0;
    for (w, fill) in [
        (&mut style.visuals.widgets.inactive, BG_RAISED),
        (&mut style.visuals.widgets.hovered, BG_HOVER),
        (&mut style.visuals.widgets.active, BG_ACTIVE),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = egui::Stroke::new(1.0_f32, STROKE_CONTROL);
        w.rounding = egui::Rounding::same(RADIUS_CONTROL);
        w.expansion = 0.0;
    }
    style.visuals.widgets.inactive.fg_stroke.color = FG_PRIMARY;
    style.spacing.interact_size.y = 30.0;
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    ctx.set_style(style);
}

// ── Icons: Tabler Icons 3.24.0 (MIT, icons/LICENSE-tabler-icons.txt),
// white, tinted at runtime, like RSOverlay. brand.svg is our own mark. ──

pub(crate) mod icons {
    use egui::ImageSource;
    macro_rules! svg_icon {
        ($name:ident, $file:expr) => {
            pub const $name: ImageSource<'static> = ImageSource::Bytes {
                uri: ::std::borrow::Cow::Borrowed(concat!("bytes://rsvr-setup/", $file)),
                bytes: ::egui::load::Bytes::Static(include_bytes!(concat!("../icons/", $file))),
            };
        };
    }
    svg_icon!(BRAND, "brand.svg");
    svg_icon!(CHECK, "check.svg");
    svg_icon!(ALERT, "alert.svg");
    svg_icon!(ABOUT, "about.svg");
    svg_icon!(UPDATE, "update.svg");
    svg_icon!(NOTES, "notes.svg");
    svg_icon!(HELP, "help.svg");
}

/// Raster at twice the point size so icons stay crisp (egui rasterises
/// SVGs at point size otherwise).
pub(crate) fn icon(
    source: egui::ImageSource<'static>,
    size: f32,
    tint: Color32,
) -> egui::Image<'static> {
    // Tabler's 24-unit viewBox.
    let scale = (size * 2.0 / 24.0).max(1.0);
    egui::Image::new(source)
        .fit_to_original_size(scale)
        .max_size(egui::vec2(size, size))
        .tint(tint)
}

// ── Pieces ────────────────────────────────────────────────────────────

/// A card: flat graphite surface, hairline edge, icon + title.
pub(crate) fn card(
    ui: &mut egui::Ui,
    src: egui::ImageSource<'static>,
    title: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::none()
        .fill(BG_CARD)
        .stroke(egui::Stroke::new(1.0_f32, STROKE_CARD))
        .rounding(RADIUS_CARD)
        .inner_margin(egui::Margin::symmetric(PAD_CARD_H, PAD_CARD_V))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(icon(src, 18.0, FG_MUTED));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(title)
                        .font(medium(SIZE_CARD_TITLE))
                        .color(FG_PRIMARY),
                );
            });
            ui.add_space(6.0);
            // Left-aligned, not justified (columns justify by default).
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), body);
        });
    ui.add_space(GUTTER);
}

/// Page title: display type over a short accent rule.
pub(crate) fn page_title(ui: &mut egui::Ui, title: &str) {
    ui.add_space(4.0);
    let r = ui
        .label(RichText::new(title).font(medium(26.0)).color(FG_PRIMARY))
        .rect;
    let rule = egui::Rect::from_min_size(
        r.left_bottom() + egui::vec2(1.0, 6.0),
        egui::vec2(28.0, 3.0),
    );
    ui.painter().rect_filled(rule, 1.5, ACCENT);
    ui.add_space(GUTTER + 6.0);
}

/// One of several choices: the selected one filled with the accent.
pub(crate) fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) {
    for (v, label) in options {
        let sel = *value == *v;
        let text =
            RichText::new(*label)
                .size(SIZE_BODY)
                .color(if sel { BG_ROOT } else { FG_MUTED });
        if ui.selectable_label(sel, text).clicked() {
            *value = *v;
        }
    }
}

/// `label · slider · value`, the slider sized to what's left.
pub(crate) fn slider_row(ui: &mut egui::Ui, label: &str, slider: egui::Slider) -> egui::Response {
    ui.horizontal(|ui| {
        ui.label(body_muted(label));
        let room = ui.available_width() - 80.0 - ui.spacing().item_spacing.x;
        ui.spacing_mut().slider_width = room.clamp(40.0, 220.0);
        ui.add(slider)
    })
    .inner
}

pub(crate) fn note(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(SIZE_CAPTION + 1.0).color(FG_MUTED));
}

/// Note where a control is (keyed by name), so scripted-input tests can
/// click it the way a laser would.
pub(crate) fn track(ui: &egui::Ui, name: impl Into<String>, r: egui::Response) -> egui::Response {
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::new(("hit", name.into())), r.rect));
    r
}

/// Where control `name` was drawn last frame.
#[cfg(test)]
pub fn hit_rect(ctx: &egui::Context, name: &str) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp(egui::Id::new(("hit", name.to_string()))))
}
