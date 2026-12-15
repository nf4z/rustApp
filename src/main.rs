mod bridge;
mod global;
mod images;
mod inventory;
mod items;
mod itemview;
mod pets;
mod theme;
mod ui;
mod updater;

use eframe::egui;
use std::{sync::mpsc::Receiver, time::Duration};

pub struct Dashboard {
    update_rx: Receiver<updater::UpdateMessage>,
    update_problem: Option<String>,
    bridge: bridge::Bridge,
    images: images::Images,
    pets: pets::PetView,
    global: global::GlobalSearch,
    search: String,
    show_config: bool,
    config_json: String,
    bridge_message: String,
}

impl Dashboard {
    fn new(ctx: egui::Context) -> Self {
        theme::apply(&ctx);
        Self {
            update_rx: updater::start(),
            update_problem: None,
            bridge: bridge::Bridge::start(),
            images: images::Images::start(ctx),
            pets: pets::PetView::default(),
            global: global::GlobalSearch::default(),
            search: String::new(),
            show_config: false,
            config_json: "{\n  \"autoHatch\": true\n}".into(),
            bridge_message: String::new(),
        }
    }
}

impl eframe::App for Dashboard {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(message) = self.update_rx.try_recv() {
            match message {
                updater::UpdateMessage::Status(status) => {
                    self.update_problem = (!status.starts_with("Up to date")).then_some(status);
                }
                updater::UpdateMessage::Ready(path) => {
                    #[cfg(windows)] {
                        if let Err(error) = updater::install_and_restart(path) {
                            self.update_problem = Some(format!("Install failed: {error}"));
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            return;
                        }
                    }
                    #[cfg(not(windows))] {
                        let _ = path;
                        self.update_problem = Some("Update ready; automatic install is Windows-only.".into());
                    }
                }
            }
        }
        self.images.poll(ctx);
        ctx.request_repaint_after(Duration::from_millis(500));
        let snap = self.bridge.snapshot();
        ui::show(self, ctx, &snap);
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Roblox Archive Dashboard")
            .with_inner_size([900.0, 760.0])
            .with_min_inner_size([600.0, 360.0]),
        renderer: eframe::Renderer::Glow,
        vsync: true,
        ..Default::default()
    };
    eframe::run_native("Roblox Archive Dashboard", options,
        Box::new(|creation| Ok(Box::new(Dashboard::new(creation.egui_ctx.clone())))))
}
