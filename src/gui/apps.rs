use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct AppEntry {
    pub name: String,
    pub exec: String,
    pub icon: String,
    pub mime_types: Vec<String>,
    pub categories: String,
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        PathBuf::from("/var/lib/snapd/desktop/applications"),
    ];
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/share/applications"));
        dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
    }
    dirs
}

fn parse_desktop(path: &Path) -> Option<AppEntry> {
    let data = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name = None;
    let mut exec = None;
    let mut icon = String::new();
    let mut mime_types = Vec::new();
    let mut no_display = false;
    let mut hidden = false;
    let mut app_type = false;
    let mut categories = String::new();
    for line in data.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue; };
        match k {
            "Name" if name.is_none() => name = Some(v.trim().to_string()),
            "Exec" => exec = Some(v.trim().to_string()),
            "Icon" => icon = v.trim().to_string(),
            "MimeType" => mime_types = v.split(';').filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_string()).collect(),
            "NoDisplay" => no_display = v.trim().eq_ignore_ascii_case("true"),
            "Hidden" => hidden = v.trim().eq_ignore_ascii_case("true"),
            "Type" => app_type = v.trim().eq_ignore_ascii_case("Application"),
            "Categories" => categories = v.trim().to_string(),
            _ => {}
        }
    }
    if hidden || no_display || !app_type {
        return None;
    }
    Some(AppEntry {
        name: name?,
        exec: exec?,
        icon,
        mime_types,
        categories,
    })
}

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

static APPS_CACHE: OnceLock<Mutex<Option<Vec<AppEntry>>>> = OnceLock::new();
static APPS_LOADING: AtomicBool = AtomicBool::new(false);

fn cache_cell() -> &'static Mutex<Option<Vec<AppEntry>>> {
    APPS_CACHE.get_or_init(|| Mutex::new(None))
}

pub fn preload_apps_async() {
    if try_load_apps().is_some() { return; }
    if APPS_LOADING.swap(true, Ordering::SeqCst) { return; }
    std::thread::spawn(|| {
        let apps = load_apps_inner();
        if let Ok(mut g) = cache_cell().lock() { *g = Some(apps); }
        APPS_LOADING.store(false, Ordering::SeqCst);
    });
}

pub fn apps_ready() -> bool {
    try_load_apps().is_some()
}

pub fn try_load_apps() -> Option<Vec<AppEntry>> {
    cache_cell().lock().ok().and_then(|g| g.clone())
}

pub fn load_apps() -> Vec<AppEntry> {
    if let Some(apps) = try_load_apps() { return apps; }
    let apps = load_apps_inner();
    if let Ok(mut g) = cache_cell().lock() { *g = Some(apps.clone()); }
    apps
}

fn load_apps_inner() -> Vec<AppEntry> {
    let mut apps = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for dir in desktop_dirs() {
        let Ok(entries) = fs::read_dir(dir) else { continue; };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let Some(app) = parse_desktop(&path) else { continue; };
            let key = app.name.to_lowercase();
            if seen.insert(key) {
                apps.push(app);
            }
        }
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

pub fn mime_type_for(path: &Path) -> Option<String> {
    let output = Command::new("xdg-mime").arg("query").arg("filetype").arg(path).output().ok();
    if let Some(out) = output {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() { return Some(s); }
        }
    }
    let output = Command::new("file").arg("--mime-type").arg("-b").arg(path).output().ok()?;
    if !output.status.success() { return None; }
    let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

pub fn recommended_for_mime<'a>(apps: &'a [AppEntry], mime: &str) -> Vec<usize> {
    let generic = mime.split('/').next().map(|p| format!("{}/*", p));
    let mut out = Vec::new();
    for (i, app) in apps.iter().enumerate() {
        let matched = app.mime_types.iter().any(|m| m == mime || Some(m.as_str()) == generic.as_deref());
        if matched { out.push(i); }
    }
    out
}

pub fn launch_app(app: &AppEntry, target: &Path) -> std::io::Result<()> {
    let mut cmd = app.exec.clone();
    let target_str = target.to_string_lossy().to_string();
    let replaced = cmd.contains("%f") || cmd.contains("%F") || cmd.contains("%u") || cmd.contains("%U");
    cmd = cmd.replace("%f", &shell_quote(&target_str))
        .replace("%F", &shell_quote(&target_str))
        .replace("%u", &shell_quote(&target_str))
        .replace("%U", &shell_quote(&target_str));
    for token in ["%i", "%c", "%k", "%d", "%D", "%n", "%N", "%v", "%m"] {
        cmd = cmd.replace(token, "");
    }
    if !replaced {
        cmd.push(' ');
        cmd.push_str(&shell_quote(&target_str));
    }
    Command::new("sh").arg("-lc").arg(cmd).spawn().map(|_| ())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}
