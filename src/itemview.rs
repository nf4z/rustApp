//! One player's potions, powerups and runes: a searchable grid, and a drawer
//! to use any of them. Uses go straight to the account over the relay's
//! command channel, and every step shows up here as it happens.

use crate::{
    bridge::{Player, Snapshot},
    images::Images,
    inventory,
    items::{Item, Job, JobStatus},
    theme::{self, *},
    ui::group,
    Dashboard,
};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Rect, Sense, Shape, Stroke, Ui};
use std::time::Duration;

const CARD_MIN_WIDTH: f32 = 128.0;
const CARD_HEIGHT: f32 = 146.0;
const GAP: f32 = 12.0;
const ICON: f32 = 68.0;
const DRAWER_WIDTH: f32 = 320.0;
/// The kinds larp reports, in the order they're listed.
const KINDS: [(&str, &str); 3] = [("Potion", "Potions"), ("Powerup", "Powerups"), ("Rune", "Runes")];
/// How long a finished use stays marked on its card.
const FLASH: Duration = Duration::from_millis(2200);

#[derive(Default)]
pub struct ItemView {
    pub search: String,
    /// Narrowed to one kind, or every kind.
    kind: Option<&'static str>,
    /// The item whose drawer is open, by key.
    open: Option<String>,
    /// The last item shown in the drawer, kept so it can slide out.
    shown: Option<Item>,
    quantity: u64,
    /// Why the last use couldn't be sent, shown in the drawer.
    problem: Option<String>,
}

impl ItemView {
    pub fn close_drawer(&mut self) -> bool { self.open.take().is_some() }
}

/// What a player's items look like right now: larp's count, minus uses still
/// on their way, so a click shows up at once.
fn pending(jobs: &[Job], player: &str, item: &str) -> u64 {
    jobs.iter().filter(|j| j.player == player && j.item == item && j.status.active()).map(|j| j.quantity).sum()
}

fn kind_rank(kind: &str) -> usize { KINDS.iter().position(|(k, _)| *k == kind).unwrap_or(KINDS.len()) }

/// Search and kind filters for the header.
pub fn controls(view: &mut ItemView, ui: &mut Ui, items: &[Item]) {
    ui.horizontal(|ui| {
        theme::search(ui, &mut view.search, "Search potions, powerups, runes", ui.available_width());
    });
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        if theme::pill(ui, "All", Some(items.len()), view.kind.is_none(), &Paint::Solid(TEXT)).clicked() {
            view.kind = None;
        }
        for (kind, label) in KINDS {
            let count = items.iter().filter(|i| i.kind == kind).count();
            if count == 0 { continue; }
            let on = view.kind == Some(kind);
            if theme::pill(ui, label, Some(count), on, &Paint::Solid(kind_color(kind))).clicked() {
                view.kind = if on { None } else { Some(kind) };
            }
        }
    });
}

fn kind_color(kind: &str) -> Color32 {
    match kind {
        "Potion" => Color32::from_rgb(126, 214, 255),
        "Powerup" => Color32::from_rgb(255, 205, 96),
        "Rune" => Color32::from_rgb(205, 150, 255),
        _ => MUTED,
    }
}

