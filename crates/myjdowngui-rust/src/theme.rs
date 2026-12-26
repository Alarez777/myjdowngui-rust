//! Dark desktop theme and colour mapping for JDownloader states.

use eframe::egui::{self, Color32, FontFamily, FontId, Stroke, TextStyle};
use jd_core::model::RowState;

pub const BG: Color32 = Color32::from_rgb(17, 19, 24);
pub const PANEL: Color32 = Color32::from_rgb(24, 27, 34);
pub const PANEL_HI: Color32 = Color32::from_rgb(31, 35, 44);
pub const BORDER: Color32 = Color32::from_rgb(46, 52, 64);
pub const TEXT: Color32 = Color32::from_rgb(226, 232, 240);
pub const MUTED: Color32 = Color32::from_rgb(140, 150, 165);
pub const ACCENT: Color32 = Color32::from_rgb(96, 165, 250);
pub const GREEN: Color32 = Color32::from_rgb(74, 222, 128);
pub const CYAN: Color32 = Color32::from_rgb(34, 211, 238);
pub const YELLOW: Color32 = Color32::from_rgb(250, 204, 21);
pub const ORANGE: Color32 = Color32::from_rgb(251, 146, 60);
pub const RED: Color32 = Color32::from_rgb(248, 113, 113);

pub const ROW_GAP: f32 = 32.0;

pub fn state_color(state: RowState) -> Color32 {
    match state {
        RowState::Finished | RowState::Extracted => GREEN,
        RowState::Downloading | RowState::Extracting => CYAN,
        RowState::Waiting | RowState::Queued | RowState::ExtractQueued => YELLOW,
        RowState::Skipped => ORANGE,
        RowState::Offline | RowState::ExtractionFailed => RED,
        RowState::Disabled => MUTED,
    }
}

pub fn install(ctx: &egui::Context) {
    // Zoom is controlled and persisted by the app's own percentage option.
    ctx.options_mut(|options| {
        options.zoom_with_keyboard = false;
        // A wheel notch is 40 points by default; a bit more makes tables
        // feel responsive even before the rapid-scroll boost kicks in.
        options.input_options.line_scroll_speed = crate::scroll::LINE_SCROLL_SPEED;
    });
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.extreme_bg_color = Color32::from_rgb(12, 14, 18);
    visuals.faint_bg_color = Color32::from_rgb(21, 24, 30);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(96, 165, 250, 70);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.bg_fill = PANEL_HI;
    visuals.widgets.inactive.weak_bg_fill = PANEL_HI;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(44, 52, 66);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(44, 52, 66);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.bg_fill = Color32::from_rgb(52, 64, 84);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(52, 64, 84);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.open.bg_fill = PANEL_HI;
    visuals.widgets.open.weak_bg_fill = PANEL_HI;
    visuals.window_corner_radius = egui::CornerRadius::same(10);
    visuals.menu_corner_radius = egui::CornerRadius::same(8);
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.window_margin = egui::Margin::same(14);
        // Wider scroll bars: 10 px when idle/floating, 16 px while hovering or
        // actively scrolling (the default is 2 / 10).
        style.spacing.scroll.floating_width = 10.0;
        style.spacing.scroll.bar_width = 16.0;
        style.text_styles.insert(TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
    });
}

/// A progress bar drawn by hand so a 0% row shows no rounded fill blob and
/// the text keeps contrast over both the track and the filled part.
pub fn progress_bar(ui: &mut egui::Ui, frac: f32, size: egui::Vec2, fill: Color32, text: &str) {
    let frac = frac.clamp(0.0, 1.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    let radius = (size.y * 0.30).max(2.0);
    painter.rect_filled(rect, radius, Color32::from_rgb(11, 13, 17));
    if frac > 0.001 {
        let mut filled = rect;
        filled.set_width((rect.width() * frac).max(1.0));
        let clip = filled.intersect(rect);
        painter.with_clip_rect(clip).rect_filled(rect, radius, fill);
    }
    let text_color = if frac > 0.55 { Color32::from_rgb(12, 14, 18) } else { TEXT };
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::new((size.y * 0.72).clamp(10.0, 12.0), FontFamily::Proportional),
        text_color,
    );
}
