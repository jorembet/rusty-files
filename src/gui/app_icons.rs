use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct IconCache {
    textures: HashMap<String, Option<egui::TextureHandle>>,
}

impl IconCache {
    pub fn get(&mut self, ctx: &egui::Context, icon_name: &str) -> Option<egui::TextureHandle> {
        if icon_name.is_empty() {
            return None;
        }
        if let Some(v) = self.textures.get(icon_name) {
            return v.clone();
        }
        let tex = load_icon(icon_name).map(|(rgba, w, h)| {
            ctx.load_texture(
                format!("appicon:{}", icon_name),
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba),
                egui::TextureOptions::LINEAR,
            )
        });
        self.textures.insert(icon_name.to_string(), tex.clone());
        tex
    }

    pub fn get_for_entry(&mut self, ctx: &egui::Context, path: &Path, name: &str, is_dir: bool, is_symlink: bool) -> Option<egui::TextureHandle> {
        let key = icon_name_for_entry(path, name, is_dir, is_symlink);
        self.get(ctx, &key)
    }

    pub fn get_thumbnail(&mut self, ctx: &egui::Context, path: &Path, name: &str) -> Option<egui::TextureHandle> {
        let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let supported = matches!(ext.as_str(), "png"|"jpg"|"jpeg"|"gif"|"bmp"|"webp"|"tif"|"tiff"|"ico"|"psd");
        if !supported { return None; }
        let key = format!("thumb:{}", path.display());
        if let Some(v) = self.textures.get(&key) { return v.clone(); }
        let tex = load_thumbnail(path).map(|(rgba, w, h)| {
            ctx.load_texture(key.clone(), egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba), egui::TextureOptions::LINEAR)
        });
        self.textures.insert(key, tex.clone());
        tex
    }
}

pub fn icon_name_for_entry(path: &Path, name: &str, is_dir: bool, is_symlink: bool) -> String {
    if is_dir { return "folder".to_string(); }
    if is_symlink { return "emblem-symbolic-link".to_string(); }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext == "desktop" {
        if let Some(icon) = desktop_icon(path) { return icon; }
        return "application-x-executable".to_string();
    }
    match ext.as_str() {
        "png"|"jpg"|"jpeg"|"gif"|"bmp"|"webp"|"tif"|"tiff"|"heic"|"avif" => "image-x-generic".to_string(),
        "svg"|"ico" => "image-x-generic".to_string(),
        "mp3"|"flac"|"wav"|"ogg"|"aac"|"m4a"|"opus"|"wma" => "audio-x-generic".to_string(),
        "mp4"|"mkv"|"avi"|"mov"|"webm"|"m4v"|"wmv"|"flv" => "video-x-generic".to_string(),
        "pdf" => "application-pdf".to_string(),
        "zip"|"tar"|"gz"|"7z"|"rar"|"xz"|"bz2"|"zst"|"tgz"|"tbz2"|"cab" => "package-x-generic".to_string(),
        "rs"|"py"|"js"|"ts"|"tsx"|"jsx"|"vue"|"go"|"c"|"cpp"|"h"|"hpp"|"java"|"kt"|"kts"|"php"|"rb"|"sh"|"bash"|"lua"|"dart" => "text-x-script".to_string(),
        "html"|"htm"|"xml"|"css"|"scss" => "text-html".to_string(),
        "json"|"yaml"|"yml"|"toml"|"sql"|"conf"|"ini"|"cfg" => "text-x-generic".to_string(),
        "md"|"txt"|"rtf"|"log" => "text-x-generic".to_string(),
        "doc"|"docx"|"odt" => "x-office-document".to_string(),
        "xls"|"xlsx"|"csv"|"ods" => "x-office-spreadsheet".to_string(),
        "ppt"|"pptx"|"odp" => "x-office-presentation".to_string(),
        "ttf"|"otf"|"woff"|"woff2" => "font-x-generic".to_string(),
        "deb"|"rpm"|"apk"|"appimage" => "system-software-install".to_string(),
        "iso"|"img" => "application-x-cd-image".to_string(),
        "exe"|"msi" => "application-x-executable".to_string(),
        "AppImage" => "application-x-executable".to_string(),
        _ => "text-x-preview".to_string(),
    }
}