pub fn show(app: &mut Dashboard, ui: &mut Ui, player: &Player, snap: &Snapshot) {
    let Some(items) = player.items.clone() else {
        return centered(ui, "Waiting for items", "Needs the latest larp. Counts arrive within a second of connecting.");
    };
    let words = inventory::words(&app.pets.items.search);
    let mut visible: Vec<&Item> = items.iter()
        .filter(|i| app.pets.items.kind.is_none_or(|k| i.kind == k) && i.matches(&words))
        .collect();
    visible.sort_by(|a, b| kind_rank(&a.kind).cmp(&kind_rank(&b.kind))
        .then_with(|| b.usable.cmp(&a.usable))
        .then_with(|| a.name.cmp(&b.name)));
    if visible.is_empty() {
        let hint = if items.is_empty() { "This account has no potions, powerups or runes." } else { "Try another search or filter." };
        return centered(ui, "No items match", hint);
    }

    ui.add_space(4.0);
    let label = if visible.len() == items.len() { format!("{} items", group(items.len() as f64)) }
        else { format!("Showing {} of {} items", group(visible.len() as f64), group(items.len() as f64)) };
    ui.label(egui::RichText::new(label).size(11.5).color(FAINT));
    ui.add_space(2.0);

    let width = ui.available_width();
    let columns = (((width + GAP) / (CARD_MIN_WIDTH + GAP)).floor() as usize).max(1);
    let card_width = (width - GAP * (columns - 1) as f32) / columns as f32;
    let rows = visible.len().div_ceil(columns);
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt("item-grid").auto_shrink([false, false])
        .show_rows(ui, CARD_HEIGHT + GAP, rows, |ui, range| {
            for row in range {
                let (rect, _) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT + GAP), Sense::hover());
                for column in 0..columns {
                    let Some(item) = visible.get(row * columns + column) else { break };
                    let min = pos2(rect.left() + column as f32 * (card_width + GAP), rect.top() + 4.0);
                    card(app, ui, player, item, &snap.jobs, Rect::from_min_size(min, vec2(card_width, CARD_HEIGHT)));
                }
            }
        });
}

fn card(app: &mut Dashboard, ui: &mut Ui, player: &Player, item: &Item, jobs: &[Job], rect: Rect) {
    let id = Id::new(("item", &player.key, &item.key));
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let view = &mut app.pets.items;
    let selected = view.open.as_deref() == Some(item.key.as_str());
    if response.clicked() {
        if selected { view.open = None; } else { open(view, item); }
    }
    let hover = fade(ui, id.with("hover"), response.hovered(), QUICK);
    let picked = fade(ui, id.with("picked"), selected, QUICK);
    let rect = rect.translate(vec2(0.0, -3.0 * ease(hover)));
    ui.painter().rect_filled(rect, 16.0, mix(SURFACE, RAISED, hover.max(picked)));
    if picked > 0.0 {
        ui.painter().rect_stroke(rect, 16.0, Stroke::new(1.5_f32, ACCENT.linear_multiply(0.8 * picked)));
    }

    let opacity = if item.usable { 1.0 } else { 0.55 };
    let center = pos2(rect.center().x, rect.top() + 16.0 + ICON / 2.0);
    icon(ui, &mut app.images, id, center, ICON * (1.0 + 0.06 * ease(hover)), item, opacity);

    if let Some(badge) = level_badge(item) {
        let galley = ui.painter().layout_no_wrap(badge, FontId::proportional(10.5), MUTED);
        let pill = Rect::from_min_size(rect.min + vec2(9.0, 9.0), galley.size() + vec2(12.0, 6.0));
        ui.painter().rect_filled(pill, 9.0, BG.linear_multiply(0.7));
        ui.painter().galley(pill.min + vec2(6.0, 3.0), galley, MUTED);
    }
    status_mark(ui, id, pos2(rect.right() - 17.0, rect.top() + 17.0), jobs, &player.key, &item.key);

    let inner = rect.width() - 20.0;
    let name_y = rect.top() + 32.0 + ICON;
    theme::text(ui, pos2(rect.center().x, name_y), Align2::CENTER_CENTER, inner, &item.name, 13.0, TEXT);
    let owned = item.amount.saturating_sub(pending(jobs, &player.key, &item.key));
    let shown = ui.ctx().animate_value_with_time(id.with("owned"), owned as f32, SMOOTH);
    theme::text(ui, pos2(rect.center().x, name_y + 19.0), Align2::CENTER_CENTER, inner,
        &format!("×{}", group(shown.round() as f64)), 12.0, kind_color(&item.kind).linear_multiply(0.9));
}

