//! A player's pets, as larp reports them: one entry per stack of identical pets.

use serde_json::Value;
use std::time::Instant;

/// Rarities from lowest to highest, the order larp ranks them in.
pub const RARITIES: [&str; 9] =
    ["Common", "Unique", "Rare", "Epic", "Legendary", "Secret", "Infinity", "Void", "Celestial"];

/// Larp caps its own list at 1,000 stacks; this only guards against bad payloads.
const MAX_STACKS: usize = 5_000;

pub struct Inventory {
    /// Highest rarity first.
    pub pets: Vec<Pet>,
    pub received: Instant,
    /// Total pets, counting every copy in each stack.
    pub total: u64,
}

#[derive(Clone)]
pub struct Pet {
    /// Stable across refreshes, so an open pet stays open when the inventory updates.
    pub key: String,
    pub name: String,
    pub rarity: String,
    /// Index into `RARITIES`, or `None` for a rarity this app doesn't know.
    pub rank: Option<usize>,
    pub amount: u64,
    pub equipped: u64,
    pub asset: String,
    pub shiny: bool,
    pub mythic: bool,
    pub xl: bool,
    pub super_: bool,
    pub enchants: Vec<String>,
    /// Stat name and value, e.g. ("Bubbles", 1250.0). Empty when the script
    /// doesn't report stats.
    pub stats: Vec<(String, f64)>,
    /// Lowercase name, rarity, variants and enchants, matched against searches.
    search: String,
}

impl Pet {
    fn from_stack(stack: &Value) -> Option<Self> {
        let text = |key: &str, limit: usize| match stack.get(key) {
            Some(Value::String(s)) => s.trim().chars().take(limit).collect::<String>(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        let count = |key: &str| stack.get(key).and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0).map(|n| n as u64).unwrap_or(0);
        let flag = |key: &str| stack.get(key).and_then(Value::as_bool).unwrap_or(false);

        let name = text("name", 80);
        if name.is_empty() { return None; }
        let rank = rank_of(&text("rarity", 40));
        let rarity = rank.map(|r| RARITIES[r].to_owned())
            .unwrap_or_else(|| Some(text("rarity", 40)).filter(|r| !r.is_empty()).unwrap_or_else(|| "Unknown".into()));
        let mut enchants: Vec<String> = stack.get("enchants").and_then(Value::as_array).into_iter().flatten()
            .filter_map(Value::as_str).map(|e| e.trim().chars().take(40).collect::<String>())
            .filter(|e| !e.is_empty()).take(8).collect();
        enchants.dedup();
        let mut stats: Vec<(String, f64)> = stack.get("stats").and_then(Value::as_object).into_iter().flatten()
            .filter_map(|(k, v)| Some((k.chars().take(40).collect(), v.as_f64().filter(|n| n.is_finite())?)))
            .take(16).collect();
        stats.sort_by_cached_key(|(name, _)| (stat_order(name), name.clone()));

        let mut pet = Pet {
            key: String::new(),
            rank, rarity,
            amount: count("amount").max(1),
            equipped: count("equipped"),
            asset: Some(text("imageAssetId", 20)).filter(|a| a.chars().all(|c| c.is_ascii_digit())).unwrap_or_default(),
            shiny: flag("shiny"),
            mythic: flag("mythic"),
            xl: flag("xl"),
            super_: flag("super"),
            enchants, stats, name,
            search: String::new(),
        };
        pet.key = format!("{}|{}|{}|{}", pet.name, pet.rarity, pet.variants().join(","), pet.enchants.join("+"));
        pet.search = format!("{} {} {} {}", pet.name, pet.rarity, pet.variants().join(" "), pet.enchants.join(" ")).to_lowercase();
        Some(pet)
    }

    /// True when every word appears in the pet's name, rarity, variants or enchants.
    pub fn matches(&self, words: &[String]) -> bool {
        words.iter().all(|w| self.search.contains(w.as_str()))
    }

    /// Rarity, then variants: how the game ranks pets, ignoring stack size.
    pub fn tier(&self) -> (i32, bool, bool, bool, bool) {
        (self.rank.map_or(-1, |r| r as i32), self.super_, self.mythic && self.shiny, self.mythic, self.shiny)
    }

    /// Variant tags in the order the game prints them.
    pub fn variants(&self) -> Vec<&'static str> {
        [(self.super_, "Super"), (self.xl, "XL"), (self.shiny, "Shiny"), (self.mythic, "Mythic")]
            .into_iter().filter(|(on, _)| *on).map(|(_, name)| name).collect()
    }
}

impl Inventory {
    pub fn from_stacks(stacks: &[Value]) -> Self {
        let mut pets: Vec<Pet> = stacks.iter().take(MAX_STACKS).filter_map(Pet::from_stack).collect();
        pets.sort_by(|a, b| sort_key(b).cmp(&sort_key(a)).then_with(|| a.name.cmp(&b.name)));
        Inventory { total: pets.iter().map(|p| p.amount).sum(), pets, received: Instant::now() }
    }

    /// How many stacks there are of each rarity, indexed like `RARITIES`.
    pub fn rarity_counts(&self) -> [usize; RARITIES.len()] {
        let mut counts = [0; RARITIES.len()];
        for rank in self.pets.iter().filter_map(|p| p.rank) { counts[rank] += 1; }
        counts
    }
}

