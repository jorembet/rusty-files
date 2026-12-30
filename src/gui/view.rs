use crate::gui::icons;
use crate::gui::state::{Dialog, FileEntry, FileManager, KeyAction, SortKey, SortOrder, ViewMode};
use crate::net::Protocol;
use eframe::egui::{self, Align2, Color32, RichText, ScrollArea};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn render(app: &mut FileManager, ctx: &egui::Context) {
    let had_cache = app.cached_apps.is_some();
    app.preload_open_with();
    if !had_cache && app.cached_apps.is_none() {
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
    if app.poll_metadata_updates() {
        ctx.request_repaint();
    }
    if app.meta_rx.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    // debounced search apply
    if let Some(t) = app.search_last_edit {
        if t.elapsed() >= std::time::Duration::from_millis(180) {
            app.search = app.search_pending.clone();
            app.search_last_edit = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }
    apply_font_scale(ctx, app.ui_font_scale);
    collect_shortcuts(app, ctx);

    egui::TopBottomPanel::top("toolbar")
        .frame(
            egui::Frame::none()
                .fill(Color32::from_rgb(32, 36, 44))
                .inner_margin(egui::Margin::symmetric(12.0_f32, 10.0_f32))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(52, 58, 70))),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let nav = |ui: &mut egui::Ui, label: &str| {
                    ui.add_sized([34.0, 28.0], egui::Button::new(label))
                };
                if nav(ui, "◀").on_hover_text("Back").clicked() {
                    app.go_back();
                }
                if nav(ui, "▶").on_hover_text("Forward").clicked() {
                    app.go_forward();
                }
                if nav(ui, "Up").on_hover_text("Up").clicked() {
                    app.go_up();
                }
                if nav(ui, "⟳").on_hover_text("Refresh").clicked() {
                    app.clear_error();
                    if let Err(e) = app.load() {
                        app.set_error(e);
                    }
                }
                ui.separator();
                ui.menu_button("☰ Menu", |ui| {
                    for (label, action) in [
                        ("📂 New Folder  (Ctrl+Shift+N)", "mkdir"),
                        ("📄 New File  (Ctrl+T)", "touch"),
                        ("✏ Rename  (F2)", "rename"),
                        ("📋 Copy  (Ctrl+C)", "copy"),
                        ("✂ Cut  (Ctrl+X)", "cut"),
                        ("📌 Paste  (Ctrl+V)", "paste"),
                        ("🗑 Delete  (Del)", "delete"),
                        ("☑ Select All  (Ctrl+A)", "select_all"),
                        ("🔄 Refresh  (F5)", "refresh"),
                        ("👁 Show Hidden  (Ctrl+H)", "hidden"),
                        ("⌨ Edit Path  (Ctrl+L)", "path"),
                        ("# SHA-256", "hash"),
                    ] {
                        if ui.button(label).clicked() {
                            match action {
                                "mkdir" => app.start_new_folder(),
                                "touch" => app.start_new_file(),
                                "rename" => app.start_rename(),
                                "copy" => app.copy_selected(),
                                "cut" => app.cut_selected(),
                                "paste" => app.paste(),
                                "delete" => app.request_delete_selected(),
                                "select_all" => app.select_all(),
                                "refresh" => app.refresh(),
                                "hidden" => app
                                    .handle_key_action(crate::gui::state::KeyAction::ToggleHidden),
                                "path" => {
                                    app.handle_key_action(crate::gui::state::KeyAction::EditPath)
                                }
                                "hash" => app.hash_selected(),
                                _ => {}
                            }
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    ui.menu_button("📄 New Document", |ui| {
                        for (label, key) in [
                            ("📄 Empty File", "empty"),
                            ("📊 LibreOffice Calc.ods", "calc"),
                            ("🎨 LibreOffice Draw.odg", "draw"),
                            ("📽 LibreOffice Impress.odp", "impress"),
                            ("📝 LibreOffice Writer.odt", "writer"),
                            ("📗 MS Excel.xlsx", "xlsx"),
                            ("📙 MS PowerPoint.pptx", "pptx"),
                            ("📘 MS Word.docx", "docx"),
                            ("📃 Text File.txt", "txt"),
                        ] {
                            if ui.button(label).clicked() {
                                app.create_document(key);
                                ui.close_menu();
                            }
                        }
                    });
                    ui.separator();
                    if ui.button("🌐 Connect Network").clicked() {
                        app.open_network_dialog();
                        ui.close_menu();
                    }
                    if app.is_remote() && ui.button("🔌 Disconnect").clicked() {
                        app.disconnect_network();
                        ui.close_menu();
                    }
                    if app.is_remote() && ui.button("⬇ Download").clicked() {
                        app.download_selected();
                        ui.close_menu();
                    }
                });
                let search_resp = ui.add(
                    egui::TextEdit::singleline(&mut app.search_pending)
                        .desired_width(160.0)
                        .hint_text("Search..."),
                );
                if search_resp.changed() {
                    app.search_last_edit = Some(std::time::Instant::now());
                }
                ui.checkbox(&mut app.show_hidden, "Hidden");
                ui.checkbox(&mut app.show_details, "Details");
                ui.separator();
                if ui
                    .small_button("A-")
                    .on_hover_text("Perkecil font")
                    .clicked()
                {
                    app.ui_font_scale = (app.ui_font_scale - 0.1).max(0.8);
                    crate::gui::state::save_ui_font_scale(app.ui_font_scale);
                }
                ui.label(RichText::new(format!("{}%", (app.ui_font_scale * 100.0) as i32)).small());
                if ui
                    .small_button("A+")
                    .on_hover_text("Perbesar font")
                    .clicked()
                {
                    app.ui_font_scale = (app.ui_font_scale + 0.1).min(2.0);
                    crate::gui::state::save_ui_font_scale(app.ui_font_scale);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mode = if app.is_remote() { "Network" } else { "Local" };
                    ui.label(
                        RichText::new(mode)
                            .color(Color32::from_rgb(120, 190, 255))
                            .small(),
                    );
                    ui.label(
                        RichText::new("Rusty Files")
                            .strong()
                            .color(Color32::from_rgb(235, 238, 245)),
                    );
                });
                let path_w = (ui.available_width() * 0.38).clamp(260.0, 620.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(path_w, 28.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        if app.editing_path {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut app.path_input)
                                    .desired_width(path_w - 60.0)
                                    .hint_text("Path..."),
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                app.navigate_from_input();
                                app.editing_path = false;
                            }
                            if ui.small_button("Go").clicked() {
                                app.navigate_from_input();
                                app.editing_path = false;
                            }
                            if ui.small_button("✕").clicked() {
                                app.editing_path = false;
                                app.path_input = app.location_label();
                            }
                        } else {
                            let crumbs = breadcrumb_segments(app);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (i, (label, path)) in crumbs.iter().enumerate() {
                                    let is_last = i + 1 == crumbs.len();
                                    let text = RichText::new(label.clone()).color(if is_last {
                                        Color32::from_rgb(235, 238, 245)
                                    } else {
                                        Color32::from_rgb(140, 190, 255)
                                    });
                                    let btn = egui::Button::new(text).frame(false);
                                    if ui.add(btn).clicked() {
                                        app.navigate(path.clone());
                                    }
                                    if !is_last {
                                        ui.label(
                                            RichText::new("›")
                                                .color(Color32::from_rgb(140, 145, 155)),
                                        );
                                    }
                                }
                            });
                            if ui.small_button("✎").on_hover_text("Edit path").clicked() {
                                app.editing_path = true;
                                app.path_input = app.location_label();
                            }
                        }
                    },
                );
            });
            ui.separator();
        });
    egui::SidePanel::left("places")
        .resizable(true)
        .default_width(236.0)
        .frame(
            egui::Frame::none()
                .fill(Color32::from_rgb(27, 30, 37))
                .inner_margin(egui::Margin::symmetric(12.0, 12.0))
                .stroke(egui::Stroke::new(1.0, Color32::from_rgb(46, 52, 64))),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Places")
                        .size(15.0)
                        .strong()
                        .color(Color32::from_rgb(210, 215, 225)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("+")
                        .on_hover_text("Bookmark current folder")
                        .clicked()
                    {
                        app.add_bookmark_current();
                    }
                });
            });
            ui.add_space(6.0);
            let places = app.sidebar_places();
            for place in places {
                let selected = app.current == place.path;
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 30.0),
                    egui::Sense::click(),
                );
                let bg = if selected {
                    Color32::from_rgb(55, 85, 125)
                } else if resp.hovered() {
                    Color32::from_rgb(48, 54, 66)
                } else {
                    Color32::TRANSPARENT
                };
                if bg != Color32::TRANSPARENT {
                    ui.painter().rect_filled(rect, 6.0, bg);
                }
                let icon = match place.icon {
                    "computer" => "🖥",
                    "user-home" => "🏠",
                    "network-server" => "🌐",
                    _ => "📁",
                };
                ui.painter().text(
                    rect.left_center() + egui::vec2(10.0, 0.0),
                    Align2::LEFT_CENTER,
                    format!("{}  {}", icon, place.name),
                    egui::FontId::proportional(13.0 * app.ui_font_scale),
                    Color32::from_rgb(230, 233, 238),
                );
                if resp.clicked() {
                    if place.name == "My Computer" {
                        app.navigate(PathBuf::from("/"));
                    } else {
                        app.navigate(place.path.clone());
                    }
                }
                resp.context_menu(|ui| {
                    if ui.button("Open").clicked() {
                        app.navigate(place.path.clone());
                        ui.close_menu();
                    }
                    if place.bookmark {
                        if ui.button("Remove Bookmark").clicked() {
                            app.remove_bookmark(&place.path);
                            ui.close_menu();
                        }
                    } else if !app.is_remote() && place.path.is_dir() {
                        if ui.button("Add to Bookmarks").clicked() {
                            app.add_bookmark_path(place.path.clone());
                            app.status = "Bookmark added".to_string();
                            ui.close_menu();
                        }
                    }
                });
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Devices")
                        .size(14.0)
                        .strong()
                        .color(Color32::from_rgb(210, 215, 225)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("⟳")
                        .on_hover_text("Refresh devices")
                        .clicked()
                    {
                        app.status = "Devices refreshed".to_string();
                    }
                });
            });
            ui.add_space(4.0);
            let devices = crate::gui::state::FileManager::list_devices();
            if devices.is_empty() {
                ui.label(RichText::new("No devices found").color(Color32::from_rgb(140, 145, 155)));
            }
            for dev in devices {
                let mounted = dev.mountpoint.is_some();
                let selected = dev
                    .mountpoint
                    .as_ref()
                    .map(|p| p == &app.current)
                    .unwrap_or(false);
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 30.0),
                    egui::Sense::click(),
                );
                let bg = if selected {
                    Color32::from_rgb(55, 85, 125)
                } else if resp.hovered() {
                    Color32::from_rgb(48, 54, 66)
                } else {
                    Color32::TRANSPARENT
                };
                if bg != Color32::TRANSPARENT {
                    ui.painter().rect_filled(rect, 6.0, bg);
                }
                let icon_name = if dev.removable {
                    "drive-removable-media-usb"
                } else {
                    "drive-harddisk"
                };
                let icon_rect = egui::Rect::from_min_size(
                    rect.left_top() + egui::vec2(8.0, 6.0),
                    egui::vec2(18.0, 18.0),
                );
                let mut drew = false;
                if let Some(tex) = app.icon_cache.get(ui.ctx(), icon_name).or_else(|| {
                    app.icon_cache.get(
                        ui.ctx(),
                        if dev.removable {
                            "media-flash"
                        } else {
                            "drive-harddisk-system"
                        },
                    )
                }) {
                    ui.painter().image(
                        tex.id(),
                        icon_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    drew = true;
                }
                if !drew {
                    let fallback = if dev.removable { "⏏" } else { "🗄" };
                    ui.painter().text(
                        icon_rect.center(),
                        Align2::CENTER_CENTER,
                        fallback,
                        egui::FontId::proportional(14.0 * app.ui_font_scale),
                        Color32::from_rgb(220, 225, 235),
                    );
                }
                let fs = if dev.fstype.is_empty() {
                    "".to_string()
                } else {
                    format!(" {}", dev.fstype)
                };
                let label = if mounted {
                    format!("{} ({}{})", dev.name, dev.size, fs)
                } else {
                    format!("{} ({}{}, not mounted)", dev.name, dev.size, fs)
                };
                let color = if mounted {
                    Color32::from_rgb(225, 228, 235)
                } else {
                    Color32::from_rgb(170, 175, 185)
                };
                ui.painter().text(
                    rect.left_center() + egui::vec2(34.0, 0.0),
                    Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(12.5 * app.ui_font_scale),
                    color,
                );
                if resp.clicked() {
                    if let Some(mp) = dev.mountpoint.clone() {
                        app.navigate(mp);
                    } else {
                        app.mount_device(&dev);
                    }
                }
                resp.context_menu(|ui| {
                    if mounted {
                        if ui.button("Open").clicked() {
                            if let Some(mp) = dev.mountpoint.clone() {
                                app.navigate(mp);
                            }
                            ui.close_menu();
                        }
                        if ui.button("Unmount").clicked() {
                            app.unmount_device(&dev);
                            ui.close_menu();
                        }
                    } else {
                        if ui.button("Mount").clicked() {
                            app.mount_device(&dev);
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button("Properties / Disk Info").clicked() {
                        app.dialog = crate::gui::state::Dialog::DeviceInfo { dev: dev.clone() };
                        ui.close_menu();
                    }
                    if ui.button("Open in Disks").clicked() {
                        let _ = std::process::Command::new("gnome-disks")
                            .arg("--block-device")
                            .arg(&dev.device)
                            .spawn()
                            .or_else(|_| std::process::Command::new("gnome-disks").spawn());
                        ui.close_menu();
                    }
                });
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Network")
                        .size(14.0)
                        .strong()
                        .color(Color32::from_rgb(210, 215, 225)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Connect").clicked() {
                        app.open_network_dialog();
                    }
                });
            });
            ui.add_space(4.0);
            if let Some(net) = &app.network {
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 28.0),
                    egui::Sense::click(),
                );
                if resp.hovered() {
                    ui.painter()
                        .rect_filled(rect, 6.0, Color32::from_rgb(48, 54, 66));
                }
                ui.painter().text(
                    rect.left_center() + egui::vec2(10.0, 0.0),
                    Align2::LEFT_CENTER,
                    format!("● {}", net.config.host),
                    egui::FontId::proportional(12.5 * app.ui_font_scale),
                    Color32::from_rgb(120, 210, 140),
                );
                if resp.clicked() {
                    app.open_network_dialog();
                }
                if ui.small_button("Disconnect").clicked() {
                    app.disconnect_network();
                }
            } else {
                ui.label(
                    RichText::new("No active connection").color(Color32::from_rgb(140, 145, 155)),
                );
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(
                RichText::new("History")
                    .size(14.0)
                    .strong()
                    .color(Color32::from_rgb(210, 215, 225)),
            );
            let history: Vec<(usize, String)> = app
                .history
                .iter()
                .enumerate()
                .rev()
                .take(10)
                .map(|(index, path)| {
                    let label = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    (index, label)
                })
                .collect();
            for (index, label) in history {
                let selected = index == app.history_index;
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 26.0),
                    egui::Sense::click(),
                );
                let bg = if selected {
                    Color32::from_rgb(55, 85, 125)
                } else if resp.hovered() {
                    Color32::from_rgb(48, 54, 66)
                } else {
                    Color32::TRANSPARENT
                };
                if bg != Color32::TRANSPARENT {
                    ui.painter().rect_filled(rect, 6.0, bg);
                }
                ui.painter().text(
                    rect.left_center() + egui::vec2(10.0, 0.0),
                    Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(12.5 * app.ui_font_scale),
                    Color32::from_rgb(220, 224, 232),
                );
                if resp.clicked() {
                    app.select_history(index);
                }
            }
        });

    if app.show_details {
        egui::SidePanel::right("details")
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| {
                render_details(app, ui);
            });
    }

    egui::CentralPanel::default()
        .frame(
            egui::Frame::none()
                .fill(Color32::from_rgb(22, 25, 31))
                .inner_margin(egui::Margin::same(12.0)),
        )
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(Color32::from_rgb(30, 34, 42))
                .rounding(egui::Rounding::same(12.0))
                .inner_margin(egui::Margin::same(10.0))
                .stroke(egui::Stroke::new(1.0, Color32::from_rgb(48, 54, 66)))
                .show(ui, |ui| {
                    render_sort_bar(app, ui);
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);
                    render_table(app, ui);
                });
        });

    egui::TopBottomPanel::bottom("status")
        .frame(
            egui::Frame::none()
                .fill(Color32::from_rgb(27, 30, 37))
                .inner_margin(egui::Margin::symmetric(14.0_f32, 9.0_f32))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(46, 52, 64))),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("●").color(if app.is_remote() {
                    Color32::from_rgb(110, 210, 140)
                } else {
                    Color32::from_rgb(120, 170, 255)
                }));
                let count = if app.selected_many.is_empty() {
                    usize::from(app.selected.is_some())
                } else {
                    app.selected_many.len()
                };
                if count > 0 {
                    ui.label(
                        RichText::new(format!("{} selected", count))
                            .color(Color32::from_rgb(140, 190, 255)),
                    );
                    ui.separator();
                }
                ui.label(RichText::new(&app.status).color(Color32::from_rgb(200, 206, 216)));
                if let Some(error) = &app.error {
                    ui.separator();
                    ui.label(RichText::new(error).color(Color32::from_rgb(240, 110, 110)));
                }
            });
        });

    render_dialog(app, ctx);
    render_network_dialog(app, ctx);
    render_rclone_crypt_dialog(app, ctx);
}