fn level_badge(item: &Item) -> Option<String> {
    item.level.filter(|_| item.kind == "Potion").map(|l| roman(l as u32))
        .or_else(|| item.tier.map(|t| format!("T{}", t as u32)))
}

fn roman(n: u32) -> String {
    match n { 1 => "I", 2 => "II", 3 => "III", 4 => "IV", 5 => "V", 6 => "VI", 7 => "VII", 8 => "VIII", 9 => "IX", 10 => "X",
        _ => return n.to_string() }.into()
}

fn open(view: &mut ItemView, item: &Item) {
    view.open = Some(item.key.clone());
    view.shown = Some(item.clone());
    view.quantity = 1;
    view.problem = None;
}

/// A spinner while a use is on its way, then a brief tick or cross.
fn status_mark(ui: &Ui, id: Id, center: egui::Pos2, jobs: &[Job], player: &str, item: &str) {
    let latest = jobs.iter().filter(|j| j.player == player && j.item == item).max_by_key(|j| j.id);
    let Some(job) = latest else { return };
    if job.status.active() {
        spinner(ui, center, 7.0, if job.status == JobStatus::Running { ACCENT } else { MUTED });
        return;
    }
    let age = job.updated.elapsed();
    if age > FLASH { return; }
    ui.ctx().request_repaint_after(Duration::from_millis(50));
    let t = 1.0 - (age.as_secs_f32() / FLASH.as_secs_f32()).powi(3);
    let pop = ease((age.as_secs_f32() / 0.18).min(1.0));
    let color = if job.status == JobStatus::Done { GREEN } else { RED };
    ui.painter().circle_filled(center, 9.0 * pop, color.linear_multiply(0.18 * t));
    if job.status == JobStatus::Done { tick(ui, center, 9.0 * pop, color.linear_multiply(t)); }
    else { ui.painter().text(center, Align2::CENTER_CENTER, "!", FontId::proportional(12.0 * pop), color.linear_multiply(t)); }
    let _ = id;
}

/// A check mark drawn as strokes; the UI font has no ✓.
fn tick(ui: &Ui, center: egui::Pos2, size: f32, color: Color32) {
    let s = size / 9.0;
    let points = vec![center + vec2(-4.0, 0.2) * s, center + vec2(-1.2, 3.0) * s, center + vec2(4.2, -2.8) * s];
    ui.painter().add(Shape::line(points, Stroke::new(1.8_f32, color)));
}

fn spinner(ui: &Ui, center: egui::Pos2, radius: f32, color: Color32) {
    let time = ui.input(|i| i.time) as f32;
    ui.ctx().request_repaint();
    let start = time * 5.0;
    let points: Vec<egui::Pos2> = (0..=20).map(|i| {
        let angle = start + i as f32 / 20.0 * std::f32::consts::PI * 1.4;
        center + vec2(angle.cos(), angle.sin()) * radius
    }).collect();
    ui.painter().circle_stroke(center, radius, Stroke::new(2.0_f32, color.linear_multiply(0.18)));
    ui.painter().add(Shape::line(points, Stroke::new(2.0_f32, color)));
}

/// An item's icon the way the game draws it: its layers stacked and tinted.
pub fn icon(ui: &Ui, images: &mut Images, id: Id, center: egui::Pos2, size: f32, item: &Item, opacity: f32) {
    if item.layers.is_empty() {
        let texture = images.asset(&item.asset);
        return theme::thumbnail(ui, id.with("icon"), center, size, texture.as_ref(), opacity, 10.0);
    }
    let textures: Vec<_> = item.layers.iter().map(|layer| images.asset(&layer.asset)).collect();
    let loaded = textures.iter().filter(|t| t.is_some()).count();
    let shown = fade(ui, id.with("layers"), loaded == textures.len(), 0.3);
    if loaded < textures.len() {
        // Pulse until every layer is in, so the icon never shows half drawn.
        return theme::thumbnail(ui, id.with("layer-wait"), center, size, None, opacity, 10.0);
    }
    let scale = 0.92 + 0.08 * ease(shown);
    for (layer, texture) in item.layers.iter().zip(&textures) {
        let Some(texture) = texture else { continue };
        let tint = layer.color.unwrap_or(Color32::WHITE).linear_multiply(opacity * shown.max(0.05));
        egui::Image::new(texture).tint(tint)
            .paint_at(ui, Rect::from_center_size(center, vec2(size, size) * layer.scale * scale));
    }
}

