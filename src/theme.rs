//! Colors, motion and the custom widgets the dashboard is drawn with.
//!
//! The look: near-black layers instead of outlines, soft rarity glows, pills
//! with a sliding highlight, and short eased transitions on every state change.

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Rect, Response, Rounding, Sense, Stroke, Ui};

pub const BG: Color32 = Color32::from_rgb(9, 9, 11);
pub const SURFACE: Color32 = Color32::from_rgb(17, 17, 20);
pub const RAISED: Color32 = Color32::from_rgb(24, 24, 28);
pub const HOVER: Color32 = Color32::from_rgb(31, 31, 37);
pub const TEXT: Color32 = Color32::from_rgb(240, 240, 244);
pub const MUTED: Color32 = Color32::from_rgb(128, 128, 140);
pub const FAINT: Color32 = Color32::from_rgb(82, 82, 92);
pub const ACCENT: Color32 = Color32::from_rgb(138, 120, 255);
pub const GREEN: Color32 = Color32::from_rgb(74, 222, 148);
pub const RED: Color32 = Color32::from_rgb(244, 112, 112);

/// Seconds for hover and selection transitions.
pub const QUICK: f32 = 0.14;
/// Seconds for panels and view changes.
pub const SMOOTH: f32 = 0.22;

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        visuals.panel_fill = BG;
        visuals.window_fill = SURFACE;
        visuals.extreme_bg_color = SURFACE;
        visuals.faint_bg_color = RAISED;
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = ACCENT.linear_multiply(0.35);
        visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        visuals.text_cursor.stroke = Stroke::new(1.5_f32, ACCENT);
        visuals.window_rounding = Rounding::same(14.0);
        visuals.menu_rounding = Rounding::same(12.0);
        visuals.window_stroke = Stroke::NONE;
        visuals.popup_shadow = egui::Shadow { offset: vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(140) };
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.rounding = Rounding::same(10.0);
            widget.bg_stroke = Stroke::NONE;
            widget.expansion = 0.0;
        }
        visuals.widgets.inactive.weak_bg_fill = RAISED;
        visuals.widgets.inactive.bg_fill = RAISED;
        visuals.widgets.hovered.weak_bg_fill = HOVER;
        visuals.widgets.hovered.bg_fill = HOVER;
        visuals.widgets.active.weak_bg_fill = HOVER;
        visuals.widgets.open.weak_bg_fill = HOVER;
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.interaction.selectable_labels = false;
        style.animation_time = SMOOTH;
    });
}

/// Mix two colors; `t` of 0 is `a`, 1 is `b`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(channel(a.r(), b.r()), channel(a.g(), b.g()), channel(a.b(), b.b()), channel(a.a(), b.a()))
}

/// Ease-out cubic, for things that slide.
pub fn ease(t: f32) -> f32 { 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3) }

/// 0 to 1 as `on` flips, eased over `seconds`.
pub fn fade(ui: &Ui, id: Id, on: bool, seconds: f32) -> f32 {
    ui.ctx().animate_bool_with_time(id, on, seconds)
}

