# ytm-iced

Native Rust GUI YouTube Music client built with [`iced 0.14`](https://iced.rs) and [`rustypipe 0.11`](https://codeberg.org/ThetaDev/rustypipe).

Designed as a lightweight alternative to Electron-based YouTube Music wrappers on Linux Wayland (~50–90 MB RAM instead of ~600 MB+ Electron), with no ads even on free accounts.

## Features (MVP — Step 1)

- **Pure-Rust YouTube Music API (`rustypipe` + `rustls`):** Home/new music discovery, track search, lyrics, and related/up-next recommendations without needing Chromium or `openssl-sys`/`pkg-config`.
- **Link & Save Playlists (`Playlists` tab):** Paste any public/unlisted YouTube or YouTube Music playlist/album URL or ID (`PL...`, `OLAK5uy_...`, `MPREb_...`), saved persistently to `~/.config/ytm-iced/playlists.json` with `Play All`, `Shuffle`, and `+Queue All`.
- **Dynamic Album Color Theme (`Color Theme: ON/OFF`):** Extracts a vibrant accent color from the currently playing track's cover art and updates the `iced` theme palette dynamically.
- **Audio-Only & Video Toggle (`Audio Only` / `Video: ON`):** Defaults to lightweight audio-only playback; toggle Video mode when you want to watch the MV.
- **Playback Backends:**
  - Automatically uses **`mpv`** (JSON IPC: smooth pause, seek, volume, VA-API hardware decode) if installed.
  - Falls back to **`ffplay`** (already installed with `ffmpeg`) with `SIGSTOP`/`SIGCONT` pause/resume so it works out-of-the-box.
- **Built-in Queue & Downloader (`DL`):** Downloads audio tracks into `~/Music/YTM/` (uses `yt-dlp` if installed, or downloads the stream directly via `reqwest` + `ffmpeg`).

## Run

```bash
cargo run --release
```

### Optional dependencies for best experience

```bash
sudo apt install -y mpv yt-dlp
```

- `mpv` unlocks smooth seeking and live volume control via Unix socket IPC.
- `yt-dlp` improves long-term resilience against YouTube signature / PO-token changes and embeds album art/metadata on downloads.

## Development Log

See [DEVLOG.md](./DEVLOG.md) for step-by-step progress notes.
