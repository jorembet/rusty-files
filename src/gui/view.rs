use crate::gui::icons;
use crate::gui::state::{is_slow_fs_path, Dialog, FileEntry, FileManager, KeyAction, SortKey, SortOrder, ViewMode};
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
    if app.poll_metadata_updates() || app.poll_devices() || app.poll_dir_load() || app.poll_preview() {
        ctx.request_repaint();
    }
    if app.dir_load_rx.is_some() || app.secondary_dir_load_rx.is_some() || app.preview_rx.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }
    if app.poll_file_op() || app.file_op.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(80));
    }
    if app.meta_rx.is_some() || app.secondary_meta_rx.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    // debounced search apply
    if let Some(t) = app.search_last_edit {
        if t.elapsed() >= std::time::Duration::from_millis(180) {
            app.search = app.search_pending.clone();
            app.search_last_edit = None;
            if app.search_recursive {
                app.refresh_recursive_search();
            }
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
                    ui.separator();
                    if ui.button("📋 Transfer Files — Status & Control...").clicked() {
                        app.open_transfer_queue();
                        ui.close_menu();
                    }
                });
                if ui.checkbox(&mut app.show_details, "Details").changed() {
                    app.persist_settings();
                }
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
                ui.separator();
                let right_reserved = 130.0 * app.ui_font_scale.max(1.0);
                let path_w = (ui.available_width() - right_reserved).clamp(160.0, 620.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(path_w, 28.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        if app.editing_path {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut app.path_input)
                                    .desired_width((path_w - 64.0).max(80.0))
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
                            let scroll_w = (path_w - 28.0).max(80.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(scroll_w, 28.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ScrollArea::horizontal()
                                        .id_salt("toolbar_path_breadcrumbs")
                                        .scroll_bar_visibility(
                                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                                        )
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 2.0;
                                                for (i, (label, path)) in crumbs.iter().enumerate()
                                                {
                                                    let is_last = i + 1 == crumbs.len();
                                                    let text =
                                                        RichText::new(label.clone()).color(
                                                            if is_last {
                                                                Color32::from_rgb(235, 238, 245)
                                                            } else {
                                                                Color32::from_rgb(140, 190, 255)
                                                            },
                                                        );
                                                    let btn = egui::Button::new(text).frame(false);
                                                    if ui.add(btn).clicked() {
                                                        app.navigate(path.clone());
                                                    }
                                                    if !is_last {
                                                        ui.label(
                                                            RichText::new("›").color(
                                                                Color32::from_rgb(140, 145, 155),
                                                            ),
                                                        );
                                                    }
                                                }
                                            });
                                        });
                                },
                            );
                            if ui.small_button("✎").on_hover_text("Edit path").clicked() {
                                app.editing_path = true;
                                app.path_input = app.location_label();
                            }
                        }
                    },
                );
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
            });
        });

    egui::TopBottomPanel::top("tabs")
        .frame(
            egui::Frame::none()
                .fill(Color32::from_rgb(26, 29, 36))
                .inner_margin(egui::Margin::symmetric(10.0_f32, 4.0_f32))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(44, 50, 60))),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mut switch_to = None;
                let mut close_idx = None;
                let tab_count = app.tabs.len();
                for (idx, tab) in app.tabs.iter().enumerate() {
                    let active = idx == app.active_tab;
                    let fill = if active {
                        Color32::from_rgb(52, 76, 112)
                    } else {
                        Color32::from_rgb(36, 40, 48)
                    };
                    egui::Frame::none()
                        .fill(fill)
                        .rounding(6.0)
                        .inner_margin(egui::Margin::symmetric(8.0_f32, 3.0_f32))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(&tab.title).small().color(if active {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_rgb(190, 196, 208)
                                            }),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    switch_to = Some(idx);
                                }
                                if tab_count > 1 && ui.small_button("×").clicked() {
                                    close_idx = Some(idx);
                                }
                            });
                        });
                }
                if ui
                    .small_button("+")
                    .on_hover_text("New Tab (Ctrl+Shift+T)")
                    .clicked()
                {
                    app.new_tab(app.current.clone());
                }
                if let Some(idx) = close_idx {
                    app.close_tab(idx);
                } else if let Some(idx) = switch_to {
                    app.switch_tab(idx);
                }
            });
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
                    "user-trash" => "🗑",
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
                        if place.icon == "user-trash" && !place.path.exists() {
                            let _ = std::fs::create_dir_all(&place.path);
                        }
                        app.navigate(place.path.clone());
                    }
                }
                if !app.dragging_paths.is_empty() && resp.hovered() {
                    ui.painter().rect_stroke(
                        rect,
                        6.0,
                        egui::Stroke::new(1.5_f32, Color32::from_rgb(120, 180, 255)),
                    );
                    if ui.input(|i| i.pointer.any_released()) {
                        let sources = std::mem::take(&mut app.dragging_paths);
                        if place.icon == "user-trash" {
                            for p in sources {
                                let _ = crate::trash_path(&p);
                            }
                            let _ = app.load();
                        } else {
                            let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
                            app.transfer_paths(sources, place.path.clone(), !ctrl);
                        }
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
                        app.refresh_devices_async();
                        app.status = "Refreshing devices...".to_string();
                    }
                });
            });
            ui.add_space(4.0);
            let devices = app.cached_devices.clone();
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
                let icon_name = if dev.fstype == "fuse.rclone" {
                    "network-server"
                } else if dev.removable {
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
                        if dev.fstype == "fuse.rclone" {
                            "folder-remote"
                        } else if dev.removable {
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
                    let fallback = if dev.fstype == "fuse.rclone" {
                        "☁"
                    } else if dev.removable {
                        "⏏"
                    } else {
                        "🗄"
                    };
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
            if app.dual_pane {
                ui.columns(2, |cols| {
                    egui::Frame::none()
                        .fill(Color32::from_rgb(30, 34, 42))
                        .rounding(egui::Rounding::same(12.0))
                        .inner_margin(egui::Margin::same(10.0))
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            if app.active_pane == 0 {
                                Color32::from_rgb(90, 135, 210)
                            } else {
                                Color32::from_rgb(48, 54, 66)
                            },
                        ))
                        .show(&mut cols[0], |ui| {
                            render_sort_bar(app, ui);
                            if app.is_in_trash() {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("🗑 Trash")
                                            .strong()
                                            .color(Color32::from_rgb(235, 190, 120)),
                                    );
                                    if !app.selected_paths().is_empty()
                                        && ui.button("♻ Restore Selected").clicked()
                                    {
                                        app.restore_selected_from_trash();
                                    }
                                    if !app.entries.is_empty()
                                        && ui.button("🗑 Empty Trash").clicked()
                                    {
                                        app.request_empty_trash();
                                    }
                                });
                            }
                            ui.add_space(4.0);
                            ui.separator();
                            ui.add_space(4.0);
                            render_table(app, ui);
                        });

                    egui::Frame::none()
                        .fill(Color32::from_rgb(30, 34, 42))
                        .rounding(egui::Rounding::same(12.0))
                        .inner_margin(egui::Margin::same(10.0))
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            if app.active_pane == 1 {
                                Color32::from_rgb(90, 135, 210)
                            } else {
                                Color32::from_rgb(48, 54, 66)
                            },
                        ))
                        .show(&mut cols[1], |ui| {
                            render_secondary_pane(app, ui);
                        });
                });
            } else {
                egui::Frame::none()
                    .fill(Color32::from_rgb(30, 34, 42))
                    .rounding(egui::Rounding::same(12.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .stroke(egui::Stroke::new(1.0, Color32::from_rgb(48, 54, 66)))
                    .show(ui, |ui| {
                        render_sort_bar(app, ui);
                        if app.is_in_trash() {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("🗑 Trash")
                                        .strong()
                                        .color(Color32::from_rgb(235, 190, 120)),
                                );
                                if !app.selected_paths().is_empty()
                                    && ui.button("♻ Restore Selected").clicked()
                                {
                                    app.restore_selected_from_trash();
                                }
                                if !app.entries.is_empty()
                                    && ui.button("🗑 Empty Trash").clicked()
                                {
                                    app.request_empty_trash();
                                }
                            });
                        }
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);
                        render_table(app, ui);
                    });
            }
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
                if let Some(op) = &mut app.file_op {
                    ui.separator();
                    let frac = if op.bytes_total > 0 {
                        (op.bytes_done as f64 / op.bytes_total as f64).clamp(0.0, 1.0) as f32
                    } else {
                        (op.done as f32 / op.total.max(1) as f32).clamp(0.0, 1.0)
                    };
                    let pct = (frac * 100.0).round() as u32;
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .desired_width(180.0)
                            .text(format!("{} {}% ({}/{})", op.label, pct, op.done, op.total)),
                    );
                    if op.minimized {
                        if ui.small_button("🗖 Show Transfer").clicked() {
                            op.minimized = false;
                        }
                    } else if ui.small_button("— Minimize").clicked() {
                        op.minimized = true;
                    }
                    if ui.small_button("Cancel").clicked() {
                        op.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        if op.detached {
                            crate::gui::state::send_transfer_ctrl("cancel");
                        }
                    }
                } else if let Some((_, _, _, q)) = crate::gui::state::read_transfer_queue() {
                    if !q.is_empty() {
                        ui.separator();
                        if ui
                            .small_button(format!("📋 Transfer Files ({})", q.len()))
                            .on_hover_text("Open transfer file list & control")
                            .clicked()
                        {
                            app.open_transfer_queue();
                        }
                    } else {
                        ui.separator();
                        if ui
                            .small_button("📋 Transfers")
                            .on_hover_text("Open transfer file list & control")
                            .clicked()
                        {
                            app.open_transfer_queue();
                        }
                    }
                } else {
                    ui.separator();
                    if ui
                        .small_button("📋 Transfers")
                        .on_hover_text("Open transfer file list & control")
                        .clicked()
                    {
                        app.open_transfer_queue();
                    }
                }
            });
        });

    render_dialog(app, ctx);
    render_transfer_modal(app, ctx);
    render_conflict_dialog(app, ctx);
    render_network_dialog(app, ctx);
    render_rclone_crypt_dialog(app, ctx);

    if !app.dragging_paths.is_empty() {
        if let Some(pos) = ctx.pointer_interact_pos() {
            let ctrl = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
            let label = format!(
                "{} {} item(s)",
                if ctrl { "Copy" } else { "Move" },
                app.dragging_paths.len()
            );
            egui::Area::new(egui::Id::new("drag_badge"))
                .fixed_pos(pos + egui::vec2(14.0, 14.0))
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(RichText::new(label).small().strong());
                    });
                });
        }
        if ctx.input(|i| i.pointer.any_released()) {
            app.dragging_paths.clear();
        }
    }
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
        if matches!(app.dialog, Dialog::QuickPreview { .. }) && i.key_pressed(egui::Key::Space) {
            actions.push(KeyAction::Escape);
            return;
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
        if i.key_pressed(egui::Key::F3) {
            actions.push(KeyAction::ToggleDualPane);
        }
        if ctrl && i.key_pressed(egui::Key::L) {
            actions.push(KeyAction::EditPath);
        }
        if ctrl && i.modifiers.shift && i.key_pressed(egui::Key::N) {
            actions.push(KeyAction::NewFolder);
        }
        if ctrl && i.modifiers.shift && i.key_pressed(egui::Key::T) {
            actions.push(KeyAction::NewTab);
        }
        if ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::W) {
            actions.push(KeyAction::CloseTab);
        }
        if i.key_pressed(egui::Key::F2) && !editing_path {
            actions.push(KeyAction::Rename);
        }

        if !editing_path {
            if ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::Z) {
                actions.push(KeyAction::Undo);
            }
            if (ctrl && i.key_pressed(egui::Key::Y))
                || (ctrl && i.modifiers.shift && i.key_pressed(egui::Key::Z))
            {
                actions.push(KeyAction::Redo);
            }
            if ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::C) {
                actions.push(KeyAction::Copy);
            }
            if ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::D) {
                actions.push(KeyAction::Duplicate);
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
            if i.key_pressed(egui::Key::Space) {
                actions.push(KeyAction::QuickPreview);
            }
            if i.key_pressed(egui::Key::ArrowDown) {
                actions.push(KeyAction::Down);
            }
            if i.key_pressed(egui::Key::ArrowUp) {
                actions.push(KeyAction::Up);
            }
            if i.key_pressed(egui::Key::ArrowLeft) {
                actions.push(KeyAction::NavLeft);
            }
            if i.key_pressed(egui::Key::ArrowRight) {
                actions.push(KeyAction::NavRight);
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
    ScrollArea::horizontal()
        .id_salt("primary_header_bar")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let nav = |ui: &mut egui::Ui, label: &str| {
                    ui.add_sized([26.0, 24.0], egui::Button::new(label))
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
                if ui
                    .selectable_label(app.view_mode == ViewMode::List, "☰ List")
                    .on_hover_text("List View")
                    .clicked()
                {
                    app.view_mode = ViewMode::List;
                    app.persist_settings();
                }
                if ui
                    .selectable_label(app.view_mode == ViewMode::Grid, "Icons")
                    .on_hover_text("Icons View")
                    .clicked()
                {
                    app.view_mode = ViewMode::Grid;
                    app.persist_settings();
                }
                if ui
                    .selectable_label(app.dual_pane, "Split")
                    .on_hover_text("Toggle Dual-Pane (F3)")
                    .clicked()
                {
                    app.toggle_dual_pane();
                }
                if app.dual_pane {
                    ui.toggle_value(&mut app.compare_split, "Diff")
                        .on_hover_text("Highlight differences between left & right panels");
                }
                ui.separator();
                if ui.small_button("−").on_hover_text("Perkecil").clicked() {
                    app.icon_scale = (app.icon_scale - 0.1).max(0.6);
                    app.persist_settings();
                }
                ui.label(
                    RichText::new(format!("{}%", (app.icon_scale * 100.0) as i32)).small(),
                );
                if ui.small_button("+").on_hover_text("Perbesar").clicked() {
                    app.icon_scale = (app.icon_scale + 0.1).min(2.4);
                    app.persist_settings();
                }
                ui.separator();
                let search_resp = ui.add(
                    egui::TextEdit::singleline(&mut app.search_pending)
                        .desired_width(100.0)
                        .hint_text("Search..."),
                );
                if search_resp.changed() {
                    app.search_last_edit = Some(std::time::Instant::now());
                }
                egui::ComboBox::from_id_salt("type_filter_combo")
                    .width(68.0)
                    .selected_text(app.type_filter.label())
                    .show_ui(ui, |ui| {
                        for tf in [
                            crate::gui::state::TypeFilter::All,
                            crate::gui::state::TypeFilter::Folders,
                            crate::gui::state::TypeFilter::Images,
                            crate::gui::state::TypeFilter::Videos,
                            crate::gui::state::TypeFilter::Audio,
                            crate::gui::state::TypeFilter::Documents,
                            crate::gui::state::TypeFilter::Archives,
                        ] {
                            ui.selectable_value(&mut app.type_filter, tf, tf.label());
                        }
                    });
                if ui
                    .checkbox(&mut app.search_recursive, "Sub")
                    .on_hover_text("Search recursively in subfolders")
                    .changed()
                {
                    app.refresh_recursive_search();
                }
                if ui
                    .checkbox(&mut app.show_hidden, "Hidden")
                    .on_hover_text("Show hidden files")
                    .changed()
                {
                    app.persist_settings();
                }
                ui.separator();
                let visible = app.visible_entries().len();
                ui.label(
                    RichText::new(format!("{}/{}", visible, app.entries.len()))
                        .small()
                        .color(Color32::from_rgb(160, 170, 185)),
                );
            });
        });
}

