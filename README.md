<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo_icon_text_dark.svg">
  <img src="assets/logo_icon_text.svg" alt="Fluent Cast" width="413">
</picture>

An open-source Windows gameplay recorder and **Instant Replay** app built with **Rust** and **GPUI**, styled with a compact **Fluent Design 2 / WinUI 3** interface.

## Features

- **Unified Single-Encoder Pipeline**
  - **Regular Recording:** Streams crash-safe MPEG-TS to disk and fast-remuxes (`-c copy -movflags +faststart`) into `Recordings/rec_<timestamp>.mp4` on stop.
  - **Instant Replay:** Continuously encodes into a GOP-aligned RAM ring buffer (`15s` / `20s` / `30s` / `60s` / `120s`) and saves snapshots into `Replays/replay_<timestamp>.mp4` without interrupting capture.
  - Run both modes **simultaneously** off a single GPU encoding session.
- **Live WASAPI Audio Capture (`cpal`)**
  - Toggle **System Sound** and **Microphone** independently (`Both`, `System Only`, `Mic Only`, or `None`) while running.
  - Mixed to 48 kHz stereo `s16le` PCM over a Windows Named Pipe (`\\.\pipe\fluent_cast_audio_*`) with silence padding so silent audio never stalls A/V sync.
  - Built-in collapsible **Audio Test** panel with live smoothed RMS level meters.
- **Native Windows Graphics Capture (`windows-capture`)**
  - Uses Windows Graphics Capture (WGC) with multi-monitor selection, cursor capture, configurable FPS (`30` / `60`), and video bitrate (`8` / `15` / `25` Mbps).
- **Auto-Probed Hardware H.264 Encoding (`ffmpeg`)**
  - Picks the best available encoder at startup: `h264_nvenc` → `h264_amf` → `h264_qsv` → `h264_mf` → `libx264`.
- **Customizable Global Hotkeys & Persistent Settings**
  - Rebind all 4 global shortcuts live in **Settings → Hotkeys** (with conflict detection, registration failure warnings, and **Reset defaults**).
  - All preferences are saved atomically to JSON on every change and on exit.

## Default Global Hotkeys

| Default Hotkey | Action |
| :--- | :--- |
| `Alt+Z` | Open / Hide Fluent Cast window |
| `Alt+F8` | Enable / Disable Instant Replay |
| `Alt+F9` | Start / Stop Regular Recording |
| `Alt+F10` | Save Instant Replay snapshot |

All shortcuts can be rebound in **Settings → Hotkeys** to any `Ctrl` / `Alt` / `Shift` combination or standalone function key (`F1`–`F12`).

## Prerequisites

- **Windows 10/11**
- **`ffmpeg`** and **`ffprobe`** available on `PATH`
- **Rust toolchain**:
  - `stable-x86_64-pc-windows-gnu` with MinGW (e.g. `$env:USERPROFILE\scoop\apps\mingw\current\bin` on `PATH`), **or**
  - `stable-x86_64-pc-windows-msvc` with the Windows 10/11 SDK installed via Visual Studio Installer.

## Build, Run & Test

Using the GNU toolchain + Scoop MinGW:

```powershell
$env:PATH = "$env:USERPROFILE\scoop\apps\mingw\current\bin;$env:PATH"

# Run in release mode
cargo +stable-x86_64-pc-windows-gnu run --release

# Build the release executable
cargo +stable-x86_64-pc-windows-gnu build --release

# Run unit & integration tests
cargo +stable-x86_64-pc-windows-gnu test --offline
```

> **Note on D3D11 Shaders / Windows SDK `fxc.exe`:** `gpui 0.3.0` embeds precompiled D3D11 `.cso` shaders at build time. If the Windows 10/11 SDK (`fxc.exe`) is not installed, run `pwsh -NoProfile -File .\scripts\compile-d3d11-shaders.ps1` once after `cargo fetch` to compile the exact shaders into `.shaders\d3d11` using Windows's built-in `d3dcompiler_47.dll`, and set `GPUI_SHADERS_DIR` (or add `[env] GPUI_SHADERS_DIR = { value = ".shaders/d3d11", relative = true }` to `.cargo/config.toml`). If `fxc.exe` is installed (or specified via `GPUI_FXC_PATH`), `cargo build --release` works with no extra setup.

## Configuration & Output Paths

- **Settings file:** `%APPDATA%\Fluent Cast\config\settings.json`
- **Default output folder:** `%USERPROFILE%\Videos\Fluent Cast\{Recordings,Replays}\` (changeable in **Settings → Output Folder**)

## Credits

- **[GPUI](https://github.com/zed-industries/gpui)** — GPU-accelerated UI framework
- **[windows-capture](https://github.com/NiiightmareXD/windows-capture)** — Windows Graphics Capture bindings
- **[cpal](https://github.com/RustAudio/cpal)** — Cross-platform audio I/O (WASAPI backend)
- **[FFmpeg](https://ffmpeg.org/)** — Hardware H.264/AAC encoding and fast MP4 remuxing
- **[Microsoft Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons)** — UI icons (MIT License)
