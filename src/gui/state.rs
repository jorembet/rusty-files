use crate::gui::app_icons::IconCache;
use crate::gui::apps::{self, AppEntry};
use crate::gui::network::NetworkSession;
use crate::net::{ConnectionConfig, Protocol};
use crate::{copy_path, hash_file, move_path, trash_path, Result, RustyError};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc::{self, Receiver}};
use std::time::{Duration, Instant, SystemTime};

const PREVIEW_LIMIT: usize = 64 * 1024;

fn decode_mount_path(raw: &str) -> String {
    raw.replace("\\040", " ")
        .replace("\\011", "\\t")
        .replace("\\012", "\\n")
        .replace("\\134", "\\")
}

pub fn is_slow_fs_path(path: &Path) -> bool {
    let Ok(mounts) = fs::read_to_string("/proc/self/mounts") else {
        return false;
    };
    let target = path.to_string_lossy();
    let mut best_len = 0usize;
    let mut slow = false;
    for line in mounts.lines() {
        let mut parts = line.split_whitespace();
        let Some(_dev) = parts.next() else { continue; };
        let Some(mp) = parts.next() else { continue; };
        let Some(fstype) = parts.next() else { continue; };
        let mount = decode_mount_path(mp);
        let trimmed = mount.trim_end_matches('/');
        let matches = if trimmed.is_empty() {
            target.starts_with('/')
        } else {
            target == trimmed
                || (target.starts_with(trimmed)
                    && target.as_bytes().get(trimmed.len()) == Some(&b'/'))
        };
        if matches && mount.len() >= best_len {
            best_len = mount.len();
            let ft = fstype.to_ascii_lowercase();
            slow = ft.starts_with("fuse")
                || matches!(
                    ft.as_str(),
                    "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs" | "sshfs" | "davfs" | "9p"
                        | "afs" | "ceph" | "glusterfs"
                );
        }
    }
    slow
}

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
    CreateSymlink(PathBuf),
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
    ConfirmEmptyTrash,
    TransferQueue,
    Input { title: String, label: String, value: String, action: InputAction },
    Properties { path: PathBuf, custom_perms: bool },
    QuickPreview { path: PathBuf },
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
    Undo,
    Redo,
    NewTab,
    CloseTab,
    ToggleDualPane,
    QuickPreview,
    Duplicate,
    NavLeft,
    NavRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeFilter {
    All,
    Folders,
    Images,
    Videos,
    Audio,
    Documents,
    Archives,
}

impl TypeFilter {
    pub fn label(self) -> &'static str {
        match self {
            TypeFilter::All => "All",
            TypeFilter::Folders => "Folders",
            TypeFilter::Images => "Images",
            TypeFilter::Videos => "Videos",
            TypeFilter::Audio => "Audio",
            TypeFilter::Documents => "Docs",
            TypeFilter::Archives => "Archives",
        }
    }

    pub fn matches(self, entry: &FileEntry) -> bool {
        if self == TypeFilter::All {
            return true;
        }
        if self == TypeFilter::Folders {
            return entry.is_dir;
        }
        if entry.is_dir {
            return false;
        }
        let ext = entry
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match self {
            TypeFilter::Images => matches!(ext.as_str(), "png"|"jpg"|"jpeg"|"gif"|"bmp"|"webp"|"svg"|"ico"|"tif"|"tiff"|"psd"),
            TypeFilter::Videos => matches!(ext.as_str(), "mp4"|"mkv"|"avi"|"mov"|"webm"|"m4v"|"wmv"|"flv"),
            TypeFilter::Audio => matches!(ext.as_str(), "mp3"|"flac"|"wav"|"ogg"|"aac"|"m4a"|"opus"|"wma"),
            TypeFilter::Documents => matches!(ext.as_str(), "pdf"|"doc"|"docx"|"odt"|"xls"|"xlsx"|"ods"|"ppt"|"pptx"|"odp"|"txt"|"md"|"rtf"|"csv"|"html"|"htm"),
            TypeFilter::Archives => matches!(ext.as_str(), "zip"|"tar"|"gz"|"tgz"|"bz2"|"tbz2"|"xz"|"txz"|"7z"|"rar"),
            TypeFilter::All | TypeFilter::Folders => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    Replace,
    Skip,
    KeepBoth,
}

#[derive(Debug, Clone)]
pub struct PendingTransfer {
    pub src: PathBuf,
    pub dest_dir: PathBuf,
    pub is_move: bool,
    pub overwrite: bool,
    pub custom_dest: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ConflictPrompt {
    pub src: PathBuf,
    pub dest: PathBuf,
    pub dest_dir: PathBuf,
    pub is_move: bool,
    pub apply_to_all: bool,
    pub remaining: Vec<PathBuf>,
    pub resolved: Vec<PendingTransfer>,
}

#[derive(Debug, Clone)]
pub struct FileOpUpdate {
    pub done: usize,
    pub total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
    pub finished: bool,
    pub error: Option<String>,
    pub undo_records: Vec<(PathBuf, PathBuf, bool)>,
}

pub struct FileOpProgress {
    pub label: String,
    pub from_dir: String,
    pub to_dir: String,
    pub done: usize,
    pub total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
    pub started_at: Instant,
    pub elapsed_offset_secs: u64,
    pub last_sample_at: Instant,
    pub last_sample_bytes: u64,
    pub speed_bps: f64,
    pub speed_history: Vec<f32>,
    pub paused: Arc<std::sync::atomic::AtomicBool>,
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    pub minimized: bool,
    pub detached: bool,
    pub worker_pid: u32,
    pub rx: Receiver<FileOpUpdate>,
}

#[derive(Debug, Clone)]
pub enum UndoRecord {
    Rename { from: PathBuf, to: PathBuf },
    Created(PathBuf),
    Batch(Vec<(PathBuf, PathBuf, bool)>),
}

#[derive(Debug, Clone)]
pub struct TabState {
    pub id: u64,
    pub title: String,
    pub current: PathBuf,
    pub history: Vec<PathBuf>,
    pub history_index: usize,
    pub view_mode: ViewMode,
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
    pub key_path: String,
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
    pub key_path: String,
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
            key_path: String::new(),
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
    if cfg!(test) {
        return None;
    }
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
fn stars_path() -> Option<PathBuf> { Some(config_dir()?.join("stars.txt")) }

pub fn load_stars() -> BTreeSet<PathBuf> {
    let Some(path) = stars_path() else { return BTreeSet::new(); };
    let Ok(text) = fs::read_to_string(path) else { return BTreeSet::new(); };
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect()
}

pub fn save_stars(stars: &BTreeSet<PathBuf>) {
    let Some(dir) = config_dir() else { return; };
    let _ = fs::create_dir_all(&dir);
    let Some(path) = stars_path() else { return; };
    let text = stars.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join("\n");
    let _ = fs::write(path, text);
}

#[derive(Debug, Clone)]
pub struct AppSettings {
    pub ui_font_scale: f32,
    pub view_mode: ViewMode,
    pub icon_scale: f32,
    pub show_hidden: bool,
    pub show_details: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            ui_font_scale: 1.0,
            view_mode: ViewMode::List,
            icon_scale: 1.0,
            show_hidden: false,
            show_details: true,
        }
    }
}

pub fn load_app_settings() -> AppSettings {
    let mut s = AppSettings::default();
    let Some(path) = settings_path() else { return s; };
    let Ok(text) = fs::read_to_string(path) else { return s; };
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("ui_font_scale=") {
            if let Ok(n) = v.trim().parse::<f32>() { s.ui_font_scale = n.clamp(0.8, 2.0); }
        } else if let Some(v) = line.strip_prefix("view_mode=") {
            s.view_mode = if v.trim() == "grid" { ViewMode::Grid } else { ViewMode::List };
        } else if let Some(v) = line.strip_prefix("icon_scale=") {
            if let Ok(n) = v.trim().parse::<f32>() { s.icon_scale = n.clamp(0.6, 2.4); }
        } else if let Some(v) = line.strip_prefix("show_hidden=") {
            s.show_hidden = v.trim() == "true";
        } else if let Some(v) = line.strip_prefix("show_details=") {
            s.show_details = v.trim() != "false";
        }
    }
    s
}

pub fn save_app_settings(s: &AppSettings) {
    let Some(dir) = config_dir() else { return; };
    let _ = fs::create_dir_all(&dir);
    let Some(path) = settings_path() else { return; };
    let vm = if s.view_mode == ViewMode::Grid { "grid" } else { "list" };
    let content = format!(
        "ui_font_scale={:.2}\nview_mode={}\nicon_scale={:.2}\nshow_hidden={}\nshow_details={}\n",
        s.ui_font_scale.clamp(0.8, 2.0),
        vm,
        s.icon_scale.clamp(0.6, 2.4),
        s.show_hidden,
        s.show_details,
    );
    let _ = fs::write(path, content);
}

pub fn load_ui_font_scale() -> f32 {
    load_app_settings().ui_font_scale
}

