pub mod ftp;
pub mod sftp;
pub mod smb;

use crate::error::{Result, RustyError};
use std::fmt;
use std::io::{Read, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Sftp,
    Ftp,
    Smb,
}

impl Protocol {
    pub fn default_port(self) -> u16 {
        match self {
            Protocol::Sftp => 22,
            Protocol::Ftp => 21,
            Protocol::Smb => 445,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Protocol::Sftp => "SFTP",
            Protocol::Ftp => "FTP",
            Protocol::Smb => "SMB",
        }
    }
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub share: String,
    pub secure_ftp: bool,
    /// Optional SSH private key file path (SFTP only; empty = password/agent/defaults).
    pub key_path: String,
}

impl ConnectionConfig {
    pub fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    pub fn display_name(&self) -> String {
        let target = match self.protocol {
            Protocol::Smb => format!("//{}/{}", self.host, self.share),
            _ => format!("{}@{}:{}", self.username, self.host, self.port),
        };
        format!("{} {}", self.protocol, target)
    }
}

#[derive(Debug, Clone)]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<u64>,
}

pub trait RemoteFs {
    fn protocol(&self) -> Protocol;
    fn list(&mut self, path: &str) -> Result<Vec<RemoteEntry>>;
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>>;
    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<()>;
    fn mkdir(&mut self, path: &str) -> Result<()>;
    fn remove_file(&mut self, path: &str) -> Result<()>;
    fn remove_dir_recursive(&mut self, path: &str) -> Result<()>;
    fn rename(&mut self, from: &str, to: &str) -> Result<()>;

    /// Stream a remote file into `dest` without holding it all in memory.
    /// Default implementation buffers via `read_file`; backends should override
    /// for large-file safety.
    fn download_to(&mut self, remote: &str, dest: &mut dyn Write) -> Result<u64> {
        let data = self.read_file(remote)?;
        dest.write_all(&data)
            .map_err(|e| remote_error(format!("write local for {}", remote), e))?;
        Ok(data.len() as u64)
    }

    /// Stream `src` into a remote file without buffering it all in memory.
    /// Default implementation buffers via `write_file`; backends should
    /// override for large-file safety.
    fn upload_from(&mut self, src: &mut dyn Read, remote: &str) -> Result<u64> {
        let mut data = Vec::new();
        src.read_to_end(&mut data)
            .map_err(|e| remote_error(format!("read local for {}", remote), e))?;
        self.write_file(remote, &data)?;
        Ok(data.len() as u64)
    }
}

pub fn connect(config: &ConnectionConfig) -> Result<Box<dyn RemoteFs>> {
    match config.protocol {
        Protocol::Sftp => Ok(Box::new(sftp::SftpBackend::connect(config)?)),
        Protocol::Ftp => Ok(Box::new(ftp::FtpBackend::connect(config)?)),
        Protocol::Smb => Ok(Box::new(smb::SmbBackend::connect(config)?)),
    }
}

pub fn join_remote(base: &str, name: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        format!("/{}", name)
    } else {
        format!("{}/{}", base, name)
    }
}

pub fn parent_remote(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    let (parent, _) = trimmed.rsplit_once('/')?;
    if parent.is_empty() {
        Some("/".to_string())
    } else {
        Some(parent.to_string())
    }
}

pub fn parse_mlsd(lines: &[String], base: &str) -> Vec<RemoteEntry> {
    let mut entries = Vec::new();
    for line in lines {
        let Some((facts, name)) = line.split_once(' ') else {
            continue;
        };
        if name == "." || name == ".." {
            continue;
        }
        let mut is_dir = false;
        let mut size = 0;
        let mut modified = None;
        for fact in facts.split(';') {
            let Some((key, value)) = fact.split_once('=') else {
                continue;
            };
            match key.to_ascii_lowercase().as_str() {
                "type" => is_dir = value.eq_ignore_ascii_case("dir"),
                "size" => size = value.parse().unwrap_or(0),
                "modify" => modified = parse_mlsd_time(value),
                _ => {}
            }
        }
        entries.push(RemoteEntry {
            name: name.to_string(),
            path: join_remote(base, name),
            is_dir,
            size,
            modified,
        });
    }
    entries
}

fn parse_mlsd_time(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    if raw.len() < 12 {
        return None;
    }
    let year: i64 = raw[0..4].parse().ok()?;
    let month: i64 = raw[4..6].parse().ok()?;
    let day: i64 = raw[6..8].parse().ok()?;
    let hour: i64 = raw[8..10].parse().ok()?;
    let min: i64 = raw[10..12].parse().ok()?;
    let sec: i64 = if raw.len() >= 14 {
        raw[12..14].parse().unwrap_or(0)
    } else {
        0
    };
    let days = days_from_civil(year, month as u32, day as u32)?;
    Some((days * 86_400 + hour * 3600 + min * 60 + sec).max(0) as u64)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy as u64;
    Some(era * 146_097 + doe as i64 - 719_468)
}

pub fn parse_unix_list(lines: &[String], base: &str) -> Vec<RemoteEntry> {
    let mut entries = Vec::new();
    for line in lines {
        let mut parts = line.split_whitespace();
        let perms = match parts.next() {
            Some(p) => p,
            None => continue,
        };
        if !perms.starts_with(['d', '-', 'l']) {
            continue;
        }
        let is_dir = perms.starts_with('d');
        let _links = parts.next();
        let _owner = parts.next();
        let _group = parts.next();
        let size = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let month = parts.next();
        let day = parts.next();
        let time_or_year = parts.next();
        let name = parts.collect::<Vec<_>>().join(" ");
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        let name = name.split(" -> ").next().unwrap_or(&name).to_string();
        let _ = (month, day, time_or_year);
        entries.push(RemoteEntry {
            name: name.clone(),
            path: join_remote(base, &name),
            is_dir,
            size,
            modified: None,
        });
    }
    entries
}

pub fn remote_error(context: impl fmt::Display, error: impl fmt::Display) -> RustyError {
    RustyError::invalid(format!("{}: {}", context, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mlsd_entries() {
        let lines = vec![
            "type=dir;modify=20261229120000; docs".to_string(),
            "type=file;size=42;modify=20260101123045; a.txt".to_string(),
        ];
        let entries = parse_mlsd(&lines, "/home");
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir);
        assert_eq!(entries[0].path, "/home/docs");
        assert!(!entries[1].is_dir);
        assert_eq!(entries[1].size, 42);
        assert!(entries[1].modified.is_some());
    }

    #[test]
    fn parses_unix_listing() {
        let lines = vec![
            "drwxr-xr-x 2 user group 4096 Dec 29 12:00 My Docs".to_string(),
            "-rw-r--r-- 1 user group 123 Dec 28 10:11 note.txt".to_string(),
        ];
        let entries = parse_unix_list(&lines, "/");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "My Docs");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].size, 123);
    }

    #[test]
    fn path_helpers() {
        assert_eq!(join_remote("/", "a.txt"), "/a.txt");
        assert_eq!(join_remote("/home", "a.txt"), "/home/a.txt");
        assert_eq!(parent_remote("/home/a.txt"), Some("/home".to_string()));
        assert_eq!(parent_remote("/a.txt"), Some("/".to_string()));
        assert_eq!(parent_remote("/"), None);
    }
}