fn collect_shortcuts(app: &mut FileManager, ctx: &egui::Context) {
    let in_dialog = !matches!(app.dialog, Dialog::None)
        || app.network_dialog.is_some()
        || app.rclone_crypt_dialog.is_some();
    let wants_text = ctx.wants_keyboard_input();
    let editing_path = app.editing_path;
    let mut actions: Vec<KeyAction> = Vec::new();

    ctx.input(|i| {
        if i.key_pressed(egui::Key::Escape) {
            actions.push(KeyAction::Escape);
        }
        if in_dialog {
            return;
        }

        let ctrl = i.modifiers.ctrl || i.modifiers.command || i.modifiers.mac_cmd;

        // Global
        if i.key_pressed(egui::Key::F5)
            || (ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::R))
        {
            actions.push(KeyAction::Refresh);
        }
        if ctrl && i.key_pressed(egui::Key::L) {
            actions.push(KeyAction::EditPath);
        }
        if ctrl && i.modifiers.shift && i.key_pressed(egui::Key::N) {
            actions.push(KeyAction::NewFolder);
        }
        if i.key_pressed(egui::Key::F2) && !editing_path {
            actions.push(KeyAction::Rename);
        }

        if !editing_path {
            if ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::C) {
                actions.push(KeyAction::Copy);
            }
            if ctrl && i.key_pressed(egui::Key::X) {
                actions.push(KeyAction::Cut);
            }
            if ctrl && i.key_pressed(egui::Key::V) {
                actions.push(KeyAction::Paste);
            }
            if ctrl && i.key_pressed(egui::Key::A) {
                actions.push(KeyAction::SelectAll);
            }
            if ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::T) {
                actions.push(KeyAction::NewFile);
            }
            if ctrl && i.key_pressed(egui::Key::H) {
                actions.push(KeyAction::ToggleHidden);
            }

            // also handle OS copy/cut/paste events
            for e in &i.events {
                match e {
                    egui::Event::Copy => actions.push(KeyAction::Copy),
                    egui::Event::Cut => actions.push(KeyAction::Cut),
                    egui::Event::Paste(_) => actions.push(KeyAction::Paste),
                    _ => {}
                }
            }
        }

        if !wants_text && !editing_path {
            if i.key_pressed(egui::Key::ArrowDown) {
                actions.push(KeyAction::Down);
            }
            if i.key_pressed(egui::Key::ArrowUp) {
                actions.push(KeyAction::Up);
            }
            if i.key_pressed(egui::Key::Enter) {
                actions.push(KeyAction::Enter);
            }
            if i.key_pressed(egui::Key::Backspace) {
                actions.push(KeyAction::Back);
            }
            if i.key_pressed(egui::Key::Delete) {
                actions.push(KeyAction::Delete);
            }
        }
    });

    // Prevent focused TextEdit (search box) from consuming command shortcuts.
    let has_cmd = actions.iter().any(|a| {
        matches!(
            a,
            KeyAction::Copy
                | KeyAction::Cut
                | KeyAction::Paste
                | KeyAction::SelectAll
                | KeyAction::NewFile
                | KeyAction::ToggleHidden
                | KeyAction::Refresh
                | KeyAction::EditPath
                | KeyAction::NewFolder
        )
    });
    if has_cmd && !in_dialog && !editing_path {
        ctx.input_mut(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command || i.modifiers.mac_cmd;
            if ctrl {
                i.events.retain(|e| match e {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => !matches!(
                        key,
                        egui::Key::A
                            | egui::Key::C
                            | egui::Key::V
                            | egui::Key::X
                            | egui::Key::T
                            | egui::Key::H
                            | egui::Key::L
                            | egui::Key::R
                            | egui::Key::N
                    ),
                    egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => false,
                    _ => true,
                });
            }
        });
    }

    actions.dedup();
    for action in actions {
        app.handle_key_action(action);
    }
}

