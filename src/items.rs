//! A player's potions, powerups and runes, as larp reports them, and the item
//! uses the dashboard has asked for.

use eframe::egui::Color32;
use serde_json::Value;
use std::time::Instant;

/// Larp lists a few hundred at most; this only guards against bad payloads.
const MAX_ITEMS: usize = 2_000;
const MAX_LAYERS: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// `Type|Name|Level|Tier`, stable across reports.
    pub key: String,
    /// "Potion", "Powerup" or "Rune".
    pub kind: String,
    /// The game's own name, sent back when the item is used.
    pub raw_name: String,
    /// The name the game shows, e.g. "Lucky Potion III".
    pub name: String,
    pub level: Option<f64>,
    pub tier: Option<f64>,
    pub amount: u64,
    pub description: String,
    pub asset: String,
    /// The icon as the game draws it: images stacked bottom to top.
    pub layers: Vec<Layer>,
    pub usable: bool,
    /// Lowercase name, kind and description, matched against searches.
    search: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub asset: String,
    /// Size relative to the icon.
    pub scale: f32,
    /// Multiplied into the image, like Roblox's ImageColor3.
    pub color: Option<Color32>,
}

impl Item {
    fn from_value(value: &Value) -> Option<Self> {
        let text = |key: &str, limit: usize| match value.get(key) {
            Some(Value::String(s)) => s.trim().chars().take(limit).collect::<String>(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        let number = |key: &str| value.get(key).and_then(Value::as_f64).filter(|n| n.is_finite());
        let key = text("key", 160);
        let raw_name = text("rawName", 80);
        if key.is_empty() || raw_name.is_empty() { return None; }
        let name = Some(text("name", 80)).filter(|n| !n.is_empty()).unwrap_or_else(|| raw_name.clone());
        let layers = value.get("imageLayers").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|layer| {
                let asset = match layer.get("imageAssetId") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ => return None,
                };
                if asset.is_empty() || asset.len() > 20 || !asset.chars().all(|c| c.is_ascii_digit()) { return None; }
                let scale = layer.get("scale").and_then(Value::as_f64).filter(|s| s.is_finite() && *s > 0.0)
                    .map_or(1.0, |s| s.min(2.0) as f32);
                let color = layer.get("color").and_then(Value::as_str).and_then(hex);
                Some(Layer { asset, scale, color })
            })
            .take(MAX_LAYERS).collect();
        let mut item = Item {
            kind: text("type", 20),
            amount: number("amount").filter(|n| *n > 0.0).map_or(0, |n| n as u64),
            level: number("level"),
            tier: number("tier"),
            description: text("description", 300),
            asset: Some(text("imageAssetId", 20)).filter(|a| a.chars().all(|c| c.is_ascii_digit())).unwrap_or_default(),
            usable: value.get("usable").and_then(Value::as_bool).unwrap_or(false),
            layers, key, raw_name, name,
            search: String::new(),
        };
        item.search = format!("{} {} {}", item.name, item.kind, item.raw_name).to_lowercase();
        Some(item)
    }

    pub fn matches(&self, words: &[String]) -> bool {
        words.iter().all(|w| self.search.contains(w.as_str()))
    }
}

/// Parses larp's item list, dropping anything malformed or not owned.
pub fn parse(value: &Value) -> Vec<Item> {
    value.as_array().into_iter().flatten().take(MAX_ITEMS)
        .filter_map(Item::from_value).filter(|i| i.amount > 0).collect()
}

/// `ff8800` or `#ff8800`.
fn hex(text: &str) -> Option<Color32> {
    let digits = text.trim().trim_start_matches('#');
    if digits.len() != 6 { return None; }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some(Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobStatus {
    /// Waiting for the account to pick it up.
    Queued,
    /// The account has it.
    Sent,
    /// The account is using the item.
    Running,
    Done,
    Failed,
}

impl JobStatus {
    pub fn active(self) -> bool { matches!(self, JobStatus::Queued | JobStatus::Sent | JobStatus::Running) }
}

/// One "use this item" request and how far it got.
#[derive(Clone, Debug)]
pub struct Job {
    pub id: u64,
    pub player: String,
    pub item: String,
    pub quantity: u64,
    pub status: JobStatus,
    pub used: Option<u64>,
    pub error: Option<String>,
    pub created: Instant,
    /// When the status last changed.
    pub updated: Instant,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_items_and_layers() {
        let items = parse(&json!([
            {"key": "Potion|Lucky|3|", "type": "Potion", "rawName": "Lucky", "name": "Lucky Potion III", "level": 3,
             "amount": 12, "usable": true, "imageAssetId": "55",
             "imageLayers": [{"imageAssetId": "54", "scale": 0.8, "color": "ff8800"}, {"imageAssetId": "55"}, {"imageAssetId": "x"}]},
            {"key": "Powerup|Golden Orb||", "type": "Powerup", "rawName": "Golden Orb", "amount": 0},
            {"key": "Rune|Fire||2", "type": "Rune", "rawName": "Fire", "tier": 2, "amount": 4},
            {"type": "Potion", "rawName": "Broken", "amount": 1},
        ]));
        assert_eq!(items.len(), 2);
        let lucky = &items[0];
        assert_eq!((lucky.name.as_str(), lucky.amount, lucky.level, lucky.usable), ("Lucky Potion III", 12, Some(3.0), true));
        assert_eq!(lucky.layers.len(), 2);
        assert_eq!(lucky.layers[0].color, Some(Color32::from_rgb(255, 136, 0)));
        assert_eq!(lucky.layers[0].scale, 0.8);
        assert_eq!(items[1].name, "Fire");
        assert!(!items[1].usable);
        assert!(lucky.matches(&["lucky".into(), "potion".into()]));
        assert!(!lucky.matches(&["rune".into()]));
    }
}
