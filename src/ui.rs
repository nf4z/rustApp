//! The dashboard view: a header and one row per player. Clicking a player
//! opens their inventory (see `pets`).

use crate::{bridge::{Player, Snapshot}, theme::{self, *}, Dashboard};
use eframe::egui::{self, pos2, vec2, Align, Align2, FontId, Id, Layout, Rect, Sense, Ui};
use serde_json::Value;

const ROW: f32 = 64.0;
const ROW_GAP: f32 = 6.0;
const PAD: f32 = 14.0;
const AVATAR: f32 = 40.0;

/// Horizontal positions shared by the column labels and every row.
struct Columns { name: (f32, f32), egg: (f32, f32), rate: f32, luck: f32 }

impl Columns {
    fn new(row: Rect) -> Self {
        let start = row.left() + PAD + AVATAR + 14.0;
        let luck = row.right() - PAD - 22.0;
        let rate = luck - 110.0;
        let space = rate - 110.0 - start;
        Columns {
            name: (start, space * 0.5 - 12.0),
            egg: (start + space * 0.5, space * 0.5),
            rate,
            luck,
        }
    }
}

pub fn show(app: &mut Dashboard, ctx: &egui::Context, snap: &Snapshot) {
    if app.pets.player.is_some() {
        crate::pets::show(app, ctx, snap);
        return;
    }
    header(app, ctx, snap);
    if app.show_config { config_panel(app, ctx, snap); }
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::symmetric(20.0, 0.0)))
        .show(ctx, |ui| {
            // Cross-fade between the player list and pet search results.
            let searching = app.global.active();
            let t = ease(ui.ctx().animate_bool_with_time(Id::new("global-search-view"), searching, SMOOTH));
            if searching {
                ui.set_opacity(t);
                crate::global::show(app, ui, snap);
            } else {
                ui.set_opacity(1.0 - t);
                players(app, ui, snap);
            }
        });
}

fn header(app: &mut Dashboard, ctx: &egui::Context, snap: &Snapshot) {
    egui::TopBottomPanel::top("header")
        .show_separator_line(false)
        .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin { left: 20.0, right: 20.0, top: 20.0, bottom: 14.0 }))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(egui::RichText::new("Players").size(22.0).color(TEXT));
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
                        if snap.connected { ui.painter().circle_filled(dot.center(), 6.5, GREEN.linear_multiply(0.15)); }
                        ui.painter().circle_filled(dot.center(), 3.5, if snap.connected { GREEN } else { FAINT });
                        let count = snap.players.len();
                        // Players who stopped reporting don't add to the total.
                        let total: f64 = snap.players.iter().filter(|p| p.live).filter_map(|p| p.hatch_rate).sum();
                        let plural = if count == 1 { "" } else { "s" };
                        ui.label(egui::RichText::new(format!("{count} connected account{plural}  ·  {} hatches / min", group(total.round())))
                            .size(12.5).color(MUTED));
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if app.show_config { "Close" } else { "Config" };
                    if theme::button(ui, label, true).clicked() { app.show_config = !app.show_config; }
                    theme::search(ui, &mut app.search, "Search players", 200.0);
                });
            });
            ui.add_space(14.0);
            let pets = theme::search(ui, &mut app.global.query, "Search pets in every inventory", ui.available_width());
            let _ = pets;
            if app.global.active() && ui.input(|i| i.key_pressed(egui::Key::Escape)) { app.global.query.clear(); }
            // Only speak up about updates when something needs attention.
            if let Some(problem) = &app.update_problem { small(ui, problem); }
        });
}

fn small(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(11.0).color(MUTED));
}

fn config_panel(app: &mut Dashboard, ctx: &egui::Context, snap: &Snapshot) {
    egui::TopBottomPanel::bottom("config")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::none().fill(SURFACE).inner_margin(egui::Margin::same(18.0)))
        .show(ctx, |ui| {
            ui.add(egui::TextEdit::multiline(&mut app.config_json)
                .code_editor().desired_rows(5).desired_width(f32::INFINITY)
                .margin(egui::Margin::same(12.0)));

            let parsed = serde_json::from_str::<Value>(&app.config_json);
            let problem = match &parsed {
                Err(error) => Some(format!("Invalid JSON at line {}, column {}", error.line(), error.column())),
                Ok(Value::Object(map)) if !map.is_empty() => None,
                Ok(_) => Some("Enter a non-empty JSON object".to_owned()),
            };
            ui.horizontal(|ui| {
                let ready = problem.is_none() && snap.connected;
                if theme::button(ui, "Send", ready).clicked() {
                    if let Ok(value) = parsed {
                        app.bridge_message = match app.bridge.queue_config(value) {
                            Ok(id) => format!("Command #{id} queued"),
                            Err(error) => error,
                        };
                    }
                }
                if let Some(problem) = &problem {
                    ui.colored_label(RED, problem);
                } else if !snap.connected {
                    small(ui, "Connect a client to send.");
                } else if snap.queued > 0 {
                    small(ui, &format!("{} waiting", snap.queued));
                } else if app.bridge_message.is_empty() {
                    small(ui, "Goes to the next client that checks in.");
                } else {
                    small(ui, &app.bridge_message);
                }
            });
            if let Some(result) = &snap.last_result { small(ui, &format!("Last result: {result}")); }
        });
}

