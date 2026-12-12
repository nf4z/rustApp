mod updater;
mod bridge;

use eframe::egui;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{mpsc::{self, Receiver, SyncSender}, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const BG: egui::Color32 = egui::Color32::from_rgb(13, 17, 26);
const PANEL: egui::Color32 = egui::Color32::from_rgb(22, 29, 43);
const PANEL_ALT: egui::Color32 = egui::Color32::from_rgb(17, 23, 36);
const BORDER: egui::Color32 = egui::Color32::from_rgb(43, 55, 76);
const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(137, 151, 174);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(111, 153, 255);
const GREEN: egui::Color32 = egui::Color32::from_rgb(76, 205, 145);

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
                        .and_then(|v| v.get("imageUrl")).and_then(Value::as_str)
                        .ok_or("Roblox thumbnail is not ready")?;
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
            config_json: r#"{ "autoHatch": true }"#.into(),
            bridge_message: String::new(),
            search: String::new(),
            image_tx, image_rx,
            textures: HashMap::new(),
            texture_order: VecDeque::new(),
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
        if let Some(id) = player.get("userId").and_then(Value::as_str)
            .filter(|s| s.chars().all(|c| c.is_ascii_digit())) {
            self.request_image(
                format!("user:{id}"),
                format!("https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={id}&size=150x150&format=Png&isCircular=false"),
            );
        }
        let asset_value = player.get("config").and_then(|c| c.get("dashboardCurrentEggIcon"));
        let asset = asset_value.and_then(Value::as_str).map(str::to_owned)
            .or_else(|| asset_value.and_then(Value::as_u64).map(|v| v.to_string()))
            .unwrap_or_default();
        if !asset.is_empty() && asset.chars().all(|c| c.is_ascii_digit()) {
            self.request_image(
                format!("egg:{asset}"),
                format!("https://thumbnails.roblox.com/v1/assets?assetIds={asset}&size=150x150&format=Png"),
            );
        }
    }
}

