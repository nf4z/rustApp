//! One player's inventory: search, rarity and variant filters, a grid of pets
//! that only loads what is on screen, and a drawer for the clicked pet.

use crate::{
    bridge::{Player, Snapshot},
    images::Images,
    inventory::{Filter, Inventory, Pet, Sort, RARITIES},
    theme::{self, *},
    ui::group,
    Dashboard,
};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Rect, Sense, Stroke, Ui};
use std::sync::Arc;

const CARD_MIN_WIDTH: f32 = 128.0;
const CARD_HEIGHT: f32 = 152.0;
const GAP: f32 = 12.0;
const PET_IMAGE: f32 = 84.0;
const DRAWER_WIDTH: f32 = 320.0;

#[derive(Default)]
pub struct PetView {
    /// The player whose inventory is open, by bridge key.
    pub player: Option<String>,
    filter: Filter,
    /// The pet whose details are open, by stack key.
    open: Option<String>,
    /// The last pet shown in the drawer, kept so it can slide out.
    shown: Option<Pet>,
    /// Filtering a few thousand stacks is cheap, but not free every frame.
    cache: Option<(usize, Filter, Arc<Vec<usize>>)>,
    /// When the view opened, for its fade-in.
    opened_at: Option<f64>,
    /// Pets or items.
    pub section: Section,
    pub items: crate::itemview::ItemView,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Section { #[default] Pets, Items }

impl PetView {
    pub fn open(&mut self, player: &Player) {
        *self = PetView { player: Some(player.key.clone()), ..Default::default() };
    }

    /// Opens `player`'s inventory searched for `search`, with one pet's details showing.
    pub fn open_at(&mut self, player: &str, search: &str, pet: &str) {
        *self = PetView {
            player: Some(player.to_owned()),
            filter: Filter { search: search.to_owned(), ..Default::default() },
            open: Some(pet.to_owned()),
            ..Default::default()
        };
    }

    fn visible(&mut self, inventory: &Arc<Inventory>) -> Arc<Vec<usize>> {
        let id = Arc::as_ptr(inventory) as usize;
        match &self.cache {
            Some((cached, filter, hits)) if *cached == id && *filter == self.filter => hits.clone(),
            _ => {
                let hits = Arc::new(self.filter.apply(inventory));
                self.cache = Some((id, self.filter.clone(), hits.clone()));
                hits
            }
        }
    }
}

pub fn show(app: &mut Dashboard, ctx: &egui::Context, snap: &Snapshot) {
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !app.pets.items.close_drawer() && app.pets.open.take().is_none() {
        app.pets.player = None;
    }
    let key = app.pets.player.clone().unwrap_or_default();
    let player = snap.players.iter().find(|p| p.key == key);
    let inventory = player.and_then(|p| p.inventory.clone());
    header_bar(app, ctx, player, inventory.as_deref());

    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin { left: 20.0, right: 20.0, top: 6.0, bottom: 0.0 }))
        .show(ctx, |ui| {
            // Fade the whole view in when it opens.
            let now = ui.input(|i| i.time);
            let opened = *app.pets.opened_at.get_or_insert(now);
            let t = ((now - opened) as f32 / SMOOTH).min(1.0);
            if t < 1.0 { ui.ctx().request_repaint(); }
            ui.set_opacity(ease(t));
            if app.pets.section == Section::Items {
                return match player {
                    Some(player) => crate::itemview::show(app, ui, player, snap),
                    None => centered(ui, "Player went offline", "Their items are cleared once they stop reporting."),
                };
            }
            let Some(inventory) = &inventory else {
                let (title, hint) = if player.is_none() {
                    ("Player went offline", "Their inventory is cleared once they stop reporting.")
                } else {
                    ("Waiting for inventory", "Larp sends it a few minutes after connecting, then again whenever it changes.")
                };
                return centered(ui, title, hint);
            };
            let visible = app.pets.visible(inventory);
            if visible.is_empty() {
                let hint = if inventory.pets.is_empty() { "This inventory is empty." } else { "Try another search or filter." };
                return centered(ui, "No pets match", hint);
            }
            grid(app, ui, inventory, &visible);
        });