/// The item drawer slides in from the right over the grid.
pub fn drawer(app: &mut Dashboard, ctx: &egui::Context, player: Option<&Player>, snap: &Snapshot) {
    // Keep the drawer's copy current, and close it if the item is gone.
    let view = &mut app.pets.items;
    if let Some(key) = view.open.clone() {
        let current = player.and_then(|p| p.items.as_ref()).and_then(|items| items.iter().find(|i| i.key == key));
        let in_use = player.is_some_and(|p| pending(&snap.jobs, &p.key, &key) > 0);
        match current {
            Some(item) => view.shown = Some(item.clone()),
            // Used the last one: leave the drawer up while its result arrives.
            None if in_use => {}
            None => view.open = None,
        }
    }
    let t = ease(ctx.animate_bool_with_time(Id::new("item-drawer"), view.open.is_some(), SMOOTH));
    if t <= 0.001 {
        view.shown = None;
        return;
    }
    let (Some(item), Some(player)) = (view.shown.clone(), player) else { return };
    let screen = ctx.screen_rect();
    let top = 12.0;
    let x = screen.right() - (DRAWER_WIDTH + 12.0) * t;
    egui::Area::new(Id::new("item-drawer-area"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(x, top))
        .show(ctx, |ui| {
            ui.set_opacity(t);
            egui::Frame::none()
                .fill(SURFACE)
                .rounding(18.0)
                .inner_margin(egui::Margin::same(18.0))
                .shadow(egui::Shadow { offset: vec2(-8.0, 12.0), blur: 40.0, spread: 0.0, color: Color32::from_black_alpha(190) })
                .show(ui, |ui| {
                    ui.set_width(DRAWER_WIDTH - 36.0);
                    ui.set_height(screen.height() - top * 2.0 - 36.0);
                    drawer_body(app, ui, player, &item, snap);
                });
        });
}

fn drawer_body(app: &mut Dashboard, ui: &mut Ui, player: &Player, item: &Item, snap: &Snapshot) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 170.0), Sense::hover());
    ui.painter().rect_filled(rect, 14.0, BG);
    icon(ui, &mut app.images, Id::new(("item-drawer", &item.key)), rect.center(), 118.0, item, 1.0);
    let close = Rect::from_min_size(pos2(rect.right() - 38.0, rect.top() + 8.0), vec2(30.0, 30.0));
    let mut close_ui = ui.new_child(egui::UiBuilder::new().max_rect(close));
    if theme::icon_button(&mut close_ui, "×", 30.0).clicked() { app.pets.items.open = None; }

    ui.add_space(14.0);
    ui.label(egui::RichText::new(&item.name).size(20.0).color(TEXT));
    let mut kind = item.kind.clone();
    if let Some(level) = item.level.filter(|_| item.kind == "Potion") { kind += &format!("  ·  Level {}", level as u32); }
    if let Some(tier) = item.tier { kind += &format!("  ·  Tier {}", tier as u32); }
    ui.label(egui::RichText::new(kind).size(12.5).color(kind_color(&item.kind)));
    if !item.description.is_empty() {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(&item.description).size(12.0).color(MUTED));
    }

    let in_use = pending(&snap.jobs, &player.key, &item.key);
    let owned = item.amount.saturating_sub(in_use);
    ui.add_space(12.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
    let half = (row.width() - 8.0) / 2.0;
    for (index, (label, value)) in [("Owned", group(owned as f64)), ("On its way", group(in_use as f64))].iter().enumerate() {
        let tile = Rect::from_min_size(pos2(row.left() + index as f32 * (half + 8.0), row.top()), vec2(half, 58.0));
        ui.painter().rect_filled(tile, 12.0, RAISED);
        theme::text(ui, pos2(tile.left() + 12.0, tile.top() + 17.0), Align2::LEFT_CENTER, half - 24.0, label, 11.0, MUTED);
        theme::text(ui, pos2(tile.left() + 12.0, tile.top() + 38.0), Align2::LEFT_CENTER, half - 24.0, value, 17.0,
            if index == 1 && in_use > 0 { ACCENT } else { TEXT });
    }

    if !item.usable {
        section(ui, "Use");
        ui.label(egui::RichText::new("The game doesn't let this item be used from here.").size(12.0).color(MUTED));
    } else {
        use_controls(app, ui, player, item, owned);
    }

    let mut history: Vec<&Job> = snap.jobs.iter().filter(|j| j.player == player.key && j.item == item.key).collect();
    if !history.is_empty() {
        history.sort_by_key(|j| std::cmp::Reverse(j.id));
        section(ui, "Activity");
        egui::ScrollArea::vertical().id_salt("item-activity").auto_shrink([false, false]).show(ui, |ui| {
            for job in history.into_iter().take(8) { job_row(ui, job); }
        });
    }
}

