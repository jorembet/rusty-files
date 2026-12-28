use crate::error::Result;
use crate::net::{join_remote, remote_error, ConnectionConfig, Protocol, RemoteEntry, RemoteFs};
use ssh2::Session;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;

pub struct SftpBackend {
    _session: Session,
    sftp: ssh2::Sftp,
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
        session
            .userauth_password(&config.username, &config.password)
            .map_err(|e| remote_error("SFTP auth", e))?;
        if !session.authenticated() {
            return Err(remote_error("SFTP auth", "authentication failed"));
        }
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
}