/// Rarest first, then variants, then the bigger stack.
fn sort_key(pet: &Pet) -> ((i32, bool, bool, bool, bool), u64) {
    (pet.tier(), pet.amount)
}

/// A search box's text as lowercase words.
pub fn words(query: &str) -> Vec<String> {
    query.to_lowercase().split_whitespace().map(str::to_owned).collect()
}

pub fn rank_of(rarity: &str) -> Option<usize> {
    let rarity = rarity.trim().to_lowercase();
    // Larp sometimes sends decorated names like "Secret Legendary"; the highest
    // tier mentioned wins, as it does in larp.
    (0..RARITIES.len()).rev().find(|&i| rarity.contains(&RARITIES[i].to_lowercase()))
}

/// Currency stats first, in the order the game's tooltip lists them.
fn stat_order(name: &str) -> usize {
    ["Bubbles", "Coins", "Gems", "Tickets", "Pearls"].iter().position(|s| s.eq_ignore_ascii_case(name)).unwrap_or(99)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Sort { #[default] Rarity, Amount, Name }

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Rarity, Sort::Amount, Sort::Name];
    pub fn label(self) -> &'static str {
        match self { Sort::Rarity => "Rarity", Sort::Amount => "Amount", Sort::Name => "Name" }
    }
}

/// What the inventory view is narrowed to.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct Filter {
    pub search: String,
    /// Bit `n` set keeps `RARITIES[n]`. Zero keeps every rarity.
    pub rarities: u16,
    pub shiny: bool,
    pub mythic: bool,
    pub xl: bool,
    pub super_: bool,
    pub equipped: bool,
    pub sort: Sort,
}

impl Filter {
    /// Indices into `inventory.pets` that pass, in display order.
    pub fn apply(&self, inventory: &Inventory) -> Vec<usize> {
        let words = words(&self.search);
        let mut hits: Vec<usize> = inventory.pets.iter().enumerate().filter(|(_, pet)| {
            (self.rarities == 0 || pet.rank.is_some_and(|r| self.rarities & (1 << r) != 0))
                && (!self.shiny || pet.shiny)
                && (!self.mythic || pet.mythic)
                && (!self.xl || pet.xl)
                && (!self.super_ || pet.super_)
                && (!self.equipped || pet.equipped > 0)
                && pet.matches(&words)
        }).map(|(i, _)| i).collect();
        let pets = &inventory.pets;
        match self.sort {
            Sort::Rarity => {} // Already the inventory's own order.
            Sort::Amount => hits.sort_by(|&a, &b| pets[b].amount.cmp(&pets[a].amount)),
            Sort::Name => hits.sort_by_cached_key(|&i| pets[i].name.to_lowercase()),
        }
        hits
    }

    pub fn is_narrowed(&self) -> bool {
        let sort = Filter { sort: self.sort, ..Default::default() };
        *self != sort
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Inventory {
        Inventory::from_stacks(json!([
            {"name": "Doggy", "rarity": "Common", "amount": 40, "imageAssetId": "123"},
            {"name": "King Doggy", "rarity": "Secret", "amount": 1, "shiny": true, "equipped": 1,
             "enchants": ["Bubbler V", "Looter V"], "stats": {"Gems": 5, "Bubbles": 1200.5}},
            {"name": "Overlord", "rarity": "Legendary", "amount": 3, "mythic": true},
            {"rarity": "Epic", "amount": 9},
            {"name": "Thing", "rarity": "Mystery", "amount": "x"},
        ]).as_array().unwrap())
    }

    #[test]
    fn parses_and_orders_rarest_first() {
        let inv = sample();
        let names: Vec<&str> = inv.pets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["King Doggy", "Overlord", "Doggy", "Thing"]);
        assert_eq!(inv.total, 45);
        assert_eq!(inv.pets[0].stats[0].0, "Bubbles");
        assert_eq!(inv.pets[3].rarity, "Mystery");
        assert_eq!(inv.pets[3].amount, 1);
    }

    #[test]
    fn filters_by_rarity_variant_and_search() {
        let inv = sample();
        let names = |f: &Filter| f.apply(&inv).into_iter().map(|i| inv.pets[i].name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&Filter { rarities: 1 << 5 | 1 << 4, ..Default::default() }), ["King Doggy", "Overlord"]);
        assert_eq!(names(&Filter { mythic: true, ..Default::default() }), ["Overlord"]);
        assert_eq!(names(&Filter { search: "doggy".into(), ..Default::default() }), ["King Doggy", "Doggy"]);
        assert_eq!(names(&Filter { search: "looter shiny".into(), ..Default::default() }), ["King Doggy"]);
        assert_eq!(names(&Filter { equipped: true, ..Default::default() }), ["King Doggy"]);
        assert_eq!(names(&Filter { sort: Sort::Amount, ..Default::default() })[0], "Doggy");
    }

    #[test]
    fn ranks_decorated_rarities() {
        assert_eq!(rank_of("secret"), Some(5));
        assert_eq!(rank_of("Celestial"), Some(8));
        assert_eq!(rank_of("Secret Legendary"), Some(5));
        assert_eq!(rank_of("???"), None);
    }
}
