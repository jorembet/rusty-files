use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static GNOME_ICON_THEME: OnceLock<Option<String>> = OnceLock::new();

fn gnome_icon_theme() -> Option<String> {
    GNOME_ICON_THEME.get_or_init(|| {
        if let Ok(out) = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "icon-theme"])
            .output()
        {
            if out.status.success() {
                let v = String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').trim_matches('"').to_string();
                if !v.is_empty() && v != "''" { return Some(v); }
            }
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for conf in [home.join(".config/gtk-4.0/settings.ini"), home.join(".config/gtk-3.0/settings.ini")] {
                if let Ok(text) = std::fs::read_to_string(conf) {
                    for line in text.lines() {
                        if let Some(v) = line.trim().strip_prefix("gtk-icon-theme-name=") {
                            let v = v.trim().trim_matches('"').trim_matches('\'');
                            if !v.is_empty() { return Some(v.to_string()); }
                        }
                    }
                }
            }
        }
        None
    }).clone()
}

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
        let is_img = matches!(ext.as_str(), "png"|"jpg"|"jpeg"|"gif"|"bmp"|"webp"|"tif"|"tiff"|"ico"|"psd");
        let is_video = matches!(ext.as_str(), "mp4"|"mkv"|"avi"|"mov"|"webm"|"m4v"|"wmv"|"flv");
        let is_audio = matches!(ext.as_str(), "mp3"|"flac"|"m4a"|"ogg"|"opus"|"aac"|"wav"|"wma");
        if !is_img && !is_video && !is_audio { return None; }
        let key = format!("thumb:{}", path.display());
        if let Some(v) = self.textures.get(&key) { return v.clone(); }

        let done_id = egui::Id::new(("thumb_done", &key));
        if let Some(done_tex) = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(done_id)) {
            self.textures.insert(key, done_tex.clone());
            return done_tex;
        }

        let pending_id = egui::Id::new(("thumb_pending", &key));
        let already_pending = ctx.data(|d| d.get_temp::<bool>(pending_id)).unwrap_or(false);
        if !already_pending {
            ctx.data_mut(|d| d.insert_temp(pending_id, true));
            enqueue_media_thumb(ThumbJob {
                ctx: ctx.clone(),
                path: path.to_path_buf(),
                key,
                done_id,
                is_video,
                is_image: is_img,
            });
        }
        None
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
    let mut theme_roots: Vec<PathBuf> = Vec::new();
    let mut push_unique = |p: PathBuf| { if !theme_roots.iter().any(|x| x == &p) { theme_roots.push(p); } };

    let mut themes = Vec::new();
    if let Some(t) = gnome_icon_theme() { themes.push(t); }
    for t in ["Yaru", "Adwaita", "hicolor"] { if !themes.iter().any(|x| x == t) { themes.push(t.to_string()); } }
    for theme in themes {
        if let Some(home) = &home {
            push_unique(home.join(".local/share/icons").join(&theme));
            push_unique(home.join(".icons").join(&theme));
        }
        push_unique(PathBuf::from("/usr/share/icons").join(&theme));
    }
    if let Some(home) = &home { push_unique(home.join(".local/share/icons")); push_unique(home.join(".icons")); }
    push_unique(PathBuf::from("/usr/share/pixmaps"));

    let sizes = ["scalable", "48x48", "64x64", "32x32", "128x128", "256x256", "24x24", "22x22", "16x16"];
    let cats = ["places", "apps", "mimetypes", "devices", "actions", "status", "emblems", "categories"];
    let exts = ["svg", "png"];

    for base in &theme_roots {
        if !base.exists() { continue; }
        for size in sizes {
            for cat in cats {
                for ext in exts {
                    let candidate = base.join(size).join(cat).join(format!("{}.{}", name, ext));
                    if candidate.exists() { return Some(candidate); }
                }
            }
        }
        // direct in theme root
        for ext in exts {
            let candidate = base.join(format!("{}.{}", name, ext));
            if candidate.exists() { return Some(candidate); }
        }
        // scalable without explicit size folder variants
        for cat in cats {
            for ext in exts {
                let candidate = base.join("scalable").join(cat).join(format!("{}.{}", name, ext));
                if candidate.exists() { return Some(candidate); }
            }
        }
    }

    // pixmaps / generic
    for base in &theme_roots {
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

struct ThumbJob {
    ctx: egui::Context,
    path: PathBuf,
    key: String,
    done_id: egui::Id,
    is_video: bool,
    is_image: bool,
}

fn enqueue_media_thumb(job: ThumbJob) {
    use std::sync::{mpsc, Mutex, OnceLock};
    static TX: OnceLock<mpsc::Sender<ThumbJob>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<ThumbJob>();
        let rx = std::sync::Arc::new(Mutex::new(rx));
        for _ in 0..4 {
            let rx_c = rx.clone();
            std::thread::spawn(move || loop {
                let next = {
                    let guard = rx_c.lock().unwrap();
                    guard.recv()
                };
                let Ok(job) = next else { break; };
                let tex = if job.is_image {
                    load_image_thumb(&job.ctx, &job.path, &job.key)
                } else {
                    load_media_thumbnail(&job.ctx, &job.path, &job.key, job.is_video)
                };
                job.ctx.data_mut(|d| d.insert_temp(job.done_id, tex));
                job.ctx.request_repaint();
            });
        }
        tx
    });
    let _ = tx.send(job);
}

