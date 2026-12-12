mod updater;
mod bridge;

use eframe::egui;
use serde_json::Value;
use std::{collections::{HashMap, HashSet, VecDeque}, sync::{mpsc::{self, Receiver, SyncSender}, Arc, Mutex}, thread, time::{Duration, Instant}};

struct ImageResult { key: String, bytes: Result<Vec<u8>, String> }
struct ImageJob { key: String, endpoint: String }
struct Dashboard {
    update_rx: Receiver<updater::UpdateMessage>,
    bridge: bridge::Bridge,
    config_json: String,
    bridge_message: String,
    search: String,
    image_tx: SyncSender<ImageJob>,
    image_rx: Receiver<ImageResult>,
    textures: HashMap<String, egui::TextureHandle>,
    texture_order: VecDeque<String>,
    pending_images: HashSet<String>,
    update_status: String,
    last_image_retry: HashMap<String, Instant>,
}
impl Dashboard {
    fn new() -> Self {
        let (image_tx, image_jobs) = mpsc::sync_channel::<ImageJob>(16);
        let (image_result_tx, image_rx) = mpsc::sync_channel::<ImageResult>(4);
        let jobs = Arc::new(Mutex::new(image_jobs));
        thread::Builder::new().name("dashboard-image-worker".into()).spawn(move || {
            let client = match reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(8)).pool_max_idle_per_host(4).build() {
                Ok(client) => client,
                Err(error) => { eprintln!("Image client initialization failed: {error}"); return; }
            };
            loop {
                let job = {
                    let receiver = jobs.lock().unwrap_or_else(|e| e.into_inner());
                    receiver.recv()
                };
                let Ok(job) = job else { break };
                let result = (|| -> Result<Vec<u8>, String> {
                    let metadata: Value = client.get(&job.endpoint).send().map_err(|e| e.to_string())?
                        .error_for_status().map_err(|e| e.to_string())?.json().map_err(|e| e.to_string())?;
                    let url = metadata.get("data").and_then(Value::as_array).and_then(|a| a.first())
                        .and_then(|v| v.get("imageUrl")).and_then(Value::as_str).ok_or("Roblox thumbnail is not ready")?;
                    let bytes = client.get(url).send().map_err(|e| e.to_string())?.error_for_status()
                        .map_err(|e| e.to_string())?.bytes().map_err(|e| e.to_string())?;
                    if bytes.len() > 512 * 1024 { return Err("Thumbnail exceeded 512 KiB limit".into()); }
                    Ok(bytes.to_vec())
                })();
                if image_result_tx.send(ImageResult { key: job.key, bytes: result }).is_err() { break; }
            }
        }).expect("dashboard image worker");
        Self {
            update_rx: updater::start(),
            bridge: bridge::Bridge::start(),
            config_json: r#"{"autoHatch": true}"#.into(),
            bridge_message: String::new(),
            search: String::new(),
            image_tx, image_rx,
            textures: HashMap::new(), texture_order: VecDeque::new(),
            pending_images: HashSet::new(),
            update_status: "Checking for updates…".into(),
            last_image_retry: HashMap::new(),
        }
    }
    fn request_image(&mut self, key: String, endpoint: String) {
        if self.textures.contains_key(&key) || self.pending_images.contains(&key) { return; }
        if self.last_image_retry.get(&key).map(|t| t.elapsed() < Duration::from_secs(30)).unwrap_or(false) { return; }
        self.pending_images.insert(key.clone());
        self.last_image_retry.insert(key.clone(), Instant::now());
        if self.image_tx.try_send(ImageJob { key: key.clone(), endpoint }).is_err() {
            self.pending_images.remove(&key);
            self.last_image_retry.remove(&key);
        }
    }
    fn ensure_player_images(&mut self, player: &Value) {
        if let Some(id) = player.get("userId").and_then(Value::as_str).filter(|s| s.chars().all(|c| c.is_ascii_digit())) {
            self.request_image(format!("user:{id}"), format!("https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={id}&size=150x150&format=Png&isCircular=false"));
        }
        let asset = player.get("config").and_then(|c| c.get("dashboardCurrentEggIcon"))
            .and_then(|v| v.as_str().or_else(|| v.as_u64().map(|_| ""))).unwrap_or("");
        let asset = if asset.is_empty() {
            player.get("config").and_then(|c| c.get("dashboardCurrentEggIcon")).and_then(Value::as_u64).map(|v| v.to_string()).unwrap_or_default()
        } else { asset.to_owned() };
        if !asset.is_empty() && asset.chars().all(|c| c.is_ascii_digit()) {
            self.request_image(format!("egg:{asset}"), format!("https://thumbnails.roblox.com/v1/assets?assetIds={asset}&size=150x150&format=Png"));
        }
    }
}
impl eframe::App for Dashboard {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(message) = self.update_rx.try_recv() {
            match message {
                updater::UpdateMessage::Status(s) => self.update_status = s,
                updater::UpdateMessage::Ready(path) => {
                    #[cfg(windows)] {
                        if let Err(e) = updater::install_and_restart(path) { self.update_status = format!("Install failed: {e}"); }
                        else { ctx.send_viewport_cmd(egui::ViewportCommand::Close); return; }
                    }
                    #[cfg(not(windows))] { self.update_status = "Update ready; automatic install is Windows-only.".into(); }
                }
            }
        }
        while let Ok(result) = self.image_rx.try_recv() {
            self.pending_images.remove(&result.key);
            if let Ok(bytes) = result.bytes {
                if let Ok(image) = image::load_from_memory(&bytes) {
                    // Decode only small display thumbnails; avoid retaining full-size Roblox images.
                    let image = image.thumbnail(96, 96).to_rgba8();
                    let size = [image.width() as usize, image.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
                    if !self.textures.contains_key(&result.key) {
                        self.texture_order.push_back(result.key.clone());
                    }
                    self.textures.insert(result.key, ctx.load_texture("dashboard-image", color, egui::TextureOptions::LINEAR));
                    while self.texture_order.len() > 24 {
                        if let Some(oldest) = self.texture_order.pop_front() { self.textures.remove(&oldest); }
                    }
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        let snap = self.bridge.snapshot();

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("BGSI Control Center");
                ui.colored_label(if snap.connected { egui::Color32::GREEN } else { egui::Color32::GRAY }, "●");
                ui.label(if snap.connected { format!("Local relay connected · {} players", snap.sessions.len()) } else { "Waiting for BGSIScript local relay…".into() });
            });
            ui.label(egui::RichText::new(format!("Version {} · Auto-updater: {}", env!("CARGO_PKG_VERSION"), self.update_status)).small().weak());
            ui.label(egui::RichText::new("Player data is read directly from the local BGSIScript relay. Remote dashboard authentication is not used here.").small().weak());
        });
        egui::TopBottomPanel::bottom("bridge").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.colored_label(if snap.connected { egui::Color32::GREEN } else { egui::Color32::GRAY }, "●");
                ui.strong("BGSIScript Local Bridge");
                ui.label(if snap.connected { format!("Connected · 127.0.0.1:{} · {} ms · {} requests", snap.port, snap.age.unwrap_or_default().as_millis(), snap.request_count) } else { format!("Waiting for Larp · relay port {}", snap.port) });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(format!("{} queued", snap.queued)); });
            });
            ui.collapsing("Remote config", |ui| {
                ui.label("Send an apply-config command to the connected BGSIScript instance.");
                ui.add(egui::TextEdit::multiline(&mut self.config_json).desired_rows(4).desired_width(f32::INFINITY).code_editor());
                if ui.button("Send config to game").clicked() {
                    match serde_json::from_str::<Value>(&self.config_json).map_err(|e| e.to_string()).and_then(|v| self.bridge.queue_config(v)) {
                        Ok(id) => self.bridge_message = format!("Config command #{id} queued"),
                        Err(e) => self.bridge_message = e,
                    }
                }
                if !self.bridge_message.is_empty() { ui.label(&self.bridge_message); }
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| { ui.heading("Live players"); ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search players…").desired_width(220.0)); });
            let players = snap.sessions;
            let online = players.len();
            let rate: u64 = players.iter().map(|p| p.get("hatchRate").and_then(Value::as_u64).unwrap_or(0)).sum();
            ui.horizontal_wrapped(|ui| {
                metric(ui, "PLAYERS", online.to_string());
                metric(ui, "COMBINED HATCH RATE", format!("{}/min", format_number(&rate.to_string())));
            });
            ui.separator();
            if players.is_empty() { ui.label("No player heartbeats received yet. Join a game with BGSIScript running."); }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let needle = self.search.to_lowercase();
                let available = ui.available_width().max(320.0);
                let columns = ((available / 340.0).floor() as usize).clamp(1, 4);
                let card_width = ((available - (columns.saturating_sub(1) as f32 * 12.0)) / columns as f32).max(280.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    for player in &players {
                        let username = player.get("username").and_then(Value::as_str).unwrap_or("Unknown");
                        let display = player.get("displayName").and_then(Value::as_str).unwrap_or(username);
                        if !needle.is_empty() && !format!("{display} {username}").to_lowercase().contains(&needle) { continue; }
                        self.ensure_player_images(player);
                        let user_key = player.get("userId").and_then(Value::as_str).map(|id| format!("user:{id}")).unwrap_or_default();
                        let egg_asset = player.get("config").and_then(|c| c.get("dashboardCurrentEggIcon")).map(field_value).unwrap_or_default();
                        let egg_key = if egg_asset == "—" || egg_asset.is_empty() { String::new() } else { format!("egg:{egg_asset}") };
                        ui.allocate_ui_with_layout(egui::vec2(card_width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            {
                                let mut player_card = egui::Frame::group(ui.style());
                                player_card.fill = egui::Color32::from_rgb(24, 29, 43);
                                player_card.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(57, 69, 94));
                                player_card.inner_margin = egui::Margin::same(14.0);
                                player_card.show(ui, |ui| {
                                ui.set_min_width(card_width - 30.0);
                                ui.set_min_height(300.0);
                                ui.horizontal(|ui| {
                                    if let Some(texture) = self.textures.get(&user_key) {
                                        ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(48.0, 48.0)));
                                    } else {
                                        ui.allocate_ui(egui::vec2(48.0, 48.0), |ui| { ui.centered_and_justified(|ui| { ui.label("👤"); }); });
                                    }
                                    ui.vertical(|ui| {
                                        ui.strong(egui::RichText::new(display).size(15.0));
                                        ui.label(egui::RichText::new(format!("@{}", username)).small().weak());
                                        ui.label(egui::RichText::new(format!("ID {}", field(player,"userId"))).small().weak());
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.colored_label(egui::Color32::from_rgb(80, 205, 130), "●");
                                    });
                                });
                                ui.add_space(10.0);
                                {
                                    let mut egg_panel = egui::Frame::group(ui.style());
                                    egg_panel.fill = egui::Color32::from_rgb(17, 22, 34);
                                    egg_panel.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(43, 54, 76));
                                    egg_panel.inner_margin = egui::Margin::same(10.0);
                                    egg_panel.show(ui, |ui| {
                                    ui.set_min_width(card_width - 54.0);
                                    ui.horizontal(|ui| {
                                        if let Some(texture) = self.textures.get(&egg_key) {
                                            ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(42.0, 42.0)));
                                        } else {
                                            ui.allocate_ui(egui::vec2(42.0, 42.0), |ui| { ui.centered_and_justified(|ui| { ui.label("🥚"); }); });
                                        }
                                        ui.vertical(|ui| {
                                            ui.strong(field(player,"currentEgg"));
                                            ui.label(egui::RichText::new(field(player,"status")).small().weak());
                                        });
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.vertical(|ui| {
                                                ui.heading(format_number(&player.get("hatchRate").and_then(Value::as_u64).unwrap_or(0).to_string()));
                                                ui.label(egui::RichText::new("per min").small().weak());
                                            });
                                        });
                                    });
                                    });
                                }
                                ui.add_space(8.0);
                                egui::Grid::new(format!("player-stats-{user_key}")).num_columns(3).spacing(egui::vec2(12.0, 12.0)).show(ui, |ui| {
                                    stat_tile(ui,"Luck",field(player,"luckPercent"));
                                    stat_tile(ui,"Secret luck",field(player,"secretLuck"));
                                    stat_tile(ui,"Infinity luck",field(player,"infinityLuck"));
                                    ui.end_row();
                                    stat_tile(ui,"Shiny",field(player,"shinyChance"));
                                    stat_tile(ui,"Mythic",field(player,"mythicChance"));
                                    stat_tile(ui,"Hatch speed",field(player,"hatchSpeed"));
                                    ui.end_row();
                                    stat_tile(ui,"Hatches",field(player,"totalHatches"));
                                    stat_tile(ui,"Bubbles",field(player,"bubbles"));
                                    stat_tile(ui,"Storage",field(player,"storage"));
                                });
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(format!("{} · {}s uptime · Best: {}", field(player,"gameName"), field(player,"uptimeSeconds"), field(player,"bestHatchName"))).small().weak());
                                });
                            }
                        });
                    }
                });
            });
        });
    }
}
fn format_number(value: &str) -> String {
    let parsed = match value.trim().parse::<f64>() {
        Ok(number) if number.is_finite() => number,
        _ => return value.to_owned(),
    };
    // Trim binary floating-point noise from Roblox telemetry (e.g. 52391.03124999997).
    let rounded = format!("{parsed:.2}");
    let normalized = rounded.trim_end_matches('0').trim_end_matches('.');
    let (integer, fraction) = normalized.split_once('.').unwrap_or((normalized, ""));
    let negative = integer.starts_with('-');
    let digits = integer.trim_start_matches('-');
    let mut grouped = String::with_capacity(normalized.len() + normalized.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 { grouped.push(','); }
        grouped.push(ch);
    }
    if negative { grouped.insert(0, '-'); }
    if !fraction.is_empty() { grouped.push('.'); grouped.push_str(fraction); }
    grouped
}
fn field_value(v: &Value) -> String { v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()) }
fn field(v: &Value, k: &str) -> String {
    v.get(k).map(|x| {
        let raw = if let Some(s) = x.as_str() { s.to_owned() } else { x.to_string() };
        let numeric = raw.chars().all(|ch| ch.is_ascii_digit() || ch == '.' || ch == '-')
            && raw.chars().any(|ch| ch.is_ascii_digit());
        if numeric { format_number(&raw) } else { raw }
    }).unwrap_or_else(|| "—".into())
}
fn metric(ui: &mut egui::Ui, label: &str, value: String) {
    egui::Frame::group(ui.style()).show(ui, |ui| { ui.set_min_width(170.0); ui.label(egui::RichText::new(label).small().weak()); ui.heading(value); });
}
fn stat_tile(ui: &mut egui::Ui, label: &str, value: String) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(label).small().weak());
        ui.strong(value);
    });
}
fn stat(ui: &mut egui::Ui, label: &str, value: String) {
    ui.vertical(|ui| { ui.label(egui::RichText::new(label).small().weak()); ui.strong(value); });
}
fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default()
        .with_title("Roblox Archive Dashboard").with_inner_size([1320.0,850.0])
        .with_min_inner_size([720.0,480.0]), renderer: eframe::Renderer::Glow, vsync: true, ..Default::default() };
    eframe::run_native("Roblox Archive Dashboard", options, Box::new(|cc| {
        let mut style = (*cc.egui_ctx.style()).clone(); style.visuals = egui::Visuals::dark();
        cc.egui_ctx.set_style(style); Ok(Box::new(Dashboard::new()))
    }))
}