fn render_sort_bar(app: &mut FileManager, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("View:");
        if ui
            .selectable_label(app.view_mode == ViewMode::List, "☰ List")
            .clicked()
        {
            app.view_mode = ViewMode::List;
        }
        if ui
            .selectable_label(app.view_mode == ViewMode::Grid, "▦ Icons")
            .clicked()
        {
            app.view_mode = ViewMode::Grid;
        }
        ui.separator();
        if ui.button("−").on_hover_text("Perkecil").clicked() {
            app.icon_scale = (app.icon_scale - 0.1).max(0.6);
        }
        ui.label(format!("{}%", (app.icon_scale * 100.0) as i32));
        if ui.button("+").on_hover_text("Perbesar").clicked() {
            app.icon_scale = (app.icon_scale + 0.1).min(2.4);
        }
        ui.separator();
        let sort_label = format!(
            "Sort: {:?} {}",
            app.sort_key,
            match app.sort_order {
                SortOrder::Asc => "↑",
                SortOrder::Desc => "↓",
            }
        );
        ui.label(RichText::new(sort_label).color(Color32::from_rgb(160, 170, 185)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let visible = app.visible_entries().len();
            ui.label(format!("{} / {} items", visible, app.entries.len()));
        });
    });
}

fn render_table(app: &mut FileManager, ui: &mut egui::Ui) {
    let visible: Vec<FileEntry> = app.visible_entries().into_iter().cloned().collect();
    match app.view_mode {
        ViewMode::List => render_list(app, ui, &visible),
        ViewMode::Grid => render_grid(app, ui, &visible),
    }
}

fn render_background_menu(app: &mut FileManager, ui: &mut egui::Ui) {
    if ui.button("📂 New Folder").clicked() {
        app.start_new_folder();
        ui.close_menu();
    }
    if ui.button("📄 New File").clicked() {
        app.start_new_file();
        ui.close_menu();
    }
    ui.menu_button("📄 New Document", |ui| {
        let items = [
            ("📄 Empty File", "empty"),
            ("📊 LibreOffice Calc.ods", "calc"),
            ("🎨 LibreOffice Draw.odg", "draw"),
            ("📽 LibreOffice Impress.odp", "impress"),
            ("📝 LibreOffice Writer.odt", "writer"),
            ("📗 MS Excel.xlsx", "xlsx"),
            ("📙 MS PowerPoint.pptx", "pptx"),
            ("📘 MS Word.docx", "docx"),
            ("📃 Text File.txt", "txt"),
        ];
        for (label, key) in items {
            if ui.button(label).clicked() {
                app.create_document(key);
                ui.close_menu();
            }
        }
    });
    ui.separator();
    let can_paste = !matches!(app.clipboard, crate::gui::state::Clipboard::Empty);
    ui.add_enabled_ui(can_paste, |ui| {
        if ui.button("📌 Paste Files").clicked() {
            app.paste();
            ui.close_menu();
        }
    });
    ui.separator();
    if ui.button("☑ Select All").clicked() {
        app.select_all();
        ui.close_menu();
    }
    if ui.button("🔄 Reload / Refresh").clicked() {
        app.refresh();
        ui.close_menu();
    }
    if ui.button("💻 Open Terminal").clicked() {
        app.open_terminal_here();
        ui.close_menu();
    }
    ui.separator();
    let id = egui::Id::new(("bg_total_size", app.current.to_string_lossy().to_string()));
    let cached: Option<u64> = ui.ctx().data(|d| d.get_temp(id));
    let size = if let Some(s) = cached {
        s
    } else {
        let s = calc_dir_size(&app.current, 200_000, 2);
        ui.ctx().data_mut(|d| d.insert_temp(id, s));
        s
    };
    ui.label(format!(
        "📦 Total size: {} ({} bytes)",
        crate::ops::format_bytes(size),
        size
    ));
    if ui.small_button("Recalculate").clicked() {
        ui.ctx().data_mut(|d| d.remove::<u64>(id));
        ui.close_menu();
    }
    if ui.button("ℹ Properties").clicked() {
        let p = app.current.clone();
        app.dialog = crate::gui::state::Dialog::Properties { path: p };
        ui.close_menu();
    }
}

fn calc_dir_size(path: &std::path::Path, max_entries: usize, max_depth: usize) -> u64 {
    fn walk(
        p: &std::path::Path,
        depth: usize,
        max_depth: usize,
        seen: &mut usize,
        max_entries: usize,
    ) -> u64 {
        if *seen >= max_entries {
            return 0;
        }
        let mut total = 0u64;
        let rd = match std::fs::read_dir(p) {
            Ok(r) => r,
            Err(_) => return 0,
        };
        for it in rd {
            if *seen >= max_entries {
                break;
            }
            let it = match it {
                Ok(x) => x,
                Err(_) => continue,
            };
            *seen += 1;
            let ft = match it.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            let p = it.path();
            if ft.is_file() {
                if let Ok(m) = it.metadata() {
                    total += m.len();
                }
            } else if ft.is_dir() && depth < max_depth {
                total += walk(&p, depth + 1, max_depth, seen, max_entries);
            }
        }
        total
    }
    let mut seen = 0usize;
    walk(path, 0, max_depth, &mut seen, max_entries)
}

