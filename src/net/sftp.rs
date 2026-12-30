use crate::error::Result;
use crate::net::{join_remote, remote_error, ConnectionConfig, Protocol, RemoteEntry, RemoteFs};
use ssh2::{CheckResult, KnownHostFileKind, Session};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};

pub struct SftpBackend {
    _session: Session,
    sftp: ssh2::Sftp,
}

fn known_hosts_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".ssh").join("known_hosts"))
}

fn host_label(config: &ConnectionConfig) -> String {
    if config.port == 22 {
        config.host.clone()
    } else {
        format!("[{}]:{}", config.host, config.port)
    }
}

/// Verify the server host key against `~/.ssh/known_hosts` (trust-on-first-use).
/// A mismatched key aborts the connection (possible man-in-the-middle).
fn verify_host_key(session: &Session, config: &ConnectionConfig) -> Result<()> {
    let Some((key, key_type)) = session.host_key() else {
        return Err(remote_error("SFTP host key", "server did not provide a host key"));
    };
    let mut known = session
        .known_hosts()
        .map_err(|e| remote_error("SFTP known_hosts", e))?;
    let known_path = known_hosts_path();
    if let Some(path) = &known_path {
        // Missing or unreadable file simply means "no entries yet".
        let _ = known.read_file(path, KnownHostFileKind::OpenSSH);
    }
    let label = host_label(config);
    match known.check_port(&config.host, config.port, key) {
        CheckResult::Match => Ok(()),
        CheckResult::Mismatch => Err(remote_error(
            "SFTP host key",
            format!(
                "host key for {} does not match ~/.ssh/known_hosts (possible man-in-the-middle); remove the stale entry there to continue",
                label
            ),
        )),
        CheckResult::NotFound => {
            // Trust on first use: pin the key so later mismatches are caught.
            if let Err(e) = known.add(&label, key, "rusty-files", key_type.into()) {
                return Err(remote_error("SFTP known_hosts add", e));
            }
            if let Some(path) = &known_path {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
                    }
                }
                // Best effort: if we cannot persist, still allow this session.
                if known.write_file(path, KnownHostFileKind::OpenSSH).is_ok() {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
                    }
                }
            }
            Ok(())
        }
        CheckResult::Failure => Err(remote_error(
            "SFTP host key",
            "failed to check host key against known_hosts",
        )),
    }
}

fn default_key_paths() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let ssh_dir = PathBuf::from(home).join(".ssh");
    ["id_ed25519", "id_rsa", "id_ecdsa"]
        .iter()
        .map(|n| ssh_dir.join(n))
        .collect()
}

fn authenticate(session: &Session, config: &ConnectionConfig) -> Result<()> {
    let mut attempts: Vec<&'static str> = Vec::new();
    let mut authed = false;

    if !config.key_path.is_empty() {
        let key = Path::new(&config.key_path);
        if key.is_file() {
            attempts.push("key file");
            authed = session
                .userauth_pubkey_file(&config.username, None, key, None)
                .is_ok();
        } else {
            return Err(remote_error(
                "SFTP auth",
                format!("key file not found: {}", config.key_path),
            ));
        }
    }

    if !authed && config.password.is_empty() {
        // Key-only setup: try ssh-agent, then default key files.
        attempts.push("agent");
        authed = session.userauth_agent(&config.username).is_ok();
        if !authed {
            for path in default_key_paths() {
                if !path.is_file() {
                    continue;
                }
                attempts.push("default key");
                if session
                    .userauth_pubkey_file(&config.username, None, &path, None)
                    .is_ok()
                {
                    authed = true;
                    break;
                }
            }
        }
    }

    if !authed && !config.password.is_empty() {
        attempts.push("password");
        authed = session
            .userauth_password(&config.username, &config.password)
            .is_ok();
    }

    if !authed || !session.authenticated() {
        let tried = if attempts.is_empty() {
            "nothing (empty password and no key)".to_string()
        } else {
            attempts.join(", ")
        };
        return Err(remote_error(
            "SFTP auth",
            format!("authentication failed (tried: {})", tried),
        ));
    }
    Ok(())
}

impl SftpBackend {
    pub fn connect(config: &ConnectionConfig) -> Result<Self> {
        let tcp =
            TcpStream::connect(config.address()).map_err(|e| remote_error("SFTP connect", e))?;
        let mut session = Session::new().map_err(|e| remote_error("SFTP session", e))?;
        session.set_tcp_stream(tcp);
        session.set_timeout(15_000);
        session
            .handshake()
            .map_err(|e| remote_error("SFTP handshake", e))?;
        verify_host_key(&session, config)?;
        authenticate(&session, config)?;
        let sftp = session.sftp().map_err(|e| remote_error("SFTP init", e))?;
        Ok(Self {
            _session: session,
            sftp,
        })
    }
}

