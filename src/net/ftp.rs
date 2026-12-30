use crate::error::Result;
use crate::net::{
    join_remote, parse_mlsd, parse_unix_list, remote_error, ConnectionConfig, Protocol,
    RemoteEntry, RemoteFs,
};
use std::io::Cursor;
use suppaftp::FtpStream;

pub struct FtpBackend {
    ftp: FtpStream,
}

impl FtpBackend {
    pub fn connect(config: &ConnectionConfig) -> Result<Self> {
        let mut ftp =
            FtpStream::connect(config.address()).map_err(|e| remote_error("FTP connect", e))?;
        ftp.login(&config.username, &config.password)
            .map_err(|e| remote_error("FTP login", e))?;
        if let Err(e) = ftp.transfer_type(suppaftp::types::FileType::Binary) {
            return Err(remote_error("FTP set binary mode", e));
        }
        Ok(Self { ftp })
    }

    fn path_arg(path: &str) -> &str {
        if path.is_empty() || path == "/" {
            "/"
        } else {
            path
        }
    }
}

impl RemoteFs for FtpBackend {
    fn protocol(&self) -> Protocol {
        Protocol::Ftp
    }

    fn list(&mut self, path: &str) -> Result<Vec<RemoteEntry>> {
        let target = Self::path_arg(path);
        match self.ftp.mlsd(Some(target)) {
            Ok(lines) => {
                let mut entries = parse_mlsd(&lines, target);
                if entries.is_empty() && !lines.is_empty() {
                    let parsed = parse_unix_list(&lines, target);
                    if !parsed.is_empty() {
                        return Ok(parsed);
                    }
                }
                entries.sort_by(|a, b| {
                    b.is_dir
                        .cmp(&a.is_dir)
                        .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                Ok(entries)
            }
            Err(_) => {
                let lines = self
                    .ftp
                    .list(Some(target))
                    .map_err(|e| remote_error(format!("FTP list {}", target), e))?;
                let mut entries = parse_unix_list(&lines, target);
                if entries.is_empty() {
                    let nlst = self.ftp.nlst(Some(target)).unwrap_or_default();
                    for name in nlst {
                        if name == "." || name == ".." {
                            continue;
                        }
                        entries.push(RemoteEntry {
                            name: name.clone(),
                            path: join_remote(target, &name),
                            is_dir: false,
                            size: 0,
                            modified: None,
                        });
                    }
                }
                entries.sort_by(|a, b| {
                    b.is_dir
                        .cmp(&a.is_dir)
                        .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                Ok(entries)
            }
        }
    }

    fn read_file(&mut self, path: &str) -> Result<Vec<u8>> {
        let cursor = self
            .ftp
            .retr_as_buffer(path)
            .map_err(|e| remote_error(format!("FTP read {}", path), e))?;
        Ok(cursor.into_inner())
    }

    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<()> {
        let mut cursor = Cursor::new(data);
        self.ftp
            .put_file(path, &mut cursor)
            .map_err(|e| remote_error(format!("FTP write {}", path), e))?;
        Ok(())
    }

    fn mkdir(&mut self, path: &str) -> Result<()> {
        self.ftp
            .mkdir(path)
            .map_err(|e| remote_error(format!("FTP mkdir {}", path), e))
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        self.ftp
            .rm(path)
            .map_err(|e| remote_error(format!("FTP remove {}", path), e))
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
        self.ftp
            .rmdir(path)
            .map_err(|e| remote_error(format!("FTP rmdir {}", path), e))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.ftp
            .rename(from, to)
            .map_err(|e| remote_error(format!("FTP rename {}", from), e))
    }

    fn download_to(&mut self, remote: &str, dest: &mut dyn std::io::Write) -> Result<u64> {
        self.ftp
            .retr(remote, |reader| {
                std::io::copy(reader, dest)
                    .map_err(suppaftp::FtpError::ConnectionError)
            })
            .map_err(|e| remote_error(format!("FTP read {}", remote), e))
    }

    fn upload_from(&mut self, src: &mut dyn std::io::Read, remote: &str) -> Result<u64> {
        let mut reader = src;
        self.ftp
            .put_file(remote, &mut reader)
            .map_err(|e| remote_error(format!("FTP write {}", remote), e))
    }
}

impl Drop for FtpBackend {
    fn drop(&mut self) {
        let _ = self.ftp.quit();
    }
}