fn render_table(app: &mut FileManager, ui: &mut egui::Ui) {
    let visible: Vec<FileEntry> = if app.search_recursive && !app.search.trim().is_empty() {
        app.recursive_results.clone()
    } else {
        app.visible_entries().into_iter().cloned().collect()
    };
    match app.view_mode {
        ViewMode::List => render_list_pane(app, ui, &visible, false),
        ViewMode::Grid => render_grid_pane(app, ui, &visible, false),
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
    let state: Option<TotalSizeState> = ui.ctx().data(|d| d.get_temp(id));
    let state = match state {
        Some(s) => s,
        None => {
            let slow = is_slow_fs_path(&app.current);
            let initial = TotalSizeState {
                loading: !slow,
                size: None,
                skipped: slow,
            };
            ui.ctx().data_mut(|d| d.insert_temp(id, initial.clone()));
            if !slow {
                let ctx_bg = ui.ctx().clone();
                let p_bg = app.current.clone();
                std::thread::spawn(move || {
                    let s = calc_dir_size(&p_bg, 200_000, 2);
                    ctx_bg.data_mut(|d| {
                        d.insert_temp(
                            id,
                            TotalSizeState {
                                loading: false,
                                size: Some(s),
                                skipped: false,
                            },
                        )
                    });
                    ctx_bg.request_repaint();
                });
            }
            initial
        }
    };
    if state.loading {
        ui.label("📦 Total size: calculating...");
    } else if let Some(size) = state.size {
        ui.label(format!("📦 Total size: {}", format_bytes_si(size)));
    } else if state.skipped {
        ui.label("📦 Total size: — (slow filesystem)");
    } else {
        ui.label("📦 Total size: —");
    }
    if ui.small_button("Recalculate").clicked() {
        ui.ctx().data_mut(|d| d.remove::<TotalSizeState>(id));
        ui.close_menu();
    }
    if ui.button("ℹ Properties").clicked() {
        let p = app.current.clone();
        app.dialog = crate::gui::state::Dialog::Properties {
            path: p,
            custom_perms: false,
        };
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

fn render_list_pane(
    app: &mut FileManager,
    ui: &mut egui::Ui,
    visible: &[FileEntry],
    is_secondary: bool,
) {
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

    let scroll_out = ScrollArea::both()
        .id_salt(if is_secondary {
            "sec_list_scroll"
        } else {
            "pri_list_scroll"
        })
        .auto_shrink([false; 2])
        .show(ui, |ui| {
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
            let resp = ui.interact(
                sort_zone,
                ui.id().with((is_secondary, "hdr", i)),
                egui::Sense::click(),
            );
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
                        SortOrder::Asc => " ^",
                        SortOrder::Desc => " v",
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
            let resp = ui.interact(
                handle,
                ui.id().with((is_secondary, "colresize", i)),
                egui::Sense::drag(),
            );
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
                ui.id().with((is_secondary, "row", &entry.path, row_idx)),
                egui::Sense::click_and_drag(),
            );
            let is_marked = if is_secondary {
                app.secondary_selected.as_ref() == Some(&entry.path)
            } else {
                app.selected.as_ref() == Some(&entry.path)
                    || app.selected_many.contains(&entry.path)
            };
            let kind = icons::kind_for_name(&entry.name, entry.is_dir, entry.is_symlink);
            let bg = if is_marked {
                Color32::from_rgb(52, 82, 122)
            } else if response.hovered() {
                Color32::from_rgb(48, 54, 66)
            } else if app.dual_pane && app.compare_split {
                let other_has = if is_secondary {
                    app.entries.iter().any(|e| e.name == entry.name)
                } else {
                    app.secondary_entries.iter().any(|e| e.name == entry.name)
                };
                if !other_has {
                    Color32::from_rgba_unmultiplied(120, 90, 40, 45)
                } else if row_idx % 2 == 1 {
                    stripe
                } else {
                    Color32::TRANSPARENT
                }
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
                ui.id().with((is_secondary, "star", &entry.path)),
                egui::Sense::click(),
            );
            if star_resp.clicked() {
                app.toggle_star(&entry.path);
            } else {
                handle_pane_entry_interaction(app, ui, entry, response, is_secondary);
            }
        }
        // empty area context menu
        let rem = ui.available_rect_before_wrap();
        if rem.height() > 4.0 {
            let resp = ui.interact(
                rem,
                ui.id().with((is_secondary, "list_empty_bg")),
                egui::Sense::click(),
            );
            if !is_secondary {
                resp.context_menu(|ui| {
                    render_background_menu(app, ui);
                });
            }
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
        let resp = ui.interact(
            below,
            ui.id().with((is_secondary, "list_empty_vp")),
            egui::Sense::click(),
        );
        if !is_secondary {
            resp.context_menu(|ui| {
                render_background_menu(app, ui);
            });
        }
    }
}

fn render_grid_pane(
    app: &mut FileManager,
    ui: &mut egui::Ui,
    visible: &[FileEntry],
    is_secondary: bool,
) {
    let item_w = 110.0 * app.icon_scale;
    let item_h = 96.0 * app.icon_scale;
    let icon_sz = 40.0 * app.icon_scale;
    ScrollArea::vertical()
        .id_salt(if is_secondary {
            "sec_grid_scroll"
        } else {
            "pri_grid_scroll"
        })
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                for entry in visible {
                    let is_marked = if is_secondary {
                        app.secondary_selected.as_ref() == Some(&entry.path)
                    } else {
                        app.selected.as_ref() == Some(&entry.path)
                            || app.selected_many.contains(&entry.path)
                    };
                    let kind = icons::kind_for_name(&entry.name, entry.is_dir, entry.is_symlink);
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(item_w, item_h), egui::Sense::click_and_drag());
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
                    handle_pane_entry_interaction(app, ui, entry, response, is_secondary);
                }
            });
            let rem = ui.available_rect_before_wrap();
            if rem.height() > 4.0 {
                let resp = ui.interact(
                    rem,
                    ui.id().with((is_secondary, "grid_empty_bg")),
                    egui::Sense::click(),
                );
                if !is_secondary {
                    resp.context_menu(|ui| {
                        render_background_menu(app, ui);
                    });
                }
            }
        });
}