pub fn save_ui_font_scale(scale: f32) {
    let mut s = load_app_settings();
    s.ui_font_scale = scale.clamp(0.8, 2.0);
    save_app_settings(&s);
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
            key_path: parts.get(8).cloned().unwrap_or_default(),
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
                esc(&c.key_path),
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
    pub dir_load_rx: Option<Receiver<DirLoadResult>>,
    pub dir_load_id: u64,
    pub preview_rx: Option<Receiver<PreviewLoadResult>>,
    pub preview_load_id: u64,
    pub editing_path: bool,
    pub search_pending: String,
    pub search_last_edit: Option<Instant>,
    pub search_recursive: bool,
    pub recursive_results: Vec<FileEntry>,
    pub undo_stack: Vec<UndoRecord>,
    pub redo_stack: Vec<UndoRecord>,
    pub file_op: Option<FileOpProgress>,
    pub conflict_dialog: Option<ConflictPrompt>,
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
    pub next_tab_id: u64,
    pub dual_pane: bool,
    pub secondary_path: PathBuf,
    pub secondary_history: Vec<PathBuf>,
    pub secondary_history_index: usize,
    pub secondary_search: String,
    pub secondary_entries: Vec<FileEntry>,
    pub secondary_selected: Option<PathBuf>,
    pub secondary_meta_rx: Option<Receiver<MetaUpdate>>,
    pub secondary_meta_scan_id: u64,
    pub secondary_active_scan: Arc<AtomicU64>,
    pub secondary_dir_load_rx: Option<Receiver<DirLoadResult>>,
    pub secondary_dir_load_id: u64,
    pub active_pane: u8,
    pub dragging_paths: Vec<PathBuf>,
    pub starred_paths: BTreeSet<PathBuf>,
    pub type_filter: TypeFilter,
    pub checksum_input: String,
    pub compare_split: bool,
    pub cached_devices: Vec<DeviceEntry>,
    pub devices_rx: Option<Receiver<Vec<DeviceEntry>>>,
    pub devices_last_refresh: Instant,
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

type DirLoadResult = (u64, PathBuf, Result<Vec<FileEntry>>);
type PreviewLoadResult = (u64, Option<String>, PreviewContent);

impl FileManager {
    pub fn refresh_devices_async(&mut self) {
        if self.devices_rx.is_some() {
            return;
        }
        self.devices_last_refresh = Instant::now();
        let (tx, rx) = mpsc::channel();
        self.devices_rx = Some(rx);
        std::thread::spawn(move || {
            let devs = Self::list_devices();
            let _ = tx.send(devs);
        });
    }

    pub fn poll_devices(&mut self) -> bool {
        if let Some(rx) = &self.devices_rx {
            match rx.try_recv() {
                Ok(devs) => {
                    self.cached_devices = devs;
                    self.devices_rx = None;
                    return true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.devices_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        } else if self.devices_last_refresh.elapsed() >= Duration::from_secs(8) {
            self.refresh_devices_async();
        }
        false
    }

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

        // Add Teldrive (fuse.rclone) to Devices
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let mut teldrive_mp: Option<PathBuf> = None;
        if let Ok(mounts) = std::fs::read_to_string("/proc/mounts") {
            let mut candidates: Vec<PathBuf> = Vec::new();
            for line in mounts.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 3 {
                    let src = parts[0];
                    let mp = parts[1].replace("\\040", " ");
                    let fs = parts[2];
                    if fs == "fuse.rclone"
                        && (src.to_ascii_lowercase().contains("teldrive")
                            || mp.to_ascii_lowercase().contains("teldrive"))
                    {
                        candidates.push(PathBuf::from(mp));
                    }
                }
            }
            if let Some(p) = candidates.iter().find(|p| *p == std::path::Path::new("/mnt/teldrive")) {
                teldrive_mp = Some(p.clone());
            } else if let Some(p) = candidates.into_iter().next() {
                teldrive_mp = Some(p);
            }
        }
        let default_mp = if PathBuf::from("/mnt/teldrive").exists() {
            Some(PathBuf::from("/mnt/teldrive"))
        } else if home.join("Teldrive").exists() {
            Some(home.join("Teldrive"))
        } else {
            None
        };
        if teldrive_mp.is_some() || default_mp.is_some() {
            let size = teldrive_mp
                .as_ref()
                .and_then(|mp| {
                    std::process::Command::new("df")
                        .args(["-h", "-P"])
                        .arg(mp)
                        .output()
                        .ok()
                        .and_then(|o| {
                            if !o.status.success() {
                                return None;
                            }
                            let t = String::from_utf8_lossy(&o.stdout);
                            t.lines()
                                .nth(1)
                                .and_then(|l| l.split_whitespace().nth(1))
                                .map(|s| s.to_string())
                        })
                })
                .unwrap_or_else(|| "Cloud".to_string());
            devs.push(DeviceEntry {
                name: "Teldrive".to_string(),
                device: "teldrive:".to_string(),
                mountpoint: teldrive_mp,
                size,
                fstype: "fuse.rclone".to_string(),
                removable: false,
                fsver: String::new(),
                uuid: String::new(),
                model: "Teldrive Cloud".to_string(),
                partlabel: String::new(),
            });
        }

        devs
    }

    pub fn mount_device(&mut self, dev: &DeviceEntry) {
        if dev.fstype == "fuse.rclone" {
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
            let target = if PathBuf::from("/mnt/teldrive").exists() {
                PathBuf::from("/mnt/teldrive")
            } else {
                home.join("Teldrive")
            };
            let _ = std::fs::create_dir_all(&target);
            let res = std::process::Command::new("rclone")
                .args(["mount", &dev.device])
                .arg(&target)
                .arg("--daemon")
                .output();
            match res {
                Ok(out) if out.status.success() => {
                    self.status = format!("Mounted {}", dev.name);
                    self.navigate(target);
                }
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    self.set_error(RustyError::invalid(if err.is_empty() {
                        format!("failed to mount {}", dev.name)
                    } else {
                        err
                    }));
                }
                Err(e) => self.set_error(RustyError::io(&dev.device, e)),
            }
            return;
        }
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
        if dev.fstype == "fuse.rclone" {
            if let Some(mp) = &dev.mountpoint {
                let res = std::process::Command::new("fusermount").arg("-u").arg(mp).output();
                match res {
                    Ok(out) if out.status.success() => {
                        self.status = format!("Unmounted {}", dev.name);
                        let _ = self.load();
                    }
                    Ok(out) => {
                        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        self.set_error(RustyError::invalid(if err.is_empty() {
                            format!("failed to unmount {}", dev.name)
                        } else {
                            err
                        }));
                    }
                    Err(e) => self.set_error(RustyError::io(mp, e)),
                }
            }
            return;
        }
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
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let trash_dir = data_home.join("Trash/files");
        places.push(SidebarPlace { name: "Trash".to_string(), path: trash_dir, icon: "user-trash", bookmark: false });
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
        let settings = load_app_settings();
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
            show_hidden: settings.show_hidden,
            sort_key: SortKey::Name,
            sort_order: SortOrder::Asc,
            status: "Ready".to_string(),
            error: None,
            dialog: Dialog::None,
            clipboard: Clipboard::Empty,
            show_details: settings.show_details,
            details_hash: None,
            details_preview: None,
            preview: PreviewContent::None,
            network: None,
            network_dialog: None,
            rclone_crypt_dialog: None,
            context_menu: None,
            icon_cache: IconCache::default(),
            cached_apps: None,
            view_mode: settings.view_mode,
            icon_scale: settings.icon_scale,
            col_widths: vec![300.0, 90.0, 110.0, 130.0, 170.0, 170.0, 170.0, 220.0, 60.0],
            bookmarks: load_bookmarks(),
            ui_font_scale: settings.ui_font_scale,
            folder_size_cache: HashMap::new(),
            meta_rx: None,
            meta_scan_id: 0,
            active_scan: Arc::new(AtomicU64::new(0)),
            dir_load_rx: None,
            dir_load_id: 0,
            preview_rx: None,
            preview_load_id: 0,
            editing_path: false,
            search_pending: String::new(),
            search_last_edit: None,
            search_recursive: false,
            recursive_results: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            file_op: None,
            conflict_dialog: None,
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 2,
            dual_pane: false,
            secondary_path: PathBuf::from("."),
            secondary_history: Vec::new(),
            secondary_history_index: 0,
            secondary_search: String::new(),
            secondary_entries: Vec::new(),
            secondary_selected: None,
            secondary_meta_rx: None,
            secondary_meta_scan_id: 0,
            secondary_active_scan: Arc::new(AtomicU64::new(0)),
            secondary_dir_load_rx: None,
            secondary_dir_load_id: 0,
            active_pane: 0,
            dragging_paths: Vec::new(),
            starred_paths: load_stars(),
            type_filter: TypeFilter::All,
            checksum_input: String::new(),
            compare_split: false,
            cached_devices: Vec::new(),
            devices_rx: None,
            devices_last_refresh: Instant::now() - Duration::from_secs(30),
        };
        app.refresh_devices_async();
        let tab_title = app.current.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| app.current.to_string_lossy().into_owned());
        app.tabs.push(TabState {
            id: 1,
            title: tab_title,
            current: app.current.clone(),
            history: app.history.clone(),
            history_index: 0,
            view_mode: app.view_mode,
        });
        app.secondary_path = app.current.clone();
        if let Err(e) = app.load() {
            app.set_error(e);
        }
        app.attach_or_resume_transfer();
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

    fn read_local_entries(dir: &Path, starred: &BTreeSet<PathBuf>) -> Result<Vec<FileEntry>> {
        let mut entries = Vec::new();
        for item in fs::read_dir(dir).map_err(|e| RustyError::io(dir, e))? {
            let item = item.map_err(|e| RustyError::io(dir, e))?;
            let path = item.path();
            let ft = match item.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            let name = item.file_name().to_string_lossy().into_owned();
            let mut e = Self::enrich_local_entry_fast(&path, name, ft.is_dir(), ft.is_symlink());
            e.starred = starred.contains(&path);
            entries.push(e);
        }
        Ok(entries)
    }

    pub fn load(&mut self) -> Result<()> {
        if self.network.is_some() {
            return self.load_remote();
        }
        if is_slow_fs_path(&self.current) {
            self.dir_load_id = self.dir_load_id.wrapping_add(1);
            let load_id = self.dir_load_id;
            self.meta_scan_id = self.meta_scan_id.wrapping_add(1);
            self.active_scan.store(self.meta_scan_id, Ordering::SeqCst);
            self.meta_rx = None;
            let path_bg = self.current.clone();
            let starred_bg = self.starred_paths.clone();
            let (tx, rx) = mpsc::channel();
            self.dir_load_rx = Some(rx);
            self.status = format!("Loading {}...", path_bg.display());
            std::thread::spawn(move || {
                let res = Self::read_local_entries(&path_bg, &starred_bg);
                let _ = tx.send((load_id, path_bg, res));
            });
            return Ok(());
        }
        self.dir_load_rx = None;
        let entries = Self::read_local_entries(&self.current, &self.starred_paths)?;
        self.entries = entries;
        self.folder_size_cache
            .retain(|_, (_, at)| at.elapsed() < Duration::from_secs(300));
        self.sort_entries();
        self.refresh_details();
        self.status = format!("{} items in {}", self.entries.len(), self.current.display());
        self.start_metadata_scan();
        Ok(())
    }

    pub fn poll_dir_load(&mut self) -> bool {
        let mut changed = false;
        let primary = self.dir_load_rx.as_ref().map(|rx| rx.try_recv());
        if let Some(res) = primary {
            match res {
                Ok((load_id, path, result)) => {
                    self.dir_load_rx = None;
                    changed = true;
                    if load_id == self.dir_load_id && path == self.current {
                        match result {
                            Ok(entries) => {
                                self.entries = entries;
                                self.folder_size_cache
                                    .retain(|_, (_, at)| at.elapsed() < Duration::from_secs(300));
                                self.sort_entries();
                                self.refresh_details();
                                self.status = format!(
                                    "{} items in {}",
                                    self.entries.len(),
                                    self.current.display()
                                );
                                self.start_metadata_scan();
                            }
                            Err(e) => {
                                self.entries.clear();
                                self.set_error(e);
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.dir_load_rx = None;
                    changed = true;
                }
            }
        }
        let secondary = self.secondary_dir_load_rx.as_ref().map(|rx| rx.try_recv());
        if let Some(res) = secondary {
            match res {
                Ok((load_id, path, result)) => {
                    self.secondary_dir_load_rx = None;
                    changed = true;
                    if load_id == self.secondary_dir_load_id && path == self.secondary_path {
                        match result {
                            Ok(mut entries) => {
                                entries.sort_by(|a, b| {
                                    b.is_dir.cmp(&a.is_dir).then(
                                        a.name
                                            .to_lowercase()
                                            .cmp(&b.name.to_lowercase()),
                                    )
                                });
                                self.secondary_entries = entries;
                                self.start_secondary_metadata_scan();
                            }
                            Err(_) => {
                                self.secondary_entries.clear();
                                self.secondary_meta_rx = None;
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.secondary_dir_load_rx = None;
                    changed = true;
                }
            }
        }
        changed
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
        let slow_fs = is_slow_fs_path(&self.current);
        std::thread::spawn(move || {
            // bounded worker pool
            let workers = if slow_fs { 2usize } else { 4usize };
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
                            if slow_fs {
                                cache
                                    .get(&path)
                                    .filter(|(_, at)| at.elapsed() < Duration::from_secs(300))
                                    .map(|(sz, _)| *sz)
                            } else if let Some((cached, at)) = cache.get(&path) {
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
        let mut changed = false;
        if let Some(rx) = &self.meta_rx {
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
        }

        let mut sec_changed = false;
        if let Some(rx) = &self.secondary_meta_rx {
            let mut disconnected = false;
            for _ in 0..400 {
                match rx.try_recv() {
                    Ok(upd) => {
                        if upd.scan_id != self.secondary_meta_scan_id { continue; }
                        if let Some(entry) = self.secondary_entries.iter_mut().find(|e| e.path == upd.path) {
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
                            sec_changed = true;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => { disconnected = true; break; }
                }
            }
            if disconnected { self.secondary_meta_rx = None; }
        }
        changed || sec_changed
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
                    && self.type_filter.matches(e)
            })
            .collect()
    }

    pub fn persist_settings(&self) {
        save_app_settings(&AppSettings {
            ui_font_scale: self.ui_font_scale,
            view_mode: self.view_mode,
            icon_scale: self.icon_scale,
            show_hidden: self.show_hidden,
            show_details: self.show_details,
        });
    }

    pub fn toggle_star(&mut self, path: &Path) {
        if self.starred_paths.contains(path) {
            self.starred_paths.remove(path);
        } else {
            self.starred_paths.insert(path.to_path_buf());
        }
        save_stars(&self.starred_paths);
        let is_starred = self.starred_paths.contains(path);
        if let Some(e) = self.entries.iter_mut().find(|e| e.path == path) {
            e.starred = is_starred;
        }
        if let Some(e) = self.secondary_entries.iter_mut().find(|e| e.path == path) {
            e.starred = is_starred;
        }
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
        self.sync_active_tab();
        if self.search_recursive {
            self.refresh_recursive_search();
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
        self.sync_active_tab();
        if self.search_recursive {
            self.refresh_recursive_search();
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

    pub fn active_selected(&self) -> Option<PathBuf> {
        if self.dual_pane && self.active_pane == 1 {
            self.secondary_selected.clone()
        } else {
            self.selected.clone()
        }
    }

    pub fn refresh_details(&mut self) {
        self.details_hash = None;
        self.details_preview = None;
        self.preview = PreviewContent::None;
        self.preview_load_id = self.preview_load_id.wrapping_add(1);
        self.preview_rx = None;
        let Some(path) = self.active_selected() else { return; };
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

        if is_slow_fs_path(&path) {
            let id = self.preview_load_id;
            let (tx, rx) = mpsc::channel();
            self.preview_rx = Some(rx);
            let path_bg = path.clone();
            std::thread::spawn(move || {
                let (preview, details) = Self::compute_local_preview(&path_bg);
                let _ = tx.send((id, details, preview));
            });
            return;
        }
        let (preview, details) = Self::compute_local_preview(&path);
        self.preview = preview;
        self.details_preview = details;
    }

    fn compute_local_preview(path: &Path) -> (PreviewContent, Option<String>) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let is_image = matches!(ext.as_str(), "png"|"jpg"|"jpeg"|"gif"|"bmp"|"webp"|"ico"|"tif"|"tiff"|"svg");
        let is_psd = ext == "psd";
        let is_audio = matches!(ext.as_str(), "mp3"|"flac"|"wav"|"ogg"|"aac"|"m4a"|"opus"|"wma");
        let is_video = matches!(ext.as_str(), "mp4"|"mkv"|"avi"|"mov"|"webm"|"m4v"|"wmv"|"flv");
        let is_pdf = ext == "pdf";
        let is_html = matches!(ext.as_str(), "html"|"htm");
        let meta = match fs::symlink_metadata(path) { Ok(m) => m, Err(_) => return (PreviewContent::None, None) };
        if meta.is_dir() { return (PreviewContent::None, None); }
        if is_image { return (PreviewContent::Image { path: path.to_path_buf() }, None); }
        if is_audio { return (PreviewContent::Media { kind: "Audio".to_string(), path: path.to_path_buf(), name }, None); }
        if is_video { return (PreviewContent::Media { kind: "Video".to_string(), path: path.to_path_buf(), name }, None); }
        if is_pdf {
            if let Some(png) = Self::render_pdf_preview(path) { return (PreviewContent::Image { path: png }, None); }
            return (PreviewContent::Document { kind: "PDF".to_string(), path: path.to_path_buf(), name }, None);
        }
        if is_psd {
            if let Some(png) = Self::render_psd_preview(path) { return (PreviewContent::Image { path: png }, None); }
            return (PreviewContent::Document { kind: "PSD".to_string(), path: path.to_path_buf(), name }, None);
        }
        if is_html {
            let details = fs::read_to_string(path).ok().map(|text| text.chars().take(12000).collect());
            return (PreviewContent::Document { kind: "HTML".to_string(), path: path.to_path_buf(), name }, details);
        }
        if meta.len() > PREVIEW_LIMIT as u64 {
            return (PreviewContent::TooLarge, Some("<file too large for preview>".to_string()));
        }
        if let Ok(mut file) = File::open(path) {
            let mut buf = Vec::new();
            if file.read_to_end(&mut buf).is_ok() {
                match String::from_utf8(buf) {
                    Ok(text) => return (PreviewContent::Text(text.clone()), Some(text)),
                    Err(_) => return (PreviewContent::Binary, Some("<binary file>".to_string())),
                }
            }
        }
        (PreviewContent::None, None)
    }

    pub fn poll_preview(&mut self) -> bool {
        let res = self.preview_rx.as_ref().map(|rx| rx.try_recv());
        match res {
            Some(Ok((id, details, preview))) => {
                self.preview_rx = None;
                if id == self.preview_load_id {
                    self.details_preview = details;
                    self.preview = preview;
                }
                true
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.preview_rx = None;
                true
            }
            _ => false,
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
        self.dialog = Dialog::Properties { path, custom_perms: false };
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
        let paths = self.selected_paths();
        if paths.is_empty() { return; }
        if self.is_remote() { self.set_error(RustyError::invalid("compress not available for remote items yet")); return; }
        let first = &paths[0];
        let base_name = if paths.len() == 1 {
            first.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".to_string())
        } else {
            self.current.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".to_string())
        };
        let out = unique_dest_path(&self.current.join(format!("{}.zip", base_name)));
        let mut cmd = std::process::Command::new("zip");
        cmd.arg("-r").arg(&out);
        for p in &paths {
            if let Some(name) = p.file_name() {
                cmd.arg(name);
            }
        }
        let res = cmd.current_dir(&self.current).status();
        match res {
            Ok(s) if s.success() => { self.status = format!("Created {}", out.display()); let _ = self.load(); }
            Ok(s) => self.set_error(RustyError::invalid(format!("zip failed with status {}", s))),
            Err(e) => self.set_error(RustyError::io(&out, e)),
        }
    }

    pub fn compress_selected_tar_gz(&mut self) {
        let paths = self.selected_paths();
        if paths.is_empty() { return; }
        if self.is_remote() { self.set_error(RustyError::invalid("compress not available for remote items yet")); return; }
        let first = &paths[0];
        let base_name = if paths.len() == 1 {
            first.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".to_string())
        } else {
            self.current.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".to_string())
        };
        let out = unique_dest_path(&self.current.join(format!("{}.tar.gz", base_name)));
        let mut cmd = std::process::Command::new("tar");
        cmd.arg("-czf").arg(&out);
        for p in &paths {
            if let Some(name) = p.file_name() {
                cmd.arg(name);
            }
        }
        let res = cmd.current_dir(&self.current).status();
        match res {
            Ok(s) if s.success() => { self.status = format!("Created {}", out.display()); let _ = self.load(); }
            Ok(s) => self.set_error(RustyError::invalid(format!("tar failed with status {}", s))),
            Err(e) => self.set_error(RustyError::io(&out, e)),
        }
    }

    pub fn duplicate_selected(&mut self) {
        if self.is_remote() { return; }
        let paths = self.selected_paths();
        if paths.is_empty() { return; }
        let mut tasks = Vec::new();
        for src in paths {
            let Some(fname) = src.file_name() else { continue; };
            let dest = unique_dest_path(&self.current.join(fname));
            tasks.push(PendingTransfer {
                src,
                dest_dir: self.current.clone(),
                is_move: false,
                overwrite: false,
                custom_dest: Some(dest),
            });
        }
        self.start_background_transfer(tasks, "Duplicating".to_string());
    }

    pub fn start_create_symlink(&mut self) {
        let Some(target) = self.selected.clone() else { return; };
        if self.is_remote() { return; }
        let name = target.file_name().map(|n| format!("{}-link", n.to_string_lossy())).unwrap_or_else(|| "symlink".to_string());
        self.dialog = Dialog::Input {
            title: "Create Symlink".to_string(),
            label: format!("Symlink name for {}", target.display()),
            value: name,
            action: InputAction::CreateSymlink(target),
        };
    }

    pub fn request_empty_trash(&mut self) {
        self.dialog = Dialog::ConfirmEmptyTrash;
    }

    pub fn is_archive_path(path: &Path) -> bool {
        let lower = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        [".zip", ".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz2", ".tar.xz", ".txz", ".7z", ".rar"]
            .iter()
            .any(|ext| lower.ends_with(ext))
    }

    pub fn extract_selected(&mut self, into_subfolder: bool) {
        let Some(path) = self.selected.clone() else { return; };
        if self.is_remote() {
            self.set_error(RustyError::invalid("extract not available for remote items"));
            return;
        }
        let parent = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let fname = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let lower = fname.to_ascii_lowercase();
        let dest = if into_subfolder {
            let stem = if lower.ends_with(".tar.gz") {
                fname.trim_end_matches(".tar.gz").to_string()
            } else if lower.ends_with(".tar.bz2") {
                fname.trim_end_matches(".tar.bz2").to_string()
            } else if lower.ends_with(".tar.xz") {
                fname.trim_end_matches(".tar.xz").to_string()
            } else {
                path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "extracted".to_string())
            };
            let d = parent.join(stem);
            if let Err(e) = std::fs::create_dir_all(&d) {
                self.set_error(RustyError::io(&d, e));
                return;
            }
            d
        } else {
            parent
        };

        let res = if lower.ends_with(".zip") {
            std::process::Command::new("unzip").arg("-o").arg(&path).arg("-d").arg(&dest).output()
        } else if lower.ends_with(".tar")
            || lower.ends_with(".tar.gz")
            || lower.ends_with(".tgz")
            || lower.ends_with(".tar.bz2")
            || lower.ends_with(".tbz2")
            || lower.ends_with(".tar.xz")
            || lower.ends_with(".txz")
        {
            std::process::Command::new("tar").arg("-xf").arg(&path).arg("-C").arg(&dest).output()
        } else if lower.ends_with(".7z") {
            std::process::Command::new("7z").arg("x").arg("-y").arg(format!("-o{}", dest.display())).arg(&path).output()
        } else if lower.ends_with(".rar") {
            std::process::Command::new("unrar").arg("x").arg("-o+").arg(&path).arg(&dest).output()
                .or_else(|_| std::process::Command::new("7z").arg("x").arg("-y").arg(format!("-o{}", dest.display())).arg(&path).output())
        } else {
            self.set_error(RustyError::invalid("Unsupported archive format"));
            return;
        };

        match res {
            Ok(out) if out.status.success() => {
                self.status = format!("Extracted to {}", dest.display());
                let _ = self.load();
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                self.set_error(RustyError::invalid(if err.is_empty() { format!("Extract failed ({})", out.status) } else { err }));
            }
            Err(e) => self.set_error(RustyError::io(&path, e)),
        }
    }

    pub fn trash_root_dir() -> PathBuf {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
        data_home.join("Trash")
    }

    pub fn is_in_trash(&self) -> bool {
        !self.is_remote() && self.current == Self::trash_root_dir().join("files")
    }

    pub fn restore_selected_from_trash(&mut self) {
        if !self.is_in_trash() { return; }
        let paths = self.selected_paths();
        if paths.is_empty() { return; }
        let info_dir = Self::trash_root_dir().join("info");
        let mut restored = 0usize;
        for p in paths {
            let Some(name) = p.file_name() else { continue; };
            let info_file = info_dir.join(format!("{}.trashinfo", name.to_string_lossy()));
            let Ok(text) = std::fs::read_to_string(&info_file) else {
                self.set_error(RustyError::invalid(format!("Missing .trashinfo for {}", name.to_string_lossy())));
                continue;
            };
            let orig_raw = text.lines().find_map(|l| l.strip_prefix("Path=")).map(|s| s.trim().to_string());
            let Some(orig_raw) = orig_raw else { continue; };
            let orig_decoded = percent_decode_str(&orig_raw);
            let dest = PathBuf::from(orig_decoded);
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let final_dest = unique_dest_path(&dest);
            match crate::move_path(&p, &final_dest, false) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&info_file);
                    restored += 1;
                }
                Err(e) => {
                    self.set_error(e);
                    break;
                }
            }
        }
        if restored > 0 {
            self.status = format!("Restored {} item(s) from Trash", restored);
            let _ = self.load();
        }
    }

    pub fn empty_trash(&mut self) {
        let root = Self::trash_root_dir();
        for sub in ["files", "info"] {
            let dir = root.join(sub);
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() && !p.is_symlink() {
                        let _ = std::fs::remove_dir_all(&p);
                    } else {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
        self.status = "Trash emptied".to_string();
        let _ = self.load();
    }

    pub fn start_move_to(&mut self) {
        self.dialog = Dialog::PickFolder { title: "Move To".to_string(), value: self.local_current.to_string_lossy().into_owned(), move_mode: true };
    }
    pub fn start_copy_to(&mut self) {
        self.dialog = Dialog::PickFolder { title: "Copy To".to_string(), value: self.local_current.to_string_lossy().into_owned(), move_mode: false };
    }

    pub fn submit_pick_folder(&mut self, dest: String, move_mode: bool) {
        let paths = self.selected_paths();
        self.dialog = Dialog::None;
        if paths.is_empty() { return; }
        let dest = PathBuf::from(dest.trim());
        self.transfer_paths(paths, dest, move_mode);
    }

    pub fn confirm_delete(&mut self) {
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
                if let Err(e) = trash_path(path) {
                    failed = Some(e);
                    break;
                }
            }
        }
        self.dialog = Dialog::None;
        match failed {
            None => {
                self.folder_size_cache.retain(|p,_| p != &self.current && !p.starts_with(&self.current));
                self.status = format!("Moved {} item(s) to trash", paths.len());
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
            InputAction::NewFolder => {
                let p = self.current.join(name);
                let r = fs::create_dir(&p).map_err(|e| RustyError::io(&p, e));
                if r.is_ok() {
                    self.undo_stack.push(UndoRecord::Created(p));
                    self.redo_stack.clear();
                }
                r
            }
            InputAction::NewFile => {
                let p = self.current.join(name);
                let r = fs::File::create(&p).map(|_| ()).map_err(|e| RustyError::io(&p, e));
                if r.is_ok() {
                    self.undo_stack.push(UndoRecord::Created(p));
                    self.redo_stack.clear();
                }
                r
            }
            InputAction::Rename(path) => {
                let dest = path.with_file_name(name);
                if dest.exists() {
                    Err(RustyError::AlreadyExists(dest))
                } else {
                    let r = fs::rename(&path, &dest).map_err(|e| RustyError::io(&path, e));
                    if r.is_ok() {
                        self.undo_stack.push(UndoRecord::Rename { from: path, to: dest });
                        self.redo_stack.clear();
                    }
                    r
                }
            }
            InputAction::CreateSymlink(target) => {
                let link_path = self.current.join(name);
                #[cfg(unix)]
                {
                    std::os::unix::fs::symlink(&target, &link_path).map_err(|e| RustyError::io(&link_path, e))
                }
                #[cfg(not(unix))]
                {
                    Err(RustyError::invalid("Symlink creation only supported on Unix"))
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
            let dest_dir = self.current.clone();
            if is_cut {
                self.clipboard = Clipboard::Empty;
            }
            self.transfer_paths(items, dest_dir, is_cut);
            return;
        }
        if is_cut {
            self.clipboard = Clipboard::Empty;
        }
        self.status = format!("Pasted {} item(s)", items.len());
        if let Err(e) = self.load() {
            self.set_error(e);
        }
        self.sync_active_tab();
        if self.search_recursive {
            self.refresh_recursive_search();
        }
    }

    pub fn transfer_paths(&mut self, items: Vec<PathBuf>, dest_dir: PathBuf, is_move: bool) {
        if items.is_empty() || self.is_remote() {
            return;
        }
        let mut resolved = Vec::new();
        let mut remaining = items.into_iter();
        while let Some(src) = remaining.next() {
            let Some(fname) = src.file_name() else { continue; };
            let dest = dest_dir.join(fname);
            if src == dest {
                continue;
            }
            if dest.exists() {
                self.conflict_dialog = Some(ConflictPrompt {
                    src,
                    dest,
                    dest_dir,
                    is_move,
                    apply_to_all: false,
                    remaining: remaining.collect(),
                    resolved,
                });
                return;
            }
            resolved.push(PendingTransfer {
                src,
                dest_dir: dest_dir.clone(),
                is_move,
                overwrite: false,
                custom_dest: None,
            });
        }
        let label = if is_move { "Moving" } else { "Copying" }.to_string();
        self.start_background_transfer(resolved, label);
    }

    pub fn resolve_conflict(&mut self, choice: ConflictResolution) {
        let Some(mut prompt) = self.conflict_dialog.take() else { return; };
        let apply_choice = |src: PathBuf, dest_dir: &Path, is_move: bool, c: ConflictResolution, out: &mut Vec<PendingTransfer>| {
            let Some(fname) = src.file_name() else { return; };
            let dest = dest_dir.join(fname);
            match c {
                ConflictResolution::Skip => {}
                ConflictResolution::Replace => {
                    out.push(PendingTransfer {
                        src,
                        dest_dir: dest_dir.to_path_buf(),
                        is_move,
                        overwrite: true,
                        custom_dest: None,
                    });
                }
                ConflictResolution::KeepBoth => {
                    let unique = unique_dest_path(&dest);
                    out.push(PendingTransfer {
                        src,
                        dest_dir: dest_dir.to_path_buf(),
                        is_move,
                        overwrite: false,
                        custom_dest: Some(unique),
                    });
                }
            }
        };

        apply_choice(prompt.src, &prompt.dest_dir, prompt.is_move, choice, &mut prompt.resolved);

        let mut iter = prompt.remaining.into_iter();
        while let Some(src) = iter.next() {
            let Some(fname) = src.file_name() else { continue; };
            let dest = prompt.dest_dir.join(fname);
            if src == dest {
                continue;
            }
            if dest.exists() {
                if prompt.apply_to_all {
                    apply_choice(src, &prompt.dest_dir, prompt.is_move, choice, &mut prompt.resolved);
                } else {
                    self.conflict_dialog = Some(ConflictPrompt {
                        src,
                        dest,
                        dest_dir: prompt.dest_dir,
                        is_move: prompt.is_move,
                        apply_to_all: false,
                        remaining: iter.collect(),
                        resolved: prompt.resolved,
                    });
                    return;
                }
            } else {
                prompt.resolved.push(PendingTransfer {
                    src,
                    dest_dir: prompt.dest_dir.clone(),
                    is_move: prompt.is_move,
                    overwrite: false,
                    custom_dest: None,
                });
            }
        }

        let label = if prompt.is_move { "Moving" } else { "Copying" }.to_string();
        self.start_background_transfer(prompt.resolved, label);
    }

    pub fn start_background_transfer(&mut self, tasks: Vec<PendingTransfer>, label: String) {
        if tasks.is_empty() {
            self.status = "No items transferred".to_string();
            return;
        }
        let total_items = tasks.len();
        let from_dir = tasks
            .first()
            .and_then(|t| t.src.parent())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let to_dir = tasks
            .first()
            .map(|t| t.dest_dir.display().to_string())
            .unwrap_or_default();

        truncate_transfer_results();
        if write_transfer_queue(&label, &from_dir, &to_dir, &tasks).is_ok() {
            clear_transfer_ctrl();
            if let Some(pid) = spawn_detached_transfer_worker() {
                let now = Instant::now();
                let (_tx, rx) = mpsc::channel();
                self.file_op = Some(FileOpProgress {
                    label,
                    from_dir,
                    to_dir,
                    done: 0,
                    total: total_items,
                    bytes_done: 0,
                    bytes_total: 0,
                    current: String::new(),
                    started_at: now,
                    elapsed_offset_secs: 0,
                    last_sample_at: now,
                    last_sample_bytes: 0,
                    speed_bps: 0.0,
                    speed_history: Vec::new(),
                    paused: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    minimized: false,
                    detached: true,
                    worker_pid: pid,
                    rx,
                });
                return;
            }
        }

        // Fallback: in-process thread if worker spawn unavailable
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_bg = cancel.clone();
        let paused = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let paused_bg = paused.clone();
        let (tx, rx) = mpsc::channel();
        let now = Instant::now();
        self.file_op = Some(FileOpProgress {
            label,
            from_dir,
            to_dir,
            done: 0,
            total: total_items,
            bytes_done: 0,
            bytes_total: 0,
            current: String::new(),
            started_at: now,
            elapsed_offset_secs: 0,
            last_sample_at: now,
            last_sample_bytes: 0,
            speed_bps: 0.0,
            speed_history: Vec::new(),
            paused,
            cancel,
            minimized: false,
            detached: false,
            worker_pid: 0,
            rx,
        });

        std::thread::spawn(move || {
            let (total_files, total_bytes) = scan_tasks_totals(&tasks);
            let total_count = total_files.max(total_items);
            let mut files_done = 0usize;
            let mut bytes_done = 0u64;
            let mut undo_records = Vec::new();
            let mut err_msg = None;
            let mut last_emit = Instant::now();
            let all_tasks = tasks.clone();
            let mut logged_rest = false;

            for (idx, t) in tasks.into_iter().enumerate() {
                if cancel_bg.load(Ordering::Relaxed) {
                    for rem in &all_tasks[idx..] {
                        let d = rem.custom_dest.clone().unwrap_or_else(|| {
                            rem.dest_dir.join(rem.src.file_name().unwrap_or_default())
                        });
                        append_transfer_result("Cancelled", &rem.src, &d, "");
                    }
                    logged_rest = true;
                    break;
                }
                let final_dest = t.custom_dest.clone().unwrap_or_else(|| {
                    t.dest_dir.join(t.src.file_name().unwrap_or_default())
                });
                let res = transfer_single_task(
                    &t.src,
                    &final_dest,
                    t.is_move,
                    t.overwrite,
                    &paused_bg,
                    &cancel_bg,
                    &mut files_done,
                    &mut bytes_done,
                    total_count,
                    total_bytes,
                    &mut last_emit,
                    &tx,
                );
                if cancel_bg.load(Ordering::Relaxed) {
                    append_transfer_result("Cancelled", &t.src, &final_dest, "");
                    for rem in &all_tasks[idx + 1..] {
                        let d = rem.custom_dest.clone().unwrap_or_else(|| {
                            rem.dest_dir.join(rem.src.file_name().unwrap_or_default())
                        });
                        append_transfer_result("Cancelled", &rem.src, &d, "");
                    }
                    logged_rest = true;
                    break;
                }
                match res {
                    Ok(()) => {
                        append_transfer_result("Done", &t.src, &final_dest, "");
                        undo_records.push((t.src, final_dest, t.is_move));
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        append_transfer_result("Error", &t.src, &final_dest, &msg);
                        if err_msg.is_none() {
                            err_msg = Some(msg);
                        }
                    }
                }
            }
            let _ = logged_rest;
            let _ = tx.send(FileOpUpdate {
                done: total_count,
                total: total_count,
                bytes_done,
                bytes_total: total_bytes,
                current: String::new(),
                finished: true,
                error: err_msg,
                undo_records,
            });
        });
    }

    pub fn attach_or_resume_transfer(&mut self) {
        if let Some(st) = read_transfer_status() {
            if !st.finished && st.pid > 0 && is_pid_alive(st.pid) {
                let now = Instant::now();
                let now_epoch = SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let elapsed_off = now_epoch.saturating_sub(st.started_epoch);
                let (_tx, rx) = mpsc::channel();
                self.file_op = Some(FileOpProgress {
                    label: st.label,
                    from_dir: st.from_dir,
                    to_dir: st.to_dir,
                    done: st.done,
                    total: st.total,
                    bytes_done: st.bytes_done,
                    bytes_total: st.bytes_total,
                    current: st.current,
                    started_at: now,
                    elapsed_offset_secs: elapsed_off,
                    last_sample_at: now,
                    last_sample_bytes: st.bytes_done,
                    speed_bps: 0.0,
                    speed_history: Vec::new(),
                    paused: Arc::new(std::sync::atomic::AtomicBool::new(st.paused)),
                    cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    minimized: false,
                    detached: true,
                    worker_pid: st.pid,
                    rx,
                });
                return;
            }
        }
        if let Some((label, from_dir, to_dir, tasks)) = read_transfer_queue() {
            if !tasks.is_empty() {
                clear_transfer_ctrl();
                if let Some(pid) = spawn_detached_transfer_worker() {
                    let now = Instant::now();
                    let (_tx, rx) = mpsc::channel();
                    self.file_op = Some(FileOpProgress {
                        label,
                        from_dir,
                        to_dir,
                        done: 0,
                        total: tasks.len(),
                        bytes_done: 0,
                        bytes_total: 0,
                        current: String::new(),
                        started_at: now,
                        elapsed_offset_secs: 0,
                        last_sample_at: now,
                        last_sample_bytes: 0,
                        speed_bps: 0.0,
                        speed_history: Vec::new(),
                        paused: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        minimized: false,
                        detached: true,
                        worker_pid: pid,
                        rx,
                    });
                }
            }
        }
    }

    pub fn open_transfer_queue(&mut self) {
        self.dialog = Dialog::TransferQueue;
    }

    pub fn resume_transfer_queue(&mut self) {
        if self.file_op.is_some() {
            if let Some(op) = &mut self.file_op {
                op.minimized = false;
                op.paused.store(false, Ordering::Relaxed);
                if op.detached {
                    send_transfer_ctrl("resume");
                }
            }
            self.dialog = Dialog::None;
            return;
        }
        self.attach_or_resume_transfer();
        self.dialog = Dialog::None;
    }

    pub fn poll_file_op(&mut self) -> bool {
        let Some(op) = &mut self.file_op else { return false; };
        if op.detached {
            let mut finished = false;
            let mut err_opt: Option<String> = None;
            let mut completed_items = 0usize;
            if let Some(st) = read_transfer_status() {
                op.label = st.label;
                op.from_dir = st.from_dir;
                op.to_dir = st.to_dir;
                op.done = st.done;
                op.total = st.total;
                op.bytes_done = st.bytes_done;
                op.bytes_total = st.bytes_total;
                if !st.current.is_empty() {
                    op.current = st.current;
                }
                op.paused.store(st.paused, Ordering::Relaxed);
                completed_items = st.done;
                if st.finished {
                    finished = true;
                    if !st.error.is_empty() {
                        err_opt = Some(st.error);
                    }
                }
            } else if op.worker_pid > 0 && !is_pid_alive(op.worker_pid) && op.started_at.elapsed() > Duration::from_secs(2) {
                finished = true;
            }

            let dt = op.last_sample_at.elapsed().as_secs_f64();
            if dt >= 0.25 {
                let delta = op.bytes_done.saturating_sub(op.last_sample_bytes);
                let inst_bps = delta as f64 / dt;
                op.speed_bps = if op.speed_bps == 0.0 {
                    inst_bps
                } else {
                    op.speed_bps * 0.6 + inst_bps * 0.4
                };
                op.speed_history.push((op.speed_bps / (1024.0 * 1024.0)) as f32);
                if op.speed_history.len() > 60 {
                    op.speed_history.remove(0);
                }
                op.last_sample_at = Instant::now();
                op.last_sample_bytes = op.bytes_done;
            }

            if finished {
                self.file_op = None;
                if let Some(p) = transfer_status_path() {
                    let _ = fs::remove_file(p);
                }
                if let Some(err) = err_opt {
                    self.set_error(RustyError::invalid(err));
                } else {
                    self.status = format!("Completed {} item(s)", completed_items);
                }
                let _ = self.load();
                if self.dual_pane {
                    self.load_secondary();
                }
            }
            return true;
        }

        let mut changed = false;
        let mut finished_update: Option<FileOpUpdate> = None;
        while let Ok(upd) = op.rx.try_recv() {
            changed = true;
            op.done = upd.done;
            op.total = upd.total;
            op.bytes_done = upd.bytes_done;
            op.bytes_total = upd.bytes_total;
            if !upd.current.is_empty() {
                op.current = upd.current.clone();
            }
            if upd.finished {
                finished_update = Some(upd);
            }
        }
        let dt = op.last_sample_at.elapsed().as_secs_f64();
        if dt >= 0.25 {
            let delta = op.bytes_done.saturating_sub(op.last_sample_bytes);
            let inst_bps = delta as f64 / dt;
            op.speed_bps = if op.speed_bps == 0.0 {
                inst_bps
            } else {
                op.speed_bps * 0.6 + inst_bps * 0.4
            };
            op.speed_history.push((op.speed_bps / (1024.0 * 1024.0)) as f32);
            if op.speed_history.len() > 60 {
                op.speed_history.remove(0);
            }
            op.last_sample_at = Instant::now();
            op.last_sample_bytes = op.bytes_done;
        }
        if let Some(upd) = finished_update {
            self.file_op = None;
            if let Some(err) = upd.error {
                self.set_error(RustyError::invalid(err));
            } else {
                let count = upd.undo_records.len();
                if !upd.undo_records.is_empty() {
                    self.undo_stack.push(UndoRecord::Batch(upd.undo_records));
                    self.redo_stack.clear();
                }
                self.status = format!("Completed {} item(s)", count);
            }
            let _ = self.load();
            if self.dual_pane {
                self.load_secondary();
            }
        }
        changed
    }

    pub fn undo(&mut self) {
        let Some(rec) = self.undo_stack.pop() else {
            self.status = "Nothing to undo".to_string();
            return;
        };
        match rec {
            UndoRecord::Rename { from, to } => {
                if let Err(e) = fs::rename(&to, &from) {
                    self.set_error(RustyError::io(&to, e));
                } else {
                    self.redo_stack.push(UndoRecord::Rename { from: from.clone(), to });
                    self.status = format!("Undid rename -> {}", from.display());
                    let _ = self.load();
                }
            }
            UndoRecord::Created(p) => {
                let res = if p.is_dir() { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
                if let Err(e) = res {
                    self.set_error(RustyError::io(&p, e));
                } else {
                    self.status = format!("Undid create {}", p.display());
                    let _ = self.load();
                }
            }
            UndoRecord::Batch(items) => {
                let mut undone = 0usize;
                for (src, dest, is_move) in items.iter().rev() {
                    if *is_move {
                        if let Some(parent) = src.parent() {
                            if crate::move_path(dest, parent, false).is_ok() {
                                undone += 1;
                            }
                        }
                    } else if trash_path(dest).is_ok() {
                        undone += 1;
                    }
                }
                self.redo_stack.push(UndoRecord::Batch(items));
                self.status = format!("Undid {} item(s)", undone);
                let _ = self.load();
                if self.dual_pane { self.load_secondary(); }
            }
        }
    }

    pub fn redo(&mut self) {
        let Some(rec) = self.redo_stack.pop() else {
            self.status = "Nothing to redo".to_string();
            return;
        };
        match rec {
            UndoRecord::Rename { from, to } => {
                if let Err(e) = fs::rename(&from, &to) {
                    self.set_error(RustyError::io(&from, e));
                } else {
                    self.undo_stack.push(UndoRecord::Rename { from, to: to.clone() });
                    self.status = format!("Redid rename -> {}", to.display());
                    let _ = self.load();
                }
            }
            UndoRecord::Created(_) => {}
            UndoRecord::Batch(items) => {
                let mut redone = 0usize;
                for (src, dest, is_move) in &items {
                    if *is_move {
                        if let Some(parent) = dest.parent() {
                            if crate::move_path(src, parent, false).is_ok() {
                                redone += 1;
                            }
                        }
                    } else if let Some(parent) = dest.parent() {
                        if crate::copy_path(src, parent, true, false).is_ok() {
                            redone += 1;
                        }
                    }
                }
                self.undo_stack.push(UndoRecord::Batch(items));
                self.status = format!("Redid {} item(s)", redone);
                let _ = self.load();
                if self.dual_pane { self.load_secondary(); }
            }
        }
    }

    pub fn sync_active_tab(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.current = self.current.clone();
            tab.history = self.history.clone();
            tab.history_index = self.history_index;
            tab.view_mode = self.view_mode;
            tab.title = self.current.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| self.current.to_string_lossy().into_owned());
        }
    }

    pub fn new_tab(&mut self, path: PathBuf) {
        self.sync_active_tab();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let title = path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        self.tabs.push(TabState {
            id,
            title,
            current: path.clone(),
            history: vec![path.clone()],
            history_index: 0,
            view_mode: self.view_mode,
        });
        self.active_tab = self.tabs.len() - 1;
        self.navigate(path);
    }

    pub fn switch_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() || idx == self.active_tab { return; }
        self.sync_active_tab();
        self.active_tab = idx;
        let tab = self.tabs[idx].clone();
        self.current = tab.current.clone();
        self.local_current = tab.current;
        self.history = tab.history;
        self.history_index = tab.history_index;
        self.view_mode = tab.view_mode;
        self.path_input = self.location_label();
        let _ = self.load();
    }

    pub fn close_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() { return; }
        self.tabs.remove(idx);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        let tab = self.tabs[self.active_tab].clone();
        self.current = tab.current.clone();
        self.local_current = tab.current;
        self.history = tab.history;
        self.history_index = tab.history_index;
        self.view_mode = tab.view_mode;
        self.path_input = self.location_label();
        let _ = self.load();
    }

    pub fn toggle_dual_pane(&mut self) {
        self.dual_pane = !self.dual_pane;
        if self.dual_pane {
            self.secondary_path = self.current.clone();
            self.secondary_history = vec![self.secondary_path.clone()];
            self.secondary_history_index = 0;
            self.secondary_search.clear();
            self.load_secondary();
        }
    }

    pub fn navigate_secondary(&mut self, path: PathBuf) {
        if path == self.secondary_path {
            return;
        }
        self.secondary_history.truncate(self.secondary_history_index + 1);
        self.secondary_history.push(path.clone());
        self.secondary_history_index = self.secondary_history.len() - 1;
        self.secondary_path = path;
        self.secondary_selected = None;
        self.load_secondary();
    }

    pub fn go_back_secondary(&mut self) {
        if self.secondary_history_index > 0 {
            self.secondary_history_index -= 1;
            self.secondary_path = self.secondary_history[self.secondary_history_index].clone();
            self.secondary_selected = None;
            self.load_secondary();
        }
    }

    pub fn go_forward_secondary(&mut self) {
        if self.secondary_history_index + 1 < self.secondary_history.len() {
            self.secondary_history_index += 1;
            self.secondary_path = self.secondary_history[self.secondary_history_index].clone();
            self.secondary_selected = None;
            self.load_secondary();
        }
    }

    pub fn go_up_secondary(&mut self) {
        if let Some(p) = self.secondary_path.parent().map(|p| p.to_path_buf()) {
            self.navigate_secondary(p);
        }
    }

    pub fn load_secondary(&mut self) {
        if is_slow_fs_path(&self.secondary_path) {
            self.secondary_dir_load_id = self.secondary_dir_load_id.wrapping_add(1);
            let load_id = self.secondary_dir_load_id;
            self.secondary_meta_scan_id = self.secondary_meta_scan_id.wrapping_add(1);
            self.secondary_active_scan
                .store(self.secondary_meta_scan_id, Ordering::SeqCst);
            self.secondary_meta_rx = None;
            let path_bg = self.secondary_path.clone();
            let (tx, rx) = mpsc::channel();
            self.secondary_dir_load_rx = Some(rx);
            std::thread::spawn(move || {
                let starred = BTreeSet::new();
                let res = Self::read_local_entries(&path_bg, &starred);
                let _ = tx.send((load_id, path_bg, res));
            });
            return;
        }
        self.secondary_dir_load_rx = None;
        match Self::read_local_entries(&self.secondary_path, &BTreeSet::new()) {
            Ok(mut items) => {
                items.sort_by(|a, b| {
                    b.is_dir
                        .cmp(&a.is_dir)
                        .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                self.secondary_entries = items;
                self.start_secondary_metadata_scan();
            }
            Err(_) => {
                self.secondary_entries.clear();
                self.secondary_meta_rx = None;
            }
        }
    }

    fn start_secondary_metadata_scan(&mut self) {
        self.secondary_meta_scan_id = self.secondary_meta_scan_id.wrapping_add(1);
        let scan_id = self.secondary_meta_scan_id;
        self.secondary_active_scan.store(scan_id, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel::<MetaUpdate>();
        self.secondary_meta_rx = Some(rx);
        let paths: Vec<(PathBuf, bool)> = self
            .secondary_entries
            .iter()
            .map(|e| (e.path.clone(), e.is_dir))
            .collect();
        let cache = self.folder_size_cache.clone();
        let active = self.secondary_active_scan.clone();
        let slow_fs = is_slow_fs_path(&self.secondary_path);
        std::thread::spawn(move || {
            let workers = if slow_fs { 2usize } else { 4usize };
            let mut idx = 0usize;
            let mut handles = Vec::new();
            for _ in 0..workers {
                let tx = tx.clone();
                let active = active.clone();
                let cache = cache.clone();
                let mut chunk = Vec::new();
                let mut i = idx;
                while i < paths.len() {
                    chunk.push(paths[i].clone());
                    i += workers;
                }
                idx += 1;
                handles.push(std::thread::spawn(move || {
                    for (path, is_dir) in chunk {
                        if active.load(Ordering::SeqCst) != scan_id {
                            return;
                        }
                        let meta = fs::metadata(&path).ok();
                        let (size, accessed, created, mode) = if let Some(m) = &meta {
                            #[cfg(unix)]
                            let mode = {
                                use std::os::unix::fs::PermissionsExt;
                                Some(m.permissions().mode())
                            };
                            #[cfg(not(unix))]
                            let mode = None::<u32>;
                            (m.len(), m.accessed().ok(), m.created().ok(), mode)
                        } else {
                            (0, None, None, None)
                        };
                        let folder_size = if is_dir {
                            if slow_fs {
                                cache
                                    .get(&path)
                                    .filter(|(_, at)| at.elapsed() < Duration::from_secs(300))
                                    .map(|(sz, _)| *sz)
                            } else if let Some((cached, at)) = cache.get(&path) {
                                if at.elapsed() < Duration::from_secs(30) {
                                    Some(*cached)
                                } else {
                                    Some(compute_dir_size(&path, &active, scan_id, 2, 20_000))
                                }
                            } else {
                                Some(compute_dir_size(&path, &active, scan_id, 2, 20_000))
                            }
                        } else {
                            None
                        };
                        if active.load(Ordering::SeqCst) != scan_id {
                            return;
                        }
                        let _ = tx.send(MetaUpdate {
                            scan_id,
                            path,
                            size,
                            accessed,
                            created,
                            mode,
                            folder_size,
                        });
                    }
                }));
            }
            drop(tx);
            for h in handles {
                let _ = h.join();
            }
        });
    }

    pub fn refresh_recursive_search(&mut self) {
        if !self.search_recursive || self.search.trim().is_empty() || self.is_remote() {
            self.recursive_results.clear();
            return;
        }
        let needle = self.search.trim().to_ascii_lowercase();
        let mut results = Vec::new();
        let mut stack = vec![self.current.clone()];
        let mut visited = 0usize;
        while let Some(dir) = stack.pop() {
            let Ok(rd) = fs::read_dir(&dir) else { continue; };
            for entry in rd.flatten() {
                visited += 1;
                if visited > 15000 || results.len() >= 500 {
                    self.recursive_results = results;
                    return;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if !self.show_hidden && name.starts_with('.') {
                    continue;
                }
                let p = entry.path();
                let ft = entry.file_type().ok();
                let is_dir = ft.map(|t| t.is_dir()).unwrap_or(false);
                let is_symlink = ft.map(|t| t.is_symlink()).unwrap_or(false);
                if name.to_ascii_lowercase().contains(&needle) {
                    let md = entry.metadata().ok();
                    results.push(FileEntry {
                        name: p.strip_prefix(&self.current).unwrap_or(&p).to_string_lossy().into_owned(),
                        path: p.clone(),
                        is_dir,
                        is_symlink,
                        size: md.as_ref().map(|m| m.len()).unwrap_or(0),
                        modified: md.as_ref().and_then(|m| m.modified().ok()),
                        accessed: None,
                        created: None,
                        mode: None,
                        folder_size: None,
                        meta_loaded: true,
                        starred: false,
                    });
                }
                if is_dir && !is_symlink {
                    stack.push(p);
                }
            }
        }
        self.recursive_results = results;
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
            KeyAction::Undo => self.undo(),
            KeyAction::Redo => self.redo(),
            KeyAction::NewTab => self.new_tab(self.current.clone()),
            KeyAction::CloseTab => { let idx = self.active_tab; self.close_tab(idx); }
            KeyAction::ToggleDualPane => self.toggle_dual_pane(),
            KeyAction::QuickPreview => {
                if let Some(p) = self.selected.clone() {
                    self.dialog = Dialog::QuickPreview { path: p };
                }
            }
            KeyAction::Duplicate => self.duplicate_selected(),
            KeyAction::NavLeft => self.select_relative(-1),
            KeyAction::NavRight => self.select_relative(1),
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
            key_path: dialog.key_path.trim().to_string(),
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
            key_path: dialog.key_path.trim().to_string(),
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
        self.sync_active_tab();
        if self.search_recursive {
            self.refresh_recursive_search();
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
        self.sync_active_tab();
        if self.search_recursive {
            self.refresh_recursive_search();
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

pub fn percent_decode_str(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn unique_dest_path(dest: &Path) -> PathBuf {
    if !dest.exists() {
        return dest.to_path_buf();
    }
    let parent = dest.parent().unwrap_or(Path::new("."));
    let stem = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for idx in 1..10000 {
        let candidate = parent.join(format!("{} ({}){}", stem, idx, ext));
        if !candidate.exists() {
            return candidate;
        }
    }
    dest.to_path_buf()
}

fn scan_tasks_totals(tasks: &[PendingTransfer]) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut stack: Vec<PathBuf> = tasks.iter().map(|t| t.src.clone()).collect();
    while let Some(p) = stack.pop() {
        let Ok(md) = fs::symlink_metadata(&p) else { continue; };
        if md.is_dir() {
            if let Ok(rd) = fs::read_dir(&p) {
                for e in rd.flatten() {
                    stack.push(e.path());
                }
            }
        } else {
            files += 1;
            bytes = bytes.saturating_add(md.len());
        }
    }
    (files, bytes)
}

#[allow(clippy::too_many_arguments)]
fn transfer_single_task(
    src: &Path,
    dest: &Path,
    is_move: bool,
    overwrite: bool,
    paused: &Arc<std::sync::atomic::AtomicBool>,
    cancel: &Arc<std::sync::atomic::AtomicBool>,
    files_done: &mut usize,
    bytes_done: &mut u64,
    total_files: usize,
    total_bytes: u64,
    last_emit: &mut Instant,
    tx: &mpsc::Sender<FileOpUpdate>,
) -> Result<()> {
    use std::io::{Read, Write};
    if cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    while paused.load(Ordering::Relaxed) {
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(80));
    }

    if is_move && !dest.exists() {
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::rename(src, dest).is_ok() {
            let (f, b) = scan_path_size(dest);
            *files_done += f.max(1);
            *bytes_done = bytes_done.saturating_add(b);
            let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let _ = tx.send(FileOpUpdate {
                done: *files_done,
                total: total_files,
                bytes_done: *bytes_done,
                bytes_total: total_bytes,
                current: name,
                finished: false,
                error: None,
                undo_records: Vec::new(),
            });
            return Ok(());
        }
    }

    let md = fs::symlink_metadata(src).map_err(|e| RustyError::io(src, e))?;
    if md.is_dir() {
        fs::create_dir_all(dest).map_err(|e| RustyError::io(dest, e))?;
        let rd = fs::read_dir(src).map_err(|e| RustyError::io(src, e))?;
        for entry in rd.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let child_src = entry.path();
            let child_dest = dest.join(entry.file_name());
            if let Err(e) = transfer_single_task(
                &child_src,
                &child_dest,
                is_move,
                overwrite,
                paused,
                cancel,
                files_done,
                bytes_done,
                total_files,
                total_bytes,
                last_emit,
                tx,
            ) {
                append_transfer_result("Error", &child_src, &child_dest, &e.to_string());
            }
        }
        if is_move && !cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_dir_all(src);
        }
        return Ok(());
    }

    if dest.exists() {
        if overwrite {
            if dest.is_dir() {
                fs::remove_dir_all(dest).map_err(|e| RustyError::io(dest, e))?;
            } else {
                fs::remove_file(dest).map_err(|e| RustyError::io(dest, e))?;
            }
        } else {
            return Err(RustyError::AlreadyExists(dest.to_path_buf()));
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| RustyError::io(parent, e))?;
    }

    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let _ = tx.send(FileOpUpdate {
        done: *files_done,
        total: total_files,
        bytes_done: *bytes_done,
        bytes_total: total_bytes,
        current: name.clone(),
        finished: false,
        error: None,
        undo_records: Vec::new(),
    });

    let mut reader = fs::File::open(src).map_err(|e| RustyError::io(src, e))?;
    let mut writer = fs::File::create(dest).map_err(|e| RustyError::io(dest, e))?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        while paused.load(Ordering::Relaxed) {
            if cancel.load(Ordering::Relaxed) {
                drop(writer);
                let _ = fs::remove_file(dest);
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        if cancel.load(Ordering::Relaxed) {
            drop(writer);
            let _ = fs::remove_file(dest);
            return Ok(());
        }
        let n = reader.read(&mut buf).map_err(|e| RustyError::io(src, e))?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n]).map_err(|e| RustyError::io(dest, e))?;
        *bytes_done = bytes_done.saturating_add(n as u64);
        if last_emit.elapsed() >= Duration::from_millis(60) {
            *last_emit = Instant::now();
            let _ = tx.send(FileOpUpdate {
                done: *files_done,
                total: total_files,
                bytes_done: *bytes_done,
                bytes_total: total_bytes,
                current: name.clone(),
                finished: false,
                error: None,
                undo_records: Vec::new(),
            });
        }
    }
    drop(writer);
    let _ = fs::set_permissions(dest, md.permissions());
    *files_done += 1;
    if is_move {
        let _ = fs::remove_file(src);
    }
    let _ = tx.send(FileOpUpdate {
        done: *files_done,
        total: total_files,
        bytes_done: *bytes_done,
        bytes_total: total_bytes,
        current: name,
        finished: false,
        error: None,
        undo_records: Vec::new(),
    });
    Ok(())
}

fn scan_path_size(p: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut stack = vec![p.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(md) = fs::symlink_metadata(&cur) else { continue; };
        if md.is_dir() {
            if let Ok(rd) = fs::read_dir(&cur) {
                for e in rd.flatten() {
                    stack.push(e.path());
                }
            }
        } else {
            files += 1;
            bytes = bytes.saturating_add(md.len());
        }
    }
    (files, bytes)
}

fn transfer_queue_path() -> Option<PathBuf> {
    Some(config_dir()?.join("transfer_queue.tsv"))
}
fn transfer_status_path() -> Option<PathBuf> {
    Some(config_dir()?.join("transfer_status.tsv"))
}
fn transfer_results_path() -> Option<PathBuf> {
    Some(config_dir()?.join("transfer_results.tsv"))
}

#[derive(Debug, Clone)]
pub struct TransferFileEntry {
    pub src: PathBuf,
    pub dest: PathBuf,
    pub status: String,
    pub error: String,
}

pub fn truncate_transfer_results() {
    if let Some(path) = transfer_results_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, "");
    }
}

pub fn clear_transfer_results() {
    if let Some(path) = transfer_results_path() {
        let _ = fs::remove_file(path);
    }
}

pub fn append_transfer_result(status: &str, src: &Path, dest: &Path, error: &str) {
    use std::io::Write;
    let Some(path) = transfer_results_path() else { return; };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let line = format!(
            "{}\t{}\t{}\t{}\n",
            esc(status),
            esc(&src.to_string_lossy()),
            esc(&dest.to_string_lossy()),
            esc(error)
        );
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn read_transfer_results() -> Vec<TransferFileEntry> {
    let Some(path) = transfer_results_path() else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 4 {
            continue;
        }
        out.push(TransferFileEntry {
            status: unesc(cols[0]),
            src: PathBuf::from(unesc(cols[1])),
            dest: PathBuf::from(unesc(cols[2])),
            error: unesc(cols[3]),
        });
    }
    out
}
fn transfer_ctrl_path() -> Option<PathBuf> {
    Some(config_dir()?.join("transfer_ctrl"))
}

pub fn send_transfer_ctrl(cmd: &str) {
    let Some(dir) = config_dir() else { return; };
    let _ = fs::create_dir_all(&dir);
    if let Some(p) = transfer_ctrl_path() {
        let _ = fs::write(p, cmd);
    }
}

fn clear_transfer_ctrl() {
    if let Some(p) = transfer_ctrl_path() {
        let _ = fs::remove_file(p);
    }
}

fn write_transfer_queue(label: &str, from_dir: &str, to_dir: &str, tasks: &[PendingTransfer]) -> std::io::Result<()> {
    let Some(dir) = config_dir() else {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no config dir"));
    };
    fs::create_dir_all(&dir)?;
    let Some(path) = transfer_queue_path() else {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no queue path"));
    };
    let mut lines = Vec::with_capacity(tasks.len() + 1);
    lines.push(format!("{}\t{}\t{}", esc(label), esc(from_dir), esc(to_dir)));
    for t in tasks {
        let final_dest = t.custom_dest.clone().unwrap_or_else(|| {
            t.dest_dir.join(t.src.file_name().unwrap_or_default())
        });
        lines.push(format!(
            "{}\t{}\t{}\t{}",
            esc(&t.src.to_string_lossy()),
            esc(&final_dest.to_string_lossy()),
            if t.is_move { "1" } else { "0" },
            if t.overwrite { "1" } else { "0" }
        ));
    }
    fs::write(path, lines.join("\n"))
}

pub fn clear_transfer_queue() {
    if let Some(p) = transfer_queue_path() {
        let _ = fs::remove_file(p);
    }
    if let Some(p) = transfer_status_path() {
        let _ = fs::remove_file(p);
    }
    clear_transfer_ctrl();
}

pub fn remove_transfer_queue_item(idx: usize) {
    let Some((label, from_dir, to_dir, mut tasks)) = read_transfer_queue() else {
        return;
    };
    if idx < tasks.len() {
        tasks.remove(idx);
    }
    if tasks.is_empty() {
        clear_transfer_queue();
    } else {
        let _ = write_transfer_queue(&label, &from_dir, &to_dir, &tasks);
    }
}

pub fn read_transfer_queue() -> Option<(String, String, String, Vec<PendingTransfer>)> {
    let path = transfer_queue_path()?;
    let text = fs::read_to_string(&path).ok()?;
    let mut lines = text.lines();
    let header = lines.next()?;
    let hp: Vec<&str> = header.split('\t').collect();
    if hp.len() < 3 {
        return None;
    }
    let label = unesc(hp[0]);
    let from_dir = unesc(hp[1]);
    let to_dir = unesc(hp[2]);
    let mut tasks = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() >= 4 {
            let src = PathBuf::from(unesc(cols[0]));
            let dest = PathBuf::from(unesc(cols[1]));
            let is_move = cols[2] == "1";
            let overwrite = cols[3] == "1";
            let dest_dir = dest.parent().unwrap_or(Path::new(".")).to_path_buf();
            tasks.push(PendingTransfer {
                src,
                dest_dir,
                is_move,
                overwrite,
                custom_dest: Some(dest),
            });
        }
    }
    Some((label, from_dir, to_dir, tasks))
}

struct DetachedTransferStatus {
    pid: u32,
    label: String,
    from_dir: String,
    to_dir: String,
    done: usize,
    total: usize,
    bytes_done: u64,
    bytes_total: u64,
    current: String,
    started_epoch: u64,
    paused: bool,
    finished: bool,
    error: String,
}

pub fn read_transfer_current() -> Option<(String, bool, bool)> {
    let st = read_transfer_status()?;
    Some((st.current, st.paused, st.finished))
}

fn read_transfer_status() -> Option<DetachedTransferStatus> {
    let path = transfer_status_path()?;
    let text = fs::read_to_string(path).ok()?;
    let cols: Vec<&str> = text.trim_end_matches('\n').split('\t').collect();
    if cols.len() < 13 {
        return None;
    }
    Some(DetachedTransferStatus {
        pid: cols[0].parse().ok()?,
        label: unesc(cols[1]),
        from_dir: unesc(cols[2]),
        to_dir: unesc(cols[3]),
        done: cols[4].parse().unwrap_or(0),
        total: cols[5].parse().unwrap_or(0),
        bytes_done: cols[6].parse().unwrap_or(0),
        bytes_total: cols[7].parse().unwrap_or(0),
        current: unesc(cols[8]),
        started_epoch: cols[9].parse().unwrap_or(0),
        paused: cols[10] == "1",
        finished: cols[11] == "1",
        error: unesc(cols[12]),
    })
}

fn write_transfer_status(st: &DetachedTransferStatus) {
    let Some(path) = transfer_status_path() else { return; };
    let tmp = path.with_extension("tsv.tmp");
    let data = format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        st.pid,
        esc(&st.label),
        esc(&st.from_dir),
        esc(&st.to_dir),
        st.done,
        st.total,
        st.bytes_done,
        st.bytes_total,
        esc(&st.current),
        st.started_epoch,
        if st.paused { "1" } else { "0" },
        if st.finished { "1" } else { "0" },
        esc(&st.error),
    );
    if fs::write(&tmp, data).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

fn is_pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{}", pid)).exists()
}

fn spawn_detached_transfer_worker() -> Option<u32> {
    if cfg!(test) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let exe_name = exe.file_name()?.to_string_lossy();
    if !exe_name.starts_with("rusty-files-gui") {
        return None;
    }
    // Use `setsid -f` when available so the worker is reparented to PID 1 and never leaves a zombie
    if let Ok(status) = std::process::Command::new("setsid")
        .arg("-f")
        .arg(&exe)
        .arg("--transfer-worker")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        if status.success() {
            return Some(0);
        }
    }
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--transfer-worker")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc_setsid();
                Ok(())
            });
        }
    }
    cmd.spawn().ok().map(|c| c.id())
}

#[cfg(unix)]
fn libc_setsid() {
    extern "C" {
        fn setsid() -> i32;
    }
    unsafe {
        let _ = setsid();
    }
}

pub fn run_transfer_worker() {
    let Some((label, from_dir, to_dir, tasks)) = read_transfer_queue() else {
        return;
    };
    if tasks.is_empty() {
        if let Some(p) = transfer_queue_path() {
            let _ = fs::remove_file(p);
        }
        return;
    }
    let pid = std::process::id();
    let started_epoch = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let paused = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<FileOpUpdate>();

    let mut st = DetachedTransferStatus {
        pid,
        label: label.clone(),
        from_dir: from_dir.clone(),
        to_dir: to_dir.clone(),
        done: 0,
        total: tasks.len(),
        bytes_done: 0,
        bytes_total: 0,
        current: "Scanning files...".to_string(),
        started_epoch,
        paused: false,
        finished: false,
        error: String::new(),
    };
    write_transfer_status(&st);

    let (total_files, total_bytes) = scan_tasks_totals(&tasks);
    let total_count = total_files.max(tasks.len());
    st.total = total_count;
    st.bytes_total = total_bytes;
    st.current.clear();
    write_transfer_status(&st);

    let status_state = std::sync::Arc::new(std::sync::Mutex::new(st));
    let status_bg = status_state.clone();
    let paused_stat = paused.clone();
    let status_handle = std::thread::spawn(move || {
        let mut last_write = Instant::now() - Duration::from_secs(1);
        for upd in rx {
            {
                let mut guard = status_bg.lock().unwrap();
                guard.done = upd.done;
                guard.total = upd.total;
                guard.bytes_done = upd.bytes_done;
                guard.bytes_total = upd.bytes_total;
                if !upd.current.is_empty() {
                    guard.current = upd.current;
                }
                guard.paused = paused_stat.load(Ordering::Relaxed);
                if last_write.elapsed() >= Duration::from_millis(80) || upd.finished {
                    write_transfer_status(&guard);
                    last_write = Instant::now();
                }
            }
        }
    });

    let paused_bg = paused.clone();
    let cancel_bg = cancel.clone();
    let ctrl_handle = std::thread::spawn(move || loop {
        if let Some(cp) = transfer_ctrl_path() {
            if let Ok(cmd) = fs::read_to_string(&cp) {
                let c = cmd.trim();
                if c == "pause" {
                    paused_bg.store(true, Ordering::Relaxed);
                } else if c == "resume" {
                    paused_bg.store(false, Ordering::Relaxed);
                } else if c == "cancel" {
                    cancel_bg.store(true, Ordering::Relaxed);
                    break;
                }
                let _ = fs::remove_file(&cp);
            }
        }
        if cancel_bg.load(Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    });

    let mut files_done = 0usize;
    let mut bytes_done = 0u64;
    let mut last_emit = Instant::now();
    let mut remaining = tasks.clone();
    let mut rest_logged = false;

    for t in tasks {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let final_dest = t.custom_dest.clone().unwrap_or_else(|| {
            t.dest_dir.join(t.src.file_name().unwrap_or_default())
        });
        let res = transfer_single_task(
            &t.src,
            &final_dest,
            t.is_move,
            t.overwrite,
            &paused,
            &cancel,
            &mut files_done,
            &mut bytes_done,
            total_count,
            total_bytes,
            &mut last_emit,
            &tx,
        );
        if cancel.load(Ordering::Relaxed) {
            for rem in &remaining {
                let d = rem.custom_dest.clone().unwrap_or_else(|| {
                    rem.dest_dir.join(rem.src.file_name().unwrap_or_default())
                });
                append_transfer_result("Cancelled", &rem.src, &d, "");
            }
            rest_logged = true;
            break;
        }
        if let Err(e) = res {
            let msg = e.to_string();
            append_transfer_result("Error", &t.src, &final_dest, &msg);
            if !remaining.is_empty() {
                remaining.remove(0);
                let _ = write_transfer_queue(&label, &from_dir, &to_dir, &remaining);
            }
            let mut guard = status_state.lock().unwrap();
            guard.error = msg;
            continue;
        }
        append_transfer_result("Done", &t.src, &final_dest, "");
        if !remaining.is_empty() {
            remaining.remove(0);
            let _ = write_transfer_queue(&label, &from_dir, &to_dir, &remaining);
        }
    }
    if cancel.load(Ordering::Relaxed) && !rest_logged {
        for rem in &remaining {
            let d = rem.custom_dest.clone().unwrap_or_else(|| {
                rem.dest_dir.join(rem.src.file_name().unwrap_or_default())
            });
            append_transfer_result("Cancelled", &rem.src, &d, "");
        }
    }

    drop(tx);
    let _ = status_handle.join();
    cancel.store(true, Ordering::Relaxed);
    let _ = ctrl_handle.join();
    if let Some(p) = transfer_queue_path() {
        let _ = fs::remove_file(p);
    }
    {
        let mut guard = status_state.lock().unwrap();
        guard.done = files_done;
        guard.bytes_done = bytes_done;
        guard.paused = false;
        guard.finished = true;
        write_transfer_status(&guard);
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
        for _ in 0..100 {
            app.poll_file_op();
            if app.file_op.is_none() { break; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(root.join("work/b.txt").exists());

        app.selected = Some(root.join("work/b.txt"));
        app.request_delete_selected();
        app.confirm_delete();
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