impl eframe::App for Dashboard {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(message) = self.update_rx.try_recv() {
            match message {
                updater::UpdateMessage::Status(status) => self.update_status = status,
                updater::UpdateMessage::Ready(path) => {
                    #[cfg(windows)] {
                        if let Err(error) = updater::install_and_restart(path) {
                            self.update_status = format!("Install failed: {error}");
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            return;
                        }
                    }
                    #[cfg(not(windows))] {
                        self.update_status = "Update ready; automatic install is Windows-only.".into();
                    }
                }
            }
        }

        while let Ok(result) = self.image_rx.try_recv() {
            self.pending_images.remove(&result.key);
            if let Ok(bytes) = result.bytes {
                if let Ok(image) = image::load_from_memory(&bytes) {
                    let image = image.thumbnail(96, 96).to_rgba8();
                    let size = [image.width() as usize, image.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
                    if !self.textures.contains_key(&result.key) {
                        self.texture_order.push_back(result.key.clone());
                    }
                    self.textures.insert(
                        result.key,
                        ctx.load_texture("dashboard-image", color, egui::TextureOptions::LINEAR),
                    );
                    while self.texture_order.len() > 32 {
                        if let Some(oldest) = self.texture_order.pop_front() {
                            self.textures.remove(&oldest);
                        }
                    }
                }
            }
        }

        ctx.request_repaint_after(Duration::from_millis(500));
        let snap = self.bridge.snapshot();

        egui::TopBottomPanel::top("app_header")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(22.0, 16.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("ROBLOX ARCHIVE").size(11.0).strong().color(ACCENT));
                        ui.heading(egui::RichText::new("Control Center").size(24.0).strong());
                    });
                    ui.add_space(18.0);
                    status_pill(ui, snap.connected, if snap.connected { "BRIDGE ONLINE" } else { "WAITING FOR BRIDGE" });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).small().color(TEXT_MUTED));
                        ui.label(egui::RichText::new(&self.update_status).small().color(TEXT_MUTED));
                    });
                });
            });

        egui::TopBottomPanel::bottom("connection_footer")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(18.0, 8.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    status_dot(ui, snap.connected);
                    ui.strong("Local game bridge");
                    ui.label(egui::RichText::new(if snap.connected {
                        format!("127.0.0.1:{}  ·  {} ms  ·  {} requests", snap.port, snap.age.unwrap_or_default().as_millis(), snap.request_count)
                    } else {
                        format!("Waiting for BGSIScript  ·  scanning ports around {}", snap.port)
                    }).small().color(TEXT_MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(format!("{} queued", snap.queued)).small().color(TEXT_MUTED));
                    });
                });
                ui.collapsing("Bridge configuration", |ui| {
                    ui.add_space(6.0);
                    ui.label("Send an apply-config command to the connected BGSIScript instance.");
                    ui.add(egui::TextEdit::multiline(&mut self.config_json)
                        .desired_rows(4).desired_width(f32::INFINITY).code_editor());
                    if ui.button("Send config to game").clicked() {
                        match serde_json::from_str::<Value>(&self.config_json)
                            .map_err(|e| e.to_string())
                            .and_then(|value| self.bridge.queue_config(value)) {
                            Ok(id) => self.bridge_message = format!("Config command #{id} queued"),
                            Err(error) => self.bridge_message = error,
                        }
                    }
                    if !self.bridge_message.is_empty() {
                        ui.label(egui::RichText::new(&self.bridge_message).color(ACCENT));
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(20.0, 18.0)))
            .show(ctx, |ui| {
                let players = snap.sessions;
                let online = players.len();
                let total_rate: u64 = players.iter()
                    .map(|p| p.get("hatchRate").and_then(Value::as_u64).unwrap_or(0))
                    .sum();

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.heading("Live players");
                        ui.label(egui::RichText::new("Real-time stats from connected game sessions").small().color(TEXT_MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.search)
                            .hint_text("Search username or display name")
                            .desired_width(250.0));
                    });
                });
                ui.add_space(14.0);

                ui.horizontal(|ui| {
                    overview_metric(ui, "PLAYERS ONLINE", &online.to_string(), "Active sessions");
                    ui.add_space(10.0);
                    overview_metric(ui, "COMBINED HATCH RATE", &format!("{}/min", format_number(&total_rate.to_string())), "Across all players");
                    ui.add_space(10.0);
                    overview_metric(ui, "BRIDGE STATUS", if snap.connected { "Connected" } else { "Offline" }, "Local BGSIScript relay");
                });
                ui.add_space(18.0);

                let needle = self.search.trim().to_lowercase();
                let visible: Vec<&Value> = players.iter().filter(|player| {
                    let username = player.get("username").and_then(Value::as_str).unwrap_or("Unknown");
                    let display = player.get("displayName").and_then(Value::as_str).unwrap_or(username);
                    needle.is_empty() || format!("{display} {username}").to_lowercase().contains(&needle)
                }).collect();

                for player in &visible {
                    self.ensure_player_images(player);
                }

                if visible.is_empty() {
                    egui::Frame::group(ui.style())
                        .fill(PANEL)
                        .stroke(egui::Stroke::new(1.0, BORDER))
                        .inner_margin(egui::Margin::same(28.0))
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(18.0);
                                ui.heading(if players.is_empty() { "No players connected yet" } else { "No matching players" });
                                ui.label(egui::RichText::new(if players.is_empty() {
                                    "Join a game with BGSIScript running to see live player data here."
                                } else {
                                    "Try a different username or display name."
                                }).color(TEXT_MUTED));
                                ui.add_space(18.0);
                            });
                        });
                } else {
                    let available = ui.available_width().max(300.0);
                    let columns = ((available / 370.0).floor() as usize).clamp(1, 4).min(visible.len());
                    ui.columns(columns, |cols| {
                        for (index, player) in visible.iter().enumerate() {
                            let username = player.get("username").and_then(Value::as_str).unwrap_or("Unknown");
                            let user_id = player.get("userId").and_then(Value::as_str).unwrap_or("");
                            let user_key = format!("user:{user_id}");
                            let egg_asset = player.get("config").and_then(|c| c.get("dashboardCurrentEggIcon"))
                                .map(field_value).unwrap_or_default();
                            let egg_key = if egg_asset == "—" || egg_asset.is_empty() { String::new() } else { format!("egg:{egg_asset}") };
                            let display = player.get("displayName").and_then(Value::as_str).unwrap_or(username);
                            draw_player_card(
                                &mut cols[index % columns],
                                player,
                                display,
                                username,
                                self.textures.get(&user_key),
                                self.textures.get(&egg_key),
                            );
                            cols[index % columns].add_space(12.0);
                        }
                    });
                }
            });
    }
}