    if let Some(inventory) = &inventory {
        let open = app.pets.open.as_ref().and_then(|k| inventory.pets.iter().find(|p| &p.key == k)).cloned();
        if open.is_none() { app.pets.open = None; }
        if open.is_some() { app.pets.shown = open; }
    } else {
        app.pets.open = None;
    }
    if app.pets.section == Section::Items {
        app.pets.open = None;
    } else {
        app.pets.items.close_drawer();
    }
    drawer(app, ctx);
    crate::itemview::drawer(app, ctx, player, snap);
}

fn header_bar(app: &mut Dashboard, ctx: &egui::Context, player: Option<&Player>, inventory: Option<&Inventory>) {
    egui::TopBottomPanel::top("inventory-header")
        .show_separator_line(false)
        .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin { left: 20.0, right: 20.0, top: 18.0, bottom: 12.0 }))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if theme::icon_button(ui, "‹", 36.0).clicked() { app.pets.player = None; }
                ui.add_space(4.0);
                let Some(player) = player else { return };
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                let avatar = app.images.avatar(&player.id);
                let center = pos2(rect.left() + 20.0, rect.center().y);
                ui.painter().circle_filled(center, 20.0, RAISED);
                theme::thumbnail(ui, Id::new(("avatar", &player.id)), center, 40.0, avatar.as_ref(), 1.0, 20.0);

                let mut right = rect.right();
                // Pets or items, at the far right.
                let sections = [(Section::Pets, "Pets"), (Section::Items, "Items")];
                let switch = Rect::from_min_max(pos2(right - 150.0, rect.top()), rect.max);
                let mut switch_ui = ui.new_child(egui::UiBuilder::new().max_rect(switch).layout(egui::Layout::right_to_left(egui::Align::Center)));
                theme::segmented(&mut switch_ui, "inventory-section", &mut app.pets.section, &sections);
                right = switch_ui.min_rect().left() - 10.0;
                if let Some(items) = player.items.as_ref().filter(|_| app.pets.section == Section::Items) {
                    let total: u64 = items.iter().map(|i| i.amount).sum();
                    for (value, label) in [(group(items.len() as f64), "kinds"), (group(total as f64), "items")] {
                        right -= stat_chip(ui, pos2(right, rect.center().y), &value, label) + 8.0;
                    }
                } else if let Some(inv) = inventory {
                    for (value, label) in [
                        (ago(inv.received.elapsed().as_secs()), ""),
                        (group(inv.pets.len() as f64), "stacks"),
                        (group(inv.total as f64), "pets"),
                    ] {
                        right -= stat_chip(ui, pos2(right, rect.center().y), &value, label) + 8.0;
                    }
                }
                let x = rect.left() + 52.0;
                let width = right - x - 8.0;
                theme::text(ui, pos2(x, rect.center().y - 9.0), Align2::LEFT_CENTER, width, &player.display_name, 17.0, TEXT);
                theme::text(ui, pos2(x, rect.center().y + 11.0), Align2::LEFT_CENTER, width, &format!("@{}", player.username), 12.0, MUTED);
            });
            if app.pets.section == Section::Items {
                if let Some(items) = player.and_then(|p| p.items.clone()) {
                    ui.add_space(10.0);
                    crate::itemview::controls(&mut app.pets.items, ui, &items);
                }
                return;
            }
            let Some(inventory) = inventory else { return };
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let filter = &mut app.pets.filter;
                let sorts: Vec<(Sort, &str)> = Sort::ALL.iter().map(|s| (*s, s.label())).collect();
                let search_width = (ui.available_width() - 230.0).max(160.0);
                theme::search(ui, &mut filter.search, "Search pets, enchants, variants", search_width);
                ui.add_space(ui.available_width() - 214.0);
                theme::segmented(ui, "pet-sort", &mut filter.sort, &sorts);
            });
            ui.add_space(8.0);
            filters(&mut app.pets.filter, &app.images, ui, inventory);
        });
}

