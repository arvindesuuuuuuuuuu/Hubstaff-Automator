# Hubstaff Automator (Rust + Slint Native Edition)

[![Release](https://img.shields.io/github/v/release/arvindesuuuuuuuuuu/Hubstaff-Automator?logo=github&style=flat-square)](https://github.com/arvindesuuuuuuuuuu/Hubstaff-Automator/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/arvindesuuuuuuuuuu/Hubstaff-Automator/total?style=flat-square)](https://github.com/arvindesuuuuuuuuuu/Hubstaff-Automator/releases)

<p align="center">
  <img src="assets/screenshot.png" alt="Hubstaff Automator Widget" width="380" />
</p>

A high-performance, native Windows desktop widget engineered in **Rust + Slint**:
- **Hardware-Accelerated Fluidity**: GPU-rasterized rendering (DirectX / Vulkan via FemtoVG / WGPU) with zero mouse lag and silky 144Hz/60Hz dragging.
- **Standalone Native Binary**: Single standalone `HubstaffAutomator.exe`. Zero Python runtime or interpreter required.
- **Auto-Detection of Hubstaff**: Live detection status badge (`Installed & Running` / `Detected & Ready` / `Not Detected`) with dedicated **Rescan** and **Browse** buttons.
- **Auto Cursor Move**: Toggle switch that reveals an interval slider (`5s` to `60s`, default `30s`) with `-5s`/`+5s` step controls, a live countdown, **Only move while Hubstaff is tracking**, and **Mix occasional harmless key tap (F15)**. Uses system idle-gating (`GetLastInputInfo`), randomized interval jitter (`0.6x–1.5x`) with occasional natural reading pauses, and smooth multi-step curved cursor glides without drifting the pointer or interrupting active mouse clicks/drags.
- **Invisible to Screenshots**: Enabled by default via Windows `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so Hubstaff and screen-capture tools cannot see the widget window (toggleable via **Hide widget from screenshots**).
- **Auto Start / Time In on Boot**: Starts in the background at Windows sign-in and applies your schedule after the configured startup delay. Automation respects active workdays, lunch breaks, and the time-out cutoff.
- **12-Hour Automation Times**: Configure shift milestones in standard 12-hour format with AM/PM:
  - **Lunch Pause**: e.g. `12:00 PM`
  - **Lunch Resume**: e.g. `01:00 PM`
  - **Time Out (Stop)**: e.g. `06:00 PM` with dedicated **ON / OFF toggle checkbox**
- **Time Out ON / OFF Toggle**: Click the checkbox on `Time Out (Stop):` to enable or disable automatic shift cutoff (for overtime or flexible hours). When disabled, the time fields are dimmed and auto-stop is skipped.
- **Header Status Pill**: Shows `TRACKING` or `IDLE` after a successful Hubstaff CLI status query, and `UNKNOWN` when status cannot be read.
- **Minimize to Notification Tray**: Checkbox to hide window completely into Windows system tray on minimize (`—`).
- **System Tray Controls**: Click tray icon to restore the widget, or use context menu to exit.
- **Close to Tray**: Clicking **X**, pressing **Alt+F4**, or closing from the taskbar hides the widget in the Windows notification area. Scheduling continues in the background. Right-click its tray icon and choose **Exit** to quit completely.
- **Reliable Scheduling**: Delayed checks and sleep/resume catch up to the latest scheduled event, with independent occurrences each day.

---

## 🚀 Downloads & Installation

Get the latest release from the [**Releases Page**](https://github.com/arvindesuuuuuuuuuu/Hubstaff-Automator/releases/latest):

| Package | Description | Direct Download |
| :--- | :--- | :--- |
| **Windows Installer** | **Recommended.** Installs the application to Program Files, sets up Desktop / Start Menu shortcuts, and integrates auto-start on Windows boot. | [⬇️ Download `HubstaffAutomator_Setup.exe`](https://github.com/arvindesuuuuuuuuuu/Hubstaff-Automator/releases/latest/download/HubstaffAutomator_Setup.exe) |
| **Portable Binary** | Standalone single executable. Zero installation required — run directly from any folder or USB drive. | [⬇️ Download `HubstaffAutomator.exe`](https://github.com/arvindesuuuuuuuu/Hubstaff-Automator/releases/latest/download/HubstaffAutomator.exe) |

---

## Quick Start

### 1. Launch the Native Executable
Download and run `HubstaffAutomator_Setup.exe` to install, or run `HubstaffAutomator.exe` directly.

Closing the window leaves the automator running in the notification area at the bottom right of Windows. Click its icon (possibly under the hidden-icons arrow) or choose **Open Widget** to restore it. Opening the executable again also restores the existing widget. Only **Exit** in the tray menu fully quits it.

Enable **Launch widget on Windows Startup** and click **Save Schedule** to start in the tray at sign-in. You can also launch it directly with `HubstaffAutomator.exe --background`.

### 2. Desktop Shortcut (Portable Version)
If using the portable binary, you can run the included PowerShell script to create a shortcut on your Desktop:
```powershell
powershell -ExecutionPolicy Bypass -File .\create_desktop_shortcut.ps1
```

---

## Configuration (`hubstaff_widget_config.json`)

The widget saves settings to `%LOCALAPPDATA%\HubstaffAutomator\hubstaff_widget_config.json`. On first launch it migrates an existing configuration beside the executable, or from the launch directory, while retaining the original. Subsequent launches use the stable user settings location.

Missing settings receive defaults. Invalid configuration files are preserved and automation stays disabled until the file is repaired and the app restarted. Invalid schedule times and failed saves are shown in the widget instead of being reported as successful.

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
  "close_on_timeout": false,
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
  "hide_from_screenshots": true,
  "auto_cursor_enabled": false,
  "auto_cursor_interval_seconds": 30,
  "auto_cursor_only_when_tracking": true,
  "auto_cursor_mix_key_tap": true,
  "window_x": null,
  "window_y": null
}
```

Hubstaff's first scripted-control query can prompt for permission. Choose **Always allow** in Hubstaff to enable unattended CLI control. Queries have a five-second timeout, and a failure to read status is displayed as `UNKNOWN`.

`sound_alerts` is retained for compatibility with the Python implementation; the native widget uses visual feedback.

## Building and testing

From `hubstaff_slint`, run `cargo test --lib --locked` for configuration, scheduler, and command-handling regression tests. These tests also run on Linux without the Windows UI dependencies.

On Windows, run `cargo build --release --locked` to build the application. The MSVC build statically links the C runtime so a separate Visual C++ Redistributable is not required. Copy `target\release\hubstaff_automator.exe` to `HubstaffAutomator.exe` in the repository root before compiling `installer.iss` with Inno Setup.

Linux cross-builds require the `x86_64-pc-windows-gnu` Rust target and MinGW compiler/binutils on `PATH`.

Tagged pushes create releases automatically. Manual GitHub Actions releases require a version tag input such as `v1.0.1`; formatting, compilation, and tests run before packaging.

---

## Source Structure

```
Hubstaff-Automator/
├── .github/workflows/
│   └── release.yml             # Automated CI/CD release workflow
├── assets/
│   └── screenshot.png          # Widget preview screenshot
├── HubstaffAutomator.exe       # Standalone compiled release binary
├── installer/
│   └── HubstaffAutomator_Setup.exe # Windows setup installer
├── installer.iss               # Inno Setup compilation script
├── create_desktop_shortcut.ps1 # Desktop shortcut installer
├── hubstaff_slint/             # Full Rust source code
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs             # Slint UI markup, events & worker threads
│       ├── config.rs           # JSON configuration manager
│       ├── cursor.rs           # Auto cursor move interval state & Win32 nudge
│       ├── command.rs          # Bounded CLI execution and response parsing
│       ├── hubstaff.rs         # Hubstaff detection & CLI/deep-link automation
│       ├── scheduler.rs        # Schedule reconciliation and regression tests
│       ├── lib.rs              # Shared logic and portable test entry point
│       ├── startup.rs          # Windows Registry auto-run integration
│       └── tray.rs             # System Tray icon and menu
└── README.md
```
