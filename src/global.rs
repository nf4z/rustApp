//! One search over every connected account's pets. Matching stacks are merged
//! by pet (name, rarity and variants), with who owns how many under each.

use crate::{
    bridge::{Player, Snapshot},
    inventory::{self, Pet},
    theme::{self, *},
    ui::group,
    Dashboard,
};
use eframe::egui::{self, pos2, vec2, Align2, Id, Rect, Sense, Stroke, Ui};
use std::{collections::{HashMap, HashSet}, sync::Arc};

const ROW: f32 = 64.0;
const OWNER_ROW: f32 = 44.0;
const GAP: f32 = 6.0;
const PAD: f32 = 14.0;
const IMAGE: f32 = 44.0;
/// Enough for any useful search; a one-letter query shouldn't lay out thousands.
const MAX_HITS: usize = 400;
const STACKED_AVATARS: usize = 5;

pub struct Owner {
    pub player: String,
    pub id: String,
    pub display_name: String,
    pub username: String,
    pub amount: u64,
    /// The owner's first matching stack, opened when they are clicked.
    pub stack: String,
}

pub struct Hit {
    /// The first stack found, for its name, rarity and image.
    pub pet: Pet,
    pub total: u64,
    /// Most copies first.
    pub owners: Vec<Owner>,
}

#[derive(Default)]
pub struct Results {
    pub hits: Vec<Hit>,
    /// Matches before `MAX_HITS` cut the list.
    pub found: usize,
    pub accounts: usize,
    /// Accounts whose inventory has arrived.
    pub searched: usize,
}

pub fn find(query: &str, players: &[Player]) -> Results {
    let words = inventory::words(query);
    let mut results = Results::default();
    if words.is_empty() { return results; }
    let mut index: HashMap<(&str, &str, Vec<&str>), usize> = HashMap::new();
    let mut accounts = HashSet::new();
    for player in players {
        let Some(inventory) = &player.inventory else { continue };
        results.searched += 1;
        for pet in inventory.pets.iter().filter(|p| p.matches(&words)) {
            accounts.insert(player.key.as_str());
            let key = (pet.name.as_str(), pet.rarity.as_str(), pet.variants());
            let at = *index.entry(key).or_insert_with(|| {
                results.hits.push(Hit { pet: pet.clone(), total: 0, owners: Vec::new() });
                results.hits.len() - 1
            });
            let hit = &mut results.hits[at];
            hit.total += pet.amount;
            match hit.owners.iter_mut().find(|o| o.player == player.key) {
                Some(owner) => owner.amount += pet.amount,
                None => hit.owners.push(Owner {
                    player: player.key.clone(),
                    id: player.id.clone(),
                    display_name: player.display_name.clone(),
                    username: player.username.clone(),
                    amount: pet.amount,
                    stack: pet.key.clone(),
                }),
            }
        }
    }
    results.accounts = accounts.len();
    results.found = results.hits.len();
    results.hits.sort_by(|a, b| b.pet.tier().cmp(&a.pet.tier())
        .then(b.total.cmp(&a.total))
        .then_with(|| a.pet.name.cmp(&b.pet.name)));
    results.hits.truncate(MAX_HITS);
    for hit in &mut results.hits {
        hit.owners.sort_by(|a, b| b.amount.cmp(&a.amount).then_with(|| a.username.cmp(&b.username)));
    }
    results
}

#[derive(Default)]
pub struct GlobalSearch {
    pub query: String,
    /// Pets whose owner list is open, by stack key of their first stack.
    expanded: HashSet<String>,
    /// Searching every inventory each frame is wasteful; this redoes it only
    /// when the query or an inventory changes.
    cache: Option<(String, Vec<usize>, Arc<Results>)>,
}

impl GlobalSearch {
    pub fn active(&self) -> bool { !self.query.trim().is_empty() }

    fn results(&mut self, players: &[Player]) -> Arc<Results> {
        let query = self.query.trim().to_lowercase();
        let inventories: Vec<usize> = players.iter()
            .map(|p| p.inventory.as_ref().map_or(0, |i| Arc::as_ptr(i) as usize)).collect();
        if let Some((q, inv, results)) = &self.cache {
            if *q == query && *inv == inventories { return results.clone(); }
        }
        if self.cache.as_ref().is_some_and(|(q, ..)| *q != query) { self.expanded.clear(); }
        let results = Arc::new(find(&query, players));
        self.cache = Some((query, inventories, results.clone()));
        results
    }
}

