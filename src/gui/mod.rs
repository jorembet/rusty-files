pub mod app_icons;
pub mod apps;
pub mod icons;
pub mod network;
pub mod state;
pub mod view;

use self::state::FileManager;
use eframe::egui;
use std::sync::Arc;

fn gnome_prefers_dark() -> bool {
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
    {
        if out.status.success() {
            let v = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if v.contains("prefer-dark") { return true; }
            if v.contains("prefer-light") || v.contains("default") { return false; }
        }
    }
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "gtk-theme"])
        .output()
    {
        if out.status.success() {
            let v = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if v.contains("dark") { return true; }
        }
    }
    true
}

fn configure_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.window_margin = egui::Margin::same(12.0_f32);
    let dark = gnome_prefers_dark();
    style.visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    style.visuals.window_rounding = egui::Rounding::same(10.0_f32);
    style.visuals.widgets.noninteractive.rounding = egui::Rounding::same(8.0_f32);
    style.visuals.widgets.inactive.rounding = egui::Rounding::same(8.0_f32);
    style.visuals.widgets.hovered.rounding = egui::Rounding::same(8.0_f32);
    style.visuals.widgets.active.rounding = egui::Rounding::same(8.0_f32);
    if dark {
        style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(45, 49, 58);
        style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(62, 78, 102);
        style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(72, 120, 170);
        style.visuals.selection.bg_fill = egui::Color32::from_rgb(72, 120, 170);
        style.visuals.extreme_bg_color = egui::Color32::from_rgb(24, 27, 33);
        style.visuals.panel_fill = egui::Color32::from_rgb(30, 33, 40);
        style.visuals.window_fill = egui::Color32::from_rgb(34, 38, 46);
    } else {
        style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(242, 242, 244);
        style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(225, 232, 242);
        style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(53, 132, 228);
        style.visuals.selection.bg_fill = egui::Color32::from_rgb(53, 132, 228);
        style.visuals.extreme_bg_color = egui::Color32::from_rgb(250, 250, 250);
        style.visuals.panel_fill = egui::Color32::from_rgb(246, 246, 248);
        style.visuals.window_fill = egui::Color32::from_rgb(250, 250, 250);
    }
    ctx.set_style(style);
}

pub fn run() -> eframe::Result {
    let start = std::env::args()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("."))
        });

    let icon = app_icon();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([900.0, 600.0])
            .with_title("Rusty Files")
            .with_app_id("rusty-files")
            .with_icon(icon),
        ..Default::default()
    };

    eframe::run_native(
        "Rusty Files",
        options,
        Box::new(move |cc| {
            configure_style(&cc.egui_ctx);
            Ok(Box::new(App::new(start)))
        }),
    )
}

struct App {
    manager: FileManager,
}

impl App {
    fn new(start: std::path::PathBuf) -> Self {
        Self {
            manager: FileManager::new(start),
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        view::render(&mut self.manager, ctx);
    }
}

fn app_icon() -> Arc<egui::IconData> {
    let size: u32 = 64;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let put = |rgba: &mut [u8], x: u32, y: u32, c: [u8; 4]| {
        if x < size && y < size {
            let i = ((y * size + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&c);
        }
    };
    let fill_rect = |rgba: &mut [u8], x0: u32, y0: u32, x1: u32, y1: u32, c: [u8; 4]| {
        for y in y0..y1.min(size) {
            for x in x0..x1.min(size) {
                let i = ((y * size + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&c);
            }
        }
    };
    // background
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - 32.0;
            let dy = y as f32 - 32.0;
            if dx * dx + dy * dy <= 30.0 * 30.0 {
                put(&mut rgba, x, y, [44, 54, 72, 255]);
            }
        }
    }
    // folder tab
    fill_rect(&mut rgba, 14, 18, 30, 24, [235, 178, 72, 255]);
    // folder body
    fill_rect(&mut rgba, 14, 24, 50, 46, [245, 195, 66, 255]);
    // inner line
    fill_rect(&mut rgba, 16, 30, 48, 32, [70, 55, 20, 120]);
    // accent R
    let accent = [120, 190, 255, 255];
    for y in 34..44 { put(&mut rgba, 34, y, accent); }
    for x in 34..42 { put(&mut rgba, x, 34, accent); put(&mut rgba, x, 39, accent); }
    for y in 34..40 { put(&mut rgba, 42, y, accent); }
    put(&mut rgba, 40, 40, accent); put(&mut rgba, 41, 41, accent); put(&mut rgba, 42, 42, accent); put(&mut rgba, 43, 43, accent);
    Arc::new(egui::IconData { rgba, width: size, height: size })
}
