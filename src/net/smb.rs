use crate::error::Result;
use crate::net::{join_remote, remote_error, ConnectionConfig, Protocol, RemoteEntry, RemoteFs};
use smb2::{SmbClient, Tree};
use tokio::runtime::Runtime;

pub struct SmbBackend {
    rt: Runtime,
    client: SmbClient,
    tree: Tree,
}

impl SmbBackend {
    pub fn connect(config: &ConnectionConfig) -> Result<Self> {
        let rt = Runtime::new().map_err(|e| remote_error("SMB runtime", e))?;
        let (client, tree) = rt.block_on(async {
            let mut client = smb2::connect(&config.address(), &config.username, &config.password)
                .await
                .map_err(|e| remote_error("SMB connect", e))?;
            let share = client
                .connect_share(&config.share)
                .await
                .map_err(|e| remote_error("SMB share", e))?;
            Ok::<_, crate::error::RustyError>((client, share))
        })?;
        Ok(Self { rt, client, tree })
    }

    fn to_smb_path(path: &str) -> String {
        path.trim_start_matches('/').to_string()
    }
}

impl RemoteFs for SmbBackend {
    fn protocol(&self) -> Protocol {
        Protocol::Smb
    }

    fn list(&mut self, path: &str) -> Result<Vec<RemoteEntry>> {
        let smb_path = Self::to_smb_path(path);
        let entries = self
            .rt
            .block_on(self.client.list_directory(&mut self.tree, &smb_path))
            .map_err(|e| remote_error(format!("SMB list {}", path), e))?;
        let mut out = Vec::new();
        for entry in entries {
            let name = entry.name;
            if name == "." || name == ".." {
                continue;
            }
            out.push(RemoteEntry {
                name: name.clone(),
                path: join_remote(path, &name),
                is_dir: entry.is_directory,
                size: entry.size,
                modified: None,
            });
        }
        Ok(out)
    }

    fn read_file(&mut self, path: &str) -> Result<Vec<u8>> {
        let smb_path = Self::to_smb_path(path);
        self.rt
            .block_on(self.client.read_file(&mut self.tree, &smb_path))
            .map_err(|e| remote_error(format!("SMB read {}", path), e))
    }

    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<()> {
        let smb_path = Self::to_smb_path(path);
        self.rt
            .block_on(self.client.write_file(&self.tree, &smb_path, data))
            .map_err(|e| remote_error(format!("SMB write {}", path), e))?;
        Ok(())
    }

    fn mkdir(&mut self, path: &str) -> Result<()> {
        let smb_path = Self::to_smb_path(path);
        self.rt
            .block_on(self.client.create_directory(&self.tree, &smb_path))
            .map_err(|e| remote_error(format!("SMB mkdir {}", path), e))
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        let smb_path = Self::to_smb_path(path);
        self.rt
            .block_on(self.client.delete_file(&self.tree, &smb_path))
            .map_err(|e| remote_error(format!("SMB remove {}", path), e))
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
        let smb_path = Self::to_smb_path(path);
        self.rt
            .block_on(self.client.delete_directory(&self.tree, &smb_path))
            .map_err(|e| remote_error(format!("SMB rmdir {}", path), e))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let from = Self::to_smb_path(from);
        let to = Self::to_smb_path(to);
        self.rt
            .block_on(self.client.rename(&self.tree, &from, &to))
            .map_err(|e| remote_error("SMB rename", e))
    }
}

impl Drop for SmbBackend {
    fn drop(&mut self) {
        let _ = self.rt.block_on(self.client.disconnect_share(&self.tree));
    }
}