pub fn show(app: &mut Dashboard, ui: &mut Ui, snap: &Snapshot) {
    let results = app.global.results(&snap.players);
    if results.searched == 0 {
        let hint = if snap.players.is_empty() { "No accounts are connected." }
            else { "Larp sends inventories a few minutes after connecting." };
        return centered(ui, "No inventories yet", hint);
    }
    if results.hits.is_empty() {
        return centered(ui, "No pets match", "Search by name, rarity, variant or enchant.");
    }

    let pets = if results.found == 1 { "pet" } else { "pets" };
    let accounts = if results.accounts == 1 { "account" } else { "accounts" };
    let mut summary = format!("{} {pets} on {} {accounts}", group(results.found as f64), results.accounts);
    if results.found > results.hits.len() { summary += &format!("  ·  showing the top {}", results.hits.len()); }
    if results.searched < snap.players.len() {
        summary += &format!("  ·  {} of {} inventories loaded", results.searched, snap.players.len());
    }
    ui.label(egui::RichText::new(summary).size(11.5).color(FAINT));
    ui.add_space(4.0);

    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt("global-results").auto_shrink([false, false]).show(ui, |ui| {
        for hit in &results.hits { hit_row(app, ui, hit); }
        ui.add_space(12.0);
    });
}

fn hit_row(app: &mut Dashboard, ui: &mut Ui, hit: &Hit) {
    let id = Id::new(("global-hit", &hit.pet.key));
    let open = app.global.expanded.contains(&hit.pet.key);
    let t = ease(fade(ui, id.with("open"), open, SMOOTH));
    let extra = (hit.owners.len() as f32 * OWNER_ROW + 8.0) * t;
    let width = ui.available_width();
    let (slot, _) = ui.allocate_exact_size(vec2(width, ROW + extra + GAP), Sense::hover());
    // Rows scrolled out of view draw nothing and ask for no images.
    if !ui.is_rect_visible(slot) { return; }

    let head = Rect::from_min_size(slot.min, vec2(width, ROW));
    let response = ui.interact(head, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        if open { app.global.expanded.remove(&hit.pet.key); } else { app.global.expanded.insert(hit.pet.key.clone()); }
    }
    let hover = fade(ui, id.with("hover"), response.hovered(), QUICK);
    let fill = mix(SURFACE, RAISED, hover.max(t * 0.6));
    let card = Rect::from_min_size(slot.min, vec2(width, ROW + extra));
    ui.painter().rect_filled(card, 14.0, fill);

    let y = head.center().y;
    let image_center = pos2(head.left() + PAD + IMAGE / 2.0, y);
    if hit.pet.asset.is_empty() {
        ui.painter().rect_filled(Rect::from_center_size(image_center, vec2(IMAGE, IMAGE)), 10.0, RAISED);
    } else {
        let image = app.images.asset(&hit.pet.asset);
        theme::thumbnail(ui, id.with("image"), image_center, IMAGE, image.as_ref(), 1.0, 10.0);
    }

    // Right side: total owned, then the owners' avatars stacked to its left.
    let chevron_x = head.right() - PAD - 6.0;
    let total_right = chevron_x - 22.0;
    theme::text(ui, pos2(total_right, y - 8.0), Align2::RIGHT_CENTER, 120.0, &group(hit.total as f64), 15.0, TEXT);
    theme::text(ui, pos2(total_right, y + 11.0), Align2::RIGHT_CENTER, 120.0, "owned", 11.0, MUTED);
    let total_width = theme::paint_width(ui, &group(hit.total as f64), 15.0).max(36.0);
    let avatars_right = total_right - total_width - 22.0;
    let avatars_left = avatar_stack(app, ui, hit, pos2(avatars_right, y), fill, 1.0 - t);

    let text_x = image_center.x + IMAGE / 2.0 + 14.0;
    let text_width = (avatars_left.min(avatars_right) - 16.0 - text_x).max(40.0);
    theme::text(ui, pos2(text_x, y - 9.0), Align2::LEFT_CENTER, text_width, &hit.pet.name, 14.5, TEXT);
    let paint = rarity_paint(hit.pet.rank);
    let variants: Vec<(&str, Paint)> = hit.pet.variants().into_iter().map(|v| (v, variant_paint(v))).collect();
    let mut x = text_x;
    for (word, word_paint) in variants.iter().map(|(v, p)| (*v, p)).chain([(hit.pet.rarity.as_str(), &paint)]) {
        if x >= text_x + text_width { break; }
        theme::paint_text(ui, pos2(x, y + 10.0), Align2::LEFT_CENTER, text_x + text_width - x, word, 12.0, word_paint);
        x += theme::paint_width(ui, word, 12.0) + 5.0;
    }

    chevron(ui, pos2(chevron_x, y), t, mix(FAINT, TEXT, hover.max(t)));

    if t > 0.01 {
        let clip = Rect::from_min_max(pos2(card.left(), head.bottom()), card.max);
        let mut list = ui.new_child(egui::UiBuilder::new().max_rect(clip));
        list.set_clip_rect(clip.intersect(ui.clip_rect()));
        list.set_opacity(t);
        list.painter().line_segment([pos2(clip.left() + PAD, clip.top()), pos2(clip.right() - PAD, clip.top())],
            Stroke::new(1.0_f32, HOVER));
        for (index, owner) in hit.owners.iter().enumerate() {
            let row = Rect::from_min_size(pos2(clip.left() + 6.0, clip.top() + 4.0 + index as f32 * OWNER_ROW),
                vec2(clip.width() - 12.0, OWNER_ROW));
            owner_row(app, &mut list, hit, owner, row);
        }
    }
}