fn handle_pane_entry_interaction(
    app: &mut FileManager,
    ui: &mut egui::Ui,
    entry: &FileEntry,
    response: egui::Response,
    is_secondary: bool,
) {
    if response.drag_started() {
        if is_secondary {
            app.secondary_selected = Some(entry.path.clone());
            app.dragging_paths = vec![entry.path.clone()];
        } else {
            if !app.selected_many.contains(&entry.path) && app.selected.as_ref() != Some(&entry.path)
            {
                app.select_single(entry.path.clone());
            }
            app.dragging_paths = app.selected_paths();
        }
    }
    if entry.is_dir && !app.dragging_paths.is_empty() && response.hovered() {
        ui.painter().rect_stroke(
            response.rect,
            4.0,
            egui::Stroke::new(1.5_f32, Color32::from_rgb(120, 180, 255)),
        );
        if ui.input(|i| i.pointer.any_released()) {
            let sources = std::mem::take(&mut app.dragging_paths);
            let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
            app.transfer_paths(sources, entry.path.clone(), !ctrl);
        }
    }
    if response.clicked() {
        if is_secondary {
            app.active_pane = 1;
            app.secondary_selected = Some(entry.path.clone());
            app.refresh_details();
        } else {
            app.active_pane = 0;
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
    }
    if response.double_clicked() {
        if is_secondary {
            if entry.is_dir {
                app.navigate_secondary(entry.path.clone());
            } else {
                let _ = std::process::Command::new("xdg-open").arg(&entry.path).spawn();
            }
        } else {
            app.select_single(entry.path.clone());
            app.open_selected();
        }
    }
    if is_secondary {
        return;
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
        if ui.button("📑 Duplicate (Ctrl+D)").clicked() {
            app.duplicate_selected();
            ui.close_menu();
        }
        if ui.button("🔗 Create Symlink").clicked() {
            app.start_create_symlink();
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
        if app.is_in_trash() {
            if ui.button("♻ Restore from Trash").clicked() {
                app.restore_selected_from_trash();
                ui.close_menu();
            }
            if ui.button("🗑 Empty Trash").clicked() {
                app.request_empty_trash();
                ui.close_menu();
            }
            ui.separator();
        }
        if ui.button("🗑 Delete").clicked() {
            app.request_delete_selected();
            ui.close_menu();
        }
        if app
            .selected
            .as_ref()
            .map(|p| crate::gui::state::FileManager::is_archive_path(p))
            .unwrap_or(false)
        {
            if ui.button("📦 Extract Here").clicked() {
                app.extract_selected(false);
                ui.close_menu();
            }
            if ui.button("📂 Extract to Folder").clicked() {
                app.extract_selected(true);
                ui.close_menu();
            }
        }
        ui.menu_button("🗜 Compress", |ui| {
            if ui.button("🗜 Compress to .zip").clicked() {
                app.compress_selected();
                ui.close_menu();
            }
            if ui.button("🗜 Compress to .tar.gz").clicked() {
                app.compress_selected_tar_gz();
                ui.close_menu();
            }
        });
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
    let Some(path) = app.active_selected() else {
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
                "Size: {}",
                format_bytes_si(entry.size),
            ));
            if let Some(m) = entry.modified {
                ui.label(format!("Modified: {}", format_time(m)));
            }
        }
    } else {
        ui.label("Path:");
        ui.label(RichText::new(path.display().to_string()).monospace());
        let entry = app
            .entries
            .iter()
            .chain(app.secondary_entries.iter())
            .find(|e| e.path == path)
            .cloned();
        if let Some(entry) = entry {
            ui.label(format!(
                "Type: {}",
                if entry.is_dir {
                    "Directory"
                } else if entry.is_symlink {
                    "Symlink"
                } else {
                    "File"
                }
            ));
            let size = if entry.is_dir {
                entry.folder_size.unwrap_or(entry.size)
            } else {
                entry.size
            };
            ui.label(format!("Size: {}", format_bytes_si(size)));
            if let Some(modified) = entry.modified {
                ui.label(format!("Modified: {}", format_time(modified)));
            }
            if entry.is_dir && !entry.meta_loaded {
                ui.label(
                    RichText::new("Metadata loading...")
                        .small()
                        .color(Color32::from_rgb(160, 168, 180)),
                );
            }
        }
    }
    ui.separator();
    if ui.button("Compute SHA-256").clicked() {
        app.hash_selected();
    }
    if let Some(hash) = &app.details_hash {
        ui.label(RichText::new(hash).monospace().small());
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.checksum_input)
                    .desired_width(170.0)
                    .hint_text("Verify SHA-256..."),
            );
            let expected = app.checksum_input.trim().to_ascii_lowercase();
            if !expected.is_empty() {
                if expected == hash.to_ascii_lowercase() {
                    ui.label(RichText::new("✓ Match").strong().color(Color32::from_rgb(120, 220, 140)));
                } else {
                    ui.label(RichText::new("✗ Mismatch").strong().color(Color32::from_rgb(240, 110, 110)));
                }
            }
        });
    }
    ui.separator();
    ui.label("Preview:");
    if crate::gui::state::FileManager::is_archive_path(&path) {
        let arch_id = egui::Id::new(("archive-preview", path.display().to_string()));
        let listing: Option<String> = ui.ctx().data(|d| d.get_temp(arch_id));
        let listing = match listing {
            Some(s) => s,
            None => {
                let init = "Loading archive contents...".to_string();
                ui.ctx().data_mut(|d| d.insert_temp(arch_id, init.clone()));
                let ctx_bg = ui.ctx().clone();
                let p_bg = path.clone();
                std::thread::spawn(move || {
                    let s = list_archive_contents(&p_bg);
                    ctx_bg.data_mut(|d| d.insert_temp(arch_id, s));
                    ctx_bg.request_repaint();
                });
                init
            }
        };
        ScrollArea::vertical()
            .id_salt("archive_preview_scroll")
            .auto_shrink([false, false])
            .max_height(ui.available_height().max(260.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(listing).monospace().small()).wrap());
            });
        return;
    }
    match &app.preview.clone() {
        crate::gui::state::PreviewContent::Image { path } => {
            let state_id = egui::Id::new(("img-preview-state", path.display().to_string()));
            let state = ui.ctx().data(|d| d.get_temp::<MediaPreviewState>(state_id));
            let state = match state {
                Some(s) => s,
                None => {
                    let initial = MediaPreviewState { loading: true, tex: None, info: Vec::new() };
                    ui.ctx().data_mut(|d| d.insert_temp(state_id, initial.clone()));
                    let ctx_bg = ui.ctx().clone();
                    let path_bg = path.clone();
                    std::thread::spawn(move || {
                        let res = build_image_preview_state(&ctx_bg, &path_bg, 1200, "preview");
                        ctx_bg.data_mut(|d| d.insert_temp(state_id, res));
                        ctx_bg.request_repaint();
                    });
                    initial
                }
            };
            if state.loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Loading image preview...").small().color(Color32::from_rgb(170, 175, 185)));
                });
            } else if let Some(t) = &state.tex {
                let size = t.size_vec2();
                let target_w = ui.available_width().max(100.0);
                let target_h = size.y * (target_w / size.x.max(1.0));
                let max_h = ui.available_height().max(260.0);
                if target_h <= max_h {
                    ui.image((t.id(), egui::vec2(target_w, target_h)));
                } else {
                    ScrollArea::vertical()
                        .id_salt("img_preview_scroll")
                        .auto_shrink([false, false])
                        .max_height(max_h)
                        .show(ui, |ui| {
                            let inner_w = ui.available_width().max(100.0);
                            let inner_h = size.y * (inner_w / size.x.max(1.0));
                            ui.image((t.id(), egui::vec2(inner_w, inner_h)));
                        });
                }
            } else {
                ui.label("(unable to preview image)");
            }
        }
        crate::gui::state::PreviewContent::Media { kind, path, name } => {
            let cache_key = egui::Id::new(("media-preview", path.display().to_string()));
            let state = ui
                .ctx()
                .data(|d| d.get_temp::<MediaPreviewState>(cache_key));
            let state = match state {
                Some(s) => s,
                None => {
                    let initial = MediaPreviewState {
                        loading: true,
                        tex: None,
                        info: Vec::new(),
                    };
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(cache_key, initial.clone()));
                    let ctx_bg = ui.ctx().clone();
                    let path_bg = path.clone();
                    let kind_bg = kind.clone();
                    std::thread::spawn(move || {
                        let result = build_media_preview(&ctx_bg, &path_bg, &kind_bg);
                        ctx_bg.data_mut(|d| d.insert_temp(cache_key, result));
                        ctx_bg.request_repaint();
                    });
                    initial
                }
            };

            if state.loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!("Loading {} preview...", kind.to_lowercase()))
                            .small()
                            .color(Color32::from_rgb(170, 175, 185)),
                    );
                });
            } else if let Some(t) = &state.tex {
                let size = t.size_vec2();
                let target_w = ui.available_width().max(100.0);
                let target_h = size.y * (target_w / size.x.max(1.0));
                let max_h = ui.available_height().max(240.0);
                if target_h <= max_h {
                    ui.image((t.id(), egui::vec2(target_w, target_h)));
                } else {
                    ScrollArea::vertical()
                        .id_salt("media_preview_scroll")
                        .auto_shrink([false, false])
                        .max_height(max_h)
                        .show(ui, |ui| {
                            let inner_w = ui.available_width().max(100.0);
                            let inner_h = size.y * (inner_w / size.x.max(1.0));
                            ui.image((t.id(), egui::vec2(inner_w, inner_h)));
                        });
                }
                ui.add_space(6.0);
            }

            ui.label(RichText::new(format!("{}: {}", kind, name)).strong());
            for (k, v) in &state.info {
                ui.label(
                    RichText::new(format!("{}: {}", k, v))
                        .small()
                        .color(Color32::from_rgb(185, 192, 205)),
                );
            }
            ui.add_space(6.0);

            let player_key = egui::Id::new("media_preview_pid");
            let running_pid: Option<(u32, String)> =
                ui.ctx().data(|d| d.get_temp(player_key));
            let is_playing_this = running_pid
                .as_ref()
                .map(|(pid, p)| *p == path.display().to_string() && is_pid_alive(*pid))
                .unwrap_or(false);

            ui.horizontal_wrapped(|ui| {
                if is_playing_this {
                    if ui.button("⏹ Stop").clicked() {
                        if let Some((pid, _)) = running_pid {
                            let _ = std::process::Command::new("kill")
                                .arg(pid.to_string())
                                .status();
                        }
                        ui.ctx().data_mut(|d| d.remove::<(u32, String)>(player_key));
                    }
                } else if ui
                    .button(format!("▶ Play {}", kind.to_lowercase()))
                    .clicked()
                {
                    if let Some((old_pid, _)) = running_pid {
                        let _ = std::process::Command::new("kill")
                            .arg(old_pid.to_string())
                            .status();
                    }
                    let mut cmd = std::process::Command::new("ffplay");
                    cmd.args(["-autoexit", "-loglevel", "quiet"]);
                    if kind == "Audio" {
                        cmd.arg("-nodisp");
                    } else {
                        cmd.args(["-window_title", name]);
                    }
                    cmd.arg(path);
                    if let Ok(child) = cmd.spawn() {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(player_key, (child.id(), path.display().to_string()))
                        });
                    } else {
                        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
                    }
                }
                if ui.button("Open System Player").clicked() {
                    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
                }
            });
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
                let html_text = app
                    .details_preview
                    .clone()
                    .or_else(|| std::fs::read_to_string(path).ok());
                if let Some(text) = html_text {
                    let snippet: String = text.chars().take(4000).collect();
                    ui.add_space(6.0);
                    ui.label(RichText::new("HTML source (snippet):").small());
                    ScrollArea::vertical()
                        .id_salt("html_preview_scroll")
                        .auto_shrink([false, false])
                        .max_height(ui.available_height().max(220.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                egui::Label::new(RichText::new(snippet).monospace().size(11.0))
                                    .wrap(),
                            );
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
            ScrollArea::vertical()
                .id_salt("text_preview_scroll")
                .auto_shrink([false, false])
                .max_height(ui.available_height().max(300.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(preview).monospace()).wrap());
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
                ScrollArea::vertical()
                    .id_salt("details_preview_scroll")
                    .auto_shrink([false, false])
                    .max_height(ui.available_height().max(300.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(preview).monospace()).wrap());
                    });
            } else {
                ui.label("(no preview)");
            }
        }
    }
}

fn render_secondary_pane(app: &mut FileManager, ui: &mut egui::Ui) {
    let needle = app.secondary_search.trim().to_ascii_lowercase();
    let entries: Vec<FileEntry> = app
        .secondary_entries
        .iter()
        .filter(|e| (app.show_hidden || !e.name.starts_with('.')))
        .filter(|e| needle.is_empty() || e.name.to_ascii_lowercase().contains(&needle))
        .cloned()
        .collect();
    ScrollArea::horizontal()
        .id_salt("secondary_header_bar")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let nav = |ui: &mut egui::Ui, label: &str| {
                    ui.add_sized([26.0, 24.0], egui::Button::new(label))
                };
                if nav(ui, "◀").on_hover_text("Back").clicked() {
                    app.go_back_secondary();
                }
                if nav(ui, "▶").on_hover_text("Forward").clicked() {
                    app.go_forward_secondary();
                }
                if nav(ui, "Up").on_hover_text("Up").clicked() {
                    app.go_up_secondary();
                }
                if nav(ui, "⟳").on_hover_text("Refresh").clicked() {
                    app.load_secondary();
                }
                ui.separator();
                if ui
                    .selectable_label(app.view_mode == ViewMode::List, "☰ List")
                    .on_hover_text("List View")
                    .clicked()
                {
                    app.view_mode = ViewMode::List;
                }
                if ui
                    .selectable_label(app.view_mode == ViewMode::Grid, "Icons")
                    .on_hover_text("Icons View")
                    .clicked()
                {
                    app.view_mode = ViewMode::Grid;
                }
                if ui
                    .selectable_label(app.dual_pane, "Split")
                    .on_hover_text("Close Split")
                    .clicked()
                {
                    app.toggle_dual_pane();
                }
                ui.separator();
                if ui.small_button("−").on_hover_text("Perkecil").clicked() {
                    app.icon_scale = (app.icon_scale - 0.1).max(0.6);
                }
                ui.label(
                    RichText::new(format!("{}%", (app.icon_scale * 100.0) as i32)).small(),
                );
                if ui.small_button("+").on_hover_text("Perbesar").clicked() {
                    app.icon_scale = (app.icon_scale + 0.1).min(2.4);
                }
                ui.separator();
                ui.add(
                    egui::TextEdit::singleline(&mut app.secondary_search)
                        .desired_width(110.0)
                        .hint_text("Search..."),
                );
                let _ = ui
                    .checkbox(&mut app.show_hidden, "Hidden")
                    .on_hover_text("Show hidden files");
                ui.separator();
                let has_sel = !app.selected_paths().is_empty();
                if has_sel
                    && ui
                        .small_button("Copy →")
                        .on_hover_text("Copy selected to right pane")
                        .clicked()
                {
                    let items = app.selected_paths();
                    let dest = app.secondary_path.clone();
                    app.transfer_paths(items, dest, false);
                }
                if has_sel
                    && ui
                        .small_button("Move →")
                        .on_hover_text("Move selected to right pane")
                        .clicked()
                {
                    let items = app.selected_paths();
                    let dest = app.secondary_path.clone();
                    app.transfer_paths(items, dest, true);
                }
                ui.label(
                    RichText::new(format!("{}/{}", entries.len(), app.secondary_entries.len()))
                        .small()
                        .color(Color32::from_rgb(160, 170, 185)),
                );
            });
        });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);

    let pane_rect = ui.available_rect_before_wrap();
    match app.view_mode {
        ViewMode::List => render_list_pane(app, ui, &entries, true),
        ViewMode::Grid => render_grid_pane(app, ui, &entries, true),
    }

    if !app.dragging_paths.is_empty() && ui.rect_contains_pointer(pane_rect) {
        ui.painter().rect_stroke(
            pane_rect,
            6.0,
            egui::Stroke::new(1.5_f32, Color32::from_rgb(120, 180, 255)),
        );
        if ui.input(|i| i.pointer.any_released()) {
            let sources = std::mem::take(&mut app.dragging_paths);
            let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
            let dest = app.secondary_path.clone();
            app.transfer_paths(sources, dest, !ctrl);
        }
    }
}

