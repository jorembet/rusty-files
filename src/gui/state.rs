use crate::gui::app_icons::IconCache;
use crate::gui::apps::{self, AppEntry};
use crate::gui::network::NetworkSession;
use crate::net::{ConnectionConfig, Protocol};
use crate::{copy_path, hash_file, move_path, remove_path, Result, RustyError};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc::{self, Receiver}};
use std::time::{Duration, Instant, SystemTime};

const PREVIEW_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub mode: Option<u32>,
    pub starred: bool,
    pub folder_size: Option<u64>,
    pub meta_loaded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Type,
    Permissions,
    Modified,
    Accessed,
    Created,
    DetailedType,
    Star,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    List,
    Grid,
}

#[derive(Debug, Clone)]
pub enum InputAction {
    NewFolder,
    NewFile,
    Rename(PathBuf),
    MultiRename,
    EncryptFile { decrypt: bool },
}

#[derive(Debug, Clone)]
pub struct DiskUsage {
    pub total: u64,
    pub used: u64,
    pub free: u64,
}

#[derive(Debug, Clone)]
pub enum Dialog {
    None,
    ConfirmDelete { paths: Vec<PathBuf> },
    Input { title: String, label: String, value: String, action: InputAction },
    Properties { path: PathBuf },
    DeviceInfo { dev: DeviceEntry },
    PickFolder { title: String, value: String, move_mode: bool },
    OpenWith { path: PathBuf, mime: Option<String>, apps: Vec<AppEntry>, recommended: Vec<usize>, filter: String, selected: Option<usize> },
}

#[derive(Debug, Clone)]
pub struct RcloneCryptDialog {
    pub password: String,
    pub salt: String,
    pub remote_name: String,
    pub remote_path: String,
    pub status: String,
    pub mode_encrypt: bool,
    pub output: String,
}

impl Default for RcloneCryptDialog {
    fn default() -> Self {
        Self {
            password: String::new(),
            salt: String::new(),
            remote_name: "teldrive-crypt".to_string(),
            remote_path: "teldrive:mnt-data-enc".to_string(),
            status: String::new(),
            mode_encrypt: true,
            output: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub enum Clipboard {
    #[default]
    Empty,
    Copy(Vec<PathBuf>),
    Cut(Vec<PathBuf>),
}

#[derive(Debug, Clone)]
pub enum PreviewContent {
    None,
    Text(String),
    Image { path: PathBuf },
    Media { kind: String, path: PathBuf, name: String },
    Document { kind: String, path: PathBuf, name: String },
    TooLarge,
    Binary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    Up,
    Down,
    Enter,
    Back,
    Delete,
    Rename,
    Copy,
    Cut,
    Paste,
    Escape,
    SelectAll,
    NewFolder,
    NewFile,
    Refresh,
    ToggleHidden,
    EditPath,
}

#[derive(Debug, Clone)]
pub struct SidebarPlace {
    pub name: String,
    pub path: PathBuf,
    pub icon: &'static str,
    pub bookmark: bool,
}

#[derive(Debug, Clone)]
pub struct DeviceEntry {
    pub name: String,      // partition/label name
    pub device: String,    // /dev/...
    pub mountpoint: Option<PathBuf>,
    pub size: String,      // lsblk size
    pub fstype: String,
    pub removable: bool,
    pub fsver: String,
    pub uuid: String,
    pub model: String,
    pub partlabel: String,
}

#[derive(Debug, Clone)]
pub struct SavedConnection {
    pub name: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
    pub share: String,
    pub start_path: String,
}

#[derive(Debug, Clone)]
pub struct NetworkDialogState {
    pub name: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
    pub share: String,
    pub start_path: String,
    pub saved: Vec<SavedConnection>,
    pub selected_saved: Option<usize>,
}

impl Default for NetworkDialogState {
    fn default() -> Self {
        Self {
            name: String::new(),
            protocol: Protocol::Sftp,
            host: String::new(),
            port: "22".to_string(),
            username: String::new(),
            password: String::new(),
            share: String::new(),
            start_path: "/".to_string(),
            saved: load_saved_connections(),
            selected_saved: None,
        }
    }
}



fn compute_dir_size(path: &Path, active: &Arc<AtomicU64>, scan_id: u64, max_depth: usize, max_entries: usize) -> u64 {
    let mut total = 0u64;
    let mut stack: Vec<(PathBuf, usize)> = vec![(path.to_path_buf(), 0)];
    let mut seen = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if active.load(Ordering::Relaxed) != scan_id { return total; }
        let Ok(rd) = fs::read_dir(&dir) else { continue; };
        for item in rd.flatten() {
            seen += 1;
            if seen > max_entries { return total; }
            if seen % 256 == 0 && active.load(Ordering::Relaxed) != scan_id { return total; }
            let p = item.path();
            let Ok(md) = fs::symlink_metadata(&p) else { continue; };
            let ft = md.file_type();
            if ft.is_file() { total = total.saturating_add(md.len()); }
            else if ft.is_dir() && depth < max_depth { stack.push((p, depth + 1)); }
        }
    }
    total
}
fn parse_lsblk_pairs(line: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break; };
        let key = rest[..eq].trim().to_string();
        rest = &rest[eq+1..];
        if let Some(stripped) = rest.strip_prefix('"') {
            let mut val = String::new();
            let mut chars = stripped.chars();
            let mut consumed = 0usize;
            while let Some(c) = chars.next() {
                consumed += c.len_utf8();
                if c == '"' { break; }
                val.push(c);
            }
            map.insert(key, val);
            rest = stripped[consumed..].trim_start();
        } else {
            let end = rest.find(' ').unwrap_or(rest.len());
            map.insert(key, rest[..end].to_string());
            rest = rest[end..].trim_start();
        }
    }
    map
}
fn config_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".config").join("rusty-files"))
}

fn connections_path() -> Option<PathBuf> {
    Some(config_dir()?.join("connections.tsv"))
}

fn bookmarks_path() -> Option<PathBuf> {
    Some(config_dir()?.join("bookmarks.txt"))
}

fn load_bookmarks() -> Vec<PathBuf> {
    let Some(path) = bookmarks_path() else { return Vec::new(); };
    let Ok(text) = fs::read_to_string(&path) else { return Vec::new(); };
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).filter(|p| p.exists()).collect()
}

fn save_bookmarks(items: &[PathBuf]) {
    let Some(dir) = config_dir() else { return; };
    let _ = fs::create_dir_all(&dir);
    let Some(path) = bookmarks_path() else { return; };
    let text = items.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join("\n");
    let _ = fs::write(path, text);
}

fn settings_path() -> Option<PathBuf> { Some(config_dir()?.join("settings.conf")) }

pub fn load_ui_font_scale() -> f32 {
    let Some(path) = settings_path() else { return 1.0; };
    let Ok(text) = fs::read_to_string(path) else { return 1.0; };
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("ui_font_scale=") {
            if let Ok(n) = v.trim().parse::<f32>() { return n.clamp(0.8, 2.0); }
        }
    }
    1.0
}