fn render_list(app: &mut FileManager, ui: &mut egui::Ui, visible: &[FileEntry]) {
    let row_h = 28.0 * app.icon_scale;
    let text = 12.5 * app.icon_scale * app.ui_font_scale;
    let pad = 10.0 * app.icon_scale;
    let names = [
        "Name",
        "Size",
        "Type",
        "Permissions",
        "Modified",
        "Accessed",
        "Created",
        "Detailed Type",
        "Star",
    ];
    let keys = [
        SortKey::Name,
        SortKey::Size,
        SortKey::Type,
        SortKey::Permissions,
        SortKey::Modified,
        SortKey::Accessed,
        SortKey::Created,
        SortKey::DetailedType,
        SortKey::Star,
    ];
    let mins = [
        160.0_f32, 70.0, 80.0, 90.0, 130.0, 130.0, 130.0, 140.0, 50.0,
    ];
    if app.col_widths.len() != names.len() {
        app.col_widths = vec![300.0, 90.0, 110.0, 130.0, 170.0, 170.0, 170.0, 220.0, 60.0];
    }
    let widths: Vec<f32> = app
        .col_widths
        .iter()
        .enumerate()
        .map(|(i, w)| (*w * app.icon_scale).max(mins[i] * app.icon_scale))
        .collect();
    let total_w: f32 = widths.iter().sum();
    let header_bg = Color32::from_rgb(44, 48, 58);
    let grid = Color32::from_rgb(58, 63, 74);
    let stripe = Color32::from_rgb(36, 39, 47);

    let scroll_out = ScrollArea::both().auto_shrink([false; 2]).show(ui, |ui| {
        ui.set_min_width(total_w);
        let (hrect, _) = ui.allocate_exact_size(egui::vec2(total_w, row_h), egui::Sense::hover());
        ui.painter().rect_filled(hrect, 4.0, header_bg);
        let mut x = hrect.left();
        for i in 0..names.len() {
            let w = widths[i];
            let cell = egui::Rect::from_min_size(egui::pos2(x, hrect.top()), egui::vec2(w, row_h));
            let sort_zone = egui::Rect::from_min_max(
                cell.left_top(),
                cell.right_bottom() - egui::vec2(6.0, 0.0),
            );
            let resp = ui.interact(sort_zone, ui.id().with(("hdr", i)), egui::Sense::click());
            if resp.hovered() {
                ui.painter()
                    .rect_filled(cell, 0.0, Color32::from_rgb(52, 58, 70));
            }
            let active = app.sort_key == keys[i];
            let label = if active {
                format!(
                    "{}{}",
                    names[i],
                    match app.sort_order {
                        SortOrder::Asc => " ↑",
                        SortOrder::Desc => " ↓",
                    }
                )
            } else {
                names[i].to_string()
            };
            let color = if active {
                Color32::from_rgb(140, 200, 255)
            } else {
                Color32::from_rgb(210, 215, 225)
            };
            ui.painter().text(
                cell.left_center() + egui::vec2(pad, 0.0),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(text),
                color,
            );
            if resp.clicked() {
                app.toggle_sort(keys[i]);
            }
            x += w;
            if i + 1 < names.len() {
                ui.painter().line_segment(
                    [
                        egui::pos2(x, hrect.top() + 4.0),
                        egui::pos2(x, hrect.bottom() - 4.0),
                    ],
                    egui::Stroke::new(1.0, grid),
                );
            }
        }
        ui.painter().line_segment(
            [hrect.left_bottom(), hrect.right_bottom()],
            egui::Stroke::new(1.0, grid),
        );

        // column resize handles
        let mut rx = hrect.left();
        for i in 0..names.len() - 1 {
            rx += widths[i];
            let handle = egui::Rect::from_center_size(
                egui::pos2(rx, hrect.center().y),
                egui::vec2(8.0, row_h),
            );
            let resp = ui.interact(handle, ui.id().with(("colresize", i)), egui::Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.painter().line_segment(
                    [egui::pos2(rx, hrect.top()), egui::pos2(rx, hrect.bottom())],
                    egui::Stroke::new(2.0, Color32::from_rgb(120, 170, 255)),
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if resp.dragged() {
                app.col_widths[i] =
                    (app.col_widths[i] + resp.drag_delta().x / app.icon_scale).max(mins[i]);
            }
        }

        // virtual scrolling: render only visible rows
        let total = visible.len();
        let full_h = total as f32 * row_h;
        let (area_rect, _) =
            ui.allocate_exact_size(egui::vec2(total_w, full_h.max(row_h)), egui::Sense::hover());
        let clip = ui.clip_rect();
        let first = (((clip.top() - area_rect.top()) / row_h).floor() as isize).max(0) as usize;
        let last = (((clip.bottom() - area_rect.top()) / row_h).ceil() as isize).max(0) as usize;
        let end = (last + 1).min(total);
        let start = first.min(end);

        for row_idx in start..end {
            let entry = &visible[row_idx];
            let row_rect = egui::Rect::from_min_size(
                egui::pos2(area_rect.left(), area_rect.top() + row_idx as f32 * row_h),
                egui::vec2(total_w, row_h),
            );
            let response = ui.interact(
                row_rect,
                ui.id().with(("row", &entry.path, row_idx)),
                egui::Sense::click(),
            );
            let is_marked = app.selected.as_ref() == Some(&entry.path)
                || app.selected_many.contains(&entry.path);
            let kind = icons::kind_for_name(&entry.name, entry.is_dir, entry.is_symlink);
            let bg = if is_marked {
                Color32::from_rgb(52, 82, 122)
            } else if response.hovered() {
                Color32::from_rgb(48, 54, 66)
            } else if row_idx % 2 == 1 {
                stripe
            } else {
                Color32::TRANSPARENT
            };
            if bg != Color32::TRANSPARENT {
                ui.painter().rect_filled(row_rect, 0.0, bg);
            }

            let mut x = row_rect.left();
            let colw = |i: usize| widths[i];
            let name_rect = egui::Rect::from_min_size(
                egui::pos2(x, row_rect.top()),
                egui::vec2(colw(0), row_h),
            );
            let icon_pos =
                name_rect.left_top() + egui::vec2(pad, (row_h - 18.0 * app.icon_scale) / 2.0);
            let small = egui::Rect::from_min_size(
                icon_pos,
                egui::vec2(20.0 * app.icon_scale, 18.0 * app.icon_scale),
            );
            let thumb = app
                .icon_cache
                .get_thumbnail(ui.ctx(), &entry.path, &entry.name);
            if let Some(tex) = thumb {
                let size = tex.size_vec2();
                let scale = (small.width() / size.x)
                    .min(small.height() / size.y)
                    .min(1.0);
                let draw = egui::Rect::from_center_size(small.center(), size * scale);
                ui.painter().image(
                    tex.id(),
                    draw,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                let tex = app.icon_cache.get_for_entry(
                    ui.ctx(),
                    &entry.path,
                    &entry.name,
                    entry.is_dir,
                    entry.is_symlink,
                );
                if let Some(tex) = tex {
                    ui.painter().image(
                        tex.id(),
                        small,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    let pnt = ui.painter_at(small.expand(1.0));
                    let c = icons::color(kind);
                    let stroke = egui::Stroke::new(1.0, c);
                    if kind == icons::FileIconKind::Folder {
                        let tab = egui::Rect::from_min_max(
                            small.left_top() + egui::vec2(1.0, 3.0),
                            small.left_top()
                                + egui::vec2(small.width() * 0.45, small.height() * 0.42),
                        );
                        let body = egui::Rect::from_min_max(
                            small.left_top() + egui::vec2(1.0, small.height() * 0.34),
                            small.right_bottom() - egui::vec2(1.0, 1.0),
                        );
                        pnt.rect_filled(tab, 1.0, c.gamma_multiply(0.85));
                        pnt.rect_filled(body, 2.0, c.gamma_multiply(0.55));
                        pnt.rect_stroke(tab, 1.0, stroke);
                        pnt.rect_stroke(body, 2.0, stroke);
                    } else {
                        let body = egui::Rect::from_min_max(
                            small.left_top() + egui::vec2(3.0, 1.0),
                            small.right_bottom() - egui::vec2(3.0, 1.0),
                        );
                        pnt.rect_filled(body, 2.0, c.gamma_multiply(0.18));
                        pnt.rect_stroke(body, 2.0, stroke);
                        pnt.text(
                            body.center(),
                            egui::Align2::CENTER_CENTER,
                            icons::badge(kind),
                            egui::FontId::proportional(7.0 * app.icon_scale * app.ui_font_scale),
                            c,
                        );
                    }
                }
            }
            let name_color = if is_marked {
                Color32::WHITE
            } else {
                Color32::from_rgb(230, 233, 238)
            };
            ui.painter().text(
                name_rect.left_center() + egui::vec2(pad + 26.0 * app.icon_scale, 0.0),
                egui::Align2::LEFT_CENTER,
                clip_text(
                    &entry.name,
                    ((colw(0) - pad * 2.0 - 30.0 * app.icon_scale) / (text * 0.58)) as usize,
                ),
                egui::FontId::proportional(text),
                name_color,
            );
            x += colw(0);

            let cells: Vec<(String, Color32, bool)> = vec![
                (display_size(entry), Color32::from_rgb(190, 195, 205), false),
                (
                    simple_type(entry).to_string(),
                    Color32::from_rgb(190, 195, 205),
                    false,
                ),
                (
                    permissions_string(entry),
                    Color32::from_rgb(170, 190, 170),
                    true,
                ),
                (
                    format_time_opt(entry.modified),
                    Color32::from_rgb(185, 190, 200),
                    false,
                ),
                (
                    format_time_opt(entry.accessed),
                    Color32::from_rgb(175, 180, 190),
                    false,
                ),
                (
                    format_time_opt(entry.created),
                    Color32::from_rgb(175, 180, 190),
                    false,
                ),
                (
                    detailed_type(entry, kind),
                    Color32::from_rgb(185, 190, 200),
                    false,
                ),
            ];
            for (i, (val, color, mono)) in cells.into_iter().enumerate() {
                let w = colw(i + 1);
                let cell =
                    egui::Rect::from_min_size(egui::pos2(x, row_rect.top()), egui::vec2(w, row_h));
                let font = if mono {
                    egui::FontId::monospace(text * 0.95)
                } else {
                    egui::FontId::proportional(text)
                };
                let max_chars = ((w - pad * 2.0) / (text * 0.56)) as usize;
                ui.painter().text(
                    cell.left_center() + egui::vec2(pad, 0.0),
                    egui::Align2::LEFT_CENTER,
                    clip_text(&val, max_chars),
                    font,
                    color,
                );
                x += w;
            }
            let star_rect = egui::Rect::from_min_size(
                egui::pos2(x, row_rect.top()),
                egui::vec2(colw(8), row_h),
            );
            let star = if entry.starred { "★" } else { "☆" };
            let star_color = if entry.starred {
                Color32::from_rgb(240, 200, 80)
            } else {
                Color32::from_rgb(120, 125, 135)
            };
            ui.painter().text(
                star_rect.center(),
                egui::Align2::CENTER_CENTER,
                star,
                egui::FontId::proportional(text * 1.1),
                star_color,
            );

            let mut lx = row_rect.left();
            for i in 0..names.len() {
                lx += widths[i];
                if i + 1 < names.len() {
                    ui.painter().line_segment(
                        [
                            egui::pos2(lx, row_rect.top()),
                            egui::pos2(lx, row_rect.bottom()),
                        ],
                        egui::Stroke::new(0.5, Color32::from_rgba_unmultiplied(80, 85, 95, 80)),
                    );
                }
            }
            ui.painter().line_segment(
                [row_rect.left_bottom(), row_rect.right_bottom()],
                egui::Stroke::new(0.5, Color32::from_rgba_unmultiplied(80, 85, 95, 70)),
            );

            let star_resp = ui.interact(
                star_rect,
                ui.id().with(("star", &entry.path)),
                egui::Sense::click(),
            );
            if star_resp.clicked() {
                if let Some(e) = app.entries.iter_mut().find(|e| e.path == entry.path) {
                    e.starred = !e.starred;
                }
            } else {
                handle_entry_interaction(app, ui, entry, response);
            }
        }
        // empty area context menu
        let rem = ui.available_rect_before_wrap();
        if rem.height() > 4.0 {
            let resp = ui.interact(rem, ui.id().with("list_empty_bg"), egui::Sense::click());
            resp.context_menu(|ui| {
                render_background_menu(app, ui);
            });
        }
    });
    // also cover viewport area below scroll content (when content shorter than viewport)
    let vp = ui.clip_rect();
    let used_bottom = ui.min_rect().bottom();
    let below = egui::Rect::from_min_max(
        egui::pos2(vp.left(), used_bottom.max(vp.top()).min(vp.bottom())),
        vp.right_bottom(),
    );
    if below.height() > 4.0 {
        let resp = ui.interact(below, ui.id().with("list_empty_vp"), egui::Sense::click());
        resp.context_menu(|ui| {
            render_background_menu(app, ui);
        });
    }
}

fn render_grid(app: &mut FileManager, ui: &mut egui::Ui, visible: &[FileEntry]) {
    let item_w = 110.0 * app.icon_scale;
    let item_h = 96.0 * app.icon_scale;
    let icon_sz = 40.0 * app.icon_scale;
    ScrollArea::vertical()
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                for entry in visible {
                    let is_marked = app.selected.as_ref() == Some(&entry.path)
                        || app.selected_many.contains(&entry.path);
                    let kind = icons::kind_for_name(&entry.name, entry.is_dir, entry.is_symlink);
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(item_w, item_h), egui::Sense::click());
                    if is_marked || response.hovered() {
                        let bg = if is_marked {
                            Color32::from_rgb(55, 85, 125)
                        } else {
                            Color32::from_rgb(45, 50, 60)
                        };
                        ui.painter().rect_filled(rect, 8.0, bg);
                    }
                    let icon_rect = egui::Rect::from_center_size(
                        rect.center_top() + egui::vec2(0.0, 28.0 * app.icon_scale),
                        egui::vec2(icon_sz, icon_sz),
                    );
                    let thumb = app
                        .icon_cache
                        .get_thumbnail(ui.ctx(), &entry.path, &entry.name);
                    if let Some(tex) = thumb {
                        let size = tex.size_vec2();
                        let scale = (icon_rect.width() / size.x)
                            .min(icon_rect.height() / size.y)
                            .min(1.0);
                        let draw = egui::Rect::from_center_size(icon_rect.center(), size * scale);
                        ui.painter().image(
                            tex.id(),
                            draw,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        ui.painter().rect_stroke(
                            draw,
                            2.0,
                            egui::Stroke::new(
                                1.0,
                                Color32::from_rgba_unmultiplied(255, 255, 255, 35),
                            ),
                        );
                    } else {
                        let tex = app.icon_cache.get_for_entry(
                            ui.ctx(),
                            &entry.path,
                            &entry.name,
                            entry.is_dir,
                            entry.is_symlink,
                        );
                        if let Some(tex) = tex {
                            ui.painter().image(
                                tex.id(),
                                icon_rect,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                Color32::WHITE,
                            );
                        } else {
                            draw_grid_icon(ui, icon_rect, kind);
                        }
                    }
                    let name = truncate_name(&entry.name, 18);
                    ui.painter().text(
                        rect.center_bottom() - egui::vec2(0.0, 18.0 * app.icon_scale),
                        egui::Align2::CENTER_CENTER,
                        name,
                        egui::FontId::proportional(12.0 * app.icon_scale * app.ui_font_scale),
                        Color32::from_rgb(225, 228, 235),
                    );
                    let response = response.on_hover_text(entry.name.clone());
                    handle_entry_interaction(app, ui, entry, response);
                }
            });
            let rem = ui.available_rect_before_wrap();
            if rem.height() > 4.0 {
                let resp = ui.interact(rem, ui.id().with("grid_empty_bg"), egui::Sense::click());
                resp.context_menu(|ui| {
                    render_background_menu(app, ui);
                });
            }
        });
}