fn render_transfer_modal(app: &mut FileManager, ctx: &egui::Context) {
    let Some(op) = &mut app.file_op else { return; };
    if op.minimized {
        return;
    }
    let is_paused = op.paused.load(std::sync::atomic::Ordering::Relaxed);
    let frac = if op.bytes_total > 0 {
        (op.bytes_done as f64 / op.bytes_total as f64).clamp(0.0, 1.0) as f32
    } else if op.total > 0 {
        (op.done as f64 / op.total as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let pct = (frac * 100.0).round() as u32;
    let remaining_bytes = op.bytes_total.saturating_sub(op.bytes_done);
    let remaining_items = op.total.saturating_sub(op.done);
    let elapsed_secs = op.elapsed_offset_secs + op.started_at.elapsed().as_secs();
    let eta_secs = if op.speed_bps > 1.0 && remaining_bytes > 0 {
        Some((remaining_bytes as f64 / op.speed_bps).ceil() as u64)
    } else {
        None
    };

    let format_dur = |s: u64| -> String {
        let h = s / 3600;
        let m = (s % 3600) / 60;
        let sec = s % 60;
        if h > 0 {
            format!("{:02}:{:02}:{:02}", h, m, sec)
        } else {
            format!("{:02}:{:02}", m, sec)
        }
    };

    let speed_str = if is_paused {
        "Paused".to_string()
    } else if op.speed_bps >= 1.0 {
        format!("{}/s", format_bytes_si(op.speed_bps as u64))
    } else {
        "Calculating...".to_string()
    };

    let mut minimize_clicked = false;
    egui::Window::new(format!("{} {} item(s)", op.label, op.total))
        .id(egui::Id::new("transfer_modal"))
        .collapsible(true)
        .resizable(true)
        .default_size([480.0, 300.0])
        .min_width(340.0)
        .min_height(210.0)
        .default_pos(ctx.screen_rect().center() - egui::vec2(240.0, 150.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("{}% complete", pct))
                            .size(18.0)
                            .strong()
                            .color(Color32::from_rgb(235, 238, 245)),
                    );
                    if !op.from_dir.is_empty() && !op.to_dir.is_empty() {
                        ui.label(
                            RichText::new(format!("From {}  →  {}", op.from_dir, op.to_dir))
                                .small()
                                .color(Color32::from_rgb(155, 162, 175)),
                        );
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button("✕ Cancel")
                        .on_hover_text("Cancel transfer")
                        .clicked()
                    {
                        op.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        if op.detached {
                            crate::gui::state::send_transfer_ctrl("cancel");
                        }
                    }
                    let pause_label = if is_paused { "▶ Resume" } else { "⏸ Pause" };
                    if ui.button(pause_label).clicked() {
                        let next = !is_paused;
                        op.paused
                            .store(next, std::sync::atomic::Ordering::Relaxed);
                        if op.detached {
                            crate::gui::state::send_transfer_ctrl(if next {
                                "pause"
                            } else {
                                "resume"
                            });
                        }
                    }
                    if ui
                        .button("—")
                        .on_hover_text("Minimize to status bar")
                        .clicked()
                    {
                        minimize_clicked = true;
                    }
                });
            });
            ui.add_space(6.0);

            // Windows Explorer-style speed graph + progress bar
            let graph_h = 54.0;
            let (grect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), graph_h),
                egui::Sense::hover(),
            );
            ui.painter()
                .rect_filled(grect, 6.0, Color32::from_rgb(24, 28, 36));
            ui.painter().rect_stroke(
                grect,
                6.0,
                egui::Stroke::new(1.0_f32, Color32::from_rgb(52, 58, 70)),
            );

            // subtle horizontal grid lines
            for i in 1..4 {
                let y = grect.top() + grect.height() * (i as f32 / 4.0);
                ui.painter().line_segment(
                    [egui::pos2(grect.left() + 1.0, y), egui::pos2(grect.right() - 1.0, y)],
                    egui::Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(120, 130, 150, 45)),
                );
            }

            if op.speed_history.len() >= 2 {
                let max_spd = op
                    .speed_history
                    .iter()
                    .copied()
                    .fold(1.0_f32, f32::max);
                let n = op.speed_history.len();
                let mut pts = Vec::with_capacity(n);
                for (i, v) in op.speed_history.iter().enumerate() {
                    let x = grect.left()
                        + 2.0
                        + (grect.width() - 4.0) * (i as f32 / (n - 1).max(1) as f32);
                    let y = grect.bottom()
                        - 2.0
                        - (grect.height() - 16.0) * (*v / max_spd).clamp(0.0, 1.0);
                    pts.push(egui::pos2(x, y));
                }
                for w in pts.windows(2) {
                    let a = w[0];
                    let b = w[1];
                    let fill_mesh = egui::Mesh {
                        vertices: vec![
                            egui::epaint::Vertex {
                                pos: a,
                                uv: egui::pos2(0.0, 0.0),
                                color: Color32::from_rgba_unmultiplied(70, 175, 115, 90),
                            },
                            egui::epaint::Vertex {
                                pos: b,
                                uv: egui::pos2(0.0, 0.0),
                                color: Color32::from_rgba_unmultiplied(70, 175, 115, 90),
                            },
                            egui::epaint::Vertex {
                                pos: egui::pos2(b.x, grect.bottom() - 2.0),
                                uv: egui::pos2(0.0, 0.0),
                                color: Color32::from_rgba_unmultiplied(70, 175, 115, 15),
                            },
                            egui::epaint::Vertex {
                                pos: egui::pos2(a.x, grect.bottom() - 2.0),
                                uv: egui::pos2(0.0, 0.0),
                                color: Color32::from_rgba_unmultiplied(70, 175, 115, 15),
                            },
                        ],
                        indices: vec![0, 1, 2, 0, 2, 3],
                        texture_id: egui::TextureId::default(),
                    };
                    ui.painter().add(egui::Shape::mesh(fill_mesh));
                    ui.painter().line_segment(
                        [a, b],
                        egui::Stroke::new(1.8_f32, Color32::from_rgb(80, 200, 130)),
                    );
                }
            }
            ui.painter().text(
                grect.left_top() + egui::vec2(8.0, 5.0),
                Align2::LEFT_TOP,
                format!("Speed: {}", speed_str),
                egui::FontId::proportional(11.5),
                Color32::from_rgb(175, 225, 195),
            );

            ui.add_space(6.0);
            let (prect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 10.0),
                egui::Sense::hover(),
            );
            ui.painter()
                .rect_filled(prect, 5.0, Color32::from_rgb(52, 58, 70));
            let fill_rect = egui::Rect::from_min_max(
                prect.left_top(),
                egui::pos2(prect.left() + prect.width() * frac, prect.bottom()),
            );
            ui.painter()
                .rect_filled(fill_rect, 5.0, Color32::from_rgb(70, 185, 120));

            ui.add_space(8.0);
            egui::Frame::none()
                .fill(Color32::from_rgb(36, 40, 50))
                .rounding(8.0)
                .inner_margin(egui::Margin::same(10.0))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(54, 60, 72)))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.columns(2, |cols| {
                        cols[0].vertical(|ui| {
                            ui.label(
                                RichText::new("Transferred")
                                    .small()
                                    .color(Color32::from_rgb(155, 162, 175)),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} / {} ({} / {} items)",
                                    format_bytes_si(op.bytes_done),
                                    format_bytes_si(op.bytes_total),
                                    op.done,
                                    op.total
                                ))
                                .strong()
                                .color(Color32::from_rgb(230, 234, 242)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("Elapsed Time")
                                    .small()
                                    .color(Color32::from_rgb(155, 162, 175)),
                            );
                            ui.label(
                                RichText::new(format_dur(elapsed_secs))
                                    .color(Color32::from_rgb(215, 220, 230)),
                            );
                        });
                        cols[1].vertical(|ui| {
                            ui.label(
                                RichText::new("Remaining")
                                    .small()
                                    .color(Color32::from_rgb(155, 162, 175)),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} ({} items)",
                                    format_bytes_si(remaining_bytes),
                                    remaining_items
                                ))
                                .strong()
                                .color(Color32::from_rgb(140, 190, 250)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("Time Remaining")
                                    .small()
                                    .color(Color32::from_rgb(155, 162, 175)),
                            );
                            ui.label(
                                RichText::new(
                                    eta_secs
                                        .map(|e| format!("About {}", format_dur(e)))
                                        .unwrap_or_else(|| "Calculating...".to_string()),
                                )
                                .color(Color32::from_rgb(130, 210, 150)),
                            );
                        });
                    });
                    if !op.current.is_empty() {
                        ui.separator();
                        ui.label(
                            RichText::new(format!("Name: {}", op.current))
                                .small()
                                .monospace()
                                .color(Color32::from_rgb(185, 192, 205)),
                        );
                    }
                    if op.detached {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("● Background worker active (keeps running if app closes)")
                                .small()
                                .color(Color32::from_rgb(115, 205, 145)),
                        );
                    }
                });
        });
    if minimize_clicked {
        op.minimized = true;
    }
}

fn render_conflict_dialog(app: &mut FileManager, ctx: &egui::Context) {
    let Some(mut prompt) = app.conflict_dialog.clone() else { return; };
    let mut choice: Option<crate::gui::state::ConflictResolution> = None;
    let mut cancelled = false;
    egui::Window::new("File Conflict")
        .id(egui::Id::new("conflict_dialog"))
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new("Destination already exists:").strong());
            ui.label(RichText::new(prompt.dest.display().to_string()).monospace().small());
            ui.add_space(6.0);
            ui.checkbox(&mut prompt.apply_to_all, "Apply to all conflicts");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Replace").clicked() {
                    choice = Some(crate::gui::state::ConflictResolution::Replace);
                }
                if ui.button("Skip").clicked() {
                    choice = Some(crate::gui::state::ConflictResolution::Skip);
                }
                if ui.button("Keep Both").clicked() {
                    choice = Some(crate::gui::state::ConflictResolution::KeepBoth);
                }
                if ui.button("Cancel").clicked() {
                    cancelled = true;
                }
            });
        });
    if cancelled {
        app.conflict_dialog = None;
    } else if let Some(c) = choice {
        app.conflict_dialog = Some(prompt);
        app.resolve_conflict(c);
    } else {
        app.conflict_dialog = Some(prompt);
    }
}

