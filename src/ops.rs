use crate::cli::Command;
use crate::error::{Result, RustyError};
use crate::hash::{hex, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Format bytes ke satuan human-readable (binary, 1024 basis). Contoh: 1536 -> "1.50 KB".
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 { return format!("{} B", bytes); }
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 { val /= 1024.0; idx += 1; }
    let decimals = if val >= 100.0 { 0 } else if val >= 10.0 { 1 } else { 2 };
    format!("{:.*} {}", decimals, val, UNITS[idx])
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub files: usize,
    pub dirs: usize,
    pub symlinks: usize,
    pub total_bytes: u64,
    pub largest_file: Option<(PathBuf, u64)>,
    pub extensions: BTreeMap<String, usize>,
}

pub fn execute(command: &Command) -> Result<()> {
    execute_to(command, &mut io::stdout())
}

pub fn execute_to<W: Write>(command: &Command, out: &mut W) -> Result<()> {
    match command {
        Command::Help => {
            out.write_all(crate::cli::USAGE.as_bytes())
                .map_err(|e| RustyError::io("<stdout>", e))?;
        }
        Command::List {
            path,
            recursive,
            hidden,
        } => list(path, *recursive, *hidden, out)?,
        Command::Tree {
            path,
            max_depth,
            hidden,
        } => tree(path, *max_depth, *hidden, out)?,
        Command::Copy {
            sources,
            dest,
            recursive,
            force,
        } => {
            for source in sources {
                copy_path(source, dest, *recursive, *force)?;
            }
        }
        Command::Move {
            sources,
            dest,
            force,
        } => {
            for source in sources {
                move_path(source, dest, *force)?;
            }
        }
        Command::Remove {
            paths,
            recursive,
            force,
        } => {
            for path in paths {
                remove_path(path, *recursive, *force)?;
            }
        }
        Command::Mkdir { paths } => {
            for path in paths {
                fs::create_dir_all(path).map_err(|e| RustyError::io(path, e))?;
            }
        }
        Command::Touch { paths } => {
            for path in paths {
                touch(path)?;
            }
        }
        Command::Stats { path } => {
            let stats = collect_stats(path)?;
            writeln!(out, "path:        {}", path.display())
                .map_err(|e| RustyError::io("<stdout>", e))?;
            writeln!(out, "files:       {}", stats.files)
                .map_err(|e| RustyError::io("<stdout>", e))?;
            writeln!(out, "directories: {}", stats.dirs)
                .map_err(|e| RustyError::io("<stdout>", e))?;
            writeln!(out, "symlinks:    {}", stats.symlinks)
                .map_err(|e| RustyError::io("<stdout>", e))?;
            writeln!(out, "total size:  {} ({} bytes)", format_bytes(stats.total_bytes), stats.total_bytes)
                .map_err(|e| RustyError::io("<stdout>", e))?;
            if let Some((largest, bytes)) = &stats.largest_file {
                writeln!(out, "largest:     {} ({} / {} bytes)", largest.display(), format_bytes(*bytes), bytes)
                    .map_err(|e| RustyError::io("<stdout>", e))?;
            }
            for (ext, count) in &stats.extensions {
                writeln!(out, "  .{}: {}", ext, count)
                    .map_err(|e| RustyError::io("<stdout>", e))?;
            }
        }
        Command::Find {
            root,
            name,
            extension,
            max_depth,
        } => {
            for found in find(root, name.as_deref(), extension.as_deref(), *max_depth)? {
                writeln!(out, "{}", found.display()).map_err(|e| RustyError::io("<stdout>", e))?;
            }
        }
        Command::Hash { path } => {
            let digest = hash_file(path)?;
            writeln!(out, "{}  {}", digest, path.display())
                .map_err(|e| RustyError::io("<stdout>", e))?;
        }
        Command::Cat { path } => {
            let mut file = open_file(path)?;
            io::copy(&mut file, out).map_err(|e| RustyError::io(path, e))?;
        }
    }
    Ok(())
}

fn io_result<T>(path: &Path, result: io::Result<T>) -> Result<T> {
    result.map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => RustyError::NotFound(path.to_path_buf()),
        _ => RustyError::io(path, e),
    })
}

fn meta(path: &Path) -> Result<fs::Metadata> {
    io_result(path, fs::symlink_metadata(path))
}

fn open_file(path: &Path) -> Result<File> {
    io_result(path, File::open(path))
}

fn sorted_entries(dir: &Path) -> Result<Vec<fs::DirEntry>> {
    let mut entries = Vec::new();
    for entry in io_result(dir, fs::read_dir(dir))? {
        entries.push(io_result(dir, entry)?);
    }
    entries.sort_by_key(|e| e.file_name());
    Ok(entries)
}