fn thumb_cache_path(path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let len = meta.len();
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in path.to_string_lossy().as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash ^= mtime;
    hash = hash.wrapping_mul(0x100000001b3);
    hash ^= len;
    hash = hash.wrapping_mul(0x100000001b3);

    let cache_root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(
        cache_root
            .join("rusty-files")
            .join("thumbs")
            .join(format!("{:016x}.png", hash)),
    )
}

fn load_image_thumb(
    ctx: &egui::Context,
    path: &Path,
    key: &str,
) -> Option<egui::TextureHandle> {
    let cache_p = thumb_cache_path(path);
    if let Some(cached) = cache_p.as_ref().filter(|p| p.exists()) {
        if let Ok(img) = image::open(cached) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            return Some(ctx.load_texture(
                key.to_string(),
                egui::ColorImage::from_rgba_unmultiplied(
                    [w as usize, h as usize],
                    &rgba.into_raw(),
                ),
                egui::TextureOptions::LINEAR,
            ));
        }
    }
    let (rgba, w, h) = load_thumbnail(path)?;
    if let Some(cache_p) = cache_p {
        if let Some(parent) = cache_p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = image::save_buffer(&cache_p, &rgba, w, h, image::ColorType::Rgba8);
    }
    Some(ctx.load_texture(
        key.to_string(),
        egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba),
        egui::TextureOptions::LINEAR,
    ))
}

fn load_media_thumbnail(
    ctx: &egui::Context,
    path: &Path,
    key: &str,
    is_video: bool,
) -> Option<egui::TextureHandle> {
    if let Some(cache_p) = thumb_cache_path(path) {
        if cache_p.exists() {
            if let Ok(img) = image::open(&cache_p) {
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                return Some(ctx.load_texture(
                    key.to_string(),
                    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba.into_raw()),
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
    }

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_png = std::env::temp_dir().join(format!(
        "rusty_files_thumb_{}_{}.png",
        std::process::id(),
        ts
    ));

    let ok = if is_video {
        std::process::Command::new("ffmpegthumbnailer")
            .args(["-i"])
            .arg(path)
            .args(["-o"])
            .arg(&tmp_png)
            .args(["-s", "160", "-q", "7"])
            .status()
            .map(|s| s.success() && tmp_png.exists())
            .unwrap_or(false)
            || std::process::Command::new("ffmpeg")
                .args(["-y", "-ss", "00:00:01", "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale=160:-1", "-loglevel", "quiet"])
                .arg(&tmp_png)
                .status()
                .map(|s| s.success() && tmp_png.exists())
                .unwrap_or(false)
            || std::process::Command::new("ffmpeg")
                .args(["-y", "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale=160:-1", "-loglevel", "quiet"])
                .arg(&tmp_png)
                .status()
                .map(|s| s.success() && tmp_png.exists())
                .unwrap_or(false)
    } else {
        std::process::Command::new("ffmpeg")
            .args(["-y", "-i"])
            .arg(path)
            .args(["-an", "-frames:v", "1", "-vf", "scale=160:-1", "-loglevel", "quiet"])
            .arg(&tmp_png)
            .status()
            .map(|s| s.success() && tmp_png.exists())
            .unwrap_or(false)
    };

    let tex = if ok {
        image::open(&tmp_png).ok().map(|img| {
            let rgba = img.thumbnail(160, 160).to_rgba8();
            let (w, h) = rgba.dimensions();
            if let Some(cache_p) = thumb_cache_path(path) {
                if let Some(parent) = cache_p.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = image::save_buffer(&cache_p, &rgba, w, h, image::ColorType::Rgba8);
            }
            ctx.load_texture(
                key.to_string(),
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba.into_raw()),
                egui::TextureOptions::LINEAR,
            )
        })
    } else {
        None
    };
    let _ = std::fs::remove_file(&tmp_png);
    tex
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