fn render_dialog(app: &mut FileManager, ctx: &egui::Context) {
    let dialog = app.dialog.clone();
    match dialog {
        Dialog::None => {}
        Dialog::TransferQueue => {
            let mut close_tq = false;
            let mut toggle_pause: Option<bool> = None;
            let mut stop_active = false;
            let mut resume_pending = false;
            let mut remove_idx: Option<usize> = None;
            let mut clear_list = false;
            let mut show_live = false;
            let active_paused = app
                .file_op
                .as_ref()
                .map(|op| op.paused.load(std::sync::atomic::Ordering::Relaxed))
                .unwrap_or(false);
            let active_stopping = app
                .file_op
                .as_ref()
                .map(|op| op.cancel.load(std::sync::atomic::Ordering::Relaxed))
                .unwrap_or(false);
            let active_progress = app.file_op.as_ref().map(|op| {
                (
                    op.done,
                    op.total,
                    op.bytes_done,
                    op.bytes_total,
                    op.label.clone(),
                )
            });
            let active_current = app
                .file_op
                .as_ref()
                .map(|op| op.current.clone())
                .unwrap_or_default()
                .to_string();
            let is_active = app.file_op.is_some();
            let cache_id = egui::Id::new("transfer_files_dialog_cache");
            let now_time = ctx.input(|i| i.time);
            let cached: Option<(
                f64,
                Option<(String, String, String, Vec<crate::gui::state::PendingTransfer>)>,
                Vec<crate::gui::state::TransferFileEntry>,
            )> = ctx.data(|d| d.get_temp(cache_id));
            let (queue, results) = match cached {
                Some((t, q, r)) if now_time - t < 0.35 => (q, r),
                _ => {
                    let q = crate::gui::state::read_transfer_queue();
                    let r = crate::gui::state::read_transfer_results();
                    ctx.data_mut(|d| d.insert_temp(cache_id, (now_time, q.clone(), r.clone())));
                    (q, r)
                }
            };

            egui::Window::new("Transfer Files — Status & Control")
                .id(egui::Id::new("transfer_queue_dialog"))
                .collapsible(true)
                .resizable(true)
                .default_size([720.0, 460.0])
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    let status_color = |s: &str| -> Color32 {
                        match s {
                            "Running" => Color32::from_rgb(115, 210, 145),
                            "Paused" => Color32::from_rgb(235, 190, 110),
                            "Done" => Color32::from_rgb(110, 180, 245),
                            "Cancelled" => Color32::from_rgb(220, 120, 120),
                            "Error" => Color32::from_rgb(240, 100, 100),
                            "Stopping" => Color32::from_rgb(240, 160, 100),
                            _ => Color32::from_rgb(160, 170, 185),
                        }
                    };
                    if let Some((done, total, bdone, btotal, label)) = &active_progress {
                        let status_txt = if active_stopping {
                            "Stopping"
                        } else if active_paused {
                            "Paused"
                        } else {
                            "Running"
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("● {} — {}", status_txt, label))
                                    .strong()
                                    .color(status_color(status_txt)),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{}/{} · {} / {}",
                                    done,
                                    total,
                                    format_bytes_si(*bdone),
                                    format_bytes_si(*btotal)
                                ))
                                .small()
                                .color(Color32::from_rgb(165, 175, 190)),
                            );
                        });
                        if !active_current.is_empty() {
                            ui.label(
                                RichText::new(format!("Current: {}", active_current))
                                    .small()
                                    .color(Color32::from_rgb(180, 188, 202)),
                            );
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let pause_label = if active_paused {
                                "▶ Resume"
                            } else {
                                "⏸ Pause"
                            };
                            if !active_stopping && ui.button(pause_label).clicked() {
                                toggle_pause = Some(!active_paused);
                            }
                            if !active_stopping && ui.button("⏹ Stop").clicked() {
                                stop_active = true;
                            }
                            if !active_stopping && ui.button("✕ Cancel").clicked() {
                                stop_active = true;
                            }
                            if ui.button("🗖 Live Progress").clicked() {
                                show_live = true;
                            }
                        });
                    } else if let Some((label, from_dir, to_dir, tasks)) = &queue {
                        if !tasks.is_empty() {
                            ui.label(
                                RichText::new(format!(
                                    "● Paused — {} ({} item(s) queued)",
                                    label,
                                    tasks.len()
                                ))
                                .strong()
                                .color(status_color("Paused")),
                            );
                            if !from_dir.is_empty() && !to_dir.is_empty() {
                                ui.label(
                                    RichText::new(format!("{}  →  {}", from_dir, to_dir))
                                        .small()
                                        .color(Color32::from_rgb(165, 175, 190)),
                                );
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui.button("▶ Resume").clicked() {
                                    resume_pending = true;
                                }
                                if ui.button("🗑 Clear Queue").clicked() {
                                    clear_list = true;
                                }
                            });
                        } else {
                            ui.label(
                                RichText::new("No transfer running.")
                                    .color(Color32::from_rgb(160, 165, 175)),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new("No transfer running.")
                                .color(Color32::from_rgb(160, 165, 175)),
                        );
                    }

                    let queued_len = queue
                        .as_ref()
                        .map(|(_, _, _, tasks)| tasks.len())
                        .unwrap_or(0);
                    if active_progress.is_some() || queued_len > 0 || !results.is_empty() {
                        ui.separator();
                        let done_n = results.iter().filter(|r| r.status == "Done").count();
                        let cancel_n = results
                            .iter()
                            .filter(|r| r.status == "Cancelled")
                            .count();
                        let err_n = results.iter().filter(|r| r.status == "Error").count();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("● Running: {}", usize::from(is_active)))
                                    .small()
                                    .color(status_color("Running")),
                            );
                            ui.separator();
                            ui.label(
                                RichText::new(format!("● Paused: {}", usize::from(active_paused || (!is_active && queued_len > 0))))
                                    .small()
                                    .color(status_color("Paused")),
                            );
                            ui.separator();
                            ui.label(
                                RichText::new(format!("● Done: {}", done_n))
                                    .small()
                                    .color(status_color("Done")),
                            );
                            ui.separator();
                            ui.label(
                                RichText::new(format!("● Cancelled: {}", cancel_n))
                                    .small()
                                    .color(status_color("Cancelled")),
                            );
                            ui.separator();
                            ui.label(
                                RichText::new(format!("● Error: {}", err_n))
                                    .small()
                                    .color(status_color("Error")),
                            );
                        });
                    }
                    ui.add_space(4.0);
                    ScrollArea::vertical()
                        .id_salt("tq_list_scroll")
                        .max_height(300.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if let Some((_, _, _, tasks)) = &queue {
                                for (idx, t) in tasks.iter().enumerate() {
                                    let name = t
                                        .src
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| t.src.display().to_string());
                                    let mode = if t.is_move { "Move" } else { "Copy" };
                                    let is_current = is_active && idx == 0;
                                    let status = if is_current {
                                        if active_stopping {
                                            "Stopping"
                                        } else if active_paused {
                                            "Paused"
                                        } else {
                                            "Running"
                                        }
                                    } else if !is_active {
                                        if idx == 0 {
                                            "Paused"
                                        } else {
                                            "Queued"
                                        }
                                    } else {
                                        "Queued"
                                    };
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("[{}]", mode))
                                                .small()
                                                .color(Color32::from_rgb(130, 180, 245)),
                                        );
                                        ui.label(
                                            RichText::new(format!("{:<9}", status))
                                                .monospace()
                                                .small()
                                                .color(status_color(status)),
                                        );
                                        ui.label(RichText::new(&name).monospace().small());
                                        if is_current && !active_current.is_empty() {
                                            ui.label(
                                                RichText::new(format!("({})", active_current))
                                                    .small()
                                                    .color(Color32::from_rgb(150, 160, 175)),
                                            );
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if is_current && !active_stopping {
                                                    if ui
                                                        .small_button("⏹ Stop")
                                                        .on_hover_text("Stop transfer")
                                                        .clicked()
                                                    {
                                                        stop_active = true;
                                                    }
                                                    let pause_lbl = if active_paused {
                                                        "▶ Resume"
                                                    } else {
                                                        "⏸ Pause"
                                                    };
                                                    if ui.small_button(pause_lbl).clicked() {
                                                        toggle_pause = Some(!active_paused);
                                                    }
                                                } else if !is_active && idx == 0 {
                                                    if ui.small_button("▶ Resume").clicked() {
                                                        resume_pending = true;
                                                    }
                                                    if ui
                                                        .small_button("✕ Cancel")
                                                        .on_hover_text("Remove from queue")
                                                        .clicked()
                                                    {
                                                        remove_idx = Some(idx);
                                                    }
                                                } else if !is_active {
                                                    if ui
                                                        .small_button("✕ Cancel")
                                                        .on_hover_text("Remove from queue")
                                                        .clicked()
                                                    {
                                                        remove_idx = Some(idx);
                                                    }
                                                }
                                            },
                                        );
                                    });
                                }
                            }
                            if !results.is_empty() {
                                if queue.as_ref().map(|q| q.3.is_empty()).unwrap_or(true) {
                                    ui.label(
                                        RichText::new("Transfer history (latest first):")
                                            .small()
                                            .strong(),
                                    );
                                } else {
                                    ui.separator();
                                    ui.label(
                                        RichText::new("Completed / history (latest first):")
                                            .small()
                                            .strong(),
                                    );
                                }
                                for r in results.iter().rev().take(500) {
                                    let name = r
                                        .src
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| r.src.display().to_string());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("{:<9}", r.status))
                                                .monospace()
                                                .small()
                                                .color(status_color(&r.status)),
                                        );
                                        ui.label(RichText::new(&name).monospace().small());
                                        if !r.error.is_empty() {
                                            ui.label(
                                                RichText::new(&r.error)
                                                    .small()
                                                    .color(Color32::from_rgb(240, 120, 120)),
                                            );
                                        }
                                    });
                                }
                            }
                        });
                    ui.add_space(6.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        if !is_active && queued_len > 0 && ui.button("▶ Resume Transfer").clicked() {
                            resume_pending = true;
                        }
                        if !is_active && (!results.is_empty() || queued_len > 0) && ui.button("🗑 Clear List").clicked() {
                            clear_list = true;
                        }
                        if ui.button("Close").clicked() {
                            close_tq = true;
                        }
                    });
                });
            if toggle_pause.is_some() || stop_active || resume_pending || remove_idx.is_some() || clear_list {
                ctx.data_mut(|d| d.remove::<(
                    f64,
                    Option<(String, String, String, Vec<crate::gui::state::PendingTransfer>)>,
                    Vec<crate::gui::state::TransferFileEntry>,
                )>(cache_id));
            }
            if let Some(paused) = toggle_pause {
                if let Some(op) = &mut app.file_op {
                    op.paused
                        .store(paused, std::sync::atomic::Ordering::Relaxed);
                    if op.detached {
                        crate::gui::state::send_transfer_ctrl(if paused {
                            "pause"
                        } else {
                            "resume"
                        });
                    }
                    app.status = if paused {
                        "Transfer paused".to_string()
                    } else {
                        "Transfer resumed".to_string()
                    };
                }
            }
            if stop_active {
                if let Some(op) = &mut app.file_op {
                    op.cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    if op.detached {
                        crate::gui::state::send_transfer_ctrl("cancel");
                    }
                }
                app.status = "Stopping transfer...".to_string();
            }
            if let Some(idx) = remove_idx {
                crate::gui::state::remove_transfer_queue_item(idx);
            }
            if resume_pending {
                app.resume_transfer_queue();
            }
            if clear_list {
                if let Some(op) = &app.file_op {
                    op.cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    if op.detached {
                        crate::gui::state::send_transfer_ctrl("cancel");
                    }
                }
                crate::gui::state::clear_transfer_queue();
                crate::gui::state::clear_transfer_results();
                if !is_active {
                    app.file_op = None;
                    app.status = "Transfer list cleared".to_string();
                } else {
                    app.status = "Cancelling transfer and clearing queue...".to_string();
                }
            }
            if show_live {
                if let Some(op) = &mut app.file_op {
                    op.minimized = false;
                }
                app.dialog = Dialog::None;
            }
            if close_tq {
                app.dialog = Dialog::None;
            }
        }
        Dialog::ConfirmEmptyTrash => {
            egui::Window::new("Empty Trash")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Permanently delete all items in Trash?");
                    ui.label(
                        RichText::new("This action cannot be undone.")
                            .small()
                            .color(Color32::from_rgb(235, 130, 130)),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Empty Trash").clicked() {
                            app.empty_trash();
                            app.dialog = Dialog::None;
                        }
                        if ui.button("Cancel").clicked() {
                            app.dialog = Dialog::None;
                        }
                    });
                });
        }
        Dialog::ConfirmDelete { paths } => {
            egui::Window::new("Confirm Delete")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!("Delete {} item(s)?", paths.len()));
                    for path in paths.iter().take(5) {
                        ui.label(RichText::new(path.display().to_string()).monospace());
                    }
                    let recursive = paths.iter().any(|p| p.is_dir());
                    if recursive {
                        ui.label("Directories will be deleted recursively.");
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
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
            action,
        } => {
            let is_multi = matches!(action, crate::gui::state::InputAction::MultiRename);
            egui::Window::new(title)
                .collapsible(false)
                .resizable(is_multi)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(label);
                    let response = ui.text_edit_singleline(&mut value);
                    response.request_focus();
                    if is_multi {
                        let mut paths = app.selected_paths();
                        paths.sort();
                        ui.add_space(6.0);
                        ui.label(RichText::new("Live Preview (Before → After):").small().strong());
                        ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                            for (idx, p) in paths.iter().take(50).enumerate() {
                                let old_name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
                                let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
                                let mut new_name = value
                                    .trim()
                                    .replace("{n}", &(idx + 1).to_string())
                                    .replace("{name}", stem)
                                    .replace("{ext}", ext);
                                if !ext.is_empty() && !new_name.contains('.') && !value.contains("{ext}") {
                                    new_name.push('.');
                                    new_name.push_str(ext);
                                }
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&old_name).monospace().small().color(Color32::from_rgb(165, 170, 180)));
                                    ui.label("→");
                                    ui.label(RichText::new(&new_name).monospace().small().color(Color32::from_rgb(130, 210, 150)));
                                });
                            }
                        });
                    }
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
        Dialog::QuickPreview { path } => {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
            let mut close_qp = false;
            egui::Window::new(format!("Quick Preview — {}", name))
                .id(egui::Id::new("quick_preview_modal"))
                .collapsible(false)
                .resizable(true)
                .default_width(680.0)
                .default_height(520.0)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
                    if matches!(ext.as_str(), "png"|"jpg"|"jpeg"|"gif"|"bmp"|"webp"|"tif"|"tiff"|"ico") {
                        let state_id = egui::Id::new(("qp-img-state", path.display().to_string()));
                        let state = ui.ctx().data(|d| d.get_temp::<MediaPreviewState>(state_id));
                        let state = match state {
                            Some(s) => s,
                            None => {
                                let initial = MediaPreviewState { loading: true, tex: None, info: Vec::new() };
                                ui.ctx().data_mut(|d| d.insert_temp(state_id, initial.clone()));
                                let ctx_bg = ui.ctx().clone();
                                let path_bg = path.clone();
                                std::thread::spawn(move || {
                                    let res = build_image_preview_state(&ctx_bg, &path_bg, 1600, "qp");
                                    ctx_bg.data_mut(|d| d.insert_temp(state_id, res));
                                    ctx_bg.request_repaint();
                                });
                                initial
                            }
                        };
                        if state.loading {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Loading image...").small());
                            });
                        } else if let Some(t) = &state.tex {
                            let s = t.size_vec2();
                            let w = ui.available_width().max(200.0);
                            let h = (ui.available_height() - 40.0).max(200.0);
                            let scale = (w / s.x).min(h / s.y).min(1.0);
                            ui.vertical_centered(|ui| {
                                ui.image((t.id(), s * scale));
                            });
                        } else {
                            ui.label("(unable to preview image)");
                        }
                    } else if matches!(ext.as_str(), "mp4"|"mkv"|"avi"|"mov"|"webm"|"m4v"|"mp3"|"flac"|"wav"|"ogg"|"m4a"|"aac") {
                        let kind = if matches!(ext.as_str(), "mp3"|"flac"|"wav"|"ogg"|"m4a"|"aac") { "Audio" } else { "Video" };
                        let cache_key = egui::Id::new(("media-preview", path.display().to_string()));
                        let state = ui.ctx().data(|d| d.get_temp::<MediaPreviewState>(cache_key));
                        if let Some(st) = state {
                            if let Some(t) = &st.tex {
                                let s = t.size_vec2();
                                let w = ui.available_width().max(200.0);
                                let h = (ui.available_height() - 90.0).max(180.0);
                                let scale = (w / s.x).min(h / s.y);
                                ui.vertical_centered(|ui| {
                                    ui.image((t.id(), s * scale));
                                });
                            }
                            for (k, v) in &st.info {
                                ui.label(RichText::new(format!("{}: {}", k, v)).small());
                            }
                        } else {
                            let ctx_bg = ui.ctx().clone();
                            let path_bg = path.clone();
                            let kind_bg = kind.to_string();
                            ui.ctx().data_mut(|d| d.insert_temp(cache_key, MediaPreviewState { loading: true, tex: None, info: Vec::new() }));
                            std::thread::spawn(move || {
                                let res = build_media_preview(&ctx_bg, &path_bg, &kind_bg);
                                ctx_bg.data_mut(|d| d.insert_temp(cache_key, res));
                                ctx_bg.request_repaint();
                            });
                            ui.spinner();
                        }
                    } else {
                        let text_id = egui::Id::new(("qp-text-state", path.display().to_string()));
                        let state = ui.ctx().data(|d| d.get_temp::<TextPreviewState>(text_id));
                        let state = match state {
                            Some(s) => s,
                            None => {
                                ui.ctx().data_mut(|d| d.insert_temp(text_id, TextPreviewState::Loading));
                                let ctx_bg = ui.ctx().clone();
                                let path_bg = path.clone();
                                std::thread::spawn(move || {
                                    let text = std::fs::read_to_string(&path_bg).ok();
                                    ctx_bg.data_mut(|d| d.insert_temp(text_id, TextPreviewState::Loaded(text)));
                                    ctx_bg.request_repaint();
                                });
                                TextPreviewState::Loading
                            }
                        };
                        match state {
                            TextPreviewState::Loading => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(RichText::new("Loading preview...").small());
                                });
                            }
                            TextPreviewState::Loaded(Some(text)) => {
                                let snippet: String = text.chars().take(16000).collect();
                                ScrollArea::both().max_height(440.0).show(ui, |ui| {
                                    ui.label(RichText::new(snippet).monospace());
                                });
                            }
                            TextPreviewState::Loaded(None) => {
                                ui.label(RichText::new(path.display().to_string()).monospace());
                                ui.label("Binary or directory item.");
                            }
                        }
                    }
                    ui.add_space(6.0);
                    if ui.button("Close (Space / Esc)").clicked() {
                        close_qp = true;
                    }
                });
            if close_qp {
                app.dialog = Dialog::None;
            }
        }
        Dialog::Properties { path, custom_perms } => {
            let mut next_custom_perms = custom_perms;
            let mut close_dialog = false;
            let title = if custom_perms {
                "Set Custom Permissions"
            } else {
                "Properties"
            };
            egui::Window::new(title)
                .id(egui::Id::new("properties_dialog"))
                .collapsible(false)
                .resizable(true)
                .default_width(390.0)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    let meta = if is_slow_fs_path(&path) {
                        let meta_id = egui::Id::new(("prop-meta", path.display().to_string()));
                        let state = ui.ctx().data(|d| d.get_temp::<PropMetaState>(meta_id));
                        let state = match state {
                            Some(s) => s,
                            None => {
                                ui.ctx().data_mut(|d| d.insert_temp(meta_id, PropMetaState::Loading));
                                let ctx_bg = ui.ctx().clone();
                                let p_bg = path.clone();
                                std::thread::spawn(move || {
                                    let meta = std::fs::symlink_metadata(&p_bg).ok();
                                    ctx_bg.data_mut(|d| d.insert_temp(meta_id, PropMetaState::Ready(meta)));
                                    ctx_bg.request_repaint();
                                });
                                PropMetaState::Loading
                            }
                        };
                        match state {
                            PropMetaState::Loading => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(RichText::new("Loading properties...").small());
                                });
                                return;
                            }
                            PropMetaState::Ready(meta) => meta,
                        }
                    } else {
                        std::fs::symlink_metadata(&path).ok()
                    };
                    let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                    let is_symlink = meta
                        .as_ref()
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false);
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());

                    if custom_perms {
                        ui.horizontal(|ui| {
                            if ui.small_button("◀ Back").clicked() {
                                next_custom_perms = false;
                            }
                            ui.label(
                                RichText::new(&name)
                                    .strong()
                                    .color(Color32::from_rgb(220, 225, 235)),
                            );
                        });
                        ui.add_space(6.0);
                    } else {
                        ui.vertical_centered(|ui| {
                            if let Some(tex) =
                                app.icon_cache.get_for_entry(ui.ctx(), &path, &name, is_dir, is_symlink)
                            {
                                ui.image((tex.id(), egui::vec2(48.0, 48.0)));
                            }
                            ui.add_space(4.0);
                            ui.label(RichText::new(&name).strong().size(16.0));
                            if let Some(m) = &meta {
                                let kind = if is_dir {
                                    "Directory"
                                } else if is_symlink {
                                    "Symlink"
                                } else {
                                    "File"
                                };
                                ui.label(
                                    RichText::new(kind)
                                        .small()
                                        .color(Color32::from_rgb(170, 175, 185)),
                                );
                            }
                            ui.label(
                                RichText::new(path.display().to_string())
                                    .monospace()
                                    .small()
                                    .color(Color32::from_rgb(140, 145, 155)),
                            );
                        });
                        ui.add_space(8.0);
                    }

                    if let Some(m) = meta {
                        let card_frame = egui::Frame::none()
                            .fill(Color32::from_rgb(38, 42, 52))
                            .rounding(8.0)
                            .inner_margin(egui::Margin::same(10.0))
                            .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(56, 62, 74)));

                        if !custom_perms {
                            card_frame.show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                if is_dir && !is_slow_fs_path(&path) {
                                    let stats_id = egui::Id::new(("prop-dir-stats", path.display().to_string()));
                                    let stats = ui.ctx().data(|d| d.get_temp::<DirPropStats>(stats_id));
                                    let stats = match stats {
                                        Some(s) => s,
                                        None => {
                                            let init = DirPropStats {
                                                loading: true,
                                                files: 0,
                                                folders: 0,
                                                bytes: 0,
                                            };
                                            ui.ctx().data_mut(|d| d.insert_temp(stats_id, init.clone()));
                                            let ctx_bg = ui.ctx().clone();
                                            let p_bg = path.clone();
                                            std::thread::spawn(move || {
                                                let res = compute_dir_prop_stats(&p_bg);
                                                ctx_bg.data_mut(|d| d.insert_temp(stats_id, res));
                                                ctx_bg.request_repaint();
                                            });
                                            init
                                        }
                                    };
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Contents").small().color(Color32::from_rgb(155, 162, 175)));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if stats.loading {
                                                ui.label(RichText::new("Calculating...").small().color(Color32::from_rgb(170, 175, 185)));
                                                ui.spinner();
                                            } else {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{} files · {} folders ({} items)",
                                                        format_with_commas(stats.files as u64),
                                                        format_with_commas(stats.folders as u64),
                                                        format_with_commas((stats.files + stats.folders) as u64)
                                                    ))
                                                    .color(Color32::from_rgb(220, 225, 235)),
                                                );
                                            }
                                        });
                                    });
                                    ui.separator();
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Total Size").small().color(Color32::from_rgb(155, 162, 175)));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if !stats.loading {
                                                ui.label(
                                                    RichText::new(format_bytes_si(stats.bytes))
                                                        .strong()
                                                        .color(Color32::from_rgb(235, 238, 245)),
                                                );
                                            } else {
                                                ui.label(RichText::new("...").small().color(Color32::from_rgb(150, 156, 168)));
                                            }
                                        });
                                    });
                                } else if is_dir {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Contents").small().color(Color32::from_rgb(155, 162, 175)));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(
                                                RichText::new("Not calculated on slow filesystem")
                                                    .small()
                                                    .color(Color32::from_rgb(170, 175, 185)),
                                            );
                                        });
                                    });
                                } else {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Size").small().color(Color32::from_rgb(155, 162, 175)));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format_bytes_si(m.len()))
                                                    .strong()
                                                    .color(Color32::from_rgb(235, 238, 245)),
                                            );
                                        });
                                    });
                                }
                            });
                            ui.add_space(8.0);

                            let disk_id = egui::Id::new(("prop-disk-usage", path.display().to_string()));
                            let cached_disk = ui.ctx().data(|d| d.get_temp::<Option<Option<crate::gui::state::DiskUsage>>>(disk_id));
                            let usage_opt = match cached_disk {
                                Some(u) => u,
                                None => {
                                    ui.ctx().data_mut(|d| d.insert_temp(disk_id, None::<Option<crate::gui::state::DiskUsage>>));
                                    let ctx_bg = ui.ctx().clone();
                                    let p_bg = path.clone();
                                    std::thread::spawn(move || {
                                        let u = disk_usage(&p_bg);
                                        ctx_bg.data_mut(|d| d.insert_temp(disk_id, Some(u)));
                                        ctx_bg.request_repaint();
                                    });
                                    None
                                }
                            }.flatten();
                            if let Some(usage) = usage_opt {
                                card_frame.show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let pct = (usage.used as f64 / usage.total.max(1) as f64 * 100.0).clamp(0.0, 100.0);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Storage").small().color(Color32::from_rgb(155, 162, 175)));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format!("{:.1}% used", pct))
                                                    .small()
                                                    .color(Color32::from_rgb(140, 185, 250)),
                                            );
                                        });
                                    });
                                    ui.add_space(5.0);
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(ui.available_width(), 8.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(rect, 4.0, Color32::from_rgb(60, 66, 78));
                                    let frac = (usage.used as f64 / usage.total.max(1) as f64).clamp(0.0, 1.0) as f32;
                                    let used_rect = egui::Rect::from_min_max(
                                        rect.left_top(),
                                        egui::pos2(rect.left() + rect.width() * frac, rect.bottom()),
                                    );
                                    let bar_color = if pct >= 90.0 {
                                        Color32::from_rgb(235, 110, 110)
                                    } else {
                                        Color32::from_rgb(95, 155, 240)
                                    };
                                    ui.painter().rect_filled(used_rect, 4.0, bar_color);
                                    ui.add_space(8.0);
                                    ui.columns(3, |cols| {
                                        cols[0].vertical(|ui| {
                                            ui.label(RichText::new("Capacity").small().color(Color32::from_rgb(155, 162, 175)));
                                            ui.label(RichText::new(format_bytes_si(usage.total)).strong().color(Color32::from_rgb(230, 234, 242)));
                                        });
                                        cols[1].vertical(|ui| {
                                            ui.label(RichText::new("Used").small().color(Color32::from_rgb(155, 162, 175)));
                                            ui.label(RichText::new(format_bytes_si(usage.used)).strong().color(Color32::from_rgb(140, 185, 250)));
                                        });
                                        cols[2].vertical(|ui| {
                                            ui.label(RichText::new("Free").small().color(Color32::from_rgb(155, 162, 175)));
                                            ui.label(RichText::new(format_bytes_si(usage.free)).strong().color(Color32::from_rgb(130, 210, 150)));
                                        });
                                    });
                                });
                                ui.add_space(8.0);
                            }

                            card_frame.show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                if let Ok(a) = m.accessed() {
                                    ui.label(
                                        RichText::new("Accessed")
                                            .small()
                                            .color(Color32::from_rgb(155, 162, 175)),
                                    );
                                    ui.label(format_time(a));
                                    ui.separator();
                                }
                                if let Ok(mod_t) = m.modified() {
                                    ui.label(
                                        RichText::new("Modified")
                                            .small()
                                            .color(Color32::from_rgb(155, 162, 175)),
                                    );
                                    ui.label(format_time(mod_t));
                                    ui.separator();
                                }
                                if let Ok(c) = m.created() {
                                    ui.label(
                                        RichText::new("Created")
                                            .small()
                                            .color(Color32::from_rgb(155, 162, 175)),
                                    );
                                    ui.label(format_time(c));
                                }
                            });
                            ui.add_space(8.0);

                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::PermissionsExt;
                                let mode = m.permissions().mode();
                                let perm_bits = mode & 0o777;
                                let owner_bits = (perm_bits >> 6) & 0o7;
                                let summary = access_summary(owner_bits, is_dir);

                                card_frame.show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label("Permissions");
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if !is_symlink
                                                    && ui
                                                        .small_button("Edit ›")
                                                        .on_hover_text("Set Custom Permissions")
                                                        .clicked()
                                                {
                                                    next_custom_perms = true;
                                                }
                                                ui.label(
                                                    RichText::new(summary).color(
                                                        Color32::from_rgb(185, 192, 205),
                                                    ),
                                                );
                                            },
                                        );
                                    });
                                    if !is_dir && !is_symlink {
                                        ui.separator();
                                        let mut is_exec = (perm_bits & 0o111) != 0;
                                        ui.horizontal(|ui| {
                                            ui.label("Executable as Program");
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui.checkbox(&mut is_exec, "").changed() {
                                                        let new_mode = if is_exec {
                                                            let mut add = 0o100;
                                                            if (perm_bits & 0o040) != 0 {
                                                                add |= 0o010;
                                                            }
                                                            if (perm_bits & 0o004) != 0 {
                                                                add |= 0o001;
                                                            }
                                                            (mode & !0o777) | (perm_bits | add)
                                                        } else {
                                                            (mode & !0o777) | (perm_bits & !0o111)
                                                        };
                                                        if let Err(e) =
                                                            apply_unix_mode(&path, new_mode)
                                                        {
                                                            app.set_error(crate::RustyError::io(
                                                                &path, e,
                                                            ));
                                                        } else {
                                                            app.status = format!(
                                                                "Permissions updated to {:03o}",
                                                                new_mode & 0o777
                                                            );
                                                            let _ = app.load();
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                    }
                                    ui.separator();
                                    ui.label(
                                        RichText::new(format!(
                                            "Mode: {:04o} ({})",
                                            mode & 0o7777,
                                            unix_mode_string(mode)
                                        ))
                                        .monospace()
                                        .small()
                                        .color(Color32::from_rgb(155, 162, 175)),
                                    );
                                });
                            }
                        } else {
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                                let mode = m.permissions().mode();
                                let mut new_perm_bits = mode & 0o777;
                                let mut changed = false;

                                let uid = m.uid();
                                let gid = m.gid();
                                let owner_name = lookup_uid_name(uid);
                                let current_user = std::env::var("USER").unwrap_or_default();
                                let owner_display = if !current_user.is_empty()
                                    && owner_name == current_user
                                {
                                    format!("{} (You)", owner_name)
                                } else {
                                    owner_name
                                };
                                let group_name = lookup_gid_name(gid);
                                let groups = user_groups();

                                // Owner card
                                card_frame.show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label("Owner");
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(&owner_display).color(
                                                        Color32::from_rgb(185, 192, 205),
                                                    ),
                                                );
                                            },
                                        );
                                    });
                                    ui.separator();
                                    let owner_bits = (new_perm_bits >> 6) & 0o7;
                                    if let Some(updated) =
                                        permission_access_combo(ui, "owner_access", owner_bits, is_dir)
                                    {
                                        new_perm_bits =
                                            (new_perm_bits & !(0o7 << 6)) | (updated << 6);
                                        changed = true;
                                    }
                                });
                                ui.add_space(6.0);

                                // Group card
                                card_frame.show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label("Group");
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if groups.len() > 1 {
                                                    let mut selected_group = group_name.clone();
                                                    egui::ComboBox::from_id_salt("group_select")
                                                        .selected_text(&selected_group)
                                                        .show_ui(ui, |ui| {
                                                            for g in &groups {
                                                                if ui
                                                                    .selectable_value(
                                                                        &mut selected_group,
                                                                        g.clone(),
                                                                        g,
                                                                    )
                                                                    .clicked()
                                                                    && *g != group_name
                                                                {
                                                                    match std::process::Command::new(
                                                                        "chgrp",
                                                                    )
                                                                    .arg(g)
                                                                    .arg(&path)
                                                                    .output()
                                                                    {
                                                                        Ok(out)
                                                                            if out.status.success() =>
                                                                        {
                                                                            app.status = format!(
                                                                                "Group changed to {}",
                                                                                g
                                                                            );
                                                                        }
                                                                        Ok(out) => {
                                                                            let err = String::from_utf8_lossy(
                                                                                &out.stderr,
                                                                            );
                                                                            app.set_error(
                                                                                crate::RustyError::invalid(
                                                                                    err.trim(),
                                                                                ),
                                                                            );
                                                                        }
                                                                        Err(e) => {
                                                                            app.set_error(
                                                                                crate::RustyError::io(
                                                                                    &path, e,
                                                                                ),
                                                                            );
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        });
                                                } else {
                                                    ui.label(
                                                        RichText::new(&group_name).color(
                                                            Color32::from_rgb(185, 192, 205),
                                                        ),
                                                    );
                                                }
                                            },
                                        );
                                    });
                                    ui.separator();
                                    let group_bits = (new_perm_bits >> 3) & 0o7;
                                    if let Some(updated) =
                                        permission_access_combo(ui, "group_access", group_bits, is_dir)
                                    {
                                        new_perm_bits =
                                            (new_perm_bits & !(0o7 << 3)) | (updated << 3);
                                        changed = true;
                                    }
                                });
                                ui.add_space(6.0);

                                // Other Users card
                                ui.label(RichText::new("Other Users").strong());
                                card_frame.show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let other_bits = new_perm_bits & 0o7;
                                    if let Some(updated) =
                                        permission_access_combo(ui, "other_access", other_bits, is_dir)
                                    {
                                        new_perm_bits = (new_perm_bits & !0o7) | updated;
                                        changed = true;
                                    }
                                });
                                ui.add_space(6.0);

                                // Fine-grained R/W/X checkboxes
                                card_frame.show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        RichText::new(format!(
                                            "Fine-grained · {:04o} ({})",
                                            (mode & !0o777 & 0o7777) | new_perm_bits,
                                            unix_mode_string(new_perm_bits)
                                        ))
                                        .monospace()
                                        .small()
                                        .color(Color32::from_rgb(170, 175, 185)),
                                    );
                                    ui.add_space(4.0);
                                    for (label, shift) in
                                        [("Owner", 6), ("Group", 3), ("Other", 0)]
                                    {
                                        ui.horizontal(|ui| {
                                            ui.allocate_ui(egui::vec2(56.0, 20.0), |ui| {
                                                ui.label(label);
                                            });
                                            let mut r = ((new_perm_bits >> shift) & 4) != 0;
                                            let mut w = ((new_perm_bits >> shift) & 2) != 0;
                                            let mut x = ((new_perm_bits >> shift) & 1) != 0;
                                            if ui.checkbox(&mut r, "Read").changed()
                                                || ui.checkbox(&mut w, "Write").changed()
                                                || ui.checkbox(&mut x, "Exec").changed()
                                            {
                                                let bits = (if r { 4 } else { 0 })
                                                    | (if w { 2 } else { 0 })
                                                    | (if x { 1 } else { 0 });
                                                new_perm_bits = (new_perm_bits & !(0o7 << shift))
                                                    | (bits << shift);
                                                changed = true;
                                            }
                                        });
                                    }
                                });

                                if changed {
                                    let new_mode = (mode & !0o777) | new_perm_bits;
                                    if let Err(e) = apply_unix_mode(&path, new_mode) {
                                        app.set_error(crate::RustyError::io(&path, e));
                                    } else {
                                        app.status = format!(
                                            "Permissions updated to {:03o}",
                                            new_perm_bits
                                        );
                                        let _ = app.load();
                                    }
                                }

                                if is_dir {
                                    ui.add_space(6.0);
                                    if ui
                                        .button("Apply Permissions to Enclosed Files")
                                        .on_hover_text(
                                            "Apply current permissions recursively to all subfolders and files",
                                        )
                                        .clicked()
                                    {
                                        let dir_mode = (mode & !0o777) | new_perm_bits;
                                        let file_mode = dir_mode & !0o111;
                                        match apply_unix_mode_recursive(&path, file_mode, dir_mode)
                                        {
                                            Ok(count) => {
                                                app.status = format!(
                                                    "Applied permissions to {} item(s)",
                                                    count
                                                );
                                                let _ = app.load();
                                            }
                                            Err(e) => {
                                                app.set_error(crate::RustyError::io(&path, e));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        ui.label("Unable to read metadata.");
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() {
                            close_dialog = true;
                        }
                    });
                });
            if close_dialog {
                app.dialog = Dialog::None;
            } else if next_custom_perms != custom_perms {
                app.dialog = Dialog::Properties {
                    path,
                    custom_perms: next_custom_perms,
                };
            }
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
            if dialog.protocol == Protocol::Sftp {
                ui.horizontal(|ui| {
                    ui.label("Key file:");
                    ui.text_edit_singleline(&mut dialog.key_path);
                });
            }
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
            ui.label("SFTP=SSH password or key file (host key checked via ~/.ssh/known_hosts), FTP=plain FTP, SMB=SMB2/3 share. Saved to ~/.config/rusty-files/connections.tsv");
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
            dialog.key_path = c.key_path;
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
    for candidate in ["/tmp", "/"] {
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

fn list_archive_contents(path: &std::path::Path) -> String {
    let lower = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let out = if lower.ends_with(".zip") {
        std::process::Command::new("unzip").arg("-l").arg(path).output()
    } else if lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.bz2")
        || lower.ends_with(".tbz2")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".txz")
    {
        std::process::Command::new("tar").arg("-tvf").arg(path).output()
    } else if lower.ends_with(".7z") {
        std::process::Command::new("7z").arg("l").arg(path).output()
    } else if lower.ends_with(".rar") {
        std::process::Command::new("unrar")
            .arg("l")
            .arg(path)
            .output()
            .or_else(|_| std::process::Command::new("7z").arg("l").arg(path).output())
    } else {
        return "(unsupported archive)".to_string();
    };
    match out {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            text.lines().take(200).collect::<Vec<_>>().join("\n")
        }
        Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
        Err(e) => format!("Error listing archive: {}", e),
    }
}