/// Up to `STACKED_AVATARS` overlapping avatars ending at `right_center`, then
/// a count of the rest. Returns the left edge.
fn avatar_stack(app: &mut Dashboard, ui: &Ui, hit: &Hit, right_center: egui::Pos2, ring: egui::Color32, opacity: f32) -> f32 {
    const SIZE: f32 = 28.0;
    const STEP: f32 = 18.0;
    let shown = hit.owners.len().min(STACKED_AVATARS);
    let rest = hit.owners.len() - shown;
    let mut right = right_center.x;
    if rest > 0 {
        let label = format!("+{rest}");
        let w = theme::paint_width(ui, &label, 11.5) + 14.0;
        let pill = Rect::from_min_size(pos2(right - w, right_center.y - SIZE / 2.0), vec2(w, SIZE));
        ui.painter().rect_filled(pill, SIZE / 2.0, HOVER.linear_multiply(opacity));
        ui.painter().text(pill.center(), Align2::CENTER_CENTER, label, egui::FontId::proportional(11.5), MUTED.linear_multiply(opacity));
        right = pill.left() - 4.0;
    }
    if opacity <= 0.01 || shown == 0 { return right; }
    // Drawn right to left so the biggest owner sits on top at the left.
    for (index, owner) in hit.owners[..shown].iter().enumerate().rev() {
        let center = pos2(right - SIZE / 2.0 - (shown - 1 - index) as f32 * STEP, right_center.y);
        ui.painter().circle_filled(center, SIZE / 2.0 + 2.0, ring.linear_multiply(opacity));
        ui.painter().circle_filled(center, SIZE / 2.0, RAISED.linear_multiply(opacity));
        let avatar = app.images.avatar(&owner.id);
        theme::thumbnail(ui, Id::new(("global-stack", &hit.pet.key, &owner.player)), center, SIZE, avatar.as_ref(), opacity, SIZE / 2.0);
    }
    right - SIZE - (shown - 1) as f32 * STEP
}

