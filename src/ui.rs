//! The dashboard view: a small header and one row per player.

use crate::{bridge::{Player, Snapshot}, theme::{self, *}, Dashboard};
use eframe::egui::{self, pos2, vec2, Align, Align2, Layout, Rect, Sense, Stroke, Ui};
use serde_json::Value;

const ROW: f32 = 56.0;
const PAD: f32 = 10.0;
const AVATAR: f32 = 36.0;

/// Horizontal positions shared by the column labels and every row.
struct Columns { name: (f32, f32), egg: (f32, f32), rate: f32, luck: f32 }

impl Columns {
    fn new(row: Rect) -> Self {
        let start = row.left() + PAD + AVATAR + 12.0;
        let luck = row.right() - PAD;
        let rate = luck - 100.0;
        let space = rate - 90.0 - start;
        Columns {
            name: (start, space * 0.55 - 12.0),
            egg: (start + space * 0.55, space * 0.45),
            rate,
            luck,
        }
    }
}

pub fn show(app: &mut Dashboard, ctx: &egui::Context, snap: &Snapshot) {
    header(app, ctx, snap);
    if app.show_config { config_panel(app, ctx, snap); }
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::symmetric(16.0, 0.0)))
        .show(ctx, |ui| players(app, ui, snap));
}

fn header(app: &mut Dashboard, ctx: &egui::Context, snap: &Snapshot) {
    egui::TopBottomPanel::top("header")
        .show_separator_line(false)
        .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin { left: 26.0, right: 16.0, top: 16.0, bottom: 10.0 }))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(8.0, 32.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.5, if snap.connected { GREEN } else { MUTED });
                let count = snap.players.len();
                // Players who stopped reporting don't add to the total.
                let total: f64 = snap.players.iter().filter(|p| p.live).filter_map(|p| p.hatch_rate).sum();
                let plural = if count == 1 { "" } else { "s" };
                ui.label(egui::RichText::new(format!("{count} player{plural} - {} / s", per_second(total))).size(15.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if app.show_config { "Close" } else { "Config" };
                    if theme::button(ui, label, true).clicked() { app.show_config = !app.show_config; }
                    ui.add(egui::TextEdit::singleline(&mut app.search)
                        .hint_text("Search")
                        .margin(egui::Margin::symmetric(10.0, 8.0))
                        .desired_width(160.0));
                });
            });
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
        .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::same(16.0)))
        .show(ctx, |ui| {
            ui.add(egui::TextEdit::multiline(&mut app.config_json)
                .code_editor().desired_rows(5).desired_width(f32::INFINITY)
                .margin(egui::Margin::same(10.0)));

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
            ("No players yet", format!("Waiting for BGSIScript on port {}.", snap.port))
        };
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.35);
            ui.label(egui::RichText::new(title).size(16.0));
            ui.label(egui::RichText::new(hint).color(MUTED));
        });
        return;
    }

    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let columns = Columns::new(rect);
    let y = rect.center().y;
    theme::text(ui, pos2(columns.name.0, y), Align2::LEFT_CENTER, columns.name.1, "Player", 11.0, MUTED);
    theme::text(ui, pos2(columns.egg.0, y), Align2::LEFT_CENTER, columns.egg.1, "Egg", 11.0, MUTED);
    theme::text(ui, pos2(columns.rate, y), Align2::RIGHT_CENTER, 80.0, "Hatch rate", 11.0, MUTED);
    theme::text(ui, pos2(columns.luck, y), Align2::RIGHT_CENTER, 90.0, "Luck", 11.0, MUTED);
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0_f32, LINE));

    ui.spacing_mut().item_spacing.y = 0.0;
    // Only the rows on screen are laid out and request thumbnails.
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW, visible.len(), |ui, range| {
        for player in &visible[range] {
            player_row(app, ui, player);
        }
    });
}

fn player_row(app: &mut Dashboard, ui: &mut Ui, player: &Player) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    if response.hovered() {
        ui.painter().rect_filled(rect.shrink2(vec2(0.0, 2.0)), 8.0, HOVER);
    }
    let columns = Columns::new(rect);
    let y = rect.center().y;
    // Players who stopped reporting are dimmed until they drop off the list.
    let opacity = if player.live { 1.0 } else { 0.4 };
    let (text, muted) = (TEXT.gamma_multiply(opacity), MUTED.gamma_multiply(opacity));

    let avatar = app.images.avatar(&player.id);
    theme::thumbnail(ui, pos2(rect.left() + PAD + AVATAR / 2.0, y), AVATAR, avatar.as_ref(), opacity);

    let (x, width) = columns.name;
    theme::text(ui, pos2(x, y - 9.0), Align2::LEFT_CENTER, width, &player.display_name, 14.0, text);
    theme::text(ui, pos2(x, y + 9.0), Align2::LEFT_CENTER, width, &format!("@{}", player.username), 11.5, muted);

    let (mut x, mut width) = columns.egg;
    if let Some(icon) = app.images.egg(&player.egg_asset) {
        theme::thumbnail(ui, pos2(x + 13.0, y), 26.0, Some(&icon), opacity);
        x += 34.0;
        width -= 34.0;
    }
    let egg = if player.egg.is_empty() { "—" } else { &player.egg };
    theme::text(ui, pos2(x, y), Align2::LEFT_CENTER, width, egg, 13.0, text);

    let rate = player.hatch_rate.map(|r| format!("{} / s", per_second(r))).unwrap_or_else(|| "—".into());
    theme::text(ui, pos2(columns.rate, y), Align2::RIGHT_CENTER, 90.0, &rate, 13.0, text);

    let luck = player.luck.map(group).unwrap_or_else(|| "—".into());
    theme::text(ui, pos2(columns.luck, y), Align2::RIGHT_CENTER, 90.0, &luck, 15.0, text);
}

/// Clients report hatches per minute; show per second, to one decimal.
fn per_second(per_minute: f64) -> String {
    group((per_minute / 60.0 * 10.0).round() / 10.0)
}

/// `1234567.5` becomes `1,234,567.5`, with at most two decimals.
fn group(number: f64) -> String {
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

    #[test]
    fn converts_to_per_second() {
        assert_eq!(super::per_second(15080.0), "251.3");
        assert_eq!(super::per_second(600000.0), "10,000");
    }
}