fn format_with_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn format_bytes_si(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{} B", bytes);
    }
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1000.0 && idx < UNITS.len() - 1 {
        val /= 1000.0;
        idx += 1;
    }
    let decimals = if val >= 100.0 { 0 } else { 1 };
    format!("{:.*} {}", decimals, val, UNITS[idx])
}

#[derive(Clone)]
struct TotalSizeState {
    loading: bool,
    size: Option<u64>,
    skipped: bool,
}

#[derive(Clone)]
enum TextPreviewState {
    Loading,
    Loaded(Option<String>),
}

#[derive(Clone)]
enum PropMetaState {
    Loading,
    Ready(Option<std::fs::Metadata>),
}

fn build_image_preview_state(
    ctx: &egui::Context,
    path: &std::path::Path,
    max_dim: u32,
    tex_prefix: &str,
) -> MediaPreviewState {
    let tex = image::open(path).ok().and_then(|img| {
        let rgba = img.thumbnail(max_dim, max_dim).to_rgba8();
        let (w, h) = rgba.dimensions();
        Some(ctx.load_texture(
            format!("{}:{}", tex_prefix, path.display()),
            egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba.into_raw()),
            egui::TextureOptions::LINEAR,
        ))
    });
    MediaPreviewState {
        loading: false,
        tex,
        info: Vec::new(),
    }
}