fn handle_entry_interaction(
    app: &mut FileManager,
    ui: &mut egui::Ui,
    entry: &FileEntry,
    response: egui::Response,
) {
    if response.clicked() {
        let ctrl = ui.input(|i| i.modifiers.command);
        let shift = ui.input(|i| i.modifiers.shift);
        if ctrl {
            app.toggle_select(entry.path.clone());
        } else if shift {
            app.select_range(entry.path.clone());
        } else {
            app.select_single(entry.path.clone());
        }
    }
    if response.double_clicked() {
        app.select_single(entry.path.clone());
        app.open_selected();
    }
    response.context_menu(|ui| {
        if !app.selected_many.contains(&entry.path) {
            app.select_single(entry.path.clone());
        }
        if ui.button("📂 Open").clicked() {
            app.open_selected();
            ui.close_menu();
        }
        if ui.button("📦 Open With...").clicked() {
            app.start_open_with();
            ui.close_menu();
        }
        ui.separator();
        if ui.button("✏ Rename").clicked() {
            app.start_rename();
            ui.close_menu();
        }
        if ui.button("🧾 Multi Rename").clicked() {
            app.start_multi_rename();
            ui.close_menu();
        }
        if ui.button("✂ Cut").clicked() {
            app.cut_selected();
            ui.close_menu();
        }
        if ui.button("📋 Copy").clicked() {
            app.copy_selected();
            ui.close_menu();
        }
        let can_paste = !matches!(app.clipboard, crate::gui::state::Clipboard::Empty);
        ui.add_enabled_ui(can_paste, |ui| {
            if ui.button("📌 Paste Files").clicked() {
                app.paste();
                ui.close_menu();
            }
        });
        ui.menu_button("📑 Copy Path", |ui| {
            if ui.button("📍 Copy Full Path").clicked() {
                ui.ctx().copy_text(entry.path.to_string_lossy().to_string());
                app.status = "Path copied".to_string();
                ui.close_menu();
            }
            if ui.button("📁 Copy Parent Path").clicked() {
                let p = entry
                    .path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                ui.ctx().copy_text(p);
                app.status = "Parent path copied".to_string();
                ui.close_menu();
            }
            if ui.button("🔤 Copy File Name").clicked() {
                ui.ctx().copy_text(entry.name.clone());
                app.status = "Name copied".to_string();
                ui.close_menu();
            }
        });
        if ui.button("📥 Move to...").clicked() {
            app.start_move_to();
            ui.close_menu();
        }
        if ui.button("📤 Copy to...").clicked() {
            app.start_copy_to();
            ui.close_menu();
        }
        ui.separator();
        if ui.button("🗑 Delete").clicked() {
            app.request_delete_selected();
            ui.close_menu();
        }
        if ui.button("🗜 Compress").clicked() {
            app.compress_selected();
            ui.close_menu();
        }
        if ui
            .button("🔐 Setup Enkripsi / Dekripsi (rclone crypt)...")
            .clicked()
        {
            app.open_rclone_crypt_dialog();
            ui.close_menu();
        }
        if ui.button("🛡 Open as Administrator").clicked() {
            app.open_as_admin();
            ui.close_menu();
        }
        ui.separator();
        if ui.button("💻 Open Terminal").clicked() {
            app.open_terminal_here();
            ui.close_menu();
        }
        if ui.button("⌨ Open Westerm").clicked() {
            app.open_westerm();
            ui.close_menu();
        }
        ui.menu_button("📨 Send to", |ui| {
            if ui.button("🔵 Bluetooth device").clicked() {
                app.send_to_bluetooth();
                ui.close_menu();
            }
        });
        ui.separator();
        if ui.button("ℹ Properties").clicked() {
            app.show_properties();
            ui.close_menu();
        }
        if ui.button("☑ Select All").clicked() {
            app.select_all();
            ui.close_menu();
        }
        ui.separator();
        ui.menu_button("📄 New Document", |ui| {
            let items = [
                ("📄 Empty File", "empty"),
                ("📊 LibreOffice Calc.ods", "calc"),
                ("🎨 LibreOffice Draw.odg", "draw"),
                ("📽 LibreOffice Impress.odp", "impress"),
                ("📝 LibreOffice Writer.odt", "writer"),
                ("📗 MS Excel.xlsx", "xlsx"),
                ("📙 MS PowerPoint.pptx", "pptx"),
                ("📘 MS Word.docx", "docx"),
                ("📃 Text File.txt", "txt"),
            ];
            for (label, key) in items {
                if ui.button(label).clicked() {
                    app.create_document(key);
                    ui.close_menu();
                }
            }
        });
        if ui.button("⭐ Add Bookmark").clicked() {
            let target = if entry.is_dir {
                entry.path.clone()
            } else {
                app.current.clone()
            };
            app.add_bookmark_path(target);
            app.status = "Bookmark added".to_string();
            ui.close_menu();
        }
        if ui.button("🔄 Reload / Refresh").clicked() {
            app.refresh();
            ui.close_menu();
        }
    });
}

fn draw_grid_icon(ui: &mut egui::Ui, rect: egui::Rect, kind: icons::FileIconKind) {
    let p = ui.painter_at(rect.expand(2.0));
    let c = icons::color(kind);
    let stroke = egui::Stroke::new(1.2_f32, c);
    match kind {
        icons::FileIconKind::Folder => {
            let tab = egui::Rect::from_min_max(
                rect.left_top() + egui::vec2(2.0, 6.0),
                rect.left_top() + egui::vec2(rect.width() * 0.45, rect.height() * 0.35),
            );
            let body = egui::Rect::from_min_max(
                rect.left_top() + egui::vec2(2.0, rect.height() * 0.28),
                rect.right_bottom() - egui::vec2(2.0, 4.0),
            );
            p.rect_filled(tab, 2.0, c.gamma_multiply(0.85));
            p.rect_filled(body, 4.0, c.gamma_multiply(0.55));
            p.rect_stroke(tab, 2.0, stroke);
            p.rect_stroke(body, 4.0, stroke);
        }
        _ => {
            let body = egui::Rect::from_min_max(
                rect.left_top() + egui::vec2(6.0, 2.0),
                rect.right_bottom() - egui::vec2(6.0, 2.0),
            );
            p.rect_filled(body, 4.0, c.gamma_multiply(0.18));
            p.rect_stroke(body, 4.0, stroke);
            let fold = [
                egui::pos2(body.right() - 10.0, body.top()),
                egui::pos2(body.right(), body.top() + 10.0),
                egui::pos2(body.right() - 10.0, body.top() + 10.0),
            ];
            p.add(egui::Shape::convex_polygon(
                fold.to_vec(),
                c.gamma_multiply(0.45),
                egui::Stroke::NONE,
            ));
            p.text(
                body.center(),
                egui::Align2::CENTER_CENTER,
                icons::badge(kind),
                egui::FontId::proportional(rect.height() * 0.24),
                c,
            );
        }
    }
}

fn truncate_name(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_string();
    }
    let mut s: String = name.chars().take(max.saturating_sub(1)).collect();
    s.push('…');
    s
}

fn apply_font_scale(ctx: &egui::Context, scale: f32) {
    let scale = scale.clamp(0.8, 2.0);
    let id = egui::Id::new("ui_font_scale_applied");
    let prev: f32 = ctx.data(|d| d.get_temp(id).unwrap_or(0.0));
    if (prev - scale).abs() < 0.01 {
        return;
    }
    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (
            egui::TextStyle::Small,
            egui::FontId::proportional(11.0 * scale),
        ),
        (
            egui::TextStyle::Body,
            egui::FontId::proportional(13.0 * scale),
        ),
        (
            egui::TextStyle::Button,
            egui::FontId::proportional(13.0 * scale),
        ),
        (
            egui::TextStyle::Heading,
            egui::FontId::proportional(18.0 * scale),
        ),
        (
            egui::TextStyle::Monospace,
            egui::FontId::monospace(12.0 * scale),
        ),
    ]
    .into();
    ctx.set_style(style);
    ctx.data_mut(|d| d.insert_temp(id, scale));
}