fn draw_player_card(
    ui: &mut egui::Ui,
    player: &Value,
    display: &str,
    username: &str,
    avatar: Option<&egui::TextureHandle>,
    egg_image: Option<&egui::TextureHandle>,
) {
    let mut card = egui::Frame::group(ui.style());
    card.fill = PANEL;
    card.stroke = egui::Stroke::new(1.0, BORDER);
    card.inner_margin = egui::Margin::same(16.0);
    card.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            if let Some(texture) = avatar {
                ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(54.0, 54.0)));
            } else {
                egui::Frame::new().fill(PANEL_ALT).corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        ui.set_min_size(egui::vec2(54.0, 54.0));
                        ui.centered_and_justified(|ui| { ui.label(egui::RichText::new("PLAYER").size(9.0).strong().color(TEXT_MUTED)); });
                    });
            }
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(display).size(16.0).strong());
                ui.label(egui::RichText::new(format!("@{username}")).small().color(TEXT_MUTED));
                ui.label(egui::RichText::new(format!("User ID  {}", field(player, "userId"))).small().color(TEXT_MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                status_dot(ui, true);
            });
        });

        ui.add_space(14.0);
        let mut egg = egui::Frame::new().fill(PANEL_ALT)
            .stroke(egui::Stroke::new(1.0, BORDER))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(12.0));
        egg.show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(texture) = egg_image {
                    ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(48.0, 48.0)));
                } else {
                    egui::Frame::new().fill(PANEL).corner_radius(egui::CornerRadius::same(8))
                        .show(ui, |ui| {
                            ui.set_min_size(egui::vec2(48.0, 48.0));
                            ui.centered_and_justified(|ui| { ui.label(egui::RichText::new("EGG").size(10.0).strong().color(TEXT_MUTED)); });
                        });
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(field(player, "currentEgg")).strong().size(14.0));
                    ui.label(egui::RichText::new(field(player, "status")).small().color(TEXT_MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(format_number(&player.get("hatchRate")
                            .and_then(Value::as_u64).unwrap_or(0).to_string())).size(22.0).strong().color(ACCENT));
                        ui.label(egui::RichText::new("HATCHES / MIN").size(9.0).color(TEXT_MUTED));
                    });
                });
            });
        });

        ui.add_space(14.0);
        ui.label(egui::RichText::new("LUCK & BOOSTS").size(10.0).strong().color(TEXT_MUTED));
        ui.add_space(6.0);
        ui.columns(3, |columns| {
            stat_tile(&mut columns[0], "Luck", field(player, "luckPercent"));
            stat_tile(&mut columns[1], "Secret luck", field(player, "secretLuck"));
            stat_tile(&mut columns[2], "Infinity luck", field(player, "infinityLuck"));
        });
        ui.add_space(10.0);
        ui.label(egui::RichText::new("PLAYER STATS").size(10.0).strong().color(TEXT_MUTED));
        ui.add_space(6.0);
        ui.columns(3, |columns| {
            stat_tile(&mut columns[0], "Shiny chance", field(player, "shinyChance"));
            stat_tile(&mut columns[1], "Mythic chance", field(player, "mythicChance"));
            stat_tile(&mut columns[2], "Hatch speed", field(player, "hatchSpeed"));
        });
        ui.add_space(10.0);
        ui.columns(3, |columns| {
            stat_tile(&mut columns[0], "Total hatches", field(player, "totalHatches"));
            stat_tile(&mut columns[1], "Bubbles", field(player, "bubbles"));
            stat_tile(&mut columns[2], "Storage", field(player, "storage"));
        });
        ui.add_space(14.0);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(field(player, "gameName")).small().color(TEXT_MUTED));
            ui.label(egui::RichText::new(format!("{}s uptime", field(player, "uptimeSeconds"))).small().color(TEXT_MUTED));
        });
        ui.label(egui::RichText::new(format!("Best hatch  ·  {}", field(player, "bestHatchName"))).small().color(TEXT_MUTED));
    });
}