#[derive(Clone)]
struct DirPropStats {
    loading: bool,
    files: usize,
    folders: usize,
    bytes: u64,
}

fn compute_dir_prop_stats(root: &std::path::Path) -> DirPropStats {
    let mut files = 0usize;
    let mut folders = 0usize;
    let mut bytes = 0u64;
    let mut stack = vec![root.to_path_buf()];
    #[cfg(unix)]
    let mut seen_inodes: std::collections::HashSet<(u64, u64)> = std::collections::HashSet::new();
    #[cfg(unix)]
    let root_dev = {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(root).ok().map(|m| m.dev())
    };
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p == std::path::Path::new("/proc")
                || p == std::path::Path::new("/sys")
                || p == std::path::Path::new("/dev")
                || p == std::path::Path::new("/run")
            {
                continue;
            }
            let Ok(md) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            #[cfg(unix)]
            if let Some(dev) = root_dev {
                use std::os::unix::fs::MetadataExt;
                if md.dev() != dev {
                    continue;
                }
            }
            if md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                folders += 1;
                stack.push(p);
            } else {
                files += 1;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if md.nlink() > 1 && !seen_inodes.insert((md.dev(), md.ino())) {
                        continue;
                    }
                }
                bytes = bytes.saturating_add(md.len());
            }
            if files + folders >= 2_000_000 {
                return DirPropStats {
                    loading: false,
                    files,
                    folders,
                    bytes,
                };
            }
        }
    }
    DirPropStats {
        loading: false,
        files,
        folders,
        bytes,
    }
}

