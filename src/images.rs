//! Background loading and caching of Roblox thumbnails.
//!
//! Only what is drawn asks for an image, and the newest request is served
//! first, so scrolling through a large inventory loads what is on screen now
//! rather than everything scrolled past. Requests are batched into one
//! thumbnail lookup per kind, and the least recently drawn textures are
//! dropped once the cache is full.

use eframe::egui;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{mpsc::{self, Receiver, Sender}, Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

const MAX_TEXTURES: usize = 384;
/// Requests beyond this are dropped oldest first; they are asked for again if
/// they come back on screen.
const MAX_QUEUED: usize = 160;
const WORKERS: usize = 4;
/// Thumbnails looked up per Roblox API call.
const BATCH: usize = 8;
const RETRY_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { User, Asset }

impl Kind {
    fn prefix(self) -> &'static str { match self { Kind::User => "user", Kind::Asset => "asset" } }
    /// Pets are shown large in their detail panel; headshots never are.
    fn pixels(self) -> u32 { match self { Kind::User => 64, Kind::Asset => 128 } }
    fn endpoint(self, ids: &str) -> String {
        match self {
            Kind::User => format!("https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={ids}&size=150x150&format=Png&isCircular=false"),
            Kind::Asset => format!("https://thumbnails.roblox.com/v1/assets?assetIds={ids}&size=150x150&format=Png"),
        }
    }
}

struct Job { kind: Kind, id: String }
struct Loaded { key: String, image: Option<egui::ColorImage> }

#[derive(Default)]
struct Queue { jobs: Mutex<VecDeque<Job>>, ready: Condvar }

struct Texture { handle: egui::TextureHandle, used: u64 }

pub struct Images {
    queue: Arc<Queue>,
    results: Receiver<Loaded>,
    textures: HashMap<String, Texture>,
    pending: HashSet<String>,
    attempted: HashMap<String, Instant>,
    rarity: HashMap<&'static str, egui::TextureHandle>,
    frame: u64,
}

impl Images {
    pub fn start(ctx: egui::Context) -> Self {
        let queue = Arc::new(Queue::default());
        let (result_tx, results) = mpsc::channel();
        let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(8)).build();
        match client {
            Ok(client) => for n in 0..WORKERS {
                let (queue, tx, ctx, client) = (queue.clone(), result_tx.clone(), ctx.clone(), client.clone());
                thread::Builder::new().name(format!("dashboard-image-worker-{n}"))
                    .spawn(move || worker(&queue, &tx, &ctx, &client))
                    .expect("dashboard image worker");
            },
            Err(error) => eprintln!("Image client initialization failed: {error}"),
        }
        Self {
            queue, results,
            textures: HashMap::new(),
            pending: HashSet::new(),
            attempted: HashMap::new(),
            rarity: rarity_badges(&ctx),
            frame: 0,
        }
    }

    /// Upload any thumbnails that finished loading since the last frame.
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        while let Ok(loaded) = self.results.try_recv() {
            self.pending.remove(&loaded.key);
            let Some(image) = loaded.image else { continue };
            let handle = ctx.load_texture(&loaded.key, image, egui::TextureOptions::LINEAR);
            self.textures.insert(loaded.key, Texture { handle, used: self.frame });
        }
        if self.textures.len() > MAX_TEXTURES {
            // Evict down to 90% at once, so this sort doesn't run every frame.
            let mut by_age: Vec<(u64, String)> = self.textures.iter().map(|(k, t)| (t.used, k.clone())).collect();
            by_age.sort_unstable();
            for (_, key) in by_age.into_iter().take(self.textures.len() - MAX_TEXTURES * 9 / 10) {
                self.textures.remove(&key);
                // Free to load again as soon as it scrolls back into view.
                self.attempted.remove(&key);
            }
        }
        if self.frame.is_multiple_of(1024) {
            self.attempted.retain(|_, at| at.elapsed() < RETRY_AFTER);
        }
    }

    pub fn avatar(&mut self, user_id: &str) -> Option<egui::TextureHandle> { self.get(Kind::User, user_id) }

    /// Any Roblox image asset: eggs and pets.
    pub fn asset(&mut self, asset_id: &str) -> Option<egui::TextureHandle> { self.get(Kind::Asset, asset_id) }

    /// The icon for an egg: the asset larp reported, else the one larp's icon
    /// cache lists for that egg name.
    pub fn egg(&mut self, reported_asset: &str, name: &str) -> Option<egui::TextureHandle> {
        if !reported_asset.is_empty() { return self.asset(reported_asset); }
        let asset = egg_asset(name)?;
        self.asset(asset)
    }

    /// The badge for a rarity that has one (Secret and up, plus Super).
    pub fn rarity(&self, name: &str) -> Option<egui::TextureHandle> {
        self.rarity.get(name.to_lowercase().as_str()).cloned()
    }

    fn get(&mut self, kind: Kind, id: &str) -> Option<egui::TextureHandle> {
        if id.is_empty() || id.len() > 20 || !id.chars().all(|c| c.is_ascii_digit()) { return None; }
        let key = format!("{}:{id}", kind.prefix());
        if let Some(texture) = self.textures.get_mut(&key) {
            texture.used = self.frame;
            return Some(texture.handle.clone());
        }
        if self.pending.contains(&key) || self.attempted.get(&key).is_some_and(|t| t.elapsed() < RETRY_AFTER) {
            return None;
        }
        let mut jobs = self.queue.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.push_front(Job { kind, id: id.to_owned() });
        while jobs.len() > MAX_QUEUED {
            if let Some(stale) = jobs.pop_back() {
                let stale = format!("{}:{}", stale.kind.prefix(), stale.id);
                self.pending.remove(&stale);
                self.attempted.remove(&stale);
            }
        }
        drop(jobs);
        self.queue.ready.notify_one();
        self.pending.insert(key.clone());
        self.attempted.insert(key, Instant::now());
        None
    }
}