pub fn save_ui_font_scale(scale: f32) {
    let Some(dir) = config_dir() else { return; };
    let _ = fs::create_dir_all(&dir);
    let Some(path) = settings_path() else { return; };
    let _ = fs::write(path, format!("ui_font_scale={:.2}\n", scale.clamp(0.8, 2.0)));
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn unesc(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn load_saved_connections() -> Vec<SavedConnection> {
    let Some(path) = connections_path() else {
        return Vec::new();
    };
    let Ok(data) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in data.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<String> = line.split('\t').map(unesc).collect();
        if parts.len() < 8 {
            continue;
        }
        let protocol = match parts[1].as_str() {
            "SFTP" => Protocol::Sftp,
            "FTP" => Protocol::Ftp,
            "SMB" => Protocol::Smb,
            _ => continue,
        };
        out.push(SavedConnection {
            name: parts[0].clone(),
            protocol,
            host: parts[2].clone(),
            port: parts[3].clone(),
            username: parts[4].clone(),
            password: parts[5].clone(),
            share: parts[6].clone(),
            start_path: parts[7].clone(),
        });
    }
    out
}

pub fn save_connections(conns: &[SavedConnection]) -> Result<()> {
    let Some(path) = connections_path() else {
        return Err(RustyError::invalid("cannot determine config path"));
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RustyError::io(parent, e))?;
    }
    let mut data = String::new();
    for c in conns {
        let proto = match c.protocol {
            Protocol::Sftp => "SFTP",
            Protocol::Ftp => "FTP",
            Protocol::Smb => "SMB",
        };
        data.push_str(
            &[
                esc(&c.name),
                esc(proto),
                esc(&c.host),
                esc(&c.port),
                esc(&c.username),
                esc(&c.password),
                esc(&c.share),
                esc(&c.start_path),
            ]
            .join("\t"),
        );
        data.push('\n');
    }
    std::fs::write(&path, data).map_err(|e| RustyError::io(&path, e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub struct FileManager {
    pub current: PathBuf,
    pub local_current: PathBuf,
    pub history: Vec<PathBuf>,
    pub history_index: usize,
    pub entries: Vec<FileEntry>,
    pub selected: Option<PathBuf>,
    pub selected_many: BTreeSet<PathBuf>,
    pub path_input: String,
    pub search: String,
    pub show_hidden: bool,
    pub sort_key: SortKey,
    pub sort_order: SortOrder,
    pub status: String,
    pub error: Option<String>,
    pub dialog: Dialog,
    pub clipboard: Clipboard,
    pub show_details: bool,
    pub details_hash: Option<String>,
    pub details_preview: Option<String>,
    pub preview: PreviewContent,
    pub network: Option<NetworkSession>,
    pub network_dialog: Option<NetworkDialogState>,
    pub rclone_crypt_dialog: Option<RcloneCryptDialog>,
    pub context_menu: Option<PathBuf>,
    pub icon_cache: IconCache,
    pub cached_apps: Option<Vec<AppEntry>>,
    pub view_mode: ViewMode,
    pub icon_scale: f32,
    pub col_widths: Vec<f32>,
    pub bookmarks: Vec<PathBuf>,
    pub ui_font_scale: f32,
    pub folder_size_cache: HashMap<PathBuf, (u64, Instant)>,
    pub meta_rx: Option<Receiver<MetaUpdate>>,
    pub meta_scan_id: u64,
    pub active_scan: Arc<AtomicU64>,
    pub editing_path: bool,
    pub search_pending: String,
    pub search_last_edit: Option<Instant>,
}

#[derive(Debug, Clone)]
pub struct MetaUpdate {
    pub scan_id: u64,
    pub path: PathBuf,
    pub size: u64,
    pub accessed: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub mode: Option<u32>,
    pub folder_size: Option<u64>,
}

impl FileManager {
    pub fn list_devices() -> Vec<DeviceEntry> {
        let out = std::process::Command::new("lsblk")
            .args(["-Pno","NAME,PATH,SIZE,FSTYPE,FSVER,MOUNTPOINT,RM,LABEL,UUID,PARTLABEL,TYPE,TRAN,HOTPLUG,MODEL"])
            .output();
        let Ok(out) = out else { return Vec::new(); };
        let text = String::from_utf8_lossy(&out.stdout);
        let mut devs = Vec::new();
        let hidden = ["SWAP","FE7C-3200","WINRE_DRV","SYSTEM_DRV"];
        for line in text.lines() {
            let m = parse_lsblk_pairs(line);
            let get = |k: &str| m.get(k).cloned().unwrap_or_default();
            let name = get("NAME");
            let path = get("PATH");
            let size = get("SIZE");
            let fstype = get("FSTYPE");
            let fsver = get("FSVER");
            let mount = get("MOUNTPOINT");
            let rm = get("RM");
            let label = get("LABEL");
            let uuid = get("UUID");
            let partlabel = get("PARTLABEL");
            let typ = get("TYPE");
            let tran = get("TRAN");
            let hotplug = get("HOTPLUG");
            let model = get("MODEL");
            if typ != "part" && typ != "disk" && typ != "loop" { continue; }
            if fstype.is_empty() && mount.is_empty() { continue; }
            if typ == "loop" { continue; }
            if name == "nvme0n1p9" || name == "nvme0n1p6" { continue; }
            if hidden.iter().any(|h| h.eq_ignore_ascii_case(&label) || h.eq_ignore_ascii_case(&name)) { continue; }
            if fstype.eq_ignore_ascii_case("swap") { continue; }
            let removable = rm == "1" || hotplug == "1" || tran == "usb" || label.eq_ignore_ascii_case("EE65-D5WB");
            let mountpoint = if mount.is_empty() { None } else { Some(PathBuf::from(&mount)) };
            let display = if !label.is_empty() { label.clone() } else if !partlabel.is_empty() { partlabel.clone() } else if !mount.is_empty() {
                PathBuf::from(&mount).file_name().and_then(|n| n.to_str()).unwrap_or(&name).to_string()
            } else { name.clone() };
            devs.push(DeviceEntry { name: display, device: path, mountpoint, size, fstype, removable, fsver, uuid, model, partlabel });
        }
        devs.sort_by(|a,b| b.removable.cmp(&a.removable).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        devs.dedup_by(|a,b| a.device == b.device);
        devs
    }

    pub fn mount_device(&mut self, dev: &DeviceEntry) {
        let res = std::process::Command::new("udisksctl").args(["mount","-b",&dev.device]).output();
        match res {
            Ok(out) if out.status.success() => {
                let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
                self.status = if msg.is_empty() { format!("Mounted {}", dev.device) } else { msg };
                if let Some(mp) = Self::detect_mountpoint(&dev.device) { self.navigate(mp); }
                else { let _ = self.load(); }
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                // fallback: gio mount
                let res2 = std::process::Command::new("gio").args(["mount","-d",&dev.device]).output();
                match res2 {
                    Ok(o2) if o2.status.success() => { self.status = format!("Mounted {}", dev.device); if let Some(mp)=Self::detect_mountpoint(&dev.device){ self.navigate(mp);} else { let _=self.load(); } }
                    _ => self.set_error(RustyError::invalid(if err.is_empty() { format!("failed to mount {}", dev.device) } else { err })),
                }
            }
            Err(e) => self.set_error(RustyError::io(&dev.device, e)),
        }
    }

    pub fn unmount_device(&mut self, dev: &DeviceEntry) {
        let res = std::process::Command::new("udisksctl").args(["unmount","-b",&dev.device]).output();
        match res {
            Ok(out) if out.status.success() => { self.status = format!("Unmounted {}", dev.device); let _ = self.load(); }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                self.set_error(RustyError::invalid(if err.is_empty(){ format!("failed to unmount {}", dev.device)} else {err}));
            }
            Err(e) => self.set_error(RustyError::io(&dev.device, e)),
        }
    }

    fn detect_mountpoint(device: &str) -> Option<PathBuf> {
        let out = std::process::Command::new("lsblk").args(["-rno","MOUNTPOINT", device]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().next()?.trim();
        if line.is_empty() { None } else { Some(PathBuf::from(line)) }
    }

    pub fn sidebar_places(&self) -> Vec<SidebarPlace> {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let mut places = vec![
            SidebarPlace { name: "My Computer".to_string(), path: PathBuf::from("/"), icon: "computer", bookmark: false },
            SidebarPlace { name: "Home".to_string(), path: home.clone(), icon: "user-home", bookmark: false },
        ];
        for (name, _icon, sub) in [("Documents","folder-documents","Documents"),("Downloads","folder-download","Downloads"),("Pictures","folder-pictures","Pictures"),("Music","folder-music","Music"),("Movies","folder-videos","Videos")] {
            let p = home.join(sub);
            if p.exists() { places.push(SidebarPlace { name: name.to_string(), path: p, icon: "folder", bookmark: false }); }
        }
        places.push(SidebarPlace { name: "Network".to_string(), path: PathBuf::from("/mnt"), icon: "network-server", bookmark: false });
        for b in &self.bookmarks {
            let name = b.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| b.to_string_lossy().into_owned());
            places.push(SidebarPlace { name, path: b.clone(), icon: "folder", bookmark: true });
        }
        places
    }
    pub fn add_bookmark_current(&mut self) {
        if self.is_remote() { self.status = "Cannot bookmark remote location".to_string(); return; }
        let p = self.current.clone();
        if self.bookmarks.iter().any(|b| b == &p) { self.status = "Bookmark already exists".to_string(); return; }
        self.bookmarks.push(p); save_bookmarks(&self.bookmarks); self.status = "Bookmark added".to_string();
    }
    pub fn add_bookmark_path(&mut self, path: PathBuf) {
        if self.bookmarks.iter().any(|b| b == &path) { self.status = "Bookmark already exists".to_string(); return; }
        self.bookmarks.push(path); save_bookmarks(&self.bookmarks);
    }
    pub fn remove_bookmark(&mut self, path: &Path) {
        self.bookmarks.retain(|b| b != path); save_bookmarks(&self.bookmarks); self.status = "Bookmark removed".to_string();
    }

    fn enrich_local_entry_fast(path: &Path, name: String, is_dir: bool, is_symlink: bool) -> FileEntry {
        FileEntry {
            name,
            path: path.to_path_buf(),
            is_dir,
            is_symlink,
            size: 0,
            modified: None,
            accessed: None,
            created: None,
            mode: None,
            starred: false,
            folder_size: None,
            meta_loaded: false,
        }
    }

    pub fn new(start: impl Into<PathBuf>) -> Self {
        let current = start.into();
        let mut app = Self {
            path_input: current.to_string_lossy().into_owned(),
            local_current: current.clone(),
            history: vec![current.clone()],
            history_index: 0,
            current,
            entries: Vec::new(),
            selected: None,
            selected_many: BTreeSet::new(),
            search: String::new(),
            show_hidden: false,
            sort_key: SortKey::Name,
            sort_order: SortOrder::Asc,
            status: "Ready".to_string(),
            error: None,
            dialog: Dialog::None,
            clipboard: Clipboard::Empty,
            show_details: true,
            details_hash: None,
            details_preview: None,
            preview: PreviewContent::None,
            network: None,
            network_dialog: None,
            rclone_crypt_dialog: None,
            context_menu: None,
            icon_cache: IconCache::default(),
            cached_apps: None,
            view_mode: ViewMode::List,
            icon_scale: 1.0,
            col_widths: vec![300.0, 90.0, 110.0, 130.0, 170.0, 170.0, 170.0, 220.0, 60.0],
            bookmarks: load_bookmarks(),
            ui_font_scale: load_ui_font_scale(),
            folder_size_cache: HashMap::new(),
            meta_rx: None,
            meta_scan_id: 0,
            active_scan: Arc::new(AtomicU64::new(0)),
            editing_path: false,
            search_pending: String::new(),
            search_last_edit: None,
        };
        if let Err(e) = app.load() {
            app.set_error(e);
        }
        app
    }

    pub fn is_remote(&self) -> bool {
        self.network.is_some()
    }

    pub fn location_label(&self) -> String {
        if let Some(net) = &self.network {
            format!("{} {}", net.config.display_name(), net.path)
        } else {
            self.current.display().to_string()
        }
    }

    pub fn set_error(&mut self, error: impl std::fmt::Display) {
        self.error = Some(error.to_string());
    }

    pub fn clear_error(&mut self) {
        self.error = None;
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        if !self.selected_many.is_empty() {
            return self.selected_many.iter().cloned().collect();
        }
        self.selected.clone().into_iter().collect()
    }

    pub fn clear_selection(&mut self) {
        self.selected = None; self.selected_many.clear();
        self.selected_many.clear();
        self.refresh_details();
    }

    pub fn select_single(&mut self, path: PathBuf) {
        self.selected = Some(path);
        self.selected_many.clear();
        self.refresh_details();
    }

    pub fn toggle_select(&mut self, path: PathBuf) {
        if self.selected_many.is_empty() {
            if let Some(cur) = self.selected.clone() { self.selected_many.insert(cur); }
        }
        if self.selected_many.contains(&path) { self.selected_many.remove(&path); } else { self.selected_many.insert(path.clone()); }
        self.selected = Some(path);
        self.refresh_details();
    }

    pub fn select_range(&mut self, path: PathBuf) {
        let visible: Vec<PathBuf> = self.visible_entries().into_iter().map(|e| e.path.clone()).collect();
        let Some(end) = visible.iter().position(|p| p == &path) else { self.select_single(path); return; };
        let start = self.selected.as_ref().and_then(|s| visible.iter().position(|p| p == s)).unwrap_or(end);
        let (a,b) = if start <= end { (start,end) } else { (end,start) };
        self.selected_many.clear();
        for p in visible[a..=b].iter().cloned() { self.selected_many.insert(p); }
        self.selected = Some(path);
        self.refresh_details();
    }

    pub fn refresh(&mut self) {
        // invalidate folder size cache for current dir so changes are reflected
        let prefix = self.current.clone();
        self.folder_size_cache.retain(|p,_| !p.starts_with(&prefix));
        if let Err(e) = self.load() { self.set_error(e); }
    }

    pub fn invalidate_dir_cache(&mut self) {
        let prefix = self.current.clone();
        self.folder_size_cache.retain(|p,_| !p.starts_with(&prefix));
    }

    pub fn load(&mut self) -> Result<()> {
        if self.network.is_some() {
            return self.load_remote();
        }
        let mut entries = Vec::new();
        for item in fs::read_dir(&self.current).map_err(|e| RustyError::io(&self.current, e))? {
            let item = item.map_err(|e| RustyError::io(&self.current, e))?;
            let path = item.path();
            let ft = match item.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            let name = item.file_name().to_string_lossy().into_owned();
            entries.push(Self::enrich_local_entry_fast(&path, name, ft.is_dir(), ft.is_symlink()));
        }
        self.entries = entries;
        self.folder_size_cache.retain(|p,_| p.exists());
        self.sort_entries();
        self.refresh_details();
        self.status = format!("{} items in {}", self.entries.len(), self.current.display());
        self.start_metadata_scan();
        Ok(())
    }

    fn start_metadata_scan(&mut self) {
        if self.is_remote() { self.meta_rx = None; return; }
        self.meta_scan_id = self.meta_scan_id.wrapping_add(1);
        let scan_id = self.meta_scan_id;
        self.active_scan.store(scan_id, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel::<MetaUpdate>();
        self.meta_rx = Some(rx);
        let paths: Vec<(PathBuf, bool)> = self.entries.iter().map(|e| (e.path.clone(), e.is_dir)).collect();
        let cache = self.folder_size_cache.clone();
        let active = self.active_scan.clone();
        std::thread::spawn(move || {
            // bounded worker pool
            let workers = 4usize;
            let mut idx = 0usize;
            let mut handles = Vec::new();
            for _ in 0..workers {
                let tx = tx.clone();
                let active = active.clone();
                let cache = cache.clone();
                let mut chunk = Vec::new();
                let mut i = idx;
                while i < paths.len() { chunk.push(paths[i].clone()); i += workers; }
                idx += 1;
                handles.push(std::thread::spawn(move || {
                    for (path, is_dir) in chunk {
                        if active.load(Ordering::SeqCst) != scan_id { return; }
                        let meta = fs::metadata(&path).ok();
                        let (size, accessed, created, mode) = if let Some(m) = &meta {
                            #[cfg(unix)]
                            let mode = { use std::os::unix::fs::PermissionsExt; Some(m.permissions().mode()) };
                            #[cfg(not(unix))]
                            let mode = None::<u32>;
                            (m.len(), m.accessed().ok(), m.created().ok(), mode)
                        } else { (0, None, None, None) };
                        let folder_size = if is_dir {
                            if let Some((cached, at)) = cache.get(&path) {
                                if at.elapsed() < Duration::from_secs(30) { Some(*cached) } else { Some(compute_dir_size(&path, &active, scan_id, 2, 20_000)) }
                            } else { Some(compute_dir_size(&path, &active, scan_id, 2, 20_000)) }
                        } else { None };
                        if active.load(Ordering::SeqCst) != scan_id { return; }
                        let _ = tx.send(MetaUpdate { scan_id, path, size, accessed, created, mode, folder_size });
                    }
                }));
            }
            drop(tx);
            for h in handles { let _ = h.join(); }
        });
    }

    pub fn poll_metadata_updates(&mut self) -> bool {
        let Some(rx) = &self.meta_rx else { return false; };
        let mut changed = false;
        let mut disconnected = false;
        for _ in 0..400 {
            match rx.try_recv() {
                Ok(upd) => {
                    if upd.scan_id != self.meta_scan_id { continue; } // generation guard
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.path == upd.path) {
                        if !entry.is_dir { entry.size = upd.size; }
                        entry.accessed = upd.accessed;
                        entry.created = upd.created;
                        entry.mode = upd.mode;
                        if let Some(fs) = upd.folder_size {
                            entry.folder_size = Some(fs);
                            if entry.is_dir { entry.size = fs; }
                            self.folder_size_cache.insert(entry.path.clone(), (fs, Instant::now()));
                        }
                        entry.meta_loaded = true;
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => { disconnected = true; break; }
            }
        }
        if disconnected { self.meta_rx = None; }
        if changed { self.sort_entries(); }
        changed
    }

    fn load_remote(&mut self) -> Result<()> {
        let Some(net) = &mut self.network else {
            return Ok(());
        };
        let items = net.list()?;
        let mut entries = Vec::new();
        for item in items {
            entries.push(FileEntry {
                name: item.name.clone(),
                path: PathBuf::from(&item.path),
                is_dir: item.is_dir,
                is_symlink: false,
                size: item.size,
                modified: item.modified.map(std::time::Duration::from_secs).map(|d| std::time::UNIX_EPOCH + d),
                accessed: None,
                created: None,
                mode: None,
                starred: false,
                folder_size: None,
                meta_loaded: true,
            });
        }
        self.entries = entries;
        self.path_input = net.path.clone();
        self.sort_entries();
        self.refresh_details();
        let label = self.location_label();
        self.status = format!("{} items in {}", self.entries.len(), label);
        Ok(())
    }

    pub fn sort_entries(&mut self) {
        let key = self.sort_key;
        let order = self.sort_order;
        self.entries.sort_by(|a, b| {
            let ord = match key {
                SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortKey::Size => a.size.cmp(&b.size),
                SortKey::Type => Self::simple_type_label(a).cmp(Self::simple_type_label(b)),
                SortKey::Permissions => a.mode.unwrap_or(0).cmp(&b.mode.unwrap_or(0)),
                SortKey::Modified => a.modified.cmp(&b.modified),
                SortKey::Accessed => a.accessed.cmp(&b.accessed),
                SortKey::Created => a.created.cmp(&b.created),
                SortKey::DetailedType => Self::detailed_type_label(a).to_lowercase().cmp(&Self::detailed_type_label(b).to_lowercase()),
                SortKey::Star => a.starred.cmp(&b.starred),
            };
            let ord = ord.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            match order { SortOrder::Asc => ord, SortOrder::Desc => ord.reverse() }
        });
        self.entries.sort_by_key(|e| !e.is_dir);
    }

    fn simple_type_label(e: &FileEntry) -> &'static str {
        if e.is_symlink { "link" } else if e.is_dir { "folder" } else { "file" }
    }

    fn detailed_type_label(e: &FileEntry) -> String {
        if e.is_symlink { return "Symbolic link".to_string(); }
        if e.is_dir { return "Folder".to_string(); }
        let ext = e.path.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
        if ext.is_empty() { "File".to_string() } else { ext }
    }

    pub fn toggle_sort(&mut self, key: SortKey) {
        if self.sort_key == key {
            self.sort_order = match self.sort_order { SortOrder::Asc => SortOrder::Desc, SortOrder::Desc => SortOrder::Asc };
        } else {
            self.sort_key = key;
            self.sort_order = SortOrder::Asc;
        }
        self.sort_entries();
    }

    pub fn visible_entries(&self) -> Vec<&FileEntry> {
        let needle = self.search.trim().to_lowercase();
        self.entries
            .iter()
            .filter(|e| {
                (self.show_hidden || !e.name.starts_with('.'))
                    && (needle.is_empty() || e.name.to_lowercase().contains(&needle))
            })
            .collect()
    }

    pub fn navigate(&mut self, path: impl Into<PathBuf>) {
        let target = path.into();
        if self.is_remote() {
            let mut remote = target.to_string_lossy().replace('\\', "/");
            if remote.is_empty() { remote = "/".to_string(); }
            if !remote.starts_with('/') { remote = format!("/{}", remote); }
            if let Some(net) = &mut self.network {
                net.navigate(remote);
            }
            self.selected = None; self.selected_many.clear();
            self.details_hash = None;
            self.details_preview = None;
            if let Err(e) = self.load() {
                self.set_error(e);
            }
            return;
        }
        if target == self.current {
            return;
        }
        self.history.truncate(self.history_index + 1);
        self.history.push(target.clone());
        self.history_index = self.history.len() - 1;
        self.current = target;
        self.path_input = self.current.to_string_lossy().into_owned();
        self.selected = None; self.selected_many.clear();
        self.details_hash = None;
        self.details_preview = None;
        if let Err(e) = self.load() {
            self.set_error(e);
        }
    }

    pub fn go_up(&mut self) {
        if self.is_remote() {
            if let Some(net) = &mut self.network {
                net.go_up();
            }
            self.selected = None; self.selected_many.clear();
            if let Err(e) = self.load() {
                self.set_error(e);
            }
            return;
        }
        if let Some(parent) = self.current.parent() {
            self.navigate(parent.to_path_buf());
        }
    }

    pub fn go_back(&mut self) {
        if self.is_remote() {
            if let Some(net) = &mut self.network {
                net.go_back();
            }
            self.selected = None; self.selected_many.clear();
            if let Err(e) = self.load() {
                self.set_error(e);
            }
            return;
        }
        if self.history_index > 0 {
            self.history_index -= 1;
            self.current = self.history[self.history_index].clone();
            self.path_input = self.current.to_string_lossy().into_owned();
            self.selected = None; self.selected_many.clear();
            if let Err(e) = self.load() {
                self.set_error(e);
            }
        }
    }

    pub fn go_forward(&mut self) {
        if self.is_remote() {
            if let Some(net) = &mut self.network {
                net.go_forward();
            }
            self.selected = None; self.selected_many.clear();
            if let Err(e) = self.load() {
                self.set_error(e);
            }
            return;
        }
        if self.history_index + 1 < self.history.len() {
            self.history_index += 1;
            self.current = self.history[self.history_index].clone();
            self.path_input = self.current.to_string_lossy().into_owned();
            self.selected = None; self.selected_many.clear();
            if let Err(e) = self.load() {
                self.set_error(e);
            }
        }
    }

    pub fn select_history(&mut self, index: usize) {
        if self.is_remote() {
            if let Some(net) = &mut self.network {
                if index < net.history.len() {
                    net.history_index = index;
                    net.path = net.history[index].clone();
                }
            }
            self.selected = None; self.selected_many.clear();
            if let Err(e) = self.load() {
                self.set_error(e);
            }
            return;
        }
        if index >= self.history.len() {
            return;
        }
        self.history_index = index;
        self.current = self.history[index].clone();
        self.path_input = self.current.to_string_lossy().into_owned();
        self.selected = None; self.selected_many.clear();
        if let Err(e) = self.load() {
            self.set_error(e);
        }
    }

    pub fn navigate_from_input(&mut self) {
        let raw = self.path_input.trim();
        if raw.is_empty() {
            return;
        }
        if self.is_remote() {
            let path = if raw.starts_with('/') {
                raw.to_string()
            } else {
                let base = self
                    .network
                    .as_ref()
                    .map(|n| n.path.as_str())
                    .unwrap_or("/");
                format!("{}/{}", base.trim_end_matches('/'), raw)
            };
            self.navigate(PathBuf::from(path));
            return;
        }
        let path = PathBuf::from(raw);
        let path = if path.is_absolute() {
            path
        } else {
            self.current.join(path)
        };
        self.navigate(path);
    }

    pub fn select_relative(&mut self, delta: isize) {
        let visible = self.visible_entries();
        if visible.is_empty() {
            return;
        }
        let current_index = self
            .selected
            .as_ref()
            .and_then(|sel| visible.iter().position(|e| &e.path == sel))
            .map(|i| i as isize);
        let next = match current_index {
            Some(i) => (i + delta).clamp(0, visible.len() as isize - 1) as usize,
            None if delta > 0 => 0,
            None => visible.len() - 1,
        };
        self.selected = Some(visible[next].path.clone());
        self.refresh_details();
    }

    pub fn refresh_details(&mut self) {
        self.details_hash = None;
        self.details_preview = None;
        self.preview = PreviewContent::None;
        let Some(path) = self.selected.clone() else { return; };
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let is_image = matches!(ext.as_str(), "png"|"jpg"|"jpeg"|"gif"|"bmp"|"webp"|"ico"|"tif"|"tiff"|"svg");
        let is_psd = ext == "psd";
        let is_audio = matches!(ext.as_str(), "mp3"|"flac"|"wav"|"ogg"|"aac"|"m4a"|"opus"|"wma");
        let is_video = matches!(ext.as_str(), "mp4"|"mkv"|"avi"|"mov"|"webm"|"m4v"|"wmv"|"flv");
        let is_pdf = ext == "pdf";
        let is_html = matches!(ext.as_str(), "html"|"htm");

        if self.is_remote() {
            let remote = path.to_string_lossy().to_string();
            let is_dir = self.entries.iter().any(|e| e.path == path && e.is_dir);
            if is_dir { return; }
            let size = self.entries.iter().find(|e| e.path == path).map(|e| e.size).unwrap_or(0);
            if is_image || is_audio || is_video || is_pdf || is_html || is_psd {
                let limit = if is_video { 40 * 1024 * 1024 } else { 20 * 1024 * 1024 };
                if size > limit { self.preview = PreviewContent::TooLarge; self.details_preview = Some("<file too large for preview>".to_string()); return; }
                let Some(net) = &mut self.network else { return; };
                if let Ok(data) = net.read(&remote) {
                    let tmp = std::env::temp_dir().join("rusty-files-preview");
                    let _ = fs::create_dir_all(&tmp);
                    let local = tmp.join(&name);
                    if std::fs::write(&local, &data).is_ok() {
                        if is_image { self.preview = PreviewContent::Image { path: local }; }
                        else if is_audio || is_video { self.preview = PreviewContent::Media { kind: if is_audio { "Audio".to_string() } else { "Video".to_string() }, path: local, name }; }
                        else if is_pdf { 
                            if let Some(png) = Self::render_pdf_preview(&local) { self.preview = PreviewContent::Image { path: png }; }
                            else { self.preview = PreviewContent::Document { kind: "PDF".to_string(), path: local, name }; }
                        }
                        else if is_psd {
                            if let Some(png) = Self::render_psd_preview(&local) { self.preview = PreviewContent::Image { path: png }; }
                            else { self.preview = PreviewContent::Document { kind: "PSD".to_string(), path: local, name }; }
                        }
                        else { self.preview = PreviewContent::Document { kind: "HTML".to_string(), path: local, name }; }
                    }
                }
                return;
            }
            if size > PREVIEW_LIMIT as u64 { self.preview = PreviewContent::TooLarge; self.details_preview = Some("<file too large for preview>".to_string()); return; }
            let Some(net) = &mut self.network else { return; };
            if let Ok(data) = net.read(&remote) {
                if data.len() <= PREVIEW_LIMIT {
                    match String::from_utf8(data) {
                        Ok(text) => { self.details_preview = Some(text.clone()); self.preview = PreviewContent::Text(text); }
                        Err(_) => { self.details_preview = Some("<binary file>".to_string()); self.preview = PreviewContent::Binary; }
                    }
                }
            }
            return;
        }

        let meta = match fs::symlink_metadata(&path) { Ok(m) => m, Err(_) => return };
        if meta.is_dir() { return; }
        if is_image { self.preview = PreviewContent::Image { path: path.clone() }; return; }
        if is_audio { self.preview = PreviewContent::Media { kind: "Audio".to_string(), path: path.clone(), name: name.clone() }; return; }
        if is_video { self.preview = PreviewContent::Media { kind: "Video".to_string(), path: path.clone(), name: name.clone() }; return; }
        if is_pdf {
            if let Some(png) = Self::render_pdf_preview(&path) { self.preview = PreviewContent::Image { path: png }; }
            else { self.preview = PreviewContent::Document { kind: "PDF".to_string(), path: path.clone(), name: name.clone() }; }
            return;
        }
        if is_psd {
            if let Some(png) = Self::render_psd_preview(&path) { self.preview = PreviewContent::Image { path: png }; }
            else { self.preview = PreviewContent::Document { kind: "PSD".to_string(), path: path.clone(), name: name.clone() }; }
            return;
        }
        if is_html {
            self.preview = PreviewContent::Document { kind: "HTML".to_string(), path: path.clone(), name: name.clone() };
            if let Ok(text) = fs::read_to_string(&path) { self.details_preview = Some(text.chars().take(12000).collect()); }
            return;
        }
        if meta.len() > PREVIEW_LIMIT as u64 { self.preview = PreviewContent::TooLarge; self.details_preview = Some("<file too large for preview>".to_string()); return; }
        if let Ok(mut file) = File::open(&path) {
            let mut buf = Vec::new();
            if file.read_to_end(&mut buf).is_ok() {
                match String::from_utf8(buf) {
                    Ok(text) => { self.details_preview = Some(text.clone()); self.preview = PreviewContent::Text(text); }
                    Err(_) => { self.details_preview = Some("<binary file>".to_string()); self.preview = PreviewContent::Binary; }
                }
            }
        }
    }

    fn render_pdf_preview(path: &Path) -> Option<PathBuf> {
        let tmp = std::env::temp_dir().join("rusty-files-preview");
        let _ = fs::create_dir_all(&tmp);
        let base = tmp.join(format!("pdf-{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("preview").replace(['/', '\\', ' '], "_")));
        let out = base.with_extension("png");
        if out.exists() { return Some(out); }
        // try pdftoppm
        let status = std::process::Command::new("pdftoppm")
            .args(["-png", "-singlefile", "-f", "1", "-l", "1"]).arg(path).arg(&base)
            .status().ok()?;
        if status.success() && out.exists() { return Some(out); }
        // try magick/convert
        let out2 = tmp.join(format!("pdf2-{}.png", std::process::id()));
        for cmd in ["magick", "convert"] {
            let ok = std::process::Command::new(cmd).args(["-density", "120"]).arg(format!("{}[0]", path.display())).args(["-quality", "90"]).arg(&out2).status().ok().map(|s| s.success()).unwrap_or(false);
            if ok && out2.exists() { return Some(out2); }
        }
        None
    }

    fn render_psd_preview(path: &Path) -> Option<PathBuf> {
        let tmp = std::env::temp_dir().join("rusty-files-preview");
        let _ = fs::create_dir_all(&tmp);
        let out = tmp.join(format!("psd-{}.png", path.file_name().and_then(|n| n.to_str()).unwrap_or("preview").replace(['/', '\\', ' '], "_")));
        if out.exists() { return Some(out); }
        for cmd in ["magick", "convert"] {
            let ok = std::process::Command::new(cmd).arg(format!("{}[0]", path.display())).arg(&out).status().ok().map(|s| s.success()).unwrap_or(false);
            if ok && out.exists() { return Some(out); }
        }
        None
    }

    pub fn hash_selected(&mut self) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        if self.is_remote() {
            let remote = path.to_string_lossy().to_string();
            let is_dir = self.entries.iter().any(|e| e.path == path && e.is_dir);
            if is_dir {
                self.set_error(RustyError::invalid("cannot hash a directory"));
                return;
            }
            let Some(net) = &mut self.network else {
                return;
            };
            match net.read(&remote) {
                Ok(data) => {
                    self.details_hash = Some(crate::hash::sha256_hex(&data));
                    self.status = "SHA-256 computed".to_string();
                }
                Err(e) => self.set_error(e),
            }
            return;
        }
        match hash_file(&path) {
            Ok(digest) => {
                self.details_hash = Some(digest);
                self.status = "SHA-256 computed".to_string();
            }
            Err(e) => self.set_error(e),
        }
    }

    pub fn open_selected(&mut self) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        if path.is_dir() {
            self.navigate(path);
            return;
        }
        if self.is_remote() {
            let remote = path.to_string_lossy().to_string();
            if self.entries.iter().any(|e| e.path == path && e.is_dir) {
                self.navigate(path);
                return;
            }
            let name = remote.rsplit('/').next().unwrap_or("file");
            let tmp = std::env::temp_dir().join("rusty-files-preview");
            let _ = std::fs::create_dir_all(&tmp);
            let local = tmp.join(name);
            let Some(net) = &mut self.network else {
                return;
            };
            match net.read(&remote) {
                Ok(data) => {
                    if let Err(e) =
                        std::fs::write(&local, data).map_err(|e| RustyError::io(&local, e))
                    {
                        self.set_error(e);
                        return;
                    }
                    match open_external(&local) {
                        Ok(()) => self.status = format!("Opened remote {}", remote),
                        Err(e) => self.set_error(e),
                    }
                }
                Err(_) => {
                    self.navigate(path);
                }
            }
            return;
        }
        match open_external(&path) {
            Ok(()) => self.status = format!("Opened {}", path.display()),
            Err(e) => self.set_error(e),
        }
    }

    pub fn request_delete_selected(&mut self) {
        let paths: Vec<PathBuf> = self.selected_paths().into_iter().filter(|p| !is_unsafe_root(p)).collect();
        if paths.is_empty() { return; }
        self.dialog = Dialog::ConfirmDelete { paths };
    }

    pub fn preload_open_with(&mut self) {
        if self.cached_apps.is_none() {
            if let Some(apps) = apps::try_load_apps() { self.cached_apps = Some(apps); }
            else { apps::preload_apps_async(); }
        }
    }

    pub fn start_open_with(&mut self) {
        let Some(path) = self.selected.clone() else { return; };
        if self.is_remote() {
            self.dialog = Dialog::Input { title: "Open With".to_string(), label: "Command (file appended)".to_string(), value: "xdg-open".to_string(), action: InputAction::NewFolder };
            return;
        }
        if self.cached_apps.is_none() {
            if let Some(apps) = apps::try_load_apps() { self.cached_apps = Some(apps); }
            else { apps::preload_apps_async(); self.status = "Loading applications… open Open With again in a moment".to_string(); return; }
        }
        let apps = self.cached_apps.clone().unwrap_or_default();
        let mime = apps::mime_type_for(&path);
        let recommended = mime.as_deref().map(|m| apps::recommended_for_mime(&apps, m)).unwrap_or_default();
        let selected = recommended.first().copied().or(if apps.is_empty() { None } else { Some(0) });
        self.dialog = Dialog::OpenWith { path, mime, apps, recommended, filter: String::new(), selected };
    }

    pub fn open_with_app(&mut self, app_index: usize) {
        let (path, app) = match &self.dialog {
            Dialog::OpenWith { path, apps, .. } => (path.clone(), apps.get(app_index).cloned()),
            _ => return,
        };
        let Some(app) = app else { return; };
        match apps::launch_app(&app, &path) {
            Ok(()) => self.status = format!("Opened with {}", app.name),
            Err(e) => self.set_error(RustyError::io(&path, e)),
        }
        self.dialog = Dialog::None;
    }

    pub fn show_properties(&mut self) {
        let Some(path) = self.selected.clone() else { return; };
        self.dialog = Dialog::Properties { path };
    }

    pub fn open_rclone_crypt_dialog(&mut self) {
        let mut d = RcloneCryptDialog::default();
        if let Some(sel) = self.selected.clone() {
            d.output = self.current.join(sel.file_name().unwrap_or_default()).to_string_lossy().into_owned();
            if d.output.ends_with(".b64") { d.output.truncate(d.output.len()-4); }
            d.remote_path = sel.to_string_lossy().into_owned();
        } else {
            d.output = self.current.to_string_lossy().into_owned();
        }
        self.rclone_crypt_dialog = Some(d);
    }

    pub fn send_to_bluetooth(&mut self) {
        if self.is_remote() { self.set_error(RustyError::invalid("Send to Bluetooth is only supported for local files")); return; }
        let paths = self.selected_paths();
        if paths.is_empty() { self.status = "No file selected".to_string(); return; }
        let cmds = ["bluetooth-sendto", "bluedevil-sendfile"];
        for cmd in cmds {
            let mut c = std::process::Command::new(cmd);
            for p in &paths { c.arg(p); }
            match c.spawn() {
                Ok(_) => { self.status = format!("Sending {} item(s) via {}", paths.len(), cmd); return; }
                Err(_) => continue,
            }
        }
        self.set_error(RustyError::invalid("Bluetooth send tool not found (install gnome-bluetooth/bluedevil)"));
    }

    pub fn select_all(&mut self) {
        let visible: Vec<PathBuf> = self.visible_entries().into_iter().map(|e| e.path.clone()).collect();
        self.selected_many.clear();
        for p in &visible { self.selected_many.insert(p.clone()); }
        self.selected = visible.last().cloned();
        self.refresh_details();
        self.status = format!("Selected {} item(s)", visible.len());
    }

    pub fn open_terminal_here(&mut self) {
        let dir = if self.is_remote() { self.local_current.clone() } else if self.current.is_dir() { self.current.clone() } else { self.current.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from(".")) };
        let res = std::process::Command::new("x-terminal-emulator").current_dir(&dir).spawn()
            .or_else(|_| std::process::Command::new("gnome-terminal").arg("--working-directory").arg(&dir).spawn())
            .or_else(|_| std::process::Command::new("kgx").arg("--working-directory").arg(&dir).spawn())
            .or_else(|_| std::process::Command::new("xfce4-terminal").arg("--working-directory").arg(&dir).spawn());
        match res { Ok(_) => self.status = format!("Terminal opened in {}", dir.display()), Err(e) => self.set_error(RustyError::io(&dir, e)) }
    }

    pub fn open_westerm(&mut self) {
        let dir = if self.is_remote() { self.local_current.clone() } else { self.current.clone() };
        let res = std::process::Command::new("westerm").current_dir(&dir).spawn()
            .or_else(|_| std::process::Command::new("wezterm").arg("start").arg("--cwd").arg(&dir).spawn());
        match res { Ok(_) => self.status = format!("Westerm opened in {}", dir.display()), Err(e) => self.set_error(RustyError::io(&dir, e)) }
    }

    pub fn open_as_admin(&mut self) {
        let Some(path) = self.selected.clone().or_else(|| Some(self.current.clone())) else { return; };
        let p = path.to_string_lossy().to_string();
        let res = std::process::Command::new("pkexec").arg("xdg-open").arg(&p).spawn()
            .or_else(|_| std::process::Command::new("sudo").arg("-A").arg("xdg-open").arg(&p).spawn());
        match res { Ok(_) => self.status = "Opened as administrator".to_string(), Err(e) => self.set_error(RustyError::io(&path, e)) }
    }

    pub fn compress_selected(&mut self) {
        let Some(path) = self.selected.clone() else { return; };
        if self.is_remote() { self.set_error(RustyError::invalid("compress not available for remote items yet")); return; }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".to_string());
        let out = path.with_file_name(format!("{}.zip", name));
        let res = std::process::Command::new("zip").arg("-r").arg(&out).arg(&name).current_dir(path.parent().unwrap_or(Path::new("."))).status();
        match res {
            Ok(s) if s.success() => { self.status = format!("Created {}", out.display()); let _ = self.load(); }
            Ok(s) => self.set_error(RustyError::invalid(format!("zip failed with status {}", s))),
            Err(e) => self.set_error(RustyError::io(&out, e)),
        }
    }

    pub fn start_move_to(&mut self) {
        self.dialog = Dialog::PickFolder { title: "Move To".to_string(), value: self.local_current.to_string_lossy().into_owned(), move_mode: true };
    }
    pub fn start_copy_to(&mut self) {
        self.dialog = Dialog::PickFolder { title: "Copy To".to_string(), value: self.local_current.to_string_lossy().into_owned(), move_mode: false };
    }

    pub fn submit_pick_folder(&mut self, dest: String, move_mode: bool) {
        let Some(src) = self.selected.clone() else { self.dialog = Dialog::None; return; };
        let dest = PathBuf::from(dest.trim());
        let result = if move_mode { crate::move_path(&src, &dest, false) } else { crate::copy_path(&src, &dest, true, false) };
        self.dialog = Dialog::None;
        match result { Ok(()) => { self.status = "Done".to_string(); let _ = self.load(); } Err(e) => self.set_error(e) }
    }

    pub fn confirm_delete(&mut self, recursive: bool) {
        let Dialog::ConfirmDelete { paths } = self.dialog.clone() else {
            return;
        };
        let mut failed = None;
        if self.is_remote() {
            for path in &paths {
                let remote = path.to_string_lossy().to_string();
                let is_dir = self.entries.iter().any(|e| e.path == *path && e.is_dir);
                let result = if is_dir {
                    self.network.as_mut().unwrap().remove_dir_recursive(&remote)
                } else {
                    self.network.as_mut().unwrap().remove_file(&remote)
                };
                if let Err(e) = result {
                    failed = Some(e);
                    break;
                }
            }
        } else {
            for path in &paths {
                if let Err(e) = remove_path(path, recursive, false) {
                    failed = Some(e);
                    break;
                }
            }
        }
        self.dialog = Dialog::None;
        match failed {
            None => {
                self.folder_size_cache.retain(|p,_| p != &self.current && !p.starts_with(&self.current));
                self.status = format!("Deleted {} item(s)", paths.len());
                self.selected = None; self.selected_many.clear();
                if let Err(e) = self.load() {
                    self.set_error(e);
                }
            }
            Some(e) => self.set_error(e),
        }
    }

    pub fn start_rename(&mut self) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.dialog = Dialog::Input {
            title: "Rename".to_string(),
            label: "New name".to_string(),
            value: name,
            action: InputAction::Rename(path),
        };
    }

    pub fn start_multi_rename(&mut self) {
        if self.is_remote() { self.set_error(RustyError::invalid("multi rename is only supported for local folders")); return; }
        let n = self.selected_paths().into_iter().filter(|p| p.exists()).count();
        if n < 2 { self.set_error(RustyError::invalid("select 2+ files for multi rename")); return; }
        self.dialog = Dialog::Input {
            title: "Multi Rename".to_string(),
            label: "Pattern: {n}=number {name}=name {ext}=ext".to_string(),
            value: "{name}_{n}".to_string(),
            action: InputAction::MultiRename,
        };
    }

    pub fn start_encrypt(&mut self, decrypt: bool) {
        if self.is_remote() { self.set_error(RustyError::invalid("encrypt/decrypt is only supported for local files")); return; }
        let Some(path) = self.selected.clone() else { self.status = "No file selected".to_string(); return; };
        if path.is_dir() { self.set_error(RustyError::invalid("select a file to encrypt/decrypt")); return; }
        let base = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
        let value = if decrypt { base.trim_end_matches(".b64").to_string() } else { format!("{}.b64", base) };
        self.dialog = Dialog::Input {
            title: if decrypt { "Decode File (Base64)".to_string() } else { "Encode File (Base64)".to_string() },
            label: "Output file name".to_string(),
            value,
            action: InputAction::EncryptFile { decrypt },
        };
    }

    pub fn start_new_folder(&mut self) {
        self.dialog = Dialog::Input {
            title: "New Folder".to_string(),
            label: "Folder name".to_string(),
            value: String::new(),
            action: InputAction::NewFolder,
        };
    }

    pub fn start_new_file(&mut self) {
        self.dialog = Dialog::Input {
            title: "New File".to_string(),
            label: "File name".to_string(),
            value: String::new(),
            action: InputAction::NewFile,
        };
    }

    pub fn create_document(&mut self, template: &str) {
        if self.is_remote() { self.set_error(RustyError::invalid("create document is only supported for local folders")); return; }
        let (name, content): (&str, &[u8]) = match template {
            "empty" => ("Empty File", b""),
            "calc" => ("New Spreadsheet.ods", include_bytes!("../../assets/templates/new.ods")),
            "draw" => ("New Drawing.odg", include_bytes!("../../assets/templates/new.odg")),
            "impress" => ("New Presentation.odp", include_bytes!("../../assets/templates/new.odp")),
            "writer" => ("New Document.odt", include_bytes!("../../assets/templates/new.odt")),
            "xlsx" => ("New Spreadsheet.xlsx", include_bytes!("../../assets/templates/new.xlsx")),
            "pptx" => ("New Presentation.pptx", include_bytes!("../../assets/templates/new.pptx")),
            "docx" => ("New Document.docx", include_bytes!("../../assets/templates/new.docx")),
            "txt" => ("New Text.txt", b""),
            _ => return,
        };
        let mut path = self.current.join(name);
        if path.exists() {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("New File").to_string();
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_string();
            for i in 2..1000 {
                let cand = if ext.is_empty() { self.current.join(format!("{} {}", stem, i)) } else { self.current.join(format!("{} {}.{}", stem, i, ext)) };
                if !cand.exists() { path = cand; break; }
            }
        }
        match fs::write(&path, content).map_err(|e| RustyError::io(&path, e)) {
            Ok(()) => {
                self.invalidate_dir_cache();
                self.status = format!("Created {}", path.file_name().and_then(|n| n.to_str()).unwrap_or("document"));
                let _ = self.load();
            }
            Err(e) => self.set_error(e),
        }
    }

    pub fn create_rclone_crypt_remote(&mut self, mut d: RcloneCryptDialog) {
        let pass = d.password.trim().to_string();
        let salt = d.salt.trim().to_string();
        let name = d.remote_name.trim().to_string();
        let path = d.remote_path.trim().to_string();
        if pass.len() < 6 { d.status = "Password minimal 6 karakter.".to_string(); self.rclone_crypt_dialog = Some(d); return; }
        if salt.is_empty() { d.status = "Salt wajib diisi.".to_string(); self.rclone_crypt_dialog = Some(d); return; }
        if salt == pass { d.status = "Salt wajib berbeda dari password.".to_string(); self.rclone_crypt_dialog = Some(d); return; }
        if name.is_empty() || path.is_empty() { d.status = "Nama remote dan path tujuan wajib diisi.".to_string(); self.rclone_crypt_dialog = Some(d); return; }

        let obscure = |secret: &str| -> std::result::Result<String, RustyError> {
            let out = std::process::Command::new("rclone").args(["obscure", secret]).output()
                .map_err(|e| RustyError::io(PathBuf::from("rclone"), e))?;
            if !out.status.success() {
                return Err(RustyError::invalid(String::from_utf8_lossy(&out.stderr).trim().to_string()));
            }
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        };
        let pass_ob = match obscure(&pass) { Ok(v)=>v, Err(e)=>{ d.status = e.to_string(); self.rclone_crypt_dialog = Some(d); return; } };
        let salt_ob = match obscure(&salt) { Ok(v)=>v, Err(e)=>{ d.status = e.to_string(); self.rclone_crypt_dialog = Some(d); return; } };

        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        let conf_dir = home.join(".config").join("rclone");
        let conf_path = conf_dir.join("rclone.conf");
        if let Err(e) = fs::create_dir_all(&conf_dir).map_err(|e| RustyError::io(&conf_dir, e)) { d.status = e.to_string(); self.rclone_crypt_dialog = Some(d); return; }
        let mut conf = fs::read_to_string(&conf_path).unwrap_or_default();
        let header = format!("[{}]", name);
        if conf.lines().any(|l| l.trim() == header) {
            d.status = format!("Remote '{}' sudah ada di rclone.conf.", name);
            self.rclone_crypt_dialog = Some(d);
            return;
        }
        let mut block = String::new();
        if !conf.is_empty() && !conf.ends_with('\n') { block.push('\n'); }
        block.push_str(&format!("\n[{}]\n", name));
        block.push_str("type = crypt\n");
        block.push_str(&format!("remote = {}\n", path));
        block.push_str(&format!("password = {}\n", pass_ob));
        block.push_str(&format!("password2 = {}\n", salt_ob));
        conf.push_str(&block);
        match fs::write(&conf_path, conf).map_err(|e| RustyError::io(&conf_path, e)) {
            Ok(()) => { self.status = format!("Remote '{}' dibuat di {}", name, conf_path.display()); self.rclone_crypt_dialog = None; }
            Err(e) => { d.status = e.to_string(); self.rclone_crypt_dialog = Some(d); }
        }
    }

    pub fn run_rclone_crypt_transfer(&mut self, mut d: RcloneCryptDialog, encrypt: bool) {
        let name = d.remote_name.trim().to_string();
        let src = d.remote_path.trim().to_string();
        let out = d.output.trim().to_string();
        if name.is_empty() || src.is_empty() || out.is_empty() {
            d.status = "Nama remote, sumber, dan tujuan wajib diisi.".to_string(); self.rclone_crypt_dialog = Some(d); return;
        }
        // encrypt: copy local/plain -> crypt remote (encrypted at backend)
        // decrypt: copy crypt remote -> local/plain
        let (from, to) = if encrypt {
            (src.clone(), format!("{}:{}", name, out.trim_start_matches('/')))
        } else {
            (format!("{}:{}", name, src.trim_start_matches('/')), out.clone())
        };
        let prog = "rclone".to_string();
        let args = vec!["copy".to_string(), from.clone(), to.clone(), "-P".to_string()];
        match std::process::Command::new(&prog).args(&args).spawn() {
            Ok(_) => {
                self.status = if encrypt { format!("Encrypt/copy started: {} -> {}", from, to) } else { format!("Decrypt/copy started: {} -> {}", from, to) };
                self.rclone_crypt_dialog = None;
            }
            Err(e) => { d.status = format!("gagal menjalankan rclone: {}", e); self.rclone_crypt_dialog = Some(d); }
        }
    }

    pub fn submit_input(&mut self, value: String) {
        if matches!(&self.dialog, Dialog::Input { title, .. } if title == "Open With") {
            let Some(path) = self.selected.clone() else { self.dialog = Dialog::None; return; };
            let cmd = value.trim().to_string();
            if cmd.is_empty() { self.dialog = Dialog::None; return; }
            let mut parts = cmd.split_whitespace();
            let prog = parts.next().unwrap_or("");
            let args: Vec<String> = parts.map(|s| s.to_string()).collect();
            let mut command = std::process::Command::new(prog);
            for a in args { command.arg(a); }
            command.arg(&path);
            match command.spawn() { Ok(_) => self.status = format!("Opened with {}", prog), Err(e) => self.set_error(RustyError::io(&path, e)) }
            self.dialog = Dialog::None;
            return;
        }
        let action = match &self.dialog {
            Dialog::Input { action, .. } => action.clone(),
            _ => return,
        };
        let name = value.trim();
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name == "."
            || name == ".."
        {
            self.set_error(RustyError::invalid("invalid name"));
            return;
        }
        let result: std::result::Result<(), RustyError> = match action {
            InputAction::NewFolder => fs::create_dir(self.current.join(name))
                .map_err(|e| RustyError::io(self.current.join(name), e)),
            InputAction::NewFile => fs::File::create(self.current.join(name))
                .map(|_| ())
                .map_err(|e| RustyError::io(self.current.join(name), e)),
            InputAction::Rename(path) => {
                let dest = path.with_file_name(name);
                if dest.exists() {
                    Err(RustyError::AlreadyExists(dest))
                } else {
                    fs::rename(&path, &dest).map_err(|e| RustyError::io(&path, e))
                }
            }
            InputAction::MultiRename => {
                let mut paths = self.selected_paths();
                paths.sort();
                let mut n: usize = 1;
                for p in paths {
                    if !p.exists() { continue; }
                    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
                    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
                    let mut new_name = value.trim().replace("{n}", &n.to_string()).replace("{name}", stem).replace("{ext}", ext);
                    if !ext.is_empty() && !value.contains('.') && !value.contains("{ext}") && !new_name.ends_with(&format!(".{}", ext)) {
                        new_name = format!("{}.{}", new_name, ext);
                    }
                    let dest = p.with_file_name(&new_name);
                    if dest != p {
                        if dest.exists() { return self.set_error(RustyError::AlreadyExists(dest)); }
                        if let Err(e) = fs::rename(&p, &dest).map_err(|e| RustyError::io(&p, e)) { return self.set_error(e); }
                    }
                    n += 1;
                }
                Ok(())
            }
            InputAction::EncryptFile { decrypt } => {
                let Some(src) = self.selected.clone() else { self.set_error(RustyError::invalid("no file selected")); return; };
                let bytes = match fs::read(&src).map_err(|e| RustyError::io(&src, e)) { Ok(b)=>b, Err(e)=>{ self.set_error(e); return; } };
                let out: Vec<u8> = if decrypt {
                    match b64_decode(&bytes) { Some(v)=>v, None=>{ self.set_error(RustyError::invalid("invalid base64 content")); return; } }
                } else {
                    b64_encode(&bytes).into_bytes()
                };
                let target = self.current.join(name);
                if target.exists() { return self.set_error(RustyError::AlreadyExists(target)); }
                fs::write(&target, out).map_err(|e| RustyError::io(&target, e))
            }
        };
        self.dialog = Dialog::None;
        match result {
            Ok(()) => {
                self.invalidate_dir_cache();
                self.status = "Done".to_string();
                if let Err(e) = self.load() {
                    self.set_error(e);
                }
            }
            Err(e) => self.set_error(e),
        }
    }

    pub fn copy_selected(&mut self) {
        let paths = self.selected_paths();
        if !paths.is_empty() { self.clipboard = Clipboard::Copy(paths.clone()); self.status = format!("Copied {} item(s)", paths.len()); }
    }

    pub fn cut_selected(&mut self) {
        let paths = self.selected_paths();
        if !paths.is_empty() { self.clipboard = Clipboard::Cut(paths.clone()); self.status = format!("Cut {} item(s)", paths.len()); }
    }

    pub fn paste(&mut self) {
        let items = match self.clipboard.clone() {
            Clipboard::Copy(items) => items,
            Clipboard::Cut(items) => items,
            Clipboard::Empty => return,
        };
        let is_cut = matches!(self.clipboard, Clipboard::Cut(_));
        if self.is_remote() {
            let base = self
                .network
                .as_ref()
                .map(|n| n.path.clone())
                .unwrap_or_else(|| "/".to_string());
            for item in &items {
                let name = item
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "item".to_string());
                let dest = crate::net::join_remote(&base, &name);
                let src = item.to_string_lossy().replace('\\', "/");
                let result = if is_cut {
                    self.network.as_mut().unwrap().rename(&src, &dest)
                } else {
                    let data = match self.network.as_mut().unwrap().read(&src) {
                        Ok(d) => d,
                        Err(e) => {
                            self.set_error(e);
                            return;
                        }
                    };
                    self.network.as_mut().unwrap().write(&dest, &data)
                };
                if let Err(e) = result {
                    self.set_error(e);
                    return;
                }
            }
        } else {
            for item in &items {
                let result = if is_cut {
                    move_path(item, &self.current, false)
                } else {
                    copy_path(item, &self.current, true, false)
                };
                if let Err(e) = result {
                    self.set_error(e);
                    return;
                }
            }
        }
        if is_cut {
            self.clipboard = Clipboard::Empty;
        }
        self.status = format!("Pasted {} item(s)", items.len());
        if let Err(e) = self.load() {
            self.set_error(e);
        }
    }

    pub fn handle_key_action(&mut self, action: KeyAction) {
        if !matches!(self.dialog, Dialog::None) || self.network_dialog.is_some() || self.rclone_crypt_dialog.is_some() {
            if action == KeyAction::Escape {
                self.dialog = Dialog::None;
                self.network_dialog = None;
                self.rclone_crypt_dialog = None;
                self.editing_path = false;
            }
            return;
        }
        match action {
            KeyAction::Up => self.select_relative(-1),
            KeyAction::Down => self.select_relative(1),
            KeyAction::Enter => self.open_selected(),
            KeyAction::Back => self.go_up(),
            KeyAction::Delete => self.request_delete_selected(),
            KeyAction::Rename => self.start_rename(),
            KeyAction::Copy => self.copy_selected(),
            KeyAction::Cut => self.cut_selected(),
            KeyAction::Paste => self.paste(),
            KeyAction::SelectAll => self.select_all(),
            KeyAction::NewFolder => self.start_new_folder(),
            KeyAction::NewFile => self.start_new_file(),
            KeyAction::Refresh => self.refresh(),
            KeyAction::ToggleHidden => { self.show_hidden = !self.show_hidden; self.status = if self.show_hidden { "Showing hidden files".into() } else { "Hiding hidden files".into() }; }
            KeyAction::EditPath => { self.editing_path = true; self.path_input = self.location_label(); }
            KeyAction::Escape => {
                self.selected = None; self.selected_many.clear();
                self.context_menu = None;
                self.editing_path = false;
                self.refresh_details();
            }
        }
    }

    pub fn open_network_dialog(&mut self) {
        self.network_dialog = Some(NetworkDialogState::default());
    }

    pub fn save_network_dialog(&mut self, dialog: &NetworkDialogState) {
        let name = if dialog.name.trim().is_empty() {
            format!("{}@{}", dialog.username.trim(), dialog.host.trim())
        } else {
            dialog.name.trim().to_string()
        };
        let mut saved = load_saved_connections();
        let entry = SavedConnection {
            name,
            protocol: dialog.protocol,
            host: dialog.host.trim().to_string(),
            port: dialog.port.trim().to_string(),
            username: dialog.username.clone(),
            password: dialog.password.clone(),
            share: dialog.share.clone(),
            start_path: dialog.start_path.clone(),
        };
        if let Some(i) = saved.iter().position(|c| c.name == entry.name) {
            saved[i] = entry;
        } else {
            saved.push(entry);
        }
        match save_connections(&saved) {
            Ok(()) => {
                self.status = format!("Saved {} connection(s)", saved.len());
                if let Some(d) = &mut self.network_dialog {
                    d.saved = saved;
                }
            }
            Err(e) => self.set_error(e),
        }
    }

    pub fn delete_saved_network(&mut self, index: usize) {
        let mut saved = load_saved_connections();
        if index < saved.len() {
            saved.remove(index);
        }
        match save_connections(&saved) {
            Ok(()) => {
                if let Some(d) = &mut self.network_dialog {
                    d.saved = saved;
                    d.selected_saved = None;
                }
                self.status = "Connection removed".to_string();
            }
            Err(e) => self.set_error(e),
        }
    }

    pub fn connect_network(&mut self, dialog: NetworkDialogState) {
        let port = dialog
            .port
            .parse::<u16>()
            .unwrap_or(dialog.protocol.default_port());
        let config = ConnectionConfig {
            protocol: dialog.protocol,
            host: dialog.host.trim().to_string(),
            port,
            username: dialog.username.clone(),
            password: dialog.password.clone(),
            share: dialog.share.clone(),
            secure_ftp: false,
        };
        if config.host.is_empty() {
            self.set_error(RustyError::invalid("host is required"));
            return;
        }
        let start = if dialog.start_path.trim().is_empty() {
            "/".to_string()
        } else {
            dialog.start_path.trim().to_string()
        };
        match NetworkSession::connect(config, start) {
            Ok(session) => {
                self.local_current = self.current.clone();
                self.network = Some(session);
                self.network_dialog = None;
                self.selected = None; self.selected_many.clear();
                self.status = "Connected".to_string();
                if let Err(e) = self.load() {
                    self.set_error(e);
                }
            }
            Err(e) => self.set_error(e),
        }
    }

    pub fn disconnect_network(&mut self) {
        self.network = None;
        self.current = self.local_current.clone();
        self.path_input = self.current.to_string_lossy().into_owned();
        self.selected = None; self.selected_many.clear();
        self.selected_many.clear();
        self.details_hash = None;
        self.details_preview = None;
        self.status = "Disconnected".to_string();
        if let Err(e) = self.load() {
            self.set_error(e);
        }
    }

    pub fn download_selected(&mut self) {
        let paths = self.selected_paths();
        if paths.is_empty() { return; }
        if !self.is_remote() { self.set_error(RustyError::invalid("download is available in remote mode")); return; }
        let dest = self.local_current.clone();
        for path in paths {
            let remote = path.to_string_lossy().to_string();
            let Some(net) = &mut self.network else { return; };
            if let Err(e) = net.download_to_local(&remote, &dest) { self.set_error(e); return; }
        }
        self.status = format!("Downloaded to {}", dest.display());
    }

    pub fn upload_local_path(&mut self, local: &str) {
        if !self.is_remote() {
            self.set_error(RustyError::invalid("connect to a remote first"));
            return;
        }
        let local = PathBuf::from(local.trim());
        let remote_dir = self
            .network
            .as_ref()
            .map(|n| n.path.clone())
            .unwrap_or_else(|| "/".to_string());
        let Some(net) = &mut self.network else {
            return;
        };
        match net.upload_from_local(&local, &remote_dir) {
            Ok(()) => self.status = format!("Uploaded {}", local.display()),
            Err(e) => {
                self.set_error(e);
                return;
            }
        }
        if let Err(e) = self.load() {
            self.set_error(e);
        }
    }
}

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((data.len() + 2) / 3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(T[((b0 >> 2) & 63) as usize] as char);
        out.push(T[(((b0 & 3) << 4) | ((b1 >> 4) & 15)) as usize] as char);
        out.push(if chunk.len() > 1 { T[(((b1 & 15) << 2) | ((b2 >> 6) & 3)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(b2 & 63) as usize] as char } else { '=' });
    }
    out
}

fn b64_decode(data: &[u8]) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b { b'A'..=b'Z' => Some(b-b'A'), b'a'..=b'z' => Some(b-b'a'+26), b'0'..=b'9' => Some(b-b'0'+52), b'+' => Some(62), b'/' => Some(63), b'=' => None, _ => None }
    }
    let bytes: Vec<u8> = data.iter().copied().filter(|b| !b" \n\r\t".contains(b)).collect();
    if bytes.is_empty() { return Some(Vec::new()); }
    let mut out = Vec::with_capacity(bytes.len()*3/4);
    let mut i = 0;
    while i < bytes.len() {
        let c0 = *bytes.get(i)?; let c1 = *bytes.get(i+1)?; let c2 = *bytes.get(i+2).unwrap_or(&b'='); let c3 = *bytes.get(i+3).unwrap_or(&b'=');
        let v0 = val(c0)?; let v1 = val(c1)?;
        out.push((v0<<2) | (v1>>4));
        if c2 != b'=' { let v2 = val(c2)?; out.push((v1<<4) | (v2>>2)); } else { break; }
        if c3 != b'=' { let v3 = val(c3)?; out.push(((val(c2)?)<<6) | v3); } else { break; }
        i += 4;
    }
    Some(out)
}