#[derive(Clone)]
struct MediaPreviewState {
    loading: bool,
    tex: Option<egui::TextureHandle>,
    info: Vec<(String, String)>,
}

fn is_pid_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{}", pid)).exists()
}

fn build_media_preview(
    ctx: &egui::Context,
    path: &std::path::Path,
    kind: &str,
) -> MediaPreviewState {
    let info = probe_media_info(path);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_png = std::env::temp_dir().join(format!(
        "rusty_files_preview_{}_{}.png",
        std::process::id(),
        ts
    ));

    let generated = if kind == "Video" {
        std::process::Command::new("ffmpegthumbnailer")
            .args(["-i"])
            .arg(path)
            .args(["-o"])
            .arg(&tmp_png)
            .args(["-s", "640", "-q", "8"])
            .status()
            .map(|s| s.success() && tmp_png.exists())
            .unwrap_or(false)
            || std::process::Command::new("ffmpeg")
                .args(["-y", "-ss", "00:00:01", "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale=640:-1", "-loglevel", "quiet"])
                .arg(&tmp_png)
                .status()
                .map(|s| s.success() && tmp_png.exists())
                .unwrap_or(false)
            || std::process::Command::new("ffmpeg")
                .args(["-y", "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale=640:-1", "-loglevel", "quiet"])
                .arg(&tmp_png)
                .status()
                .map(|s| s.success() && tmp_png.exists())
                .unwrap_or(false)
    } else {
        std::process::Command::new("ffmpeg")
            .args(["-y", "-i"])
            .arg(path)
            .args(["-an", "-frames:v", "1", "-vf", "scale=640:-1", "-loglevel", "quiet"])
            .arg(&tmp_png)
            .status()
            .map(|s| s.success() && tmp_png.exists())
            .unwrap_or(false)
            || std::process::Command::new("ffmpeg")
                .args(["-y", "-i"])
                .arg(path)
                .args([
                    "-filter_complex",
                    "showwavespic=s=640x180:colors=#78aaff",
                    "-frames:v",
                    "1",
                    "-loglevel",
                    "quiet",
                ])
                .arg(&tmp_png)
                .status()
                .map(|s| s.success() && tmp_png.exists())
                .unwrap_or(false)
    };

    let tex = if generated {
        let loaded = image::open(&tmp_png).ok().map(|img| {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            ctx.load_texture(
                format!("media_preview:{}", path.display()),
                egui::ColorImage::from_rgba_unmultiplied(
                    [w as usize, h as usize],
                    &rgba.into_raw(),
                ),
                egui::TextureOptions::LINEAR,
            )
        });
        let _ = std::fs::remove_file(&tmp_png);
        loaded
    } else {
        let _ = std::fs::remove_file(&tmp_png);
        None
    };

    MediaPreviewState {
        loading: false,
        tex,
        info,
    }
}

fn probe_media_info(path: &std::path::Path) -> Vec<(String, String)> {
    let mut info = Vec::new();
    let Ok(out) = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration,bit_rate:stream=codec_type,codec_name,width,height,sample_rate,channels",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()
    else {
        return info;
    };
    if !out.status.success() {
        return info;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut duration: Option<f64> = None;
    let mut bit_rate: Option<u64> = None;
    let mut v_codec = String::new();
    let mut width = String::new();
    let mut height = String::new();
    let mut a_codec = String::new();
    let mut sample_rate = String::new();
    let mut cur_type = String::new();

    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k {
                "codec_type" => cur_type = v.to_string(),
                "codec_name" => {
                    if cur_type == "video" && v_codec.is_empty() {
                        v_codec = v.to_string();
                    } else if cur_type == "audio" && a_codec.is_empty() {
                        a_codec = v.to_string();
                    }
                }
                "width" if cur_type == "video" && width.is_empty() => width = v.to_string(),
                "height" if cur_type == "video" && height.is_empty() => height = v.to_string(),
                "sample_rate" if cur_type == "audio" && sample_rate.is_empty() => {
                    sample_rate = v.to_string()
                }
                "duration" => duration = v.parse::<f64>().ok(),
                "bit_rate" => bit_rate = v.parse::<u64>().ok(),
                _ => {}
            }
        }
    }
    if let Some(d) = duration {
        let secs = d.round() as u64;
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        let formatted = if h > 0 {
            format!("{:02}:{:02}:{:02}", h, m, s)
        } else {
            format!("{:02}:{:02}", m, s)
        };
        info.push(("Duration".to_string(), formatted));
    }
    if !width.is_empty() && !height.is_empty() {
        info.push(("Resolution".to_string(), format!("{}x{}", width, height)));
    }
    if !v_codec.is_empty() {
        info.push(("Video".to_string(), v_codec));
    }
    if !a_codec.is_empty() {
        let detail = if sample_rate.is_empty() {
            a_codec
        } else {
            format!("{} ({} Hz)", a_codec, sample_rate)
        };
        info.push(("Audio".to_string(), detail));
    }
    if let Some(br) = bit_rate {
        info.push(("Bitrate".to_string(), format!("{} kbps", br / 1000)));
    }
    info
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

#[cfg(unix)]
fn access_summary(bits: u32, is_dir: bool) -> &'static str {
    if is_dir {
        match bits {
            0 => "None",
            4 => "List files only",
            5 => "Read-Only",
            7 => "Read and Write",
            _ => "Custom",
        }
    } else {
        match bits & 0o6 {
            0 => "None",
            4 => "Read-Only",
            6 => "Read and Write",
            _ => "Custom",
        }
    }
}

#[cfg(unix)]
fn permission_access_combo(
    ui: &mut egui::Ui,
    id: &str,
    current_bits: u32,
    is_dir: bool,
) -> Option<u32> {
    let mut chosen = None;
    let current_label = access_summary(current_bits, is_dir);
    ui.horizontal(|ui| {
        ui.label("Access");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt(id)
                .selected_text(current_label)
                .show_ui(ui, |ui| {
                    let options: &[(&str, u32)] = if is_dir {
                        &[
                            ("None", 0),
                            ("List files only", 4),
                            ("Read-Only", 5),
                            ("Read and Write", 7),
                        ]
                    } else {
                        &[
                            ("None", 0),
                            ("Read-Only", 4 | (current_bits & 1)),
                            ("Read and Write", 6 | (current_bits & 1)),
                        ]
                    };
                    for &(label, bits) in options {
                        if ui.selectable_label(current_label == label, label).clicked() {
                            chosen = Some(bits);
                        }
                    }
                });
        });
    });
    chosen
}

#[cfg(unix)]
fn apply_unix_mode(path: &std::path::Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(unix)]
fn apply_unix_mode_recursive(
    root: &std::path::Path,
    file_mode: u32,
    dir_mode: u32,
) -> std::io::Result<usize> {
    let mut count = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        apply_unix_mode(&dir, dir_mode)?;
        count += 1;
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let p = entry.path();
            let ft = entry.file_type()?;
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(p);
            } else {
                apply_unix_mode(&p, file_mode)?;
                count += 1;
            }
        }
    }
    Ok(count)
}

#[cfg(unix)]
fn lookup_uid_name(uid: u32) -> String {
    if let Ok(text) = std::fs::read_to_string("/etc/passwd") {
        let uid_str = uid.to_string();
        for line in text.lines() {
            let mut parts = line.split(':');
            if let (Some(name), Some(_), Some(u)) = (parts.next(), parts.next(), parts.next()) {
                if u == uid_str {
                    return name.to_string();
                }
            }
        }
    }
    uid.to_string()
}

#[cfg(unix)]
fn lookup_gid_name(gid: u32) -> String {
    if let Ok(text) = std::fs::read_to_string("/etc/group") {
        let gid_str = gid.to_string();
        for line in text.lines() {
            let mut parts = line.split(':');
            if let (Some(name), Some(_), Some(g)) = (parts.next(), parts.next(), parts.next()) {
                if g == gid_str {
                    return name.to_string();
                }
            }
        }
    }
    gid.to_string()
}

#[cfg(unix)]
fn user_groups() -> Vec<String> {
    let user = std::env::var("USER").unwrap_or_default();
    let mut groups = Vec::new();
    if let Ok(text) = std::fs::read_to_string("/etc/group") {
        for line in text.lines() {
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() >= 4 {
                let gname = parts[0];
                let members: Vec<&str> = parts[3].split(',').collect();
                if (!user.is_empty() && (gname == user || members.contains(&user.as_str()))) {
                    groups.push(gname.to_string());
                }
            }
        }
    }
    groups.sort();
    groups.dedup();
    groups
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