/// A value with a quiet label, right-aligned at `right`. Returns its width.
fn stat_chip(ui: &Ui, right_center: egui::Pos2, value: &str, label: &str) -> f32 {
    let value_galley = ui.painter().layout_no_wrap(value.to_owned(), FontId::proportional(13.0), TEXT);
    let label_galley = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(11.5), MUTED);
    let gap = if label.is_empty() { 0.0 } else { 5.0 };
    let width = value_galley.size().x + gap + label_galley.size().x + 24.0;
    let rect = Rect::from_min_size(pos2(right_center.x - width, right_center.y - 15.0), vec2(width, 30.0));
    ui.painter().rect_filled(rect, 15.0, SURFACE);
    let y = rect.center().y;
    let vx = rect.left() + 12.0;
    ui.painter().galley(pos2(vx, y - value_galley.size().y / 2.0), value_galley.clone(), TEXT);
    ui.painter().galley(pos2(vx + value_galley.size().x + gap, y - label_galley.size().y / 2.0), label_galley, MUTED);
    width
}

fn filters(filter: &mut Filter, _images: &Images, ui: &mut Ui, inventory: &Inventory) {
    let counts = inventory.rarity_counts();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        if theme::pill(ui, "All", Some(inventory.pets.len()), filter.rarities == 0, &Paint::Solid(TEXT)).clicked() {
            filter.rarities = 0;
        }
        // Only rarities this player owns, rarest first.
        for rank in (0..RARITIES.len()).rev().filter(|&r| counts[r] > 0) {
            let on = filter.rarities & (1 << rank) != 0;
            if theme::pill(ui, RARITIES[rank], Some(counts[rank]), on, &rarity_paint(Some(rank))).clicked() {
                filter.rarities ^= 1 << rank;
            }
        }
    });
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        for (label, flag) in [
            ("Super", &mut filter.super_),
            ("Shiny", &mut filter.shiny),
            ("Mythic", &mut filter.mythic),
            ("XL", &mut filter.xl),
            ("Equipped", &mut filter.equipped),
        ] {
            let paint = match label { "Equipped" => Paint::Solid(GREEN), "XL" => Paint::Solid(TEXT), _ => variant_paint(label) };
            if theme::pill(ui, label, None, *flag, &paint).clicked() { *flag = !*flag; }
        }
        let narrowed = filter.is_narrowed();
        let clear = ui.ctx().animate_bool_with_time(Id::new("clear-filters"), narrowed, QUICK);
        if clear > 0.0 {
            ui.add_space(4.0);
            ui.set_opacity(clear);
            if theme::pill(ui, "Clear all", None, false, &Paint::Solid(RED)).clicked() && narrowed {
                *filter = Filter { sort: filter.sort, ..Default::default() };
            }
        }
    });
}

fn grid(app: &mut Dashboard, ui: &mut Ui, inventory: &Inventory, visible: &[usize]) {
    ui.add_space(4.0);
    let label = if visible.len() == inventory.pets.len() { format!("{} stacks", group(visible.len() as f64)) }
        else { format!("Showing {} of {} stacks", group(visible.len() as f64), group(inventory.pets.len() as f64)) };
    ui.label(egui::RichText::new(label).size(11.5).color(FAINT));
    ui.add_space(2.0);

    let width = ui.available_width();
    let columns = (((width + GAP) / (CARD_MIN_WIDTH + GAP)).floor() as usize).max(1);
    let card_width = (width - GAP * (columns - 1) as f32) / columns as f32;
    let rows = visible.len().div_ceil(columns);
    ui.spacing_mut().item_spacing.y = 0.0;
    // Only rows on screen are laid out, so only their pets ask for images.
    egui::ScrollArea::vertical().id_salt("pet-grid").auto_shrink([false, false])
        .show_rows(ui, CARD_HEIGHT + GAP, rows, |ui, range| {
            for row in range {
                let (rect, _) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT + GAP), Sense::hover());
                for column in 0..columns {
                    let Some(&index) = visible.get(row * columns + column) else { break };
                    let min = pos2(rect.left() + column as f32 * (card_width + GAP), rect.top() + 4.0);
                    card(app, ui, &inventory.pets[index], Rect::from_min_size(min, vec2(card_width, CARD_HEIGHT)));
                }
            }
        });
}