fn use_controls(app: &mut Dashboard, ui: &mut Ui, player: &Player, item: &Item, owned: u64) {
    section(ui, "Use");
    let view = &mut app.pets.items;
    let max = owned.max(1);
    view.quantity = view.quantity.clamp(1, max);

    // − [amount] +
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if theme::icon_button(ui, "−", 34.0).clicked() { view.quantity = view.quantity.saturating_sub(1).max(1); }
        let mut value = view.quantity as f64;
        let width = ui.available_width() - 40.0;
        ui.add_sized([width, 34.0], egui::DragValue::new(&mut value).range(1.0..=max as f64).speed(0.25).max_decimals(0));
        view.quantity = (value.round() as u64).clamp(1, max);
        if theme::icon_button(ui, "+", 34.0).clicked() { view.quantity = (view.quantity + 1).min(max); }
    });
    ui.add_space(6.0);
    // Quick amounts, as equal chips.
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let presets = [("1", 1), ("10", 10), ("100", 100), ("Max", max)];
    let chip_width = (row.width() - 6.0 * (presets.len() - 1) as f32) / presets.len() as f32;
    for (index, (label, amount)) in presets.into_iter().enumerate() {
        let chip = Rect::from_min_size(pos2(row.left() + index as f32 * (chip_width + 6.0), row.top()), vec2(chip_width, 30.0));
        let enabled = amount <= max;
        let id = Id::new(("quantity-chip", index));
        let response = ui.interact(chip, id, if enabled { Sense::click() } else { Sense::hover() });
        let on = fade(ui, id.with("on"), enabled && view.quantity == amount, QUICK);
        let hover = fade(ui, id.with("hover"), enabled && response.hovered(), QUICK);
        ui.painter().rect_filled(chip, 10.0, mix(mix(RAISED, HOVER, hover), ACCENT.linear_multiply(0.35), on));
        let color = if enabled { mix(MUTED, TEXT, hover.max(on)) } else { FAINT };
        ui.painter().text(chip.center(), Align2::CENTER_CENTER, label, FontId::proportional(12.5), color);
        if response.clicked() { view.quantity = amount; }
        if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand); }
    }
    ui.add_space(10.0);

    let ready = owned > 0 && player.live;
    let label = if !player.live { "Account is offline".to_owned() }
        else if owned == 0 { "None left".to_owned() }
        else { format!("Use {}", group(view.quantity as f64)) };
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter)) && !ui.ctx().wants_keyboard_input();
    if (use_button(ui, &label, ready).clicked() || enter) && ready {
        view.problem = app.bridge.use_item(&player.key, item, view.quantity).err();
    }
    if let Some(problem) = &app.pets.items.problem {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(problem).size(12.0).color(RED));
    }
}

