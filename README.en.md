<div align="center">

# NetPulse

**A Lightweight, Native, High-Craft Windows 11 / 10 Taskbar System & Network Monitor**

[![Release](https://img.shields.io/github/v/release/heihu520/NetPulse?style=flat-square&color=10E88A)](https://github.com/heihu520/NetPulse/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%2011%20%2F%2010%20x64-0EA5E9?style=flat-square)](https://github.com/heihu520/NetPulse/releases)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-F97316?style=flat-square)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%20%2B%20Win32%20DWM-A855F7?style=flat-square)](https://github.com/heihu520/NetPulse)
[![Community](https://img.shields.io/badge/Community-LINUX%20DO-38BDF8?style=flat-square)](https://linux.do)
[![License](https://img.shields.io/badge/License-AGPL--3.0--or--later-64748B?style=flat-square)](LICENSE)

[简体中文](README.md) | **English**

</div>

---

> **100% Native Rust + GPUI Kit + Win32 / DWM / DirectComposition** — **Zero Electron / Zero WebView / Zero Kernel Drivers**.  
> Built upon the native telemetry foundation of [Ray-lea/Argus](https://github.com/Ray-lea/Argus), focused on an ultra-crisp embedded Windows taskbar monitor, permanent local SQLite history, and polished Fluent glass craft.

---

## 📸 Real Screenshots

### Embedded Windows 11 Taskbar Widget (Left-Docked · Optical Alignment)
<p align="center">
  <img src="docs/screenshots/taskbar-live.png" alt="NetPulse live Windows 11 taskbar widget" width="760" />
</p>

### Hardware Monitor (Dual-GPU Smart Tracking · Integrated Shared VRAM & Power)
<p align="center">
  <img src="docs/screenshots/hardware-monitor.jpg" alt="NetPulse Hardware Monitor" width="820" />
</p>

### Quarterly Multi-Metric Heatmap & Traffic History
<p align="center">
  <img src="docs/screenshots/history-heatmap.jpg" alt="NetPulse History & Quarterly Heatmap" width="820" />
</p>

### Per-Metric Custom Heatmap Color Studio (100-Tick Hairline Sliders)
<p align="center">
  <img src="docs/screenshots/history-custom-color.jpg" alt="NetPulse Custom Heatmap Colors" width="820" />
</p>

### Light Mode Mica Alt Taskbar Live Preview
<p align="center">
  <img src="docs/screenshots/taskbar-preview-light.png" alt="NetPulse Light Mode Taskbar Preview" width="780" />
</p>

---

## ✨ Key Features

### 1. Native Taskbar Embedding & 10 Visual Styles
- **True `Shell_TrayWnd` Child Window**: Runs on an isolated Win32 layered window thread (not a floating always-on-top overlay), left-docked by default with Left/Right anchor switching and pixel-precise horizontal offset control. Never steals window focus (`WS_EX_NOACTIVATE`) and automatically recovers across DPI changes, Explorer restarts, sleep/resume, and fullscreen games.
- **10 Display Styles × 8 Independent Color Palettes**:
  - Styles: `Precision Arc C2`, `Minimal Line`, `Energy Bar`, `Precision Ticks`, `Pearl Dots`, `Live Trend`, `Aurora Gradient`, `Soft Capsule`, `Monochrome Business`, and `Continuous Arc`.
  - Palettes: `Classic Multi`, `Glacier Blue`, `Lotus Purple`, `Sakura Pink`, `Emerald`, `Amber Gold`, `Titanium Gray`, and `Sea Salt Cyan` — automatically adapting to Dark, Light, and System themes.
  - **Zero Layout Shift**: Every theme shares one strict optical-alignment layout engine with tabular numerals (`tnum`).
- **120Hz+ Silky Animations & Drag-to-Reorder**: Adaptive exponential damping matched to 60Hz–240Hz displays; cursor-following floating drag card + 120Hz FLIP row slide animation + drop-settle spring in Settings.

### 2. Native Windows 11 Glass Backdrops & Popups
- **Adjustable DWM Mica / Acrylic**: Supports `Auto` (Light Mica Alt + contrast-safe Dark Acrylic), `Mica Alt`, `Gaussian Acrylic`, and `Solid` with a **100-tick glass transparency slider**, synced 1:1 across the main window, tray quick panel, and traffic flyout.
- **Interactive Popups**: Double-click the taskbar network area for a 28-day traffic heatmap flyout; hover the tray icon for a click-through (`WS_EX_TRANSPARENT`) live telemetry preview.

### 3. Real Hardware Telemetry & Smart Network Monitoring
- **Dual-GPU Laptop Smart Tracking**: Automatically tracks whichever GPU is actively loaded (e.g. Intel Iris Xe on desktop, auto-switching to NVIDIA dGPU during 3D/CUDA workloads), accurately computes integrated GPU shared memory, supplements Intel RAPL iGPU power, and respects native Win32 PnP D0/D3 power gating without waking sleeping dGPUs.
- **Per-Process Live Network Speed Ranking**: Zero-driver real-time Top 8 bandwidth-consuming processes with merged multi-process grouping, active TCP/UDP connection counts, and segmented tick bars (0% CPU when hidden in tray).
- **Virtual Adapter Deduplication**: Intelligently filters Clash TUN / VPN / Hyper-V / WSL virtual adapters to avoid double-counting traffic, with 4 NIC selection modes and spike/rollover protection.
- **Daily & Monthly Traffic Quota Alerts**: Configurable daily (0–200 GB) and monthly (0–2000 GB) quotas with 80% amber warnings, 100% crimson taskbar alerts, and live progress cards.

### 4. Permanent Tiered SQLite History & Visualization
- **4-Tier SQLite WAL Storage**: In-memory 5-min second ring → 30-day minute rollups → 365-day hourly rollups → **permanent daily & monthly rollups**.
- **Rich Visual Analytics**:
  - **Interactive Trend Bar Chart**: Switch between Total Traffic, Stacked Upload/Download, CPU, Memory, and Temperature over 7 / 14 / 30 periods with live hover inspection.
  - **Quarterly GitHub-Style Heatmap**: 7 metrics with independent per-metric HSL custom color controls.
  - **Full Period Ledger**: Complete daily, full-calendar-month, and full-calendar-year aggregations with day-count badges.
- **Backup & Cloud Sync**: UTF-8 BOM CSV export, SQLite online hot backup/restore, and **WebDAV multi-device sync** (credentials encrypted via Windows DPAPI).

### 5. Achievements Gallery & Native PNG Report Card
- **6 Categories · 27 Real-Data Badges** (including **5 Hidden Easter Eggs**): Secret badges remain masked (`???`) with cryptic hints until earned; unlocking any badge triggers a **120Hz physics confetti celebration overlay**.
- **One-Click Personal Report Card (PNG)**: Offline native `1200 × 760` SDF anti-aliased frosted-glass poster featuring the NetPulse heartbeat logo, lifetime traffic & streak KPIs, hardware specs, metallic honor badges, and a 100-tick progress bar.

### 6. In-App Self-Updater & Portable Mode
- Built-in GitHub Releases checker with one-click in-app update (supports custom mirror prefixes).
- **Portable Mode**: Place an empty `portable.flag` file beside `NetPulse.exe` to store `settings.json` and `netpulse_history.db` inside `./data/`; otherwise data is stored in `%LOCALAPPDATA%\NetPulse\`.

---

## 📦 Download

Grab the latest release from **[GitHub Releases](https://github.com/heihu520/NetPulse/releases/latest)**:
- **`NetPulse.exe`**: Standalone Windows x64 executable.
- **`NetPulse-Portable-x64.zip`**: Ready-to-run portable archive (includes `portable.flag`).

---

## 🛠️ Building from Source (Windows x64 MSVC)

All source crates (`crates/netpulse-core`, `crates/netpulse-history`, `crates/netpulse-ui`, `crates/argus-core`, etc.) are included in this repository.

**Requirements**: Windows 11 / 10 x64, Rust (`stable-x86_64-pc-windows-msvc`, Rust 1.88+), Visual Studio Build Tools (MSVC).

```bat
:: Check compilation
scripts\build-local.bat check

:: Run unit tests
scripts\build-local.bat test

:: Build Release executable (outputs dist\NetPulse.exe)
scripts\build-local.bat release

:: Build portable ZIP archive (outputs dist\NetPulse-Portable-x64.zip)
scripts\build-local.bat portable
```

---

## 🙏 Acknowledgments

NetPulse is built upon and inspired by the following outstanding open-source projects:

- **[Ray-lea/Argus](https://github.com/Ray-lea/Argus)**: NetPulse is derived from Argus's Rust + GPUI Kit + Windows NT Native / D3DKMT / NVML / PDH telemetry foundation and deeply inspired by its modern frosted-glass desktop design. Huge thanks to the Argus authors and contributors!
- **[Zed Industries — GPUI](https://github.com/zed-industries/zed)** & **gpui-kit**: High-framerate GPU-accelerated native desktop UI framework.
- **[microsoft/windows-rs](https://github.com/microsoft/windows-rs)**: Comprehensive Rust bindings for Win32, DWM, WDK, and IP Helper APIs.
- **[rusqlite](https://github.com/rusqlite/rusqlite)** & **SQLite**: Reliable embedded storage powering NetPulse's permanent tiered history and achievements.
- **Rust Open-Source Ecosystem**: Maintainers of `chrono`, `serde`, `png`, `rfd`, and all upstream dependencies.
- **[LINUX DO Community](https://linux.do)**: Thanks to the LINUX DO community for discussion, feedback, and open-source support!

---

## 📄 License

Licensed under the **[GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE)**.  
See [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) for complete third-party copyright notices.
