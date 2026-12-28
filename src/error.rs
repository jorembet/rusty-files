use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum RustyError {
    Io { path: PathBuf, source: io::Error },
    InvalidInput(String),
    NotFound(PathBuf),
    AlreadyExists(PathBuf),
    UnsafeTarget(PathBuf),
    Unsupported(String),
}

pub type Result<T> = std::result::Result<T, RustyError>;

impl RustyError {
    pub fn io(path: impl AsRef<Path>, source: io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidInput(message.into())
    }
}

impl fmt::Display for RustyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {}", path.display(), source),
            Self::InvalidInput(message) => write!(f, "invalid input: {}", message),
            Self::NotFound(path) => write!(f, "not found: {}", path.display()),
            Self::AlreadyExists(path) => write!(f, "already exists: {}", path.display()),
            Self::UnsafeTarget(path) => {
                write!(f, "refusing to operate on unsafe path: {}", path.display())
            }
            Self::Unsupported(message) => write!(f, "unsupported: {}", message),
        }
    }
}

impl std::error::Error for RustyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