fn desktop_icon(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut in_desktop = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') { in_desktop = line == "[Desktop Entry]"; continue; }
        if in_desktop {
            if let Some(v) = line.strip_prefix("Icon=") {
                let v = v.trim();
                if !v.is_empty() { return Some(v.to_string()); }
            }
        }
    }
    None
}

fn load_icon(name: &str) -> Option<(Vec<u8>, u32, u32)> {
    let path = resolve_icon_path(name)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "svg" => load_svg(&path),
        "png" => load_raster(&path),
        "jpg" | "jpeg" => load_raster(&path),
        "xpm" => None,
        _ => load_raster(&path).or_else(|| load_svg(&path)),
    }
}

fn resolve_icon_path(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(name);
    if p.is_absolute() && p.exists() {
        return Some(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut bases: Vec<PathBuf> = vec![
        PathBuf::from("/usr/share/icons/hicolor"),
        PathBuf::from("/usr/share/icons/Yaru"),
        PathBuf::from("/usr/share/icons/Adwaita"),
        PathBuf::from("/usr/share/icons"),
        PathBuf::from("/usr/share/pixmaps"),
    ];
    if let Some(home) = &home {
        bases.insert(0, home.join(".local/share/icons/hicolor"));
        bases.insert(1, home.join(".local/share/icons"));
        bases.push(home.join(".icons"));
    }
    let sizes = ["48x48", "64x64", "32x32", "scalable", "128x128", "256x256", "24x24", "22x22", "16x16"];
    let exts = ["png", "svg"];
    // themed dirs
    for base in &bases {
        for size in sizes {
            for ext in exts {
                let candidate = base.join(size).join("apps").join(format!("{}.{}", name, ext));
                if candidate.exists() { return Some(candidate); }
                let candidate = base.join(size).join("categories").join(format!("{}.{}", name, ext));
                if candidate.exists() { return Some(candidate); }
                let candidate = base.join(size).join("mimetypes").join(format!("{}.{}", name, ext));
                if candidate.exists() { return Some(candidate); }
                let candidate = base.join(size).join("actions").join(format!("{}.{}", name, ext));
                if candidate.exists() { return Some(candidate); }
            }
        }
    }
    // pixmaps / direct
    for base in &bases {
        for ext in exts {
            let candidate = base.join(format!("{}.{}", name, ext));
            if candidate.exists() { return Some(candidate); }
        }
    }
    // fallback: search limited depth
    for base in &bases {
        if !base.exists() { continue; }
        for ext in exts {
            let pat = format!("{}.{}", name, ext);
            if let Some(found) = find_icon_file(base, &pat, 4) { return Some(found); }
        }
    }
    None
}

fn find_icon_file(base: &Path, file_name: &str, depth: usize) -> Option<PathBuf> {
    let mut stack = vec![(base.to_path_buf(), depth)];
    while let Some((dir, d)) = stack.pop() {
        let entries = std::fs::read_dir(&dir).ok()?;
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() && p.file_name().and_then(|n| n.to_str()) == Some(file_name) {
                return Some(p);
            }
            if d > 0 && p.is_dir() {
                stack.push((p, d - 1));
            }
        }
    }
    None
}

fn load_raster(path: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let img = image::open(path).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

fn load_thumbnail(path: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > 15 * 1024 * 1024 { return None; }
    let img = image::open(path).ok()?;
    let img = img.thumbnail(96, 96).to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

fn load_svg(path: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let data = std::fs::read(path).ok()?;
    let mut opt = resvg::usvg::Options::default();
    opt.resources_dir = path.parent().map(|p| p.to_path_buf());
    let tree = resvg::usvg::Tree::from_data(&data, &opt).ok()?;
    let size = tree.size().to_int_size();
    let (w, h) = (size.width().max(1), size.height().max(1));
    let target = 32u32;
    let (tw, th) = if w >= h {
        (target, ((h as f32 / w as f32) * target as f32).round().max(1.0) as u32)
    } else {
        (((w as f32 / h as f32) * target as f32).round().max(1.0) as u32, target)
    };
    let mut pixmap = resvg::tiny_skia::Pixmap::new(tw, th)?;
    let sx = tw as f32 / w as f32;
    let sy = th as f32 / h as f32;
    let transform = resvg::tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some((pixmap.data().to_vec(), tw, th))
}