/// A filled button with no outline, lifting slightly on hover.
pub fn button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let font = FontId::proportional(13.0);
    let text_width = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), TEXT).size().x;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(text_width + 28.0, 34.0), sense);
    let hover = fade(ui, response.id.with("hover"), enabled && response.hovered(), QUICK);
    let pressed = enabled && response.is_pointer_button_down_on();
    let rect = Rect::from_center_size(rect.center(), rect.size() * if pressed { 0.96 } else { 1.0 });
    ui.painter().rect_filled(rect, 10.0, mix(RAISED, HOVER, hover));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, if enabled { TEXT } else { FAINT });
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// A round icon button, for back and close.
pub fn icon_button(ui: &mut Ui, glyph: &str, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hover = fade(ui, response.id.with("hover"), response.hovered(), QUICK);
    ui.painter().circle_filled(rect.center(), size / 2.0, mix(RAISED, HOVER, hover));
    ui.painter().text(rect.center() - vec2(0.0, 1.0), Align2::CENTER_CENTER, glyph, FontId::proportional(size * 0.55), mix(MUTED, TEXT, hover));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A rounded search field with a magnifier and an animated focus ring.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 38.0), Sense::hover());
    let id = ui.id().with(("search", hint));
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    let focus = fade(ui, id.with("focus"), focused, QUICK);
    ui.painter().rect(rect, 12.0, mix(SURFACE, RAISED, focus), Stroke::new(1.0_f32, ACCENT.linear_multiply(0.7 * focus)));
    ui.painter().circle_stroke(pos2(rect.left() + 18.0, rect.center().y - 1.0), 5.0, Stroke::new(1.5_f32, mix(FAINT, ACCENT, focus)));
    ui.painter().line_segment([pos2(rect.left() + 21.5, rect.center().y + 2.5), pos2(rect.left() + 25.0, rect.center().y + 6.0)],
        Stroke::new(1.5_f32, mix(FAINT, ACCENT, focus)));
    let inner = Rect::from_min_max(pos2(rect.left() + 32.0, rect.top()), pos2(rect.right() - 30.0, rect.bottom()));
    let response = ui.put(inner, egui::TextEdit::singleline(text).id(id).frame(false).hint_text(
        egui::RichText::new(hint).color(FAINT)).vertical_align(egui::Align::Center).margin(egui::Margin::symmetric(4.0, 0.0)));
    if !text.is_empty() {
        let clear = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(20.0, 20.0));
        let clear_response = ui.interact(clear, id.with("clear"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let c = if clear_response.hovered() { TEXT } else { MUTED };
        ui.painter().circle_filled(clear.center(), 9.0, HOVER);
        ui.painter().text(clear.center(), Align2::CENTER_CENTER, "×", FontId::proportional(14.0), c);
        if clear_response.clicked() { text.clear(); }
    }
    response
}

/// A pill toggle whose label is drawn in `paint`, with a dimmer count after it.
pub fn pill(ui: &mut Ui, label: &str, count: Option<usize>, selected: bool, paint: &Paint) -> Response {
    let count_text = count.map(|c| c.to_string()).unwrap_or_default();
    let label_width = paint_width(ui, label, 12.5);
    let count_width = if count.is_some() { paint_width(ui, &count_text, 11.0) + 7.0 } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(label_width + count_width + 26.0, 30.0), Sense::click());
    let on = fade(ui, response.id.with("on"), selected, QUICK);
    let hover = fade(ui, response.id.with("hover"), response.hovered(), QUICK);
    ui.painter().rect_filled(rect, 15.0, mix(mix(SURFACE, RAISED, hover), HOVER, on));
    if on > 0.01 {
        ui.painter().rect_stroke(rect, 15.0, Stroke::new(1.0_f32, paint.base().linear_multiply(0.6 * on)));
    }
    let x = rect.left() + 13.0;
    paint_text(ui, pos2(x, rect.center().y), Align2::LEFT_CENTER, label_width + 2.0, label, 12.5, paint);
    if count.is_some() {
        ui.painter().text(pos2(x + label_width + 7.0, rect.center().y), Align2::LEFT_CENTER, count_text,
            FontId::proportional(11.0), mix(FAINT, MUTED, on.max(hover)));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A segmented control whose highlight slides to the chosen option.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, &str)]) {
    let font = FontId::proportional(12.5);
    let widths: Vec<f32> = options.iter()
        .map(|(_, label)| ui.painter().layout_no_wrap(label.to_string(), font.clone(), TEXT).size().x + 26.0).collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 8.0, 38.0), Sense::hover());
    ui.painter().rect_filled(rect, 12.0, SURFACE);
    let id = ui.id().with(id);
    let chosen = options.iter().position(|(v, _)| v == value).unwrap_or(0);
    let target_x: f32 = widths[..chosen].iter().sum();
    let x = ui.ctx().animate_value_with_time(id.with("x"), target_x, SMOOTH);
    let w = ui.ctx().animate_value_with_time(id.with("w"), widths[chosen], SMOOTH);
    let highlight = Rect::from_min_size(pos2(rect.left() + 4.0 + x, rect.top() + 4.0), vec2(w, rect.height() - 8.0));
    ui.painter().rect_filled(highlight, 9.0, HOVER);
    let mut left = rect.left() + 4.0;
    for (index, ((option, label), width)) in options.iter().zip(&widths).enumerate() {
        let segment = Rect::from_min_size(pos2(left, rect.top()), vec2(*width, rect.height()));
        let response = ui.interact(segment, id.with(index), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() { *value = *option; }
        let active = fade(ui, id.with(("active", index)), index == chosen, SMOOTH);
        let color = mix(if response.hovered() { TEXT } else { MUTED }, TEXT, active);
        ui.painter().text(segment.center(), Align2::CENTER_CENTER, *label, font.clone(), color);
        left += width;
    }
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

/// Square thumbnail that fades in once loaded, over a softly pulsing
/// placeholder while it loads. `id` keeps the fade per image slot.
pub fn thumbnail(ui: &Ui, id: Id, center: egui::Pos2, size: f32, texture: Option<&egui::TextureHandle>, opacity: f32, rounding: f32) {
    let rect = Rect::from_center_size(center, vec2(size, size));
    let shown = fade(ui, id.with("thumb"), texture.is_some(), 0.3);
    if shown < 1.0 {
        let time = ui.input(|i| i.time) as f32;
        let pulse = 0.55 + 0.45 * (time * 3.0).sin().abs();
        ui.painter().rect_filled(rect, rounding, RAISED.linear_multiply(pulse * (1.0 - shown) * opacity));
        if texture.is_none() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(50)); }
    }
    if let Some(texture) = texture {
        let scale = 0.92 + 0.08 * ease(shown);
        egui::Image::new(texture)
            .rounding(rounding)
            .tint(Color32::WHITE.linear_multiply(opacity * shown))
            .paint_at(ui, Rect::from_center_size(center, vec2(size, size) * scale));
    }
}