fn is_unsafe_root(path: &Path) -> bool {
    path == Path::new("/") || path.as_os_str().is_empty()
}

fn open_external(path: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    let program = "xdg-open";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(target_os = "windows")]
    let program = "cmd /C start";

    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("start")
        .arg("")
        .arg(path)
        .status();
    #[cfg(not(target_os = "windows"))]
    let status = std::process::Command::new(program).arg(path).status();

    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(RustyError::invalid(format!(
            "{} failed with status {}",
            program, s
        ))),
        Err(e) => Err(RustyError::io(path, e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "rusty_gui_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn navigation_filtering_and_selection() {
        let root = temp_root();
        fs::create_dir(root.join("docs")).unwrap();
        fs::write(root.join("notes.txt"), b"hello").unwrap();
        fs::write(root.join(".secret"), b"hidden").unwrap();

        let mut app = FileManager::new(&root);
        assert_eq!(app.visible_entries().len(), 2);
        app.select_relative(1);
        assert!(app.selected.is_some());

        app.search = "notes".to_string();
        assert_eq!(app.visible_entries().len(), 1);
        assert_eq!(app.visible_entries()[0].name, "notes.txt");

        app.search.clear();
        app.show_hidden = true;
        assert_eq!(app.visible_entries().len(), 3);

        app.selected = Some(root.join("docs").clone());
        app.open_selected();
        assert_eq!(app.current, root.join("docs"));
        app.go_back();
        assert_eq!(app.current, root);
        app.go_forward();
        assert_eq!(app.current, root.join("docs"));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn create_rename_copy_and_delete() {
        let root = temp_root();
        let mut app = FileManager::new(&root);

        app.start_new_folder();
        app.submit_input("work".to_string());
        assert!(root.join("work").is_dir());

        app.start_new_file();
        app.submit_input("a.txt".to_string());
        assert!(root.join("a.txt").is_file());

        app.selected = Some(root.join("a.txt"));
        app.start_rename();
        app.submit_input("b.txt".to_string());
        assert!(!root.join("a.txt").exists());
        assert!(root.join("b.txt").exists());

        app.selected = Some(root.join("b.txt"));
        app.copy_selected();
        app.navigate(root.join("work"));
        app.paste();
        assert!(root.join("work/b.txt").exists());

        app.selected = Some(root.join("work/b.txt"));
        app.request_delete_selected();
        app.confirm_delete(false);
        assert!(!root.join("work/b.txt").exists());
        assert!(root.join("b.txt").exists());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn hash_selected_computes_digest() {
        let root = temp_root();
        let file = root.join("abc.txt");
        fs::write(&file, b"abc").unwrap();
        let mut app = FileManager::new(&root);
        app.selected = Some(file);
        app.hash_selected();
        assert_eq!(
            app.details_hash.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