fn worker(queue: &Queue, tx: &Sender<Loaded>, ctx: &egui::Context, client: &reqwest::blocking::Client) {
    loop {
        // The newest request, plus a few more of the same kind to look up with it.
        let (kind, ids) = {
            let mut jobs = queue.jobs.lock().unwrap_or_else(|e| e.into_inner());
            while jobs.is_empty() { jobs = queue.ready.wait(jobs).unwrap_or_else(|e| e.into_inner()); }
            let kind = jobs[0].kind;
            let mut ids = Vec::with_capacity(BATCH);
            let mut index = 0;
            while index < jobs.len() && ids.len() < BATCH {
                if jobs[index].kind == kind {
                    if let Some(job) = jobs.remove(index) { ids.push(job.id); }
                } else {
                    index += 1;
                }
            }
            (kind, ids)
        };
        let mut urls = lookup(client, kind, &ids).unwrap_or_default();
        for id in ids {
            let image = urls.remove(&id).and_then(|url| download(client, &url, kind.pixels()).ok());
            if tx.send(Loaded { key: format!("{}:{id}", kind.prefix()), image }).is_err() { return; }
            ctx.request_repaint();
        }
    }
}

/// Image URL for each id whose thumbnail Roblox has ready.
fn lookup(client: &reqwest::blocking::Client, kind: Kind, ids: &[String]) -> Result<HashMap<String, String>, String> {
    let metadata: Value = client.get(kind.endpoint(&ids.join(","))).send()
        .and_then(|r| r.error_for_status()).and_then(|r| r.json()).map_err(|e| e.to_string())?;
    Ok(metadata["data"].as_array().into_iter().flatten().filter_map(|entry| {
        let id = match &entry["targetId"] { Value::Number(n) => n.to_string(), Value::String(s) => s.clone(), _ => return None };
        let url = entry["imageUrl"].as_str().filter(|_| entry["state"].as_str().unwrap_or("Completed") == "Completed")?;
        Some((id, url.to_owned()))
    }).collect())
}

fn download(client: &reqwest::blocking::Client, url: &str, pixels: u32) -> Result<egui::ColorImage, String> {
    let bytes = client.get(url).send().and_then(|r| r.error_for_status()).and_then(|r| r.bytes()).map_err(|e| e.to_string())?;
    if bytes.len() > 512 * 1024 { return Err("Thumbnail exceeded 512 KiB limit".into()); }
    decode(&bytes, pixels)
}

fn decode(bytes: &[u8], pixels: u32) -> Result<egui::ColorImage, String> {
    let image = image::load_from_memory(bytes).map_err(|e| e.to_string())?.thumbnail(pixels, pixels).to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok(egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

/// Rarity badges ship inside the executable (from nf4z/larp assets/rarity).
fn rarity_badges(ctx: &egui::Context) -> HashMap<&'static str, egui::TextureHandle> {
    let files: [(&'static str, &[u8]); 5] = [
        ("secret", include_bytes!("../assets/rarity/secret.png")),
        ("infinity", include_bytes!("../assets/rarity/infinity.png")),
        ("void", include_bytes!("../assets/rarity/void.png")),
        ("celestial", include_bytes!("../assets/rarity/celestial.png")),
        ("super", include_bytes!("../assets/rarity/super.png")),
    ];
    files.into_iter().filter_map(|(name, bytes)| {
        let image = decode(bytes, 96).ok()?;
        Some((name, ctx.load_texture(format!("rarity:{name}"), image, egui::TextureOptions::LINEAR)))
    }).collect()
}

/// Asset id for an egg name, from the table shipped with the app.
fn egg_asset(name: &str) -> Option<&'static str> {
    static TABLE: std::sync::OnceLock<HashMap<String, &'static str>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| include_str!("../assets/egg-icons.tsv").lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .map(|(egg, id)| (egg.trim().to_lowercase(), id.trim()))
        .collect());
    let name = name.trim().to_lowercase();
    if name.is_empty() { return None; }
    // Luck events prefix the egg, e.g. "4x Luck Ultra Carnival Egg".
    let base = name.split_once(" luck ").filter(|(p, _)| p.ends_with('x')).map_or(name.as_str(), |(_, egg)| egg);
    table.get(name.as_str()).or_else(|| table.get(base)).copied()
}
