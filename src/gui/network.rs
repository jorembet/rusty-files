use crate::error::Result;
use crate::net::{connect, ConnectionConfig, RemoteEntry, RemoteFs};
use std::io::Write;

pub struct NetworkSession {
    pub config: ConnectionConfig,
    pub backend: Box<dyn RemoteFs>,
    pub path: String,
    pub history: Vec<String>,
    pub history_index: usize,
}

impl NetworkSession {
    pub fn connect(config: ConnectionConfig, start: String) -> Result<Self> {
        let backend = connect(&config)?;
        let path = if start.is_empty() {
            "/".to_string()
        } else {
            start
        };
        Ok(Self {
            config,
            backend,
            history: vec![path.clone()],
            history_index: 0,
            path,
        })
    }

    pub fn list(&mut self) -> Result<Vec<RemoteEntry>> {
        self.backend.list(&self.path)
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        self.backend.read_file(path)
    }

    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<()> {
        self.backend.write_file(path, data)
    }

    pub fn mkdir(&mut self, path: &str) -> Result<()> {
        self.backend.mkdir(path)
    }

    pub fn remove_file(&mut self, path: &str) -> Result<()> {
        self.backend.remove_file(path)
    }

    pub fn remove_dir_recursive(&mut self, path: &str) -> Result<()> {
        self.backend.remove_dir_recursive(path)
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.backend.rename(from, to)
    }

    pub fn navigate(&mut self, path: String) {
        if path == self.path {
            return;
        }
        self.history.truncate(self.history_index + 1);
        self.history.push(path.clone());
        self.history_index = self.history.len() - 1;
        self.path = path;
    }

    pub fn go_up(&mut self) {
        if let Some(parent) = crate::net::parent_remote(&self.path) {
            self.navigate(parent);
        }
    }

    pub fn go_back(&mut self) {
        if self.history_index > 0 {
            self.history_index -= 1;
            self.path = self.history[self.history_index].clone();
        }
    }

    pub fn go_forward(&mut self) {
        if self.history_index + 1 < self.history.len() {
            self.history_index += 1;
            self.path = self.history[self.history_index].clone();
        }
    }

    pub fn download_to_local(&mut self, remote_path: &str, local: &std::path::Path) -> Result<()> {
        let entry_name = remote_path.rsplit('/').next().unwrap_or("download");
        let dest = if local.is_dir() {
            local.join(entry_name)
        } else {
            local.to_path_buf()
        };
        if let Ok(items) = self.backend.list(remote_path) {
            std::fs::create_dir_all(&dest).map_err(|e| crate::error::RustyError::io(&dest, e))?;
            for item in items {
                self.download_to_local(&item.path, &dest)?;
            }
            return Ok(());
        }
        let file = std::fs::File::create(&dest).map_err(|e| crate::error::RustyError::io(&dest, e))?;
        let mut writer = std::io::BufWriter::new(file);
        self.backend.download_to(remote_path, &mut writer)?;
        writer
            .flush()
            .map_err(|e| crate::error::RustyError::io(&dest, e))?;
        Ok(())
    }

    pub fn upload_from_local(&mut self, local: &std::path::Path, remote_dir: &str) -> Result<()> {
        let name = local
            .file_name()
            .ok_or_else(|| crate::error::RustyError::invalid("invalid local path"))?
            .to_string_lossy()
            .into_owned();
        let remote_path = crate::net::join_remote(remote_dir, &name);
        let meta =
            std::fs::symlink_metadata(local).map_err(|e| crate::error::RustyError::io(local, e))?;
        if meta.is_dir() {
            let _ = self.mkdir(&remote_path);
            for entry in
                std::fs::read_dir(local).map_err(|e| crate::error::RustyError::io(local, e))?
            {
                let entry = entry.map_err(|e| crate::error::RustyError::io(local, e))?;
                self.upload_from_local(&entry.path(), &remote_path)?;
            }
            return Ok(());
        }
        let file = std::fs::File::open(local).map_err(|e| crate::error::RustyError::io(local, e))?;
        let mut reader = std::io::BufReader::new(file);
        self.backend.upload_from(&mut reader, &remote_path)?;
        Ok(())
    }
}