/// The drawer's main action: a full-width accent button that dips when pressed.
fn use_button(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), if enabled { Sense::click() } else { Sense::hover() });
    let hover = fade(ui, response.id.with("hover"), enabled && response.hovered(), QUICK);
    let press = fade(ui, response.id.with("press"), enabled && response.is_pointer_button_down_on(), 0.08);
    let rect = rect.shrink(2.0 * press);
    let fill = if enabled { mix(ACCENT, Color32::from_rgb(160, 145, 255), hover) } else { RAISED };
    ui.painter().rect_filled(rect, 12.0, fill);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(14.0), if enabled { Color32::WHITE } else { MUTED });
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

fn job_row(ui: &mut Ui, job: &Job) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
    ui.painter().rect_filled(row, 10.0, RAISED);
    let mark = pos2(row.left() + 18.0, row.center().y);
    let amount = group(job.quantity as f64);
    let (text, color) = match job.status {
        JobStatus::Queued => { spinner(ui, mark, 6.0, MUTED); (format!("Sending {amount}…"), MUTED) }
        JobStatus::Sent => { spinner(ui, mark, 6.0, MUTED); (format!("Received, using {amount}…"), TEXT) }
        JobStatus::Running => { spinner(ui, mark, 6.0, ACCENT); (format!("Using {amount}…"), TEXT) }
        JobStatus::Done => {
            tick(ui, mark, 9.0, GREEN);
            let took = job.updated.duration_since(job.created).as_secs_f32();
            (format!("Used {}  ·  {took:.1}s", group(job.used.unwrap_or(job.quantity) as f64)), TEXT)
        }
        JobStatus::Failed => {
            ui.painter().text(mark, Align2::CENTER_CENTER, "!", FontId::proportional(13.0), RED);
            (job.error.clone().unwrap_or_else(|| "Failed".into()), RED.linear_multiply(0.9))
        }
    };
    let text_x = row.left() + 34.0;
    theme::text(ui, pos2(text_x, row.center().y), Align2::LEFT_CENTER, row.right() - text_x - 50.0, &text, 12.0, color);
    theme::text(ui, pos2(row.right() - 10.0, row.center().y), Align2::RIGHT_CENTER, 50.0, &ago(job.created.elapsed()), 11.0, FAINT);
    if matches!(job.status, JobStatus::Failed) {
        if let Some(error) = &job.error { ui.interact(row, Id::new(("job", job.id)), Sense::hover()).on_hover_text(error); }
    }
    ui.add_space(6.0);
}

fn ago(elapsed: Duration) -> String {
    match elapsed.as_secs() {
        0..=4 => "now".into(),
        s @ 5..=59 => format!("{s}s"),
        s => format!("{}m", s / 60),
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(12.0);
    ui.label(egui::RichText::new(title.to_uppercase()).size(10.5).color(FAINT));
    ui.add_space(2.0);
}

fn centered(ui: &mut Ui, title: &str, hint: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.35);
        ui.label(egui::RichText::new(title).size(17.0));
        ui.label(egui::RichText::new(hint).color(MUTED));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn counts_uses_still_on_their_way() {
        let job = |player: &str, status| Job {
            id: 1, player: player.into(), item: "Potion|Lucky|1|".into(), quantity: 5,
            status, used: None, error: None, created: Instant::now(), updated: Instant::now(),
        };
        let jobs = [job("a", JobStatus::Queued), job("a", JobStatus::Running), job("a", JobStatus::Done), job("b", JobStatus::Sent)];
        assert_eq!(pending(&jobs, "a", "Potion|Lucky|1|"), 10);
        assert_eq!(pending(&jobs, "b", "Potion|Lucky|1|"), 5);
        assert_eq!(pending(&jobs, "a", "Rune|Fire||1"), 0);
        assert_eq!(roman(4), "IV");
        assert_eq!(roman(12), "12");
    }
}