fn breadcrumb_segments(app: &FileManager) -> Vec<(String, PathBuf)> {
    if let Some(net) = &app.network {
        let mut out = vec![("Network".to_string(), PathBuf::from("/"))];
        let mut cur = String::new();
        for part in net.path.split('/').filter(|p| !p.is_empty()) {
            cur.push('/');
            cur.push_str(part);
            out.push((part.to_string(), PathBuf::from(cur.clone())));
        }
        if out.len() == 1 {
            out.push((net.path.clone(), PathBuf::from(&net.path)));
        }
        return out;
    }
    let path = app.current.clone();
    let mut parts: Vec<PathBuf> = Vec::new();
    let mut cur = path.clone();
    loop {
        parts.push(cur.clone());
        if let Some(parent) = cur.parent() {
            if parent == cur {
                break;
            }
            cur = parent.to_path_buf();
        } else {
            break;
        }
    }
    parts.reverse();
    parts
        .into_iter()
        .map(|p| {
            let label = if p.parent().is_none() {
                "/".to_string()
            } else {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("/")
                    .to_string()
            };
            (label, p)
        })
        .collect()
}

fn clip_text(s: &str, max_chars: usize) -> String {
    let max_chars = max_chars.max(4);
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        truncate_name(s, max_chars)
    }
}

fn render_details(app: &mut FileManager, ui: &mut egui::Ui) {
    ui.heading("Details");
    ui.separator();
    let Some(path) = app.selected.clone() else {
        ui.label("Select an item to inspect it.");
        return;
    };
    if app.is_remote() {
        ui.label("Path:");
        ui.label(RichText::new(path.display().to_string()).monospace());
        if let Some(entry) = app.entries.iter().find(|e| e.path == path) {
            ui.label(format!(
                "Type: {}",
                if entry.is_dir { "Directory" } else { "File" }
            ));
            ui.label(format!(
                "Size: {} ({} bytes)",
                crate::ops::format_bytes(entry.size),
                entry.size
            ));
            if let Some(m) = entry.modified {
                ui.label(format!("Modified: {}", format_time(m)));
            }
        }
    } else {
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) => {
                ui.label(format!("Error: {}", e));
                return;
            }
        };
        ui.label("Path:");
        ui.label(RichText::new(path.display().to_string()).monospace());
        ui.label(format!(
            "Type: {}",
            if meta.is_dir() {
                "Directory"
            } else if meta.file_type().is_symlink() {
                "Symlink"
            } else {
                "File"
            }
        ));
        ui.label(format!(
            "Size: {} ({} bytes)",
            crate::ops::format_bytes(meta.len()),
            meta.len()
        ));
        if let Ok(modified) = meta.modified() {
            ui.label(format!("Modified: {}", format_time(modified)));
        }
    }
    ui.separator();
    if ui.button("Compute SHA-256").clicked() {
        app.hash_selected();
    }
    if let Some(hash) = &app.details_hash {
        ui.label(RichText::new(hash).monospace());
    }
    ui.separator();
    ui.label("Preview:");
    match &app.preview.clone() {
        crate::gui::state::PreviewContent::Image { path } => {
            let tex_id = egui::Id::new(("img-preview", path.display().to_string()));
            let mut tex: Option<egui::TextureHandle> =
                ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(tex_id));
            if tex.is_none() {
                if let Ok(img) = image::open(path) {
                    let img = img.thumbnail(1200, 1200).to_rgba8();
                    let (w, h) = img.dimensions();
                    let t = ui.ctx().load_texture(
                        format!("preview:{}", path.display()),
                        egui::ColorImage::from_rgba_unmultiplied(
                            [w as usize, h as usize],
                            &img.into_raw(),
                        ),
                        egui::TextureOptions::LINEAR,
                    );
                    ui.ctx().data_mut(|d| d.insert_temp(tex_id, t.clone()));
                    tex = Some(t);
                }
            }
            if let Some(t) = tex {
                let size = t.size_vec2();
                let max_w = ui.available_width().max(100.0);
                let scale = (max_w / size.x).min(260.0 / size.y).min(1.0);
                ui.image((t.id(), size * scale));
            } else {
                ui.label("(unable to preview image)");
            }
        }
        crate::gui::state::PreviewContent::Media { kind, path, name } => {
            ui.label(RichText::new(format!("{}: {}", kind, name)).strong());
            ui.label(
                RichText::new(path.display().to_string())
                    .monospace()
                    .small(),
            );
            ui.add_space(6.0);
            if ui
                .button(format!("▶ Play {}", kind.to_lowercase()))
                .clicked()
            {
                let _ = std::process::Command::new("xdg-open").arg(path).spawn();
            }
            ui.label(
                RichText::new("Playback uses your system player (xdg-open).")
                    .small()
                    .color(Color32::from_rgb(160, 165, 175)),
            );
        }
        crate::gui::state::PreviewContent::Document { kind, path, name } => {
            ui.label(RichText::new(format!("{}: {}", kind, name)).strong());
            ui.label(
                RichText::new(path.display().to_string())
                    .monospace()
                    .small(),
            );
            ui.add_space(6.0);
            if ui.button(format!("Open {}", kind)).clicked() {
                let _ = std::process::Command::new("xdg-open").arg(path).spawn();
            }
            if kind == "HTML" {
                if let Ok(text) = std::fs::read_to_string(path) {
                    let snippet: String = text.chars().take(4000).collect();
                    ui.add_space(6.0);
                    ui.label(RichText::new("HTML source (snippet):").small());
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        ui.label(RichText::new(snippet).monospace().size(11.0));
                    });
                }
            } else {
                ui.label(
                    RichText::new("PDF preview opens in your system viewer.")
                        .small()
                        .color(Color32::from_rgb(160, 165, 175)),
                );
            }
        }
        crate::gui::state::PreviewContent::Text(t) => {
            let preview: String = t.chars().take(8000).collect();
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                ui.label(RichText::new(preview).monospace());
            });
        }
        crate::gui::state::PreviewContent::TooLarge => {
            ui.label("<file too large for preview>");
        }
        crate::gui::state::PreviewContent::Binary => {
            ui.label("<binary file>");
        }
        crate::gui::state::PreviewContent::None => {
            if let Some(preview) = &app.details_preview {
                let preview: String = preview.chars().take(8000).collect();
                ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    ui.label(RichText::new(preview).monospace());
                });
            } else {
                ui.label("(no preview)");
            }
        }
    }
}