/// How a rarity or variant name is colored: one color, or a gradient that
/// drifts slowly along the text the way the game animates it.
pub enum Paint {
    Solid(Color32),
    /// Stops at 0..1 positions, looping back to the first stop.
    Gradient(&'static [(f32, Color32)]),
}

impl Paint {
    /// Color at `t`, wrapping around so the gradient can scroll endlessly.
    pub fn at(&self, t: f32) -> Color32 {
        let stops = match self { Paint::Solid(c) => return *c, Paint::Gradient(stops) => *stops };
        let t = t.rem_euclid(1.0);
        for pair in stops.windows(2) {
            let ((a, ca), (b, cb)) = (pair[0], pair[1]);
            if t >= a && t <= b { return mix(ca, cb, if b > a { (t - a) / (b - a) } else { 0.0 }); }
        }
        stops.last().map_or(TEXT, |s| s.1)
    }

    /// One representative color, for outlines and fills.
    pub fn base(&self) -> Color32 { self.at(0.0) }

    fn animated(&self) -> bool { matches!(self, Paint::Gradient(_)) }
}

/// Width `paint_text` will take for `content`.
pub fn paint_width(ui: &Ui, content: &str, size: f32) -> f32 {
    ui.painter().layout_no_wrap(content.to_owned(), FontId::proportional(size), TEXT).size().x
}

/// Text colored per character from `paint`, cut off with an ellipsis at `width`.
pub fn paint_text(ui: &Ui, pos: egui::Pos2, align: Align2, width: f32, content: &str, size: f32, paint: &Paint) {
    let phase = if paint.animated() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
        ui.input(|i| i.time) as f32 * 0.18
    } else { 0.0 };
    let count = content.chars().count().max(1) as f32;
    let mut job = egui::text::LayoutJob::default();
    for (index, ch) in content.chars().enumerate() {
        let color = paint.at(phase + index as f32 / count * 0.55);
        job.append(&ch.to_string(), 0.0, egui::TextFormat::simple(FontId::proportional(size), color));
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = ui.painter().layout_job(job);
    let rect = align.anchor_size(pos, galley.size());
    ui.painter().galley(rect.min, galley, TEXT);
}

/// Words in their own paints on one line, centered on `center`, separated by
/// spaces. Leading words are dropped if the line doesn't fit in `width`; the
/// last word (the rarity) always stays.
pub fn paint_words(ui: &Ui, center: egui::Pos2, width: f32, words: &[(&str, &Paint)], size: f32) {
    let space = paint_width(ui, " ", size).max(3.5);
    let widths: Vec<f32> = words.iter().map(|(w, _)| paint_width(ui, w, size)).collect();
    let mut first = 0;
    let line = |from: usize| widths[from..].iter().sum::<f32>() + space * (words.len() - from).saturating_sub(1) as f32;
    while first + 1 < words.len() && line(first) > width { first += 1; }
    let mut x = center.x - line(first).min(width) / 2.0;
    for ((word, paint), w) in words[first..].iter().zip(&widths[first..]) {
        paint_text(ui, pos2(x, center.y), Align2::LEFT_CENTER, width, word, size, paint);
        x += w + space;
    }
}

const fn hex(rgb: u32) -> Color32 { Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8) }