fn status_dot(ui: &mut egui::Ui, connected: bool) {
    let color = if connected { GREEN } else { TEXT_MUTED };
    ui.colored_label(color, "●");
}

fn status_pill(ui: &mut egui::Ui, connected: bool, label: &str) {
    let color = if connected { GREEN } else { TEXT_MUTED };
    egui::Frame::new()
        .fill(if connected { egui::Color32::from_rgb(19, 48, 42) } else { PANEL_ALT })
        .stroke(egui::Stroke::new(1.0, if connected { egui::Color32::from_rgb(38, 91, 75) } else { BORDER }))
        .corner_radius(egui::CornerRadius::same(20))
        .inner_margin(egui::Margin::symmetric(10.0, 5.0))
        .show(ui, |ui| { ui.label(egui::RichText::new(label).size(9.0).strong().color(color)); });
}

fn overview_metric(ui: &mut egui::Ui, label: &str, value: &str, note: &str) {
    let width = ((ui.available_width() - 20.0) / 3.0).max(150.0);
    egui::Frame::new()
        .fill(PANEL)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14.0, 11.0))
        .show(ui, |ui| {
            ui.set_min_width(width);
            ui.label(egui::RichText::new(label).size(9.0).strong().color(TEXT_MUTED));
            ui.add_space(3.0);
            ui.label(egui::RichText::new(value).size(21.0).strong());
            ui.label(egui::RichText::new(note).small().color(TEXT_MUTED));
        });
}

fn stat_tile(ui: &mut egui::Ui, label: &str, value: String) {
    egui::Frame::new()
        .fill(PANEL_ALT)
        .corner_radius(egui::CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(8.0, 7.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(label).size(9.0).color(TEXT_MUTED));
            ui.add(egui::Label::new(egui::RichText::new(value).size(13.0).strong()).wrap());
        });
}

fn format_number(value: &str) -> String {
    let parsed = match value.trim().parse::<f64>() {
        Ok(number) if number.is_finite() => number,
        _ => return value.to_owned(),
    };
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

fn field_value(value: &Value) -> String {
    value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string())
}

fn field(value: &Value, key: &str) -> String {
    value.get(key).map(|item| {
        let raw = if let Some(string) = item.as_str() { string.to_owned() } else { item.to_string() };
        let numeric = raw.chars().all(|ch| ch.is_ascii_digit() || ch == '.' || ch == '-')
            && raw.chars().any(|ch| ch.is_ascii_digit());
        if numeric { format_number(&raw) } else { raw }
    }).unwrap_or_else(|| "—".into())
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Roblox Archive Dashboard")
            .with_inner_size([1440.0, 940.0])
            .with_min_inner_size([900.0, 620.0]),
        renderer: eframe::Renderer::Glow,
        vsync: true,
        ..Default::default()
    };
    eframe::run_native("Roblox Archive Dashboard", options, Box::new(|creation| {
        let mut style = (*creation.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = PANEL;
        style.visuals.extreme_bg_color = PANEL_ALT;
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        creation.egui_ctx.set_style(style);
        Ok(Box::new(Dashboard::new()))
    }))
}
