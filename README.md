# Hubstaff Automator (Rust + Slint Native Edition)

A high-performance, native Windows desktop widget engineered in **Rust + Slint**:
- **Hardware-Accelerated Fluidity**: GPU-rasterized rendering (DirectX / Vulkan via FemtoVG / WGPU) with zero mouse lag and silky 144Hz/60Hz dragging.
- **Standalone Native Binary**: Single standalone `HubstaffAutomator.exe` (~12 MB). Zero Python runtime or interpreter required.
- **Auto-Detection of Hubstaff**: Live detection status badge (`● Detected & Ready` / `● Installed & Running` / `● Not Detected`) with automatic path scanning and custom browse selector.
- **Auto Start / Time In on Boot**: Automatically initializes Hubstaff and begins tracking when Windows boots.
- **12-Hour Automation Times**: Configure shift milestones in standard 12-hour format with AM/PM:
  - **Lunch Pause**: e.g. `12:00 PM`
  - **Lunch Resume**: e.g. `01:00 PM`
  - **Time Out (Stop)**: e.g. `06:00 PM` with dedicated **ON / OFF toggle checkbox**
- **Time Out ON / OFF Toggle**: Click the checkbox on `Time Out (Stop):` to enable or disable automatic shift cutoff (for overtime or flexible hours). When disabled, the time fields are dimmed and auto-stop is skipped.
- **Header Status Pill**: Live tracking status (`🟢 TRACKING`, `🟡 PAUSED`, `🔴 STOPPED`, `⚪ IDLE`) embedded right in the title bar.
- **Minimize to Notification Tray**: Checkbox to hide window completely into Windows system tray on minimize (`—`).
- **System Tray Controls**: Click tray icon to restore the widget, or use context menu to exit.

---

## Quick Start

### 1. Launch the Native Executable
Double-click `HubstaffAutomator.exe` directly in `d:\random shit`!
```cmd
d:\random shit\HubstaffAutomator.exe
```

### 2. Desktop Shortcut
Run in PowerShell to create a shortcut on your Desktop:
```powershell
powershell -ExecutionPolicy Bypass -File .\create_desktop_shortcut.ps1
```

---

## Configuration (`hubstaff_widget_config.json`)

The widget automatically persists your settings into `hubstaff_widget_config.json`:

```json
{
  "lunch_pause": "12:00 PM",
  "lunch_resume": "01:00 PM",
  "time_out": "06:00 PM",
  "timeout_enabled": true,
  "auto_schedule_enabled": true,
  "startup_delay_seconds": 10,
  "start_with_windows": true,
  "minimize_to_tray": true,
  "active_days": [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday"
  ],
  "hubstaff_app_path": "auto",
  "hubstaff_cli_path": "auto",
  "project_id": "",
  "sound_alerts": true,
  "always_on_top": true,
  "window_x": null,
  "window_y": null
}
```

---

## Source Structure

```
d:\random shit\
├── HubstaffAutomator.exe       # Standalone compiled release binary
├── create_desktop_shortcut.ps1 # Desktop shortcut installer
├── hubstaff_slint\             # Full Rust source code
│   ├── Cargo.toml
│   └── src\
│       ├── main.rs             # Slint UI markup, events & scheduler thread
│       ├── config.rs           # JSON configuration manager
│       ├── hubstaff.rs         # Hubstaff detection & CLI/deep-link automation
│       ├── startup.rs          # Windows Registry auto-run integration
│       └── tray.rs             # System Tray icon and menu
└── README.md
```
# Hubstaff-Automator