fn card(app: &mut Dashboard, ui: &mut Ui, pet: &Pet, rect: Rect) {
    let id = Id::new(("pet", &pet.key));
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let selected = app.pets.open.as_deref() == Some(pet.key.as_str());
    if response.clicked() {
        app.pets.open = if selected { None } else { Some(pet.key.clone()) };
    }
    let hover = fade(ui, id.with("hover"), response.hovered(), QUICK);
    let picked = fade(ui, id.with("picked"), selected, QUICK);
    let paint = rarity_paint(pet.rank);
    // Hovering lifts the card a little.
    let rect = rect.translate(vec2(0.0, -3.0 * ease(hover)));
    ui.painter().rect_filled(rect, 16.0, mix(SURFACE, RAISED, hover.max(picked)));
    if picked > 0.0 {
        ui.painter().rect_stroke(rect, 16.0, Stroke::new(1.5_f32, paint.base().linear_multiply(0.8 * picked)));
    }

    let image_center = pos2(rect.center().x, rect.top() + 14.0 + PET_IMAGE / 2.0);
    if pet.asset.is_empty() {
        ui.painter().text(image_center, Align2::CENTER_CENTER, "?", FontId::proportional(28.0), FAINT);
    } else {
        let image = app.images.asset(&pet.asset);
        theme::thumbnail(ui, id, image_center, PET_IMAGE * (1.0 + 0.06 * ease(hover)), image.as_ref(), 1.0, 10.0);
    }

    let inner = rect.width() - 20.0;
    let name_y = rect.top() + 28.0 + PET_IMAGE;
    theme::text(ui, pos2(rect.center().x, name_y), Align2::CENTER_CENTER, inner, &pet.name, 13.5, TEXT);
    // Variants then rarity, colored the way the game colors them.
    let variants: Vec<(&str, Paint)> = pet.variants().into_iter().map(|v| (v, variant_paint(v))).collect();
    let mut words: Vec<(&str, &Paint)> = variants.iter().map(|(v, p)| (*v, p)).collect();
    words.push((pet.rarity.as_str(), &paint));
    theme::paint_words(ui, pos2(rect.center().x, name_y + 19.0), inner, &words, 12.0);
}

/// The pet drawer slides in from the right over the grid.
fn drawer(app: &mut Dashboard, ctx: &egui::Context) {
    let t = ease(ctx.animate_bool_with_time(Id::new("pet-drawer"), app.pets.open.is_some(), SMOOTH));
    if t <= 0.001 {
        app.pets.shown = None;
        return;
    }
    let Some(pet) = app.pets.shown.clone() else { return };
    let screen = ctx.screen_rect();
    let top = 12.0;
    let x = screen.right() - (DRAWER_WIDTH + 12.0) * t;
    egui::Area::new(Id::new("pet-drawer-area"))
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
                    drawer_body(app, ui, &pet);
                });
        });
}