fn owner_row(app: &mut Dashboard, ui: &mut Ui, hit: &Hit, owner: &Owner, row: Rect) {
    let id = Id::new(("global-owner", &hit.pet.key, &owner.player));
    let response = ui.interact(row, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        app.pets.open_at(&owner.player, &hit.pet.name, &owner.stack);
    }
    let hover = fade(ui, id.with("hover"), response.hovered(), QUICK);
    ui.painter().rect_filled(row, 10.0, HOVER.linear_multiply(hover));
    let y = row.center().y;

    let center = pos2(row.left() + 10.0 + 14.0, y);
    ui.painter().circle_filled(center, 14.0, RAISED);
    let avatar = app.images.avatar(&owner.id);
    theme::thumbnail(ui, id.with("avatar"), center, 28.0, avatar.as_ref(), 1.0, 14.0);

    let x = center.x + 24.0;
    let name_width = theme::paint_width(ui, &owner.display_name, 13.5).min(row.width() * 0.4);
    theme::text(ui, pos2(x, y), Align2::LEFT_CENTER, name_width + 1.0, &owner.display_name, 13.5, TEXT);
    theme::text(ui, pos2(x + name_width + 8.0, y), Align2::LEFT_CENTER, row.width() * 0.3, &format!("@{}", owner.username), 12.0, MUTED);

    // "Open" slides in beside the count on hover.
    let right = row.right() - 14.0;
    let open_x = right + 8.0 * (1.0 - hover);
    theme::text(ui, pos2(open_x, y), Align2::RIGHT_CENTER, 80.0, "Open ›", 12.0, ACCENT.linear_multiply(hover));
    let count = format!("×{}", group(owner.amount as f64));
    theme::text(ui, pos2(right - 56.0 * ease(hover), y), Align2::RIGHT_CENTER, 120.0, &count, 13.5, mix(MUTED, TEXT, hover));
}

/// A chevron that turns from pointing right to pointing down as `t` goes to 1.
fn chevron(ui: &Ui, center: egui::Pos2, t: f32, color: egui::Color32) {
    let angle = t * std::f32::consts::FRAC_PI_2;
    let (sin, cos) = angle.sin_cos();
    let turn = |x: f32, y: f32| center + vec2(x * cos - y * sin, x * sin + y * cos);
    let stroke = Stroke::new(1.8_f32, color);
    ui.painter().line_segment([turn(-2.5, -5.0), turn(2.5, 0.0)], stroke);
    ui.painter().line_segment([turn(2.5, 0.0), turn(-2.5, 5.0)], stroke);
}

fn centered(ui: &mut Ui, title: &str, hint: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.3);
        ui.label(egui::RichText::new(title).size(17.0));
        ui.label(egui::RichText::new(hint).color(MUTED));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::Inventory;
    use serde_json::json;

    fn player(key: &str, pets: serde_json::Value) -> Player {
        let mut player = Player::test(key);
        player.inventory = Some(Arc::new(Inventory::from_stacks(pets.as_array().unwrap())));
        player
    }

    #[test]
    fn merges_matches_across_accounts() {
        let players = [
            player("a", json!([
                {"name": "King Doggy", "rarity": "Secret", "amount": 1, "enchants": ["Looter V"]},
                {"name": "King Doggy", "rarity": "Secret", "amount": 2, "enchants": ["Bubbler V"]},
                {"name": "King Doggy", "rarity": "Secret", "amount": 1, "shiny": true},
                {"name": "Doggy", "rarity": "Common", "amount": 50},
            ])),
            player("b", json!([{"name": "King Doggy", "rarity": "Secret", "amount": 4}])),
            player("c", json!([{"name": "Cat", "rarity": "Common", "amount": 9}])),
            Player::test("d"),
        ];
        let results = find("doggy", &players);
        assert_eq!((results.accounts, results.searched, results.found), (2, 3, 3));
        let summary: Vec<(String, u64, usize)> = results.hits.iter()
            .map(|h| (format!("{} {}", h.pet.variants().join(" "), h.pet.name).trim().to_owned(), h.total, h.owners.len())).collect();
        assert_eq!(summary, [("Shiny King Doggy".to_owned(), 1, 1), ("King Doggy".to_owned(), 7, 2), ("Doggy".to_owned(), 50, 1)]);
        let owners: Vec<(&str, u64)> = results.hits[1].owners.iter().map(|o| (o.player.as_str(), o.amount)).collect();
        assert_eq!(owners, [("b", 4), ("a", 3)]);
        assert_eq!(find("looter", &players).hits[0].total, 1);
        assert!(find("  ", &players).hits.is_empty());
    }
}
