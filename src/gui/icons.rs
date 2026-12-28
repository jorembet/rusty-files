use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Ui, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileIconKind {
    Folder,
    Image,
    Audio,
    Video,
    Archive,
    Code,
    Document,
    Pdf,
    Executable,
    Font,
    Symlink,
    Generic,
}

pub fn kind_for_name(name: &str, is_dir: bool, is_symlink: bool) -> FileIconKind {
    if is_dir {
        return FileIconKind::Folder;
    }
    if is_symlink {
        return FileIconKind::Symlink;
    }
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "ico" | "tif" | "tiff"
        | "heic" | "avif" => FileIconKind::Image,
        "mp3" | "flac" | "wav" | "ogg" | "aac" | "m4a" | "opus" | "wma" => FileIconKind::Audio,
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "m4v" | "wmv" | "flv" => FileIconKind::Video,
        "zip" | "tar" | "gz" | "7z" | "rar" | "xz" | "bz2" | "zst" | "tgz" | "tbz2" | "cab" => {
            FileIconKind::Archive
        }
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "vue" | "go" | "c" | "cpp" | "h" | "hpp"
        | "java" | "kt" | "kts" | "php" | "rb" | "sh" | "bash" | "html" | "css" | "scss"
        | "json" | "yaml" | "yml" | "toml" | "xml" | "sql" | "lua" | "dart" => FileIconKind::Code,
        "pdf" => FileIconKind::Pdf,
        "doc" | "docx" | "odt" | "md" | "txt" | "rtf" | "csv" | "xls" | "xlsx" | "ppt" | "pptx" => {
            FileIconKind::Document
        }
        "exe" | "msi" | "deb" | "rpm" | "apk" | "appimage" | "bin" | "so" | "dll" => {
            FileIconKind::Executable
        }
        "ttf" | "otf" | "woff" | "woff2" => FileIconKind::Font,
        _ => FileIconKind::Generic,
    }
}

pub fn badge(kind: FileIconKind) -> &'static str {
    match kind {
        FileIconKind::Folder => "DIR",
        FileIconKind::Image => "IMG",
        FileIconKind::Audio => "AUD",
        FileIconKind::Video => "VID",
        FileIconKind::Archive => "ARC",
        FileIconKind::Code => "SRC",
        FileIconKind::Document => "DOC",
        FileIconKind::Pdf => "PDF",
        FileIconKind::Executable => "EXE",
        FileIconKind::Font => "FNT",
        FileIconKind::Symlink => "LNK",
        FileIconKind::Generic => "FILE",
    }
}

pub fn color(kind: FileIconKind) -> Color32 {
    match kind {
        FileIconKind::Folder => Color32::from_rgb(245, 195, 66),
        FileIconKind::Image => Color32::from_rgb(120, 200, 120),
        FileIconKind::Audio => Color32::from_rgb(186, 130, 255),
        FileIconKind::Video => Color32::from_rgb(255, 110, 110),
        FileIconKind::Archive => Color32::from_rgb(255, 170, 80),
        FileIconKind::Code => Color32::from_rgb(100, 170, 255),
        FileIconKind::Document => Color32::from_rgb(130, 210, 230),
        FileIconKind::Pdf => Color32::from_rgb(235, 90, 90),
        FileIconKind::Executable => Color32::from_rgb(170, 170, 170),
        FileIconKind::Font => Color32::from_rgb(120, 220, 200),
        FileIconKind::Symlink => Color32::from_rgb(200, 200, 120),
        FileIconKind::Generic => Color32::from_rgb(190, 190, 190),
    }
}

pub fn draw(ui: &mut Ui, kind: FileIconKind) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(20.0, 18.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let c = color(kind);
    let stroke = Stroke::new(1.0_f32, c);

    match kind {
        FileIconKind::Folder => {
            let tab = Rect::from_min_max(
                Pos2::new(rect.left() + 1.0, rect.top() + 3.0),
                Pos2::new(rect.left() + 9.0, rect.top() + 7.0),
            );
            let body = Rect::from_min_max(
                Pos2::new(rect.left() + 1.0, rect.top() + 6.0),
                Pos2::new(rect.right() - 1.0, rect.bottom() - 2.0),
            );
            p.rect_filled(tab, 1.0, c.gamma_multiply(0.85));
            p.rect_filled(body, 2.0, c.gamma_multiply(0.55));
            p.rect_stroke(tab, 1.0, stroke);
            p.rect_stroke(body, 2.0, stroke);
        }
        _ => {
            let body = Rect::from_min_max(
                Pos2::new(rect.left() + 3.0, rect.top() + 1.0),
                Pos2::new(rect.right() - 3.0, rect.bottom() - 1.0),
            );
            p.rect_filled(body, 2.0, c.gamma_multiply(0.18));
            p.rect_stroke(body, 2.0, stroke);
            let fold = [
                Pos2::new(rect.right() - 7.0, rect.top() + 1.0),
                Pos2::new(rect.right() - 3.0, rect.top() + 5.0),
                Pos2::new(rect.right() - 7.0, rect.top() + 5.0),
            ];
            p.add(egui::Shape::convex_polygon(
                fold.to_vec(),
                c.gamma_multiply(0.45),
                Stroke::NONE,
            ));
            let label = badge(kind);
            p.text(
                body.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(7.5),
                c,
            );
        }
    }
}
