//! Background loading and caching of Roblox thumbnails.

use eframe::egui;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const MAX_TEXTURES: usize = 128;
const RETRY_AFTER: Duration = Duration::from_secs(30);

struct Job { key: String, endpoint: String }
struct Loaded { key: String, image: Option<egui::ColorImage> }

pub struct Images {
    jobs: SyncSender<Job>,
    results: Receiver<Loaded>,
    textures: HashMap<String, egui::TextureHandle>,
    order: VecDeque<String>,
    pending: HashSet<String>,
    attempted: HashMap<String, Instant>,
}

impl Images {
    pub fn start(ctx: egui::Context) -> Self {
        let (jobs, job_rx) = mpsc::sync_channel::<Job>(64);
        let (result_tx, results) = mpsc::channel();
        thread::Builder::new().name("dashboard-image-worker".into()).spawn(move || {
            let client = match reqwest::blocking::Client::builder().timeout(Duration::from_secs(8)).build() {
                Ok(client) => client,
                Err(error) => { eprintln!("Image client initialization failed: {error}"); return; }
            };
            for job in job_rx {
                let image = fetch(&client, &job.endpoint).ok();
                if result_tx.send(Loaded { key: job.key, image }).is_err() { break; }
                ctx.request_repaint();
            }
        }).expect("dashboard image worker");
        Self {
            jobs, results,
            textures: HashMap::new(),
            order: VecDeque::new(),
            pending: HashSet::new(),
            attempted: HashMap::new(),
        }
    }

    /// Upload any thumbnails that finished loading since the last frame.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(loaded) = self.results.try_recv() {
            self.pending.remove(&loaded.key);
            let Some(image) = loaded.image else { continue };
            let texture = ctx.load_texture(&loaded.key, image, egui::TextureOptions::LINEAR);
            if self.textures.insert(loaded.key.clone(), texture).is_none() {
                self.order.push_back(loaded.key);
            }
            while self.order.len() > MAX_TEXTURES {
                if let Some(oldest) = self.order.pop_front() { self.textures.remove(&oldest); }
            }
        }
    }

    pub fn avatar(&mut self, user_id: &str) -> Option<egui::TextureHandle> {
        self.get("user", user_id, |id| format!(
            "https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={id}&size=150x150&format=Png&isCircular=false"))
    }

    pub fn egg(&mut self, asset_id: &str) -> Option<egui::TextureHandle> {
        self.get("egg", asset_id, |id| format!(
            "https://thumbnails.roblox.com/v1/assets?assetIds={id}&size=150x150&format=Png"))
    }

    fn get(&mut self, kind: &str, id: &str, endpoint: impl Fn(&str) -> String) -> Option<egui::TextureHandle> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) { return None; }
        let key = format!("{kind}:{id}");
        if let Some(texture) = self.textures.get(&key) { return Some(texture.clone()); }
        let recently_tried = self.attempted.get(&key).is_some_and(|t| t.elapsed() < RETRY_AFTER);
        if !recently_tried && !self.pending.contains(&key)
            && self.jobs.try_send(Job { key: key.clone(), endpoint: endpoint(id) }).is_ok() {
            self.pending.insert(key.clone());
            self.attempted.insert(key, Instant::now());
        }
        None
    }
}

fn fetch(client: &reqwest::blocking::Client, endpoint: &str) -> Result<egui::ColorImage, String> {
    let get = |url: &str| client.get(url).send().and_then(|r| r.error_for_status()).map_err(|e| e.to_string());
    let metadata: Value = get(endpoint)?.json().map_err(|e| e.to_string())?;
    let url = metadata["data"][0]["imageUrl"].as_str().ok_or("Roblox thumbnail is not ready")?;
    let bytes = get(url)?.bytes().map_err(|e| e.to_string())?;
    if bytes.len() > 512 * 1024 { return Err("Thumbnail exceeded 512 KiB limit".into()); }
    let image = image::load_from_memory(&bytes).map_err(|e| e.to_string())?.thumbnail(64, 64).to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok(egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}