fn render_dialog(app: &mut FileManager, ctx: &egui::Context) {
    let dialog = app.dialog.clone();
    match dialog {
        Dialog::None => {}
        Dialog::ConfirmDelete { paths } => {
            egui::Window::new("Confirm Delete")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!("Move {} item(s) to trash?", paths.len()));
                    for path in paths.iter().take(5) {
                        ui.label(RichText::new(path.display().to_string()).monospace());
                    }
                    ui.label("Directories will be moved to trash.");
                    ui.horizontal(|ui| {
                        if ui.button("Move to Trash").clicked() {
                            app.confirm_delete();
                        }
                        if ui.button("Cancel").clicked() {
                            app.dialog = Dialog::None;
                        }
                    });
                });
        }
        Dialog::Input {
            title,
            label,
            mut value,
            ..
        } => {
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(label);
                    let response = ui.text_edit_singleline(&mut value);
                    response.request_focus();
                    let submit = (response.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        || ui.button("OK").clicked();
                    if submit {
                        app.submit_input(value.clone());
                    }
                    if ui.button("Cancel").clicked() {
                        app.dialog = Dialog::None;
                    }
                    if !submit {
                        if let Dialog::Input {
                            action,
                            title,
                            label,
                            ..
                        } = app.dialog.clone()
                        {
                            app.dialog = Dialog::Input {
                                title,
                                label,
                                value,
                                action,
                            };
                        }
                    }
                });
        }
        Dialog::Properties { path } => {
            egui::Window::new("Properties")
                .collapsible(false)
                .resizable(true)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(RichText::new(path.display().to_string()).monospace());
                    if let Ok(meta) = std::fs::symlink_metadata(&path) {
                        ui.label(format!(
                            "Type: {}",
                            if meta.is_dir() {
                                "Directory"
                            } else if meta.file_type().is_symlink() {
                                "Symlink"
                            } else {
                                "File"
                            }
                        ));
                        ui.label(format!(
                            "Size: {} ({} bytes)",
                            crate::ops::format_bytes(meta.len()),
                            meta.len()
                        ));
                        if let Ok(m) = meta.modified() {
                            ui.label(format!("Modified: {}", format_time(m)));
                        }
                        if let Ok(a) = meta.accessed() {
                            ui.label(format!("Accessed: {}", format_time(a)));
                        }
                        if let Ok(c) = meta.created() {
                            ui.label(format!("Created: {}", format_time(c)));
                        }
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            let mode = meta.permissions().mode();
                            ui.label(format!(
                                "Permissions: {:o} ({})",
                                mode & 0o7777,
                                unix_mode_string(mode)
                            ));
                        }
                    }
                    if ui.button("Close").clicked() {
                        app.dialog = Dialog::None;
                    }
                });
        }
        Dialog::DeviceInfo { dev } => {
            egui::Window::new("Properties")
                .collapsible(false)
                .resizable(true)
                .default_width(520.0)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    let icon_name = if dev.removable {
                        "drive-removable-media-usb"
                    } else {
                        "drive-harddisk-system"
                    };
                    ui.horizontal(|ui| {
                        if let Some(tex) = app.icon_cache.get(ui.ctx(), icon_name) {
                            ui.image((tex.id(), egui::vec2(48.0, 48.0)));
                        }
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&dev.name).strong().size(18.0));
                            ui.label(
                                RichText::new(&dev.device)
                                    .monospace()
                                    .color(Color32::from_rgb(170, 175, 185)),
                            );
                        });
                    });
                    ui.add_space(8.0);
                    ui.separator();

                    // usage (GNOME-like)
                    if let Some(mp) = dev.mountpoint.as_ref() {
                        if let Some(usage) = disk_usage(mp) {
                            let used_s = crate::ops::format_bytes(usage.used);
                            let total_s = crate::ops::format_bytes(usage.total);
                            let free_s = crate::ops::format_bytes(usage.free);
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("{} used of {}", used_s, total_s)).strong(),
                            );
                            ui.label(
                                RichText::new(format!("{} free", free_s))
                                    .color(Color32::from_rgb(170, 175, 185)),
                            );
                            ui.add_space(6.0);
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width().min(460.0), 18.0),
                                egui::Sense::hover(),
                            );
                            ui.painter()
                                .rect_filled(rect, 6.0, Color32::from_rgb(70, 74, 84));
                            let frac = (usage.used as f64 / usage.total.max(1) as f64)
                                .clamp(0.0, 1.0) as f32;
                            let used_rect = egui::Rect::from_min_max(
                                rect.left_top(),
                                egui::pos2(rect.left() + rect.width() * frac, rect.bottom()),
                            );
                            ui.painter().rect_filled(
                                used_rect,
                                6.0,
                                Color32::from_rgb(86, 156, 255),
                            );
                            ui.add_space(8.0);
                        } else {
                            ui.label(
                                RichText::new("Could not read usage for this mount.")
                                    .color(Color32::from_rgb(220, 180, 120)),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new("Not mounted").color(Color32::from_rgb(220, 180, 120)),
                        );
                        ui.label(
                            RichText::new("Mount the volume to calculate used/free space.").small(),
                        );
                    }

                    ui.separator();
                    egui::Grid::new("disk_props_grid")
                        .num_columns(2)
                        .spacing([18.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Name").color(Color32::from_rgb(170, 175, 185)));
                            ui.label(&dev.name);
                            ui.end_row();
                            ui.label(RichText::new("Type").color(Color32::from_rgb(170, 175, 185)));
                            ui.label("Folder / Volume");
                            ui.end_row();
                            let fs = if dev.fsver.is_empty() {
                                dev.fstype.clone()
                            } else {
                                format!("{} {}", dev.fstype, dev.fsver)
                            };
                            ui.label(
                                RichText::new("Filesystem").color(Color32::from_rgb(170, 175, 185)),
                            );
                            ui.label(if fs.is_empty() { "—".to_string() } else { fs });
                            ui.end_row();
                            ui.label(
                                RichText::new("Contents").color(Color32::from_rgb(170, 175, 185)),
                            );
                            ui.label(format!("Size {}", dev.size));
                            ui.end_row();
                            let mp = dev
                                .mountpoint
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "—".to_string());
                            ui.label(
                                RichText::new("Location").color(Color32::from_rgb(170, 175, 185)),
                            );
                            ui.label(mp);
                            ui.end_row();
                            ui.label(
                                RichText::new("Device").color(Color32::from_rgb(170, 175, 185)),
                            );
                            ui.monospace(&dev.device);
                            ui.end_row();
                            if !dev.partlabel.is_empty() {
                                ui.label(
                                    RichText::new("Partition label")
                                        .color(Color32::from_rgb(170, 175, 185)),
                                );
                                ui.label(&dev.partlabel);
                                ui.end_row();
                            }
                            if !dev.model.is_empty() {
                                ui.label(
                                    RichText::new("Model").color(Color32::from_rgb(170, 175, 185)),
                                );
                                ui.label(&dev.model);
                                ui.end_row();
                            }
                            if !dev.uuid.is_empty() {
                                ui.label(
                                    RichText::new("UUID").color(Color32::from_rgb(170, 175, 185)),
                                );
                                ui.monospace(&dev.uuid);
                                ui.end_row();
                            }

                            if let Some(mp) = dev.mountpoint.as_ref() {
                                if let Ok(meta) = std::fs::metadata(mp) {
                                    if let Ok(m) = meta.modified() {
                                        ui.label(
                                            RichText::new("Modified")
                                                .color(Color32::from_rgb(170, 175, 185)),
                                        );
                                        ui.label(format_time(m));
                                        ui.end_row();
                                    }
                                    if let Ok(a) = meta.accessed() {
                                        ui.label(
                                            RichText::new("Accessed")
                                                .color(Color32::from_rgb(170, 175, 185)),
                                        );
                                        ui.label(format_time(a));
                                        ui.end_row();
                                    }
                                    if let Ok(c) = meta.created() {
                                        ui.label(
                                            RichText::new("Created")
                                                .color(Color32::from_rgb(170, 175, 185)),
                                        );
                                        ui.label(format_time(c));
                                        ui.end_row();
                                    }
                                    #[cfg(unix)]
                                    {
                                        use std::os::unix::fs::PermissionsExt;
                                        let mode = meta.permissions().mode();
                                        ui.label(
                                            RichText::new("Permissions")
                                                .color(Color32::from_rgb(170, 175, 185)),
                                        );
                                        ui.label(format!(
                                            "{:o} ({})",
                                            mode & 0o7777,
                                            unix_mode_string(mode)
                                        ));
                                        ui.end_row();
                                    }
                                }
                            }
                        });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Open in Disks").clicked() {
                            let _ = std::process::Command::new("gnome-disks")
                                .arg("--block-device")
                                .arg(&dev.device)
                                .spawn()
                                .or_else(|_| std::process::Command::new("gnome-disks").spawn());
                        }
                        if let Some(mp) = dev.mountpoint.as_ref() {
                            if ui.button("Open").clicked() {
                                app.navigate(mp.clone());
                                app.dialog = Dialog::None;
                            }
                        }
                        if ui.button("Close").clicked() {
                            app.dialog = Dialog::None;
                        }
                    });
                });
        }
        Dialog::PickFolder {
            title,
            mut value,
            move_mode,
        } => {
            egui::Window::new(title.clone())
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Destination folder:");
                    ui.text_edit_singleline(&mut value);
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            app.submit_pick_folder(value.clone(), move_mode);
                        }
                        if ui.button("Cancel").clicked() {
                            app.dialog = Dialog::None;
                        }
                    });
                    if !matches!(app.dialog, Dialog::None)
                        && !matches!(app.dialog, Dialog::PickFolder { .. })
                    {
                        return;
                    }
                    if let Dialog::PickFolder { title, .. } = app.dialog.clone() {
                        app.dialog = Dialog::PickFolder {
                            title,
                            value,
                            move_mode,
                        };
                    }
                });
        }
        Dialog::OpenWith {
            path,
            mime,
            apps,
            recommended,
            mut filter,
            mut selected,
        } => {
            let mut close = false;
            let mut open_idx: Option<usize> = None;
            egui::Window::new("Open With")
                .collapsible(false)
                .resizable(true)
                .default_size([620.0, 560.0])
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(RichText::new(path.display().to_string()).monospace());
                    ui.label(format!(
                        "Type: {}",
                        mime.clone().unwrap_or_else(|| "unknown".to_string())
                    ));
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Search:");
                        ui.text_edit_singleline(&mut filter);
                    });
                    ui.separator();
                    let filter_l = filter.to_lowercase();
                    let show = |i: usize| {
                        let a = &apps[i];
                        filter_l.is_empty()
                            || a.name.to_lowercase().contains(&filter_l)
                            || a.exec.to_lowercase().contains(&filter_l)
                    };
                    ui.label(RichText::new("Recommended Applications").strong());
                    egui::ScrollArea::vertical()
                        .max_height(170.0)
                        .id_source("rec_apps")
                        .show(ui, |ui| {
                            let mut any = false;
                            for &i in &recommended {
                                if !show(i) {
                                    continue;
                                }
                                any = true;
                                let a = &apps[i];
                                let row = ui
                                    .horizontal(|ui| {
                                        if let Some(tex) = app.icon_cache.get(ctx, &a.icon) {
                                            ui.image((tex.id(), egui::vec2(22.0, 22.0)));
                                        } else {
                                            ui.label("  ");
                                        }
                                        ui.selectable_label(selected == Some(i), &a.name)
                                    })
                                    .inner;
                                if row.clicked() {
                                    selected = Some(i);
                                }
                                if row.double_clicked() {
                                    open_idx = Some(i);
                                }
                            }
                            if !any {
                                ui.label("(no recommended application)");
                            }
                        });
                    ui.separator();
                    ui.label(RichText::new("All Applications").strong());
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .id_source("all_apps")
                        .show(ui, |ui| {
                            for i in 0..apps.len() {
                                if !show(i) {
                                    continue;
                                }
                                let a = &apps[i];
                                let row = ui
                                    .horizontal(|ui| {
                                        if let Some(tex) = app.icon_cache.get(ctx, &a.icon) {
                                            ui.image((tex.id(), egui::vec2(22.0, 22.0)));
                                        } else {
                                            ui.label("  ");
                                        }
                                        ui.selectable_label(
                                            selected == Some(i),
                                            format!("{}  —  {}", a.name, a.exec),
                                        )
                                    })
                                    .inner;
                                if row.clicked() {
                                    selected = Some(i);
                                }
                                if row.double_clicked() {
                                    open_idx = Some(i);
                                }
                            }
                        });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Open").clicked() {
                            open_idx = selected;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                app.dialog = Dialog::None;
                return;
            }
            if let Some(i) = open_idx {
                app.open_with_app(i);
                return;
            }
            if let Dialog::OpenWith {
                path: p2,
                mime: m2,
                apps: a2,
                recommended: r2,
                ..
            } = app.dialog.clone()
            {
                app.dialog = Dialog::OpenWith {
                    path: p2,
                    mime: m2,
                    apps: a2,
                    recommended: r2,
                    filter,
                    selected,
                };
            }
        }
    }
}

