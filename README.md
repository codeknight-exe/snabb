# Snabb

Fast, lightweight, open-source multi-connection download manager for Windows built with **Rust (2024 edition)**, **Tauri v2**, **React + TypeScript + Tailwind CSS**, **Tokio**, and **SQLite**.

## Features

- **True Parallel HTTP/1.1 Engine** — Opens up to 32 independent TCP sockets (`.http1_only()` + `TCP_NODELAY`) to bypass per-connection server limits and avoid HTTP/2 single-socket head-of-line blocking.
- **Dynamic Work-Stealing** — When a worker finishes early, it splits the largest remaining active segment in half (`4 MiB` min threshold, up to `256` total splits) and immediately helps finish slow chunks.
- **High-Throughput Disk Writer** — Dedicated `boltget-writer` OS thread behind a bounded `64 MiB` RAM disk-cache queue with Windows `FSCTL_SET_SPARSE` to avoid NTFS `FO_SYNCHRONOUS_IO` lock contention and VDL zero-filling.
- **Crash-Safe Pause & Resume** — Persists exact byte offsets per segment in embedded SQLite (WAL mode).
- **IDM-Style Download File Info** — Auto-probes filename, size, MIME type, and range support; supports category routing, batch URL lists, and custom `Referer` / `Cookies` / `User-Agent` headers.
- **Zero-Extension Clipboard Monitor** — Toggleable monitor that detects copied direct download links from any browser (Chrome, Brave, Edge, Firefox) and pops up the download dialog automatically.
- **Browser Extension (MV3)** — Optional Chrome/Brave/Edge extension in `extension/` adding **"Download with Snabb"** to the right-click menu and forwarding downloads over a token-protected local Axum bridge (`127.0.0.1:17892`).
- **Compact Single Binary** — Release build configured with `opt-level = 3`, `lto = true`, `codegen-units = 1`, `strip = true`, and `trim-paths = "object"` (~8.9 MB standalone `.exe`).
- **System Tray & Single Instance** — Closing the window minimizes to the system tray while downloads keep running in the background.

## Project Structure

```
snabb/
├── src-tauri/
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs             # Tauri v2 setup, single-instance, tray
│       ├── commands.rs        # Tauri IPC commands
│       ├── db.rs              # Embedded SQLite persistence
│       ├── server.rs          # Localhost Axum bridge server
│       └── engine/
│           ├── mod.rs         # Download coordinator & HTTP/1.1 workers
│           ├── probe.rs       # HEAD / Range GET probe & filename parser
│           ├── segment.rs     # Range splitter & dynamic work-stealing
│           └── writer.rs      # Dedicated writer thread & 64 MiB queue
├── src/                       # React + TypeScript + Tailwind dark UI
└── extension/                 # Manifest V3 Chrome/Edge/Brave extension
```

## Development & Build

```bash
# Install frontend dependencies
npm install

# Run in dev mode
npm run tauri dev

# Build optimized standalone release executable
npm run tauri build -- --no-bundle
```

On Windows with MinGW-w64 (`x86_64-pc-windows-gnu`), set:
```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
```

## Browser Extension (Optional)

1. Open `brave://extensions`, `chrome://extensions`, or `edge://extensions`.
2. Enable **Developer mode**.
3. Click **Load unpacked** and select the `extension/` folder.
4. Copy your **Bridge Token** from Snabb **Settings** and paste it into the extension popup.

## License

MIT
