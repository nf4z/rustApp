mod updater;
mod bridge;

use eframe::egui;
use reqwest::blocking::Client;
use serde_json::Value;
use std::{sync::mpsc::{self, Receiver, Sender}, thread, time::{Duration, Instant}};

const API: &str = "https://dash.robloxarchive.com/api/v1/dashboard";

struct FetchResult { data: Result<Value, String>, elapsed: u128 }
struct Dashboard {
    client: Client, tx: Sender<FetchResult>, rx: Receiver<FetchResult>,
    update_rx: Receiver<updater::UpdateMessage>, data: Option<Value>,
    loading: bool, status: String, update_status: String, error: Option<String>,
    search: String, last_updated: String, next_refresh: Instant,
    bridge: bridge::Bridge, config_json: String, bridge_message: String,
}
impl Dashboard {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let update_rx = updater::start();
        let client = Client::builder().connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12)).pool_max_idle_per_host(1)
            .user_agent(concat!("RobloxArchiveDashboard/", env!("CARGO_PKG_VERSION")))
            .build().expect("HTTP client initialization failed");
        let mut app = Self { client, tx, rx, update_rx, data: None, loading: false,
            status: "Connecting…".into(), update_status: "Checking for updates…".into(),
            error: None, search: String::new(), last_updated: "—".into(),
            next_refresh: Instant::now(), bridge: bridge::Bridge::start(),
            config_json: r#"{"autoHatch": true}"#.into(), bridge_message: String::new() };
        app.fetch();
        app
    }
    fn fetch(&mut self) {
        if self.loading { return; }
        self.loading = true;
        let tx = self.tx.clone();
        let client = self.client.clone();
        thread::spawn(move || {
            let start = Instant::now();
            let result = client.get(API).send().map_err(|e| e.to_string())
                .and_then(|r| { let r = r.error_for_status().map_err(|e| e.to_string())?;
                    r.json::<Value>().map_err(|e| e.to_string()) });
            let _ = tx.send(FetchResult { data: result, elapsed: start.elapsed().as_millis() });
        });
    }
}
impl eframe::App for Dashboard {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(message) = self.update_rx.try_recv() {
            match message {
                updater::UpdateMessage::Status(s) => self.update_status = s,
                updater::UpdateMessage::Ready(path) => {
                    #[cfg(windows)] {
                        if let Err(e) = updater::install_and_restart(path) {
                            self.update_status = format!("Install failed: {e}");
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            return;
                        }
                    }
                    #[cfg(not(windows))] { self.update_status = "Update ready; automatic install is Windows-only.".into(); }
                }
            }
        }
        while let Ok(result) = self.rx.try_recv() {
            self.loading = false;
            match result.data {
                Ok(v) => { self.last_updated = v.get("generatedAt").and_then(Value::as_str).unwrap_or("Unknown").into();
                    self.data = Some(v); self.error = None; self.status = format!("Live · {} ms", result.elapsed); }
                Err(e) => { self.error = Some(e); self.status = "Connection error".into(); }
            }
            self.next_refresh = Instant::now() + Duration::from_secs(15);
        }
        if !self.loading && Instant::now() >= self.next_refresh { self.fetch(); }
        ctx.request_repaint_after(Duration::from_secs(1));

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("BGSI Control Center");
                ui.colored_label(if self.error.is_some() { egui::Color32::RED } else { egui::Color32::GREEN }, "●");
                ui.label(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("↻ Refresh").clicked() { self.fetch(); }
                });
            });
            ui.label(egui::RichText::new(format!("API updated: {} · Version {}", self.last_updated, env!("CARGO_PKG_VERSION"))).small().weak());
            ui.label(egui::RichText::new(format!("Auto-updater: {}", self.update_status)).small().weak());
            if let Some(e) = &self.error { ui.colored_label(egui::Color32::LIGHT_RED, e); }
        });
        egui::TopBottomPanel::bottom("bridge").show(ctx, |ui| {
            let snap = self.bridge.snapshot();
            ui.horizontal(|ui| {
                ui.colored_label(if snap.connected { egui::Color32::GREEN } else { egui::Color32::GRAY }, "●");
                ui.strong("BGSIScript Local Bridge");
                ui.label(if snap.connected { format!("Connected · 127.0.0.1:{} · {} ms · {} requests", snap.port, snap.age.unwrap_or_default().as_millis(), snap.request_count) } else { format!("Waiting for Larp · relay port {}", snap.port) });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(format!("{} queued", snap.queued)); });
            });
            ui.collapsing("Remote config", |ui| {
                ui.label("Send an apply-config command to the connected BGSIScript instance. BGSIScript validates allowed keys.");
                ui.add(egui::TextEdit::multiline(&mut self.config_json).desired_rows(4).desired_width(f32::INFINITY).code_editor());
                if ui.button("Send config to game").clicked() {
                    match serde_json::from_str::<Value>(&self.config_json).map_err(|e| e.to_string())
                        .and_then(|v| self.bridge.queue_config(v)) {
                        Ok(id) => self.bridge_message = format!("Config command #{id} queued"),
                        Err(e) => self.bridge_message = e,
                    }
                }
                if !self.bridge_message.is_empty() { ui.label(&self.bridge_message); }
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| { ui.heading("Live game session"); ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search accounts…").desired_width(200.0)); });
            let snap = self.bridge.snapshot();
            if let Some(live) = snap.latest.as_ref() {
                ui.horizontal_wrapped(|ui| {
                    metric(ui, "PLAYER", live.get("username").and_then(Value::as_str).unwrap_or("Unknown").to_string());
                    metric(ui, "HATCH RATE", format!("{}/min", live.get("hatchRate").and_then(Value::as_u64).unwrap_or(0)));
                    metric(ui, "CURRENT EGG", live.get("currentEgg").and_then(Value::as_str).unwrap_or("—").to_string());
                    metric(ui, "SCRIPT", live.get("scriptVersion").and_then(Value::as_str).unwrap_or("—").to_string());
                });
                ui.separator();
                ui.label(format!("Status: {} · Place: {} · Uptime: {}s", live.get("status").and_then(Value::as_str).unwrap_or("—"), live.get("placeId").and_then(Value::as_str).unwrap_or("—"), live.get("uptimeSeconds").and_then(Value::as_u64).unwrap_or(0)));
            } else { ui.label("Waiting for BGSIScript heartbeat…"); }
            let Some(data) = self.data.as_ref() else { return; };
            let accounts = data.get("accounts").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let online = accounts.iter().filter(|a| a.get("online").and_then(Value::as_bool).unwrap_or(false)).count();
            let rate: u64 = accounts.iter().map(|a| a.get("hatchRate").and_then(Value::as_u64).unwrap_or(0)).sum();
            let rare: u64 = accounts.iter().map(|a| ["secretPetCount","infinityPetCount","celestialPetCount","voidPetCount"].iter().map(|k| a.get(*k).and_then(Value::as_u64).unwrap_or(0)).sum::<u64>()).sum();
            ui.horizontal_wrapped(|ui| {
                metric(ui, "ONLINE", format!("{online}/{}", accounts.len()));
                metric(ui, "HATCH RATE", format!("{rate}/min"));
                metric(ui, "EGGS OPENED", data.get("totalHatches").map(ToString::to_string).unwrap_or_else(|| "—".into()));
                metric(ui, "RARE PETS", rare.to_string());
            });
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                let needle = self.search.to_lowercase();
                for a in accounts {
                    let username = a.get("username").and_then(Value::as_str).unwrap_or("Unknown");
                    let display = a.get("displayName").and_then(Value::as_str).unwrap_or(username);
                    if !needle.is_empty() && !format!("{display} {username}").to_lowercase().contains(&needle) { continue; }
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let online = a.get("online").and_then(Value::as_bool).unwrap_or(false);
                            ui.colored_label(if online { egui::Color32::GREEN } else { egui::Color32::GRAY }, "●");
                            ui.vertical(|ui| { ui.strong(display); ui.label(format!("@{username}")); });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.heading(format!("{}/min", a.get("hatchRate").and_then(Value::as_u64).unwrap_or(0)));
                            });
                        });
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            stat(ui, "Current egg", field(a,"currentEgg"));
                            stat(ui, "Luck", field(a,"luckPercent"));
                            stat(ui, "Secret luck", field(a,"luckMultiplier"));
                            stat(ui, "Secrets", field(a,"secretPetCount"));
                            stat(ui, "Infinity", field(a,"infinityPetCount"));
                            stat(ui, "Celestial", field(a,"celestialPetCount"));
                            stat(ui, "Status", field(a,"status"));
                        });
                    });
                }
            });
        });
    }
}
fn field(v: &Value, k: &str) -> String { v.get(k).map(|x| if let Some(s)=x.as_str(){s.into()}else{x.to_string()}).unwrap_or_else(|| "—".into()) }
fn metric(ui: &mut egui::Ui, label: &str, value: String) {
    egui::Frame::group(ui.style()).show(ui, |ui| { ui.set_min_width(140.0); ui.label(egui::RichText::new(label).small().weak()); ui.heading(value); });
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