fn render_rclone_crypt_dialog(app: &mut FileManager, ctx: &egui::Context) {
    let Some(mut d) = app.rclone_crypt_dialog.clone() else {
        return;
    };
    let mut close = false;
    let mut create = false;
    let mut run = false;
    egui::Window::new("Setup Enkripsi / Dekripsi (rclone crypt)")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut d.mode_encrypt, true, "🔐 Encrypt / Buat Remote");
                ui.selectable_value(&mut d.mode_encrypt, false, "🔓 Decrypt (copy dari crypt)");
            });
            ui.separator();
            ui.label("Password & salt disimpan ter-obscure di ~/.config/rclone/rclone.conf (bukan plain text).");
            ui.label(RichText::new("⚠ Simpan password & salt. Jika hilang, data terenkripsi tidak bisa dipulihkan.").color(Color32::from_rgb(255, 190, 120)));
            ui.separator();
            ui.horizontal(|ui| { ui.label("Password (min 6):"); ui.add(egui::TextEdit::singleline(&mut d.password).password(true).desired_width(320.0)); });
            ui.horizontal(|ui| { ui.label("Salt (beda dari password):"); ui.add(egui::TextEdit::singleline(&mut d.salt).password(true).desired_width(320.0)); });
            ui.horizontal(|ui| { ui.label("Nama remote crypt:"); ui.text_edit_singleline(&mut d.remote_name); });
            ui.horizontal(|ui| { ui.label(if d.mode_encrypt { "Path tujuan terenkripsi (remote sumber):" } else { "Path/file di dalam remote crypt:" }); ui.text_edit_singleline(&mut d.remote_path); });
            ui.horizontal(|ui| { ui.label(if d.mode_encrypt { "Sumber lokal -> tujuan (di remote crypt):" } else { "Tujuan lokal (hasil decrypt):" }); ui.text_edit_singleline(&mut d.output); });
            ui.separator();
            ui.label(RichText::new("Encrypt: copy file lokal ke remote crypt (terenkripsi). Decrypt: copy dari remote crypt ke lokal (terdekripsi).").small());
            if !d.status.is_empty() { ui.colored_label(Color32::from_rgb(255, 190, 120), &d.status); }
            ui.horizontal(|ui| {
                if ui.button("Buat Remote Terenkripsi").clicked() { create = true; }
                if ui.button(if d.mode_encrypt { "Encrypt (Copy ke Crypt)" } else { "Decrypt (Copy ke Lokal)" }).clicked() { run = true; }
                if ui.button("Batal").clicked() { close = true; }
            });
        });
    if close {
        app.rclone_crypt_dialog = None;
        return;
    }
    if create {
        app.create_rclone_crypt_remote(d);
    } else if run {
        let encrypt = d.mode_encrypt;
        app.run_rclone_crypt_transfer(d, encrypt);
    } else {
        app.rclone_crypt_dialog = Some(d);
    }
}

fn render_network_dialog(app: &mut FileManager, ctx: &egui::Context) {
    let Some(mut dialog) = app.network_dialog.clone() else {
        return;
    };
    let mut close = false;
    let mut connect = false;
    let mut save = false;
    let mut delete_saved: Option<usize> = None;
    let mut load_saved: Option<usize> = None;
    egui::Window::new("Connect Network")
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label("Saved connections:");
            if dialog.saved.is_empty() {
                ui.label("(none)");
            } else {
                for (i, c) in dialog.saved.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let label = format!("{} [{} {}@{}]", c.name, c.protocol.label(), c.username, c.host);
                        if ui.selectable_label(dialog.selected_saved == Some(i), label).clicked() {
                            load_saved = Some(i);
                        }
                        if ui.small_button("Delete").clicked() { delete_saved = Some(i); }
                    });
                }
            }
            ui.separator();
            ui.horizontal(|ui| { ui.label("Name:"); ui.text_edit_singleline(&mut dialog.name); });
            ui.horizontal(|ui| {
                ui.label("Protocol:");
                ui.selectable_value(&mut dialog.protocol, Protocol::Sftp, "SFTP");
                ui.selectable_value(&mut dialog.protocol, Protocol::Ftp, "FTP");
                ui.selectable_value(&mut dialog.protocol, Protocol::Smb, "SMB");
            });
            ui.horizontal(|ui| { ui.label("Host:"); ui.text_edit_singleline(&mut dialog.host); });
            ui.horizontal(|ui| { ui.label("Port:"); ui.text_edit_singleline(&mut dialog.port); });
            ui.horizontal(|ui| { ui.label("Username:"); ui.text_edit_singleline(&mut dialog.username); });
            ui.horizontal(|ui| { ui.label("Password:"); ui.add(egui::TextEdit::singleline(&mut dialog.password).password(true)); });
            if dialog.protocol == Protocol::Smb {
                ui.horizontal(|ui| { ui.label("Share:"); ui.text_edit_singleline(&mut dialog.share); });
            }
            ui.horizontal(|ui| { ui.label("Start path:"); ui.text_edit_singleline(&mut dialog.start_path); });
            ui.horizontal(|ui| {
                if ui.button("Connect").clicked() { connect = true; }
                if ui.button("Save").clicked() { save = true; }
                if ui.button("Cancel").clicked() { close = true; }
            });
            ui.separator();
            ui.label("SFTP=SSH password, FTP=plain FTP, SMB=SMB2/3 share. Saved to ~/.config/rusty-files/connections.tsv");
        });
    if close {
        app.network_dialog = None;
        return;
    }
    if let Some(i) = delete_saved {
        app.delete_saved_network(i);
        return;
    }
    if let Some(i) = load_saved {
        if let Some(c) = dialog.saved.get(i).cloned() {
            dialog.selected_saved = Some(i);
            dialog.name = c.name;
            dialog.protocol = c.protocol;
            dialog.host = c.host;
            dialog.port = c.port;
            dialog.username = c.username;
            dialog.password = c.password;
            dialog.share = c.share;
            dialog.start_path = c.start_path;
        }
        app.network_dialog = Some(dialog);
        return;
    }
    if save {
        app.save_network_dialog(&dialog);
        return;
    }
    if connect {
        app.connect_network(dialog.clone());
        return;
    }
    app.network_dialog = Some(dialog);
}

fn quick_places() -> Vec<(String, PathBuf)> {
    let mut places = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        places.push(("Home".to_string(), PathBuf::from(home)));
    }
    for candidate in ["/mnt/teldrive", "/mnt/data", "/tmp", "/"] {
        let path = PathBuf::from(candidate);
        if path.exists() {
            places.push((candidate.to_string(), path));
        }
    }
    if let Ok(entries) = std::fs::read_dir("/mnt") {
        let mut extra = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && !places.iter().any(|(_, ex)| ex == &p) {
                extra.push((p.display().to_string(), p));
            }
        }
        extra.sort_by(|a, b| a.0.cmp(&b.0));
        places.extend(extra);
    }
    places
}

fn format_size(bytes: u64) -> String {
    crate::ops::format_bytes(bytes)
}

fn format_time_opt(time: Option<SystemTime>) -> String {
    time.map(format_time).unwrap_or_else(|| "—".to_string())
}

fn simple_type(entry: &FileEntry) -> &'static str {
    if entry.is_symlink {
        "Link"
    } else if entry.is_dir {
        "Folder"
    } else {
        "File"
    }
}

fn display_size(entry: &FileEntry) -> String {
    if entry.is_dir {
        if let Some(sz) = entry.folder_size {
            return format_size(sz);
        }
        if entry.meta_loaded {
            return format_size(entry.size);
        }
        return "…".to_string();
    }
    format_size(entry.size)
}

fn permissions_string(entry: &FileEntry) -> String {
    let Some(mode) = entry.mode else {
        return "—".to_string();
    };
    let bits = mode & 0o777;
    let mut s = String::with_capacity(9);
    for (shift, chars) in [
        (6, ['r', 'w', 'x']),
        (3, ['r', 'w', 'x']),
        (0, ['r', 'w', 'x']),
    ] {
        let part = (bits >> shift) & 0o7;
        s.push(if part & 0o4 != 0 { chars[0] } else { '-' });
        s.push(if part & 0o2 != 0 { chars[1] } else { '-' });
        s.push(if part & 0o1 != 0 { chars[2] } else { '-' });
    }
    format!("{:o} {}", bits, s)
}

fn detailed_type(entry: &FileEntry, kind: icons::FileIconKind) -> String {
    if entry.is_symlink {
        return "Symbolic link".to_string();
    }
    if entry.is_dir {
        return "Folder".to_string();
    }
    let ext = entry
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let label = match kind {
        icons::FileIconKind::Image => "Image",
        icons::FileIconKind::Video => "Video",
        icons::FileIconKind::Audio => "Audio",
        icons::FileIconKind::Archive => "Archive",
        icons::FileIconKind::Code => "Source code",
        icons::FileIconKind::Document => "Document",
        icons::FileIconKind::Executable => "Executable",
        icons::FileIconKind::Folder => "Folder",
        icons::FileIconKind::Generic => "File",
        icons::FileIconKind::Pdf => "PDF document",
        icons::FileIconKind::Font => "Font",
        icons::FileIconKind::Symlink => "Symbolic link",
    };
    if ext.is_empty() {
        label.to_string()
    } else {
        format!("{} (.{})", label, ext)
    }
}

fn unix_mode_string(mode: u32) -> String {
    let mut s = String::with_capacity(9);
    for (shift, chars) in [
        (6, ['r', 'w', 'x']),
        (3, ['r', 'w', 'x']),
        (0, ['r', 'w', 'x']),
    ] {
        let b = (mode >> shift) & 0o7;
        s.push(if b & 4 != 0 { chars[0] } else { '-' });
        s.push(if b & 2 != 0 { chars[1] } else { '-' });
        s.push(if b & 1 != 0 { chars[2] } else { '-' });
    }
    s
}

fn disk_usage(mount: &std::path::Path) -> Option<crate::gui::state::DiskUsage> {
    let out = std::process::Command::new("df")
        .args(["-B1", "-P"])
        .arg(mount)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1)?;
    // Filesystem 1B-blocks Used Available Capacity Mounted on
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 4 {
        return None;
    }
    let total = parts[1].parse::<u64>().ok()?;
    let used = parts[2].parse::<u64>().ok()?;
    let free = parts[3].parse::<u64>().ok()?;
    Some(crate::gui::state::DiskUsage { total, used, free })
}

fn format_time(time: SystemTime) -> String {
    let Ok(duration) = time.duration_since(UNIX_EPOCH) else {
        return "before epoch".to_string();
    };
    let secs = duration.as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year,
        month,
        day,
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}
