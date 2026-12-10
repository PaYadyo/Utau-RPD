# Utau Discord Rich Presence (`Utau-RPD`)

[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20(x64)-0078D6?logo=windows)](https://github.com/PaYadyo/Utau-RPD/releases)
[![Built With](https://img.shields.io/badge/built%20with-Rust%20Native-DEA584?logo=rust)](https://www.rust-lang.org/)
[![RAM Usage](https://img.shields.io/badge/RAM-~3--5%20MB-2EA043)](#performance)
[![Latest Release](https://img.shields.io/github/v/release/PaYadyo/Utau-RPD?label=release)](https://github.com/PaYadyo/Utau-RPD/releases/latest)

An ultra-lightweight, native Windows Discord Rich Presence client for **[utau.link (K-STAGE)](https://utau.link/)** — written in pure Rust using Win32, WinRT (SMTC), and WinHTTP.

Runs silently in the **System Tray**, consumes only **~3–5 MB of RAM**, requires **no Node.js / PowerShell / .NET**, and supports **automatic online updates** via GitHub Releases.

---

## Prerequisites (Required Before Use)

> **Important:** This app detects **Utau as a desktop app**, not a regular browser tab.
> You **must first package `https://utau.link/` into a desktop app using [Pake](https://github.com/tw93/Pake)** before using Utau Discord Rich Presence.

### 1. Package `utau.link` with Pake
Make sure `pake-utau.exe` is installed at the default path:
```text
C:\Program Files\Utau\pake-utau.exe
```

If you haven't packaged `utau.link` yet, you can build it yourself with [Pake CLI](https://github.com/tw93/Pake) (requires Node.js + Rust/Tauri):
```powershell
npm install -g pake-cli
pake https://utau.link/ --name utau --install
```

*(If your packaged executable has a different filename or install path, you can change `processName` and `utauExePath` in `config.json` — see [Configuration](#configuration).)*

### 2. Discord Desktop Client
- Discord Desktop must be installed and running on Windows (Discord Web does not expose local IPC pipes).
- Enable **User Settings → Activity Privacy → Share your detected activities with others**.

---

## Features

- **Ultra-Low Memory Footprint (~3–5 MB RAM)** — Single native Rust executable with Win32 tray UI, WinHTTP (no bundled TLS libraries), on-demand SQLite history reading, and automatic working-set trimming. Sleeps in low-power mode when Utau is closed.
- **Voice Channel (VC) App Icon** — Uses Discord `Playing` activity type by default so the Utau icon appears next to your name in Voice Channels (configurable to `listening` if you prefer the Spotify-style progress bar).
- **Full `utau.link` Mode Detection**:
  - **Singing (`Singing <Title>`)** — Tracks song title, artist, album/cover artwork, and live song duration — including Key Shift (`mods=KS-12`) Web Audio gameplay where Windows SMTC is unavailable.
  - **Multiplayer Mode (`Multiplayer: <Room>` / `Singing <Title>`)** — Shows live **player count** (e.g., `3 players` or `3/8`), displays a **Join Room** button linking directly to the room, and automatically detects **password-protected rooms** (`🔒 Password` badge + configurable join button behavior).
  - **Mapping (`Mapping <Title>` / `Mapping on Utau`)** — Detects the Map Editor (`/karaoke/editor/<id>`) and map creation pages with song metadata, artwork, and elapsed time.
  - **Studio (`Studio: <Title>` / `In Studio`)** — Detects K-STAGE Studio (`?studio=1`, Covers tab, and `?project=...` recording/mixing sessions) with verified cover artwork fallback (filters out dead 404 thumbnails).
  - **Song Selection (Idle)** — Displays browsing status with the official `utau.link` icon.
- **Direct Utau Song Thumbnails** — Pulls the exact official song thumbnail directly from `utau.link` (`/api/karaoke/maps/<id>/assets/background.jpg`) for Singing, Multiplayer, Mapping, and Studio, with automatic fallback (`iTunes → Deezer → VocaDB → utau.link icon`) and HTTP `HEAD` validation so broken images never appear.
- **Online Auto-Update** — Automatically checks [GitHub Releases](https://github.com/PaYadyo/Utau-RPD/releases/latest) at startup and every 6 hours (or manually via Tray → **Check for Updates**), downloading and installing the updated `.msi` in one click.
- **Auto-Start on Windows Login** — Registers a clean per-user startup entry (`HKCU\...\Run`) that is automatically removed on uninstall.
- **Priority Over Antigravity RPC (`agy-discord-rpc`)** — Optional automatic yield so Utau stays on top while open and resumes AGY RPC when closed.

---

## Installation

1. Make sure you have completed the [Prerequisites](#prerequisites-required-before-use) (packaged `utau.link` with Pake).
2. Download the latest **`UtauDiscordRPC-vX.Y.Z.msi`** from **[Releases](https://github.com/PaYadyo/Utau-RPD/releases/latest)**.
3. Double-click the `.msi` installer:
   - Installs per-user to `%LocalAppData%\Programs\Utau Discord RPC` (no Administrator prompt required).
   - Creates Start Menu shortcuts (**Utau Discord RPC** and **Utau + Discord RPC**).
   - Enables Windows Startup auto-run and launches immediately in the System Tray.
4. To uninstall cleanly at any time, go to **Windows Settings → Apps → Installed apps → Utau Discord Rich Presence → Uninstall**.

---

## System Tray Menu

Right-click the **Utau** icon in the Windows notification area (System Tray):

| Menu Item | Action |
|---|---|
| **Open Utau** | Launches `pake-utau.exe` (also triggered by double-clicking the tray icon) |
| **Edit Config (`config.json`)** | Opens `%APPDATA%\UtauDiscordRPC\config.json` in Notepad |
| **View Log (`utau-rpc.log`)** | Opens `%APPDATA%\UtauDiscordRPC\utau-rpc.log` for diagnostics |
| **Check for Updates** | Immediately checks GitHub Releases for a newer `.msi` version |
| **Restart RPC** | Reloads `config.json` and reconnects to Discord IPC |
| **Exit** | Stops the RPC cleanly, clears Discord status, and exits |

---

## Configuration

User configuration is stored at `%APPDATA%\UtauDiscordRPC\config.json` (preserved across MSI upgrades).

| Key | Type | Default | Description |
|---|---|---|---|
| `clientId` | `string` | `"1580554439004004517"` | Discord Application ID |
| `utauExePath` | `string` | `"C:\\Program Files\\Utau\\pake-utau.exe"` | Path to your Pake-packaged Utau executable |
| `processName` | `string` | `"pake-utau"` | Process name to monitor (without `.exe`) |
| `activityType` | `string` | `"playing"` | `"playing"` (shows VC icon), `"listening"` (shows progress bar), `"watching"`, or `"competing"` |
| `prioritizeOverAgy` | `boolean` | `true` | Automatically pause `agy-discord-rpc` while Utau is open |
| `fetchCoverArt` | `boolean` | `true` | Automatically look up song cover artwork |
| `hideJoinButtonForPasswordRooms` | `boolean` | `false` | Set `true` to hide the **Join Room** button when a multiplayer room has a password |
| `autoCheckUpdates` | `boolean` | `true` | Automatically check GitHub Releases for updates |
| `updateRepo` | `string` | `"PaYadyo/Utau-RPD"` | GitHub repository (`owner/repo`) used for update checks |
| `pollIntervalMs` | `number` | `1500` | Poll interval in milliseconds while Utau is running |
| `showButtons` | `boolean` | `true` | Show clickable profile buttons (Join Room / Sing on utau.link) |

After editing `config.json`, right-click the tray icon and choose **Restart RPC**.

---

## Performance

| Metric | Value |
|---|---|
| Binary Size (`UtauDiscordRPC.exe`) | ~1.4 MB |
| MSI Installer Size | ~770 KB |
| Active RAM Usage (Private) | ~3–5 MB |
| Idle CPU Usage | ~0.0% |
| External Runtime Dependencies | None |

---

## Building from Source

### Requirements
- Windows 10/11 (x64)
- [Rust toolchain](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc`)
- [.NET 8 Runtime](https://dotnet.microsoft.com/download/dotnet/8.0) (for running WiX v5; downloaded automatically by the build script)

### Build the Native Binary & `.msi` Installer
```powershell
git clone https://github.com/PaYadyo/Utau-RPD.git
cd Utau-RPD
.\installer\build-msi.ps1
```
Output files:
- Native executable: `native\target\release\UtauDiscordRPC.exe`
- Standalone installer: `dist\UtauDiscordRPC-vX.Y.Z.msi`

---

## Publishing a New Public Release

This repository includes a GitHub Actions workflow (`.github/workflows/release.yml`) that builds and publishes the `.msi` automatically on every version tag:

1. Bump `version` in `native/Cargo.toml` (e.g., `"2.3.0"`).
2. Commit, tag, and push:
   ```powershell
   git add .
   git commit -m "Release v2.3.0"
   git tag v2.3.0
   git push origin main --tags
   ```
3. GitHub Actions builds `UtauDiscordRPC-v2.3.0.msi` and publishes a Public Release — existing users receive an automatic update prompt.

---

## Troubleshooting

- **Status does not appear on Discord**:
  - Verify Discord Desktop is open and **User Settings → Activity Privacy → Share your detected activities with others** is enabled.
  - Verify `pake-utau.exe` is running (check Task Manager). If your Pake app uses a different `.exe` name, update `processName` in `%APPDATA%\UtauDiscordRPC\config.json`.
- **View runtime logs**:
  - Right-click the tray icon → **View Log** (or open `%APPDATA%\UtauDiscordRPC\utau-rpc.log`).