impl RemoteFs for SftpBackend {
    fn protocol(&self) -> Protocol {
        Protocol::Sftp
    }

    fn list(&mut self, path: &str) -> Result<Vec<RemoteEntry>> {
        let path = if path.is_empty() { "/" } else { path };
        let entries = self
            .sftp
            .readdir(Path::new(path))
            .map_err(|e| remote_error(format!("SFTP list {}", path), e))?;
        let mut out = Vec::new();
        for (p, stat) in entries {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.is_empty() || name == "." || name == ".." {
                continue;
            }
            let is_dir = stat.is_dir();
            out.push(RemoteEntry {
                name: name.clone(),
                path: join_remote(path, &name),
                is_dir,
                size: stat.size.unwrap_or(0),
                modified: stat.mtime,
            });
        }
        Ok(out)
    }

    fn read_file(&mut self, path: &str) -> Result<Vec<u8>> {
        let path = if path.is_empty() { "/" } else { path };
        let stat = self.sftp.stat(Path::new(path)).ok();
        if stat.as_ref().is_some_and(|s| s.is_dir()) {
            return Err(remote_error(
                format!("SFTP read {}", path),
                "path is a directory",
            ));
        }
        let mut file = self
            .sftp
            .open(Path::new(path))
            .map_err(|e| remote_error(format!("SFTP open {}", path), e))?;
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)
            .map_err(|e| remote_error(format!("SFTP read {}", path), e))?;
        Ok(buf)
    }

    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<()> {
        let mut file = self
            .sftp
            .create(Path::new(path))
            .map_err(|e| remote_error(format!("SFTP create {}", path), e))?;
        file.write_all(data)
            .map_err(|e| remote_error(format!("SFTP write {}", path), e))?;
        file.close()
            .map_err(|e| remote_error(format!("SFTP close {}", path), e))?;
        Ok(())
    }

    fn mkdir(&mut self, path: &str) -> Result<()> {
        self.sftp
            .mkdir(Path::new(path), 0o755)
            .map_err(|e| remote_error(format!("SFTP mkdir {}", path), e))
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        self.sftp
            .unlink(Path::new(path))
            .map_err(|e| remote_error(format!("SFTP remove {}", path), e))
    }

    fn remove_dir_recursive(&mut self, path: &str) -> Result<()> {
        let entries = self.list(path).unwrap_or_default();
        for entry in entries {
            if entry.is_dir {
                self.remove_dir_recursive(&entry.path)?;
            } else {
                self.remove_file(&entry.path)?;
            }
        }
        self.sftp
            .rmdir(Path::new(path))
            .map_err(|e| remote_error(format!("SFTP rmdir {}", path), e))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.sftp
            .rename(Path::new(from), Path::new(to), None)
            .map_err(|e| remote_error(format!("SFTP rename {}", from), e))
    }

    fn download_to(&mut self, remote: &str, dest: &mut dyn Write) -> Result<u64> {
        let mut file = self
            .sftp
            .open(Path::new(remote))
            .map_err(|e| remote_error(format!("SFTP open {}", remote), e))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| remote_error(format!("SFTP read {}", remote), e))?;
            if n == 0 {
                break;
            }
            dest.write_all(&buf[..n])
                .map_err(|e| remote_error(format!("write local for {}", remote), e))?;
            total += n as u64;
        }
        Ok(total)
    }

    fn upload_from(&mut self, src: &mut dyn Read, remote: &str) -> Result<u64> {
        let mut file = self
            .sftp
            .create(Path::new(remote))
            .map_err(|e| remote_error(format!("SFTP create {}", remote), e))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = src
                .read(&mut buf)
                .map_err(|e| remote_error(format!("read local for {}", remote), e))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| remote_error(format!("SFTP write {}", remote), e))?;
            total += n as u64;
        }
        file.close()
            .map_err(|e| remote_error(format!("SFTP close {}", remote), e))?;
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(port: u16) -> ConnectionConfig {
        ConnectionConfig {
            protocol: Protocol::Sftp,
            host: "example.com".to_string(),
            port,
            username: "user".to_string(),
            password: String::new(),
            share: String::new(),
            secure_ftp: false,
            key_path: String::new(),
        }
    }

    #[test]
    fn host_label_uses_plain_name_for_default_port() {
        assert_eq!(host_label(&config(22)), "example.com");
    }

    #[test]
    fn host_label_uses_bracket_form_for_custom_port() {
        assert_eq!(host_label(&config(2222)), "[example.com]:2222");
    }

    #[test]
    fn known_hosts_path_follows_home() {
        // Path is only meaningful when HOME is set (always true in CI/tests).
        if std::env::var_os("HOME").is_some() {
            let p = known_hosts_path().expect("HOME set implies known_hosts path");
            assert!(p.ends_with(".ssh/known_hosts"));
        }
    }
}