fn players(app: &mut Dashboard, ui: &mut Ui, snap: &Snapshot) {
    let needle = app.search.trim().to_lowercase();
    let visible: Vec<&Player> = snap.players.iter().filter(|p| {
        needle.is_empty()
            || p.display_name.to_lowercase().contains(&needle)
            || p.username.to_lowercase().contains(&needle)
    }).collect();

    if visible.is_empty() {
        let (title, hint) = if !snap.players.is_empty() {
            ("No matches", "Try another name.".to_owned())
        } else if snap.port == 0 {
            ("Bridge could not start", "Ports 17676-17700 are all busy.".to_owned())
        } else {
            ("No players yet", format!("Waiting for larp on port {}.", snap.port))
        };
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.35);
            ui.label(egui::RichText::new(title).size(17.0));
            ui.label(egui::RichText::new(hint).color(MUTED));
        });
        return;
    }

    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let columns = Columns::new(rect);
    let y = rect.center().y;
    for (x, align, width, label) in [
        (columns.name.0, Align2::LEFT_CENTER, columns.name.1, "PLAYER"),
        (columns.egg.0, Align2::LEFT_CENTER, columns.egg.1, "EGG"),
        (columns.rate, Align2::RIGHT_CENTER, 100.0, "HATCHES / MIN"),
        (columns.luck, Align2::RIGHT_CENTER, 100.0, "LUCK"),
    ] {
        theme::text(ui, pos2(x, y), align, width, label, 10.5, FAINT);
    }
    ui.add_space(4.0);

    ui.spacing_mut().item_spacing.y = 0.0;
    // Only the rows on screen are laid out and request thumbnails.
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW + ROW_GAP, visible.len(), |ui, range| {
        for player in &visible[range] {
            player_row(app, ui, player);
        }
    });
}

fn player_row(app: &mut Dashboard, ui: &mut Ui, player: &Player) {
    let (slot, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW + ROW_GAP), Sense::click());
    let rect = Rect::from_min_size(slot.min, vec2(slot.width(), ROW));
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() { app.pets.open(player); }
    let hover = fade(ui, Id::new(("player-row", &player.key)), response.hovered(), QUICK);
    ui.painter().rect_filled(rect, 14.0, mix(SURFACE, RAISED, hover));

    let columns = Columns::new(rect);
    let y = rect.center().y;
    // Players who stopped reporting are dimmed until they drop off the list.
    let opacity = if player.live { 1.0 } else { 0.4 };
    let (text, muted) = (TEXT.linear_multiply(opacity), MUTED.linear_multiply(opacity));

    let avatar = app.images.avatar(&player.id);
    let center = pos2(rect.left() + PAD + AVATAR / 2.0, y);
    ui.painter().circle_filled(center, AVATAR / 2.0, RAISED);
    theme::thumbnail(ui, Id::new(("avatar", &player.id)), center, AVATAR, avatar.as_ref(), opacity, AVATAR / 2.0);
    if player.live {
        ui.painter().circle_filled(center + vec2(14.0, 14.0), 6.0, mix(SURFACE, RAISED, hover));
        ui.painter().circle_filled(center + vec2(14.0, 14.0), 3.5, GREEN);
    }

    let (x, width) = columns.name;
    theme::text(ui, pos2(x, y - 9.0), Align2::LEFT_CENTER, width, &player.display_name, 14.5, text);
    theme::text(ui, pos2(x, y + 10.0), Align2::LEFT_CENTER, width, &format!("@{}", player.username), 12.0, muted);

    let (mut x, mut width) = columns.egg;
    if let Some(icon) = app.images.egg(&player.egg_asset, &player.egg) {
        theme::thumbnail(ui, Id::new(("egg", &player.key)), pos2(x + 14.0, y), 28.0, Some(&icon), opacity, 6.0);
        x += 36.0;
        width -= 36.0;
    }
    let egg = if player.egg.is_empty() { "Idle" } else { &player.egg };
    theme::text(ui, pos2(x, y), Align2::LEFT_CENTER, width, egg, 13.0, if player.egg.is_empty() { muted } else { text });

    let rate = player.hatch_rate.map(|r| group(r.round())).unwrap_or_else(|| "—".into());
    theme::text(ui, pos2(columns.rate, y), Align2::RIGHT_CENTER, 100.0, &rate, 14.0, text);

    let luck = player.luck.map(|l| format!("{}%", group(l))).unwrap_or_else(|| "—".into());
    theme::text(ui, pos2(columns.luck, y), Align2::RIGHT_CENTER, 100.0, &luck, 14.0, text);

    // A chevron that slides in on hover says the row opens something.
    let chevron_x = rect.right() - PAD - 4.0 + 4.0 * (1.0 - hover);
    ui.painter().text(pos2(chevron_x, y - 1.0), Align2::RIGHT_CENTER, "›", FontId::proportional(20.0), mix(FAINT, TEXT, hover));
}

/// `1234567.5` becomes `1,234,567.5`, with at most two decimals.
pub fn group(number: f64) -> String {
    let fixed = format!("{:.2}", number.abs());
    let (integer, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let mut out = String::from(if number < 0.0 { "-" } else { "" });
    for (index, digit) in integer.chars().enumerate() {
        if index > 0 && (integer.len() - index) % 3 == 0 { out.push(','); }
        out.push(digit);
    }
    let fraction = fraction.trim_end_matches('0');
    if !fraction.is_empty() { out.push('.'); out.push_str(fraction); }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn groups_thousands() {
        assert_eq!(super::group(0.0), "0");
        assert_eq!(super::group(15080.0), "15,080");
        assert_eq!(super::group(-52376.661), "-52,376.66");
    }
}