fn is_hidden(entry: &fs::DirEntry) -> bool {
    entry.file_name().to_string_lossy().starts_with('.')
}

fn list<W: Write>(path: &Path, recursive: bool, hidden: bool, out: &mut W) -> Result<()> {
    if meta(path)?.is_file() {
        write_entry(path, &meta(path)?, out)?;
        return Ok(());
    }
    list_dir(path, recursive, hidden, out)
}

fn list_dir<W: Write>(dir: &Path, recursive: bool, hidden: bool, out: &mut W) -> Result<()> {
    for entry in sorted_entries(dir)? {
        if !hidden && is_hidden(&entry) {
            continue;
        }
        let entry_path = entry.path();
        let entry_meta = meta(&entry_path)?;
        write_entry(&entry_path, &entry_meta, out)?;
        if recursive && entry_meta.is_dir() {
            list_dir(&entry_path, true, hidden, out)?;
        }
    }
    Ok(())
}

fn write_entry<W: Write>(path: &Path, m: &fs::Metadata, out: &mut W) -> Result<()> {
    let kind = if m.file_type().is_symlink() {
        "LINK".to_string()
    } else if m.is_dir() {
        "DIR ".to_string()
    } else {
        format!("{:>5}", m.len())
    };
    writeln!(out, "{}  {}", kind, path.display()).map_err(|e| RustyError::io("<stdout>", e))
}

fn tree<W: Write>(root: &Path, max_depth: Option<usize>, hidden: bool, out: &mut W) -> Result<()> {
    writeln!(out, "{}", root.display()).map_err(|e| RustyError::io("<stdout>", e))?;
    tree_dir(root, "", 1, max_depth, hidden, out)
}

fn tree_dir<W: Write>(
    dir: &Path,
    prefix: &str,
    depth: usize,
    max_depth: Option<usize>,
    hidden: bool,
    out: &mut W,
) -> Result<()> {
    if max_depth.is_some_and(|limit| depth > limit) || meta(dir)?.is_symlink() {
        return Ok(());
    }
    let entries: Vec<fs::DirEntry> = sorted_entries(dir)?
        .into_iter()
        .filter(|e| hidden || !is_hidden(e))
        .collect();
    let count = entries.len();
    for (index, entry) in entries.into_iter().enumerate() {
        let last = index + 1 == count;
        let branch = if last { "└── " } else { "├── " };
        let name = entry.file_name().to_string_lossy().into_owned();
        writeln!(out, "{}{}{}", prefix, branch, name).map_err(|e| RustyError::io("<stdout>", e))?;
        if meta(&entry.path())?.is_dir() {
            let next_prefix = format!("{}{}", prefix, if last { "    " } else { "│   " });
            tree_dir(
                &entry.path(),
                &next_prefix,
                depth + 1,
                max_depth,
                hidden,
                out,
            )?;
        }
    }
    Ok(())
}

pub fn collect_stats(root: &Path) -> Result<Stats> {
    let mut stats = Stats::default();
    walk(root, 0, None, &mut |path, m| {
        if m.file_type().is_symlink() {
            stats.symlinks += 1;
        } else if m.is_dir() {
            stats.dirs += 1;
        } else {
            stats.files += 1;
            let size = m.len();
            stats.total_bytes = stats.total_bytes.saturating_add(size);
            if stats
                .largest_file
                .as_ref()
                .is_none_or(|(_, current)| size > *current)
            {
                stats.largest_file = Some((path.to_path_buf(), size));
            }
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                *stats.extensions.entry(ext.to_lowercase()).or_insert(0) += 1;
            }
        }
        Ok(true)
    })?;
    Ok(stats)
}

pub fn find(
    root: &Path,
    name: Option<&str>,
    extension: Option<&str>,
    max_depth: Option<usize>,
) -> Result<Vec<PathBuf>> {
    let name = name.map(|s| s.to_lowercase());
    let ext = extension.map(|s| s.trim_start_matches('.').to_lowercase());
    let mut matches = Vec::new();
    walk(root, 0, max_depth, &mut |path, _| {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let name_ok = name
            .as_ref()
            .is_none_or(|needle| file_name.contains(needle));
        let ext_ok = ext.as_ref().is_none_or(|wanted| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|actual| actual.eq_ignore_ascii_case(wanted))
        });
        if name_ok && ext_ok {
            matches.push(path.to_path_buf());
        }
        Ok(true)
    })?;
    Ok(matches)
}

