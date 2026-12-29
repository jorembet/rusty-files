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
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.window_margin = egui::Margin::same(14.0_f32);
    style.spacing.interact_size.y = 30.0;
    let dark = gnome_prefers_dark();
    style.visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let r8 = egui::Rounding::same(8.0_f32);
    let r10 = egui::Rounding::same(10.0_f32);
    style.visuals.window_rounding = egui::Rounding::same(14.0_f32);
    style.visuals.menu_rounding = r10;
    style.visuals.widgets.noninteractive.rounding = r8;
    style.visuals.widgets.inactive.rounding = r8;
    style.visuals.widgets.hovered.rounding = r8;
    style.visuals.widgets.active.rounding = r8;
    if dark {
        let bg = egui::Color32::from_rgb(24, 26, 31);
        let panel = egui::Color32::from_rgb(30, 33, 40);
        let card = egui::Color32::from_rgb(38, 42, 51);
        let accent = egui::Color32::from_rgb(88, 140, 255);
        let accent_soft = egui::Color32::from_rgb(58, 92, 160);
        let text = egui::Color32::from_rgb(232, 236, 243);
        let muted = egui::Color32::from_rgb(154, 162, 176);
        style.visuals.override_text_color = Some(text);
        style.visuals.widgets.noninteractive.fg_stroke.color = text;
        style.visuals.widgets.inactive.fg_stroke.color = text;
        style.visuals.widgets.hovered.fg_stroke.color = egui::Color32::WHITE;
        style.visuals.widgets.active.fg_stroke.color = egui::Color32::WHITE;
        style.visuals.widgets.inactive.bg_fill = card;
        style.visuals.widgets.inactive.weak_bg_fill = card;
        style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(52, 60, 76);
        style.visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(52, 60, 76);
        style.visuals.widgets.active.bg_fill = accent_soft;
        style.visuals.widgets.active.weak_bg_fill = accent_soft;
        style.visuals.selection.bg_fill = accent;
        style.visuals.selection.stroke.color = egui::Color32::WHITE;
        style.visuals.hyperlink_color = egui::Color32::from_rgb(120, 170, 255);
        style.visuals.extreme_bg_color = egui::Color32::from_rgb(20, 22, 27);
        style.visuals.faint_bg_color = egui::Color32::from_rgb(28, 31, 38);
        style.visuals.panel_fill = panel;
        style.visuals.window_fill = egui::Color32::from_rgb(32, 35, 43);
        style.visuals.window_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(58, 64, 76));
        style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(55, 60, 72));
        style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(60, 66, 78));
        style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(98, 140, 220));
        style.visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(120, 170, 255));
        style.visuals.popup_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 8.0), blur: 24.0, spread: 2.0, color: egui::Color32::from_black_alpha(70) };
        style.visuals.window_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 10.0), blur: 30.0, spread: 4.0, color: egui::Color32::from_black_alpha(80) };
        let _ = (bg, muted);
    } else {
        let accent = egui::Color32::from_rgb(53, 132, 228);
        style.visuals.override_text_color = Some(egui::Color32::from_rgb(32, 36, 42));
        style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(244, 245, 247);
        style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(228, 236, 248);
        style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(210, 226, 248);
        style.visuals.selection.bg_fill = accent;
        style.visuals.extreme_bg_color = egui::Color32::from_rgb(252, 252, 253);
        style.visuals.faint_bg_color = egui::Color32::from_rgb(246, 247, 249);
        style.visuals.panel_fill = egui::Color32::from_rgb(246, 247, 249);
        style.visuals.window_fill = egui::Color32::from_rgb(252, 252, 253);
        style.visuals.window_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(220, 224, 230));
        style.visuals.window_rounding = egui::Rounding::same(14.0_f32);
        style.visuals.popup_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 8.0), blur: 24.0, spread: 2.0, color: egui::Color32::from_black_alpha(25) };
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