fn drawer_body(app: &mut Dashboard, ui: &mut Ui, pet: &Pet) {
    let paint = rarity_paint(pet.rank);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 190.0), Sense::hover());
    ui.painter().rect_filled(rect, 14.0, BG);
    let image = app.images.asset(&pet.asset);
    theme::thumbnail(ui, Id::new(("drawer", &pet.key)), rect.center(), 140.0, image.as_ref(), 1.0, 14.0);
    let close = Rect::from_min_size(pos2(rect.right() - 38.0, rect.top() + 8.0), vec2(30.0, 30.0));
    let mut close_ui = ui.new_child(egui::UiBuilder::new().max_rect(close));
    if theme::icon_button(&mut close_ui, "×", 30.0).clicked() { app.pets.open = None; }
    let mut badge_x = rect.left() + 10.0;
    for badge in [app.images.rarity(&pet.rarity), pet.super_.then(|| app.images.rarity("super")).flatten()].into_iter().flatten() {
        egui::Image::new(&badge).paint_at(ui, Rect::from_min_size(pos2(badge_x, rect.top() + 10.0), vec2(44.0, 44.0)));
        badge_x += 40.0;
    }

    ui.add_space(14.0);
    ui.label(egui::RichText::new(&pet.name).size(20.0).color(TEXT));
    ui.add_space(2.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let variants: Vec<(&str, Paint)> = pet.variants().into_iter().map(|v| (v, variant_paint(v))).collect();
    let mut x = line.left();
    for (word, word_paint) in variants.iter().map(|(v, p)| (*v, p)).chain([(pet.rarity.as_str(), &paint)]) {
        theme::paint_text(ui, pos2(x, line.center().y), Align2::LEFT_CENTER, line.right() - x, word, 14.0, word_paint);
        x += theme::paint_width(ui, word, 14.0) + 5.0;
    }

    egui::ScrollArea::vertical().id_salt("pet-drawer-scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.add_space(14.0);
        let mut tiles = vec![("Owned".to_owned(), group(pet.amount as f64))];
        tiles.push(("Equipped".to_owned(), group(pet.equipped as f64)));
        tiles.extend(pet.stats.iter().map(|(name, value)| (name.clone(), short_f(*value))));
        stat_tiles(ui, &tiles);

        section(ui, "Enchants");
        if pet.enchants.is_empty() {
            let hint = if pet.rank.is_some_and(|r| r >= 5) || pet.super_ { "No enchants" }
                else { "Larp only reports enchants on Secret-or-rarer and Super pets." };
            ui.label(egui::RichText::new(hint).size(12.0).color(MUTED));
        }
        for enchant in &pet.enchants {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            ui.painter().rect_filled(row, 10.0, RAISED);
            ui.painter().rect_filled(Rect::from_min_size(pos2(row.left() + 10.0, row.center().y - 7.0), vec2(3.0, 14.0)), 2.0, ACCENT);
            theme::text(ui, pos2(row.left() + 22.0, row.center().y), Align2::LEFT_CENTER, row.width() - 30.0, enchant, 13.0, TEXT);
            ui.add_space(6.0);
        }
        if pet.stats.is_empty() {
            section(ui, "Stats");
            ui.label(egui::RichText::new("Not reported by this version of larp.").size(12.0).color(MUTED));
        }
    });
}

/// Two-column tiles: a quiet label over a large value.
fn stat_tiles(ui: &mut Ui, tiles: &[(String, String)]) {
    let width = (ui.available_width() - 8.0) / 2.0;
    for pair in tiles.chunks(2) {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
        for (column, (label, value)) in pair.iter().enumerate() {
            let tile = Rect::from_min_size(pos2(row.left() + column as f32 * (width + 8.0), row.top()), vec2(width, 58.0));
            ui.painter().rect_filled(tile, 12.0, RAISED);
            theme::text(ui, pos2(tile.left() + 12.0, tile.top() + 17.0), Align2::LEFT_CENTER, width - 24.0, label, 11.0, MUTED);
            theme::text(ui, pos2(tile.left() + 12.0, tile.top() + 38.0), Align2::LEFT_CENTER, width - 24.0, value, 17.0, TEXT);
        }
        ui.add_space(8.0);
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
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

fn ago(seconds: u64) -> String {
    match seconds {
        0..=9 => "Just now".into(),
        10..=59 => format!("{seconds}s ago"),
        60..=3599 => format!("{}m ago", seconds / 60),
        _ => format!("{}h ago", seconds / 3600),
    }
}

/// `12345` becomes `12.3K`; small numbers stay exact.
fn short_f(n: f64) -> String {
    let abs = n.abs();
    let (value, suffix) = if abs >= 1e12 { (n / 1e12, "T") } else if abs >= 1e9 { (n / 1e9, "B") }
        else if abs >= 1e6 { (n / 1e6, "M") } else if abs >= 1e4 { (n / 1e3, "K") } else { return group(n) };
    let text = format!("{value:.1}");
    format!("{}{suffix}", text.trim_end_matches(".0"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn shortens_large_numbers() {
        assert_eq!(super::short_f(250.0), "250");
        assert_eq!(super::short_f(12_345.0), "12.3K");
        assert_eq!(super::short_f(2_000_000.0), "2M");
        assert_eq!(super::short_f(1_250.5), "1,250.5");
    }
}