fn walk<F>(root: &Path, depth: usize, max_depth: Option<usize>, visit: &mut F) -> Result<()>
where
    F: FnMut(&Path, &fs::Metadata) -> Result<bool>,
{
    let m = meta(root)?;
    if !visit(root, &m)? {
        return Ok(());
    }
    if !m.is_dir() || max_depth.is_some_and(|limit| depth >= limit) || m.file_type().is_symlink() {
        return Ok(());
    }
    for entry in sorted_entries(root)? {
        walk(&entry.path(), depth + 1, max_depth, visit)?;
    }
    Ok(())
}

fn destination_for(source: &Path, dest: &Path, force: bool) -> Result<PathBuf> {
    let target = if dest.is_dir() {
        let name = source.file_name().ok_or_else(|| {
            RustyError::invalid(format!("invalid source path: {}", source.display()))
        })?;
        dest.join(name)
    } else {
        dest.to_path_buf()
    };
    if !force && meta(&target).is_ok() {
        return Err(RustyError::AlreadyExists(target));
    }
    Ok(target)
}

pub fn copy_path(source: &Path, dest: &Path, recursive: bool, force: bool) -> Result<()> {
    let source_meta = meta(source)?;
    let target = destination_for(source, dest, force)?;

    if source_meta.file_type().is_symlink() {
        return Err(RustyError::Unsupported(format!(
            "copying symlinks is not supported: {}",
            source.display()
        )));
    }
    if source_meta.is_dir() {
        if !recursive {
            return Err(RustyError::invalid(format!(
                "{} is a directory (use -r to copy recursively)",
                source.display()
            )));
        }
        ensure_safe_target(&target, false)?;
        fs::create_dir_all(&target).map_err(|e| RustyError::io(&target, e))?;
        for entry in sorted_entries(source)? {
            copy_path(&entry.path(), &target, true, force)?;
        }
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| RustyError::io(parent, e))?;
        }
        io_result(&target, fs::copy(source, &target))?;
    }
    Ok(())
}

pub fn move_path(source: &Path, dest: &Path, force: bool) -> Result<()> {
    let target = destination_for(source, dest, force)?;
    ensure_safe_target(&target, false)?;
    match fs::rename(source, &target) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_path(source, &target, true, true)?;
            remove_path(source, true, true)
        }
        Err(e) => Err(RustyError::io(source, e)),
    }
}

pub fn trash_path(path: &Path) -> Result<()> {
    trash::delete(path).map_err(|e| RustyError::Unsupported(e.to_string()))?;
    Ok(())
}

pub fn remove_path(path: &Path, recursive: bool, force: bool) -> Result<()> {
    let m = match meta(path) {
        Ok(m) => m,
        Err(RustyError::NotFound(_)) if force => return Ok(()),
        Err(e) => return Err(e),
    };
    ensure_safe_target(path, recursive)?;
    if m.is_dir() && !m.file_type().is_symlink() {
        if !recursive {
            return Err(RustyError::invalid(format!(
                "{} is a directory (use -r to remove recursively)",
                path.display()
            )));
        }
        io_result(path, fs::remove_dir_all(path))?;
    } else {
        io_result(path, fs::remove_file(path))?;
    }
    Ok(())
}

fn ensure_safe_target(path: &Path, recursive: bool) -> Result<()> {
    if path.as_os_str().is_empty() || path == Path::new(".") || path == Path::new("..") {
        return Err(RustyError::UnsafeTarget(path.to_path_buf()));
    }
    if recursive {
        let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if resolved.parent().is_none() {
            return Err(RustyError::UnsafeTarget(path.to_path_buf()));
        }
    }
    Ok(())
}

fn touch(path: &Path) -> Result<()> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map(|_| ())
        .map_err(|e| RustyError::io(path, e))
}

pub fn hash_file(path: &Path) -> Result<String> {
    let mut file = open_file(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let read = io_result(path, file.read(&mut buffer))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_counts_nested_entries() {
        let root = std::env::temp_dir().join(format!("rusty_files_stats_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.txt"), b"hello").unwrap();
        fs::write(root.join("sub/b.TXT"), b"world!").unwrap();

        let stats = collect_stats(&root).unwrap();
        assert_eq!(stats.files, 2);
        assert_eq!(stats.dirs, 2);
        assert_eq!(stats.total_bytes, 11);
        assert_eq!(stats.extensions.get("txt"), Some(&2));
        assert_eq!(stats.largest_file.as_ref().unwrap().1, 6);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn trash_path_moves_file_and_dir() {
        let root = std::env::temp_dir().join(format!("rusty_files_trash_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let file = root.join("a.txt");
        let dir = root.join("sub");
        fs::write(&file, b"hello").unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("b.txt"), b"world").unwrap();

        trash_path(&file).unwrap();
        trash_path(&dir).unwrap();

        assert!(!file.exists());
        assert!(!dir.exists());

        fs::remove_dir_all(&root).unwrap();
    }
}