// The game's own colors: Constants.RarityColors and the UIGradients in
// ReplicatedStorage.Assets.Gradients.
pub static RAINBOW: [(f32, Color32); 10] = [(0.0, hex(0xff2626)), (0.11, hex(0xffb726)), (0.22, hex(0xb7ff26)), (0.33, hex(0x26ff26)),
    (0.44, hex(0x26ffb7)), (0.56, hex(0x26b7ff)), (0.67, hex(0x2626ff)), (0.78, hex(0xb726ff)), (0.89, hex(0xff26b7)), (1.0, hex(0xff2626))];
pub static SECRET: [(f32, Color32); 3] = [(0.0, hex(0xf700ff)), (0.5, hex(0xffabc8)), (1.0, hex(0xf700ff))];
pub static INFINITY: [(f32, Color32); 3] = [(0.0, hex(0x5d00ff)), (0.5, hex(0xff0004)), (1.0, hex(0x5d00ff))];
/// The game's Void gradient fades to near-black at both ends, which can't be
/// read on a dark background; this keeps its middle.
pub static VOID: [(f32, Color32); 3] = [(0.0, hex(0x4a24ff)), (0.5, hex(0xea00ff)), (1.0, hex(0x4a24ff))];
pub static CELESTIAL: [(f32, Color32); 3] = [(0.0, hex(0xff9bf7)), (0.5, hex(0x79f8ff)), (1.0, hex(0xff9bf7))];
pub static SHINY_GRADIENT: [(f32, Color32); 3] = [(0.0, hex(0xff7700)), (0.5, hex(0xffdb0c)), (1.0, hex(0xff7700))];
pub static MYTHIC_GRADIENT: [(f32, Color32); 3] = [(0.0, hex(0x7a3dff)), (0.5, hex(0xff82ff)), (1.0, hex(0x7a3dff))];
pub static SUPER_GRADIENT: [(f32, Color32); 5] = [(0.0, hex(0xff5e00)), (0.25, hex(0xf1ce1f)), (0.5, hex(0xffffff)), (0.75, hex(0xf1ce1f)), (1.0, hex(0xff5e00))];

/// Paint for a rarity, indexed like `inventory::RARITIES`.
pub fn rarity_paint(rank: Option<usize>) -> Paint {
    match rank {
        Some(0) => Paint::Solid(hex(0xffffff)),
        Some(1) => Paint::Solid(hex(0xffc494)),
        Some(2) => Paint::Solid(hex(0xff6060)),
        Some(3) => Paint::Solid(hex(0xd165ff)),
        Some(4) => Paint::Gradient(&RAINBOW),
        Some(5) => Paint::Gradient(&SECRET),
        Some(6) => Paint::Gradient(&INFINITY),
        Some(7) => Paint::Gradient(&VOID),
        Some(8) => Paint::Gradient(&CELESTIAL),
        _ => Paint::Solid(MUTED),
    }
}

pub fn variant_paint(variant: &str) -> Paint {
    match variant {
        "Shiny" => Paint::Gradient(&SHINY_GRADIENT),
        "Mythic" => Paint::Gradient(&MYTHIC_GRADIENT),
        "Super" => Paint::Gradient(&SUPER_GRADIENT),
        _ => Paint::Solid(TEXT),
    }
}
