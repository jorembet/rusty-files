# RustyFiles

RustyFiles is a lightweight file manager written in Rust, with both a CLI (`rusty-files`) and a desktop GUI (`rusty-files-gui`) built with `egui/eframe`.

## Features

### GUI (`rusty-files-gui`)
- File browsing in **List** and **Icon/Grid** view (zoomable)
- Clickable breadcrumb path bar + editable path input
- Multi-select (Ctrl/Shift), copy/cut/paste, move/copy-to dialog, rename, multi-rename (`{n}`, `{name}`, `{ext}`)
- Move to trash (with confirmation), compress to `.tar.gz`, create folder/file
- **New Document** templates: Empty file, `.txt`, LibreOffice (`.odt/.ods/.odp/.odg`), MS Office (`.docx/.xlsx/.pptx`)
- Open / Open With (desktop app picker), Open as Administrator, Open Terminal / Westerm
- Preview pane: images (thumbnail/preview), text, audio/video (open with system player), PDF/PSD render (via `pdftoppm`/ImageMagick when available), HTML snippet
- File details: size, type, permissions, modified/accessed/created, SHA-256
- Sidebar: Places, bookmarks (persistent), devices (mount/unmount via `udisksctl`), network history
- Network connections: **SFTP**, **FTP**, **SMB** (connect dialog, saved connections); SFTP verifies the host key via `~/.ssh/known_hosts` (trust-on-first-use, mismatch aborts) and supports password, ssh-agent/default keys, or an explicit key file
- Copy Path (full/parent/name), Send to Bluetooth (`bluetooth-sendto`/`bluedevil-sendfile`)
- rclone crypt helper: create obscured crypt remote in `~/.config/rclone/rclone.conf`, encrypt/decrypt copy via `rclone`
- GNOME-aware icons/theme (light/dark), adjustable UI font scale (`A-`/`A+`)
- Lazy metadata loading + background folder-size scan for responsive navigation

### CLI (`rusty-files`)
```text
list, ls       List directory entries        [-r|--recursive] [-a|--all] [path]
tree           Print directory tree          [-d|--depth N] [-a|--all] [path]
copy, cp       Copy files or directories     [-r|--recursive] [-f|--force] <sources...> <dest>
move, mv       Move files or directories     [-f|--force] <sources...> <dest>
remove, rm     Remove files or directories   [-r|--recursive] [-f|--force] <paths...>
mkdir, md      Create directories            <paths...>
touch          Create empty files            <paths...>
stats, stat    Summarize size and counts     [path]
find           Search by name/extension      [--name SUBSTR] [--ext EXT] [--depth N] [root]
hash           Print SHA-256 hex digest      <path>
cat            Print file contents           <path>
help           Show this message
```

## Build

Requires a recent Rust toolchain.

```bash
cargo build --release
```

Binaries:
- `target/release/rusty-files`
- `target/release/rusty-files-gui`

## Run

```bash
# GUI (optional start path)
./target/release/rusty-files-gui
./target/release/rusty-files-gui /home/user

# CLI
./target/release/rusty-files ls -a
./target/release/rusty-files tree --depth 2
./target/release/rusty-files hash ./README.md
```

## Config

RustyFiles stores user config under `~/.config/rusty-files/`:

- `bookmarks.txt` — saved sidebar bookmarks
- `connections.tsv` — saved network connections (local config; permissions set to `0600` on Unix)
- `settings.conf` — UI settings (e.g. `ui_font_scale`)

rclone crypt setup writes obscured credentials to `~/.config/rclone/rclone.conf` (rclone config, not plain text in app config).

## Notes

- Network backends: SFTP (`ssh2`), FTP (`suppaftp`), SMB2/3 (`smb`). Remote downloads/uploads stream in 64 KiB chunks (SFTP/FTP) so large files do not fill memory. SFTP pins the server host key in `~/.ssh/known_hosts` on first use and refuses connections on mismatch.
- Some previews/integrations rely on system tools when present: `xdg-open`, `pdftoppm`/`magick`/`convert`, `bluetooth-sendto`/`bluedevil-sendfile`, `udisksctl`, `rclone`.
- Folder sizes are computed in background with a bounded scan for responsiveness.

## License

MIT
