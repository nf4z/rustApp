//! Colors and the few custom widgets the dashboard needs.

use eframe::egui::{self, vec2, Align2, Color32, FontId, Rect, Response, Rounding, Sense, Stroke, Ui};

pub const BG: Color32 = Color32::from_rgb(12, 12, 14);
pub const SURFACE: Color32 = Color32::from_rgb(20, 20, 23);
pub const HOVER: Color32 = Color32::from_rgb(27, 27, 31);
pub const LINE: Color32 = Color32::from_rgb(36, 36, 41);
pub const TEXT: Color32 = Color32::from_rgb(237, 237, 240);
pub const MUTED: Color32 = Color32::from_rgb(139, 139, 148);
pub const GREEN: Color32 = Color32::from_rgb(74, 201, 138);
pub const RED: Color32 = Color32::from_rgb(232, 104, 104);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        visuals.panel_fill = BG;
        visuals.window_fill = SURFACE;
        visuals.extreme_bg_color = SURFACE;
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = Color32::from_rgb(62, 62, 72);
        visuals.selection.stroke = Stroke::new(1.0_f32, MUTED);
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
        ] {
            widget.rounding = Rounding::same(8.0);
            widget.bg_stroke = Stroke::new(1.0_f32, LINE);
            widget.expansion = 0.0;
        }
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.interaction.selectable_labels = false;
    });
}

/// A button that shrinks slightly while pressed.
pub fn button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let font = FontId::proportional(13.0);
    let text_width = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), TEXT).size().x;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(text_width + 28.0, 32.0), sense);
    let pressed = enabled && response.is_pointer_button_down_on();
    let rect = Rect::from_center_size(rect.center(), rect.size() * if pressed { 0.97 } else { 1.0 });
    let fill = if enabled && response.hovered() { HOVER } else { SURFACE };
    ui.painter().rect(rect, 8.0, fill, Stroke::new(1.0_f32, LINE));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, if enabled { TEXT } else { MUTED });
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// Single line of text, cut off with an ellipsis at `width`. `align` picks
/// which edge of the text sits on `pos`.
pub fn text(ui: &Ui, pos: egui::Pos2, align: Align2, width: f32, content: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(content.to_owned(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = ui.painter().layout_job(job);
    let rect = align.anchor_size(pos, galley.size());
    ui.painter().galley(rect.min, galley, color);
}

/// Square thumbnail, or a flat placeholder while it loads.
pub fn thumbnail(ui: &Ui, center: egui::Pos2, size: f32, texture: Option<&egui::TextureHandle>, opacity: f32) {
    let rect = Rect::from_center_size(center, vec2(size, size));
    match texture {
        Some(texture) => egui::Image::new(texture)
            .rounding(8.0)
            .tint(Color32::WHITE.gamma_multiply(opacity))
            .paint_at(ui, rect),
        None => { ui.painter().rect_filled(rect, 8.0, LINE); }
    }
}
