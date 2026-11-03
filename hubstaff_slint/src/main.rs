#![windows_subsystem = "windows"]

mod config;
mod hubstaff;
mod startup;
mod tray;

use chrono::{Local, Timelike};
use config::ConfigManager;
use hubstaff::{HubstaffController, InstallationStatus};
use slint::{ComponentHandle, SharedString};
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tray_icon::menu::MenuEvent;
use tray_icon::TrayIconEvent;
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, EnumWindows, FindWindowW, GetCursorPos, GetWindowLongW,
    GetWindowThreadProcessId, SetForegroundWindow, SetWindowLongW, SetWindowPos, SetWindowTextW,
    ShowWindow, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

unsafe extern "system" fn enum_thread_wnd_callback(hwnd: HWND, lparam: LPARAM) -> i32 {
    let ptr = lparam as *mut HWND;
    unsafe {
        *ptr = hwnd;
    }
    0
}

unsafe extern "system" fn enum_process_wnd_callback(hwnd: HWND, lparam: LPARAM) -> i32 {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        let my_pid = windows_sys::Win32::System::Threading::GetCurrentProcessId();
        if pid == my_pid {
            let ptr = lparam as *mut HWND;
            *ptr = hwnd;
            0
        } else {
            1
        }
    }
}

fn get_current_window_hwnd() -> Option<HWND> {
    unsafe {
        let tid = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        let mut target_hwnd: HWND = std::ptr::null_mut();
        EnumThreadWindows(
            tid,
            Some(enum_thread_wnd_callback),
            &mut target_hwnd as *mut _ as isize,
        );
        if !target_hwnd.is_null() {
            return Some(target_hwnd);
        }

        // Fallback: search by process ID across windows on current desktop
        EnumWindows(
            Some(enum_process_wnd_callback),
            &mut target_hwnd as *mut _ as isize,
        );
        if !target_hwnd.is_null() {
            Some(target_hwnd)
        } else {
            None
        }
    }
}

fn configure_native_window(hwnd: HWND, always_on_top: bool) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        // Set window title so FindWindowW, Taskbar, and Task Manager identify it
        let title_wide: Vec<u16> = std::ffi::OsStr::new("Hubstaff Automator")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        SetWindowTextW(hwnd, title_wide.as_ptr());

        // Ensure WS_EX_APPWINDOW is set so it appears in taskbar and Alt-Tab
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        SetWindowLongW(
            hwnd,
            GWL_EXSTYLE,
            (ex_style | WS_EX_APPWINDOW as i32) & !(WS_EX_TOOLWINDOW as i32),
        );

        // Apply Topmost if pinned
        let insert_after = if always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        SetWindowPos(
            hwnd,
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );

        // Ensure it is shown and brought to front
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        log_step(&format!("Native window configured successfully: HWND={:?}", hwnd));
    }
}

fn log_step(msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("d:\\random shit\\debug.log") {
        let _ = writeln!(f, "[{}] {}", Local::now().to_rfc3339(), msg);
    }
}

slint::slint! {
    export component MainWindow inherits Window {
        title: "Hubstaff Automator";
        no-frame: true;
        width: 350px;
        height: 415px;
        background: #11121A;

        in-out property <bool> is_tracking: false;
        in-out property <string> status_text: "IDLE";
        in-out property <color> status_bg: #252D3D;
        in-out property <string> detect_status: "● Checking...";
        in-out property <color> detect_color: #F59E0B;
        in-out property <string> detect_btn_text: "Browse...";

        in-out property <string> lunch_pause_time: "12:00";
        in-out property <string> lunch_pause_ampm: "PM";

        in-out property <string> lunch_resume_time: "01:00";
        in-out property <string> lunch_resume_ampm: "PM";

        in-out property <bool> timeout_enabled: true;
        in-out property <string> timeout_time: "06:00";
        in-out property <string> timeout_ampm: "PM";

        in-out property <bool> auto_schedule_enabled: true;
        in-out property <bool> minimize_to_tray: true;
        in-out property <bool> launch_on_startup: false;
        in-out property <bool> is_always_on_top: true;

        in-out property <string> save_btn_text: "Save Schedule";
        in-out property <color> save_btn_bg: #06B6D4;

        callback drag_started();
        callback drag_moved();
        callback toggle_pin();
        callback minimize_window();
        callback close_window();
        callback handle_detect_action();
        callback toggle_lunch_pause_ampm();
        callback toggle_lunch_resume_ampm();
        callback toggle_timeout_ampm();
        callback save_schedule();

        VerticalLayout {
            padding: 0px;
            spacing: 0px;

            // 1. Draggable Header Bar
            Rectangle {
                height: 38px;
                background: #191B26;

                TouchArea {
                    pointer-event(event) => {
                        if (event.button == PointerEventButton.left && event.kind == PointerEventKind.down) {
                            root.drag_started();
                        }
                    }
                    moved => {
                        if (self.pressed) {
                            root.drag_moved();
                        }
                    }
                }

                HorizontalLayout {
                    height: 100%;
                    padding-left: 12px;
                    padding-right: 10px;
                    alignment: space-between;

                    // Left Side: Cyan Vector Bolt + Title + Status Pill
                    HorizontalLayout {
                        spacing: 8px;
                        alignment: start;

                        // 1. Cyan Vector Lightning Bolt
                        VerticalLayout {
                            alignment: center;
                            Path {
                                width: 11px;
                                height: 14px;
                                fill: #06B6D4;
                                commands: "M 6 0 L 0 8 L 5 8 L 4 14 L 11 5 L 6 5 Z";
                            }
                        }

                        // 2. Window Title
                        VerticalLayout {
                            alignment: center;
                            Text {
                                text: "Hubstaff Automator";
                                font-size: 11px;
                                font-weight: 700;
                                color: #F8FAFC;
                            }
                        }

                        // 3. Status Badge Pill
                        VerticalLayout {
                            alignment: center;
                            Rectangle {
                                height: 20px;
                                border-radius: 10px;
                                background: root.status_bg;
                                border-width: 1px;
                                border-color: root.is_tracking ? #059669 : #3B455C;

                                HorizontalLayout {
                                    padding-left: 8px;
                                    padding-right: 8px;
                                    spacing: 5px;
                                    alignment: center;

                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 6px;
                                            height: 6px;
                                            border-radius: 3px;
                                            background: root.is_tracking ? #10B981 : transparent;
                                            border-width: root.is_tracking ? 0px : 1.5px;
                                            border-color: root.is_tracking ? transparent : #94A3B8;
                                        }
                                    }

                                    VerticalLayout {
                                        alignment: center;
                                        Text {
                                            text: root.status_text;
                                            font-size: 9px;
                                            font-weight: 800;
                                            color: root.is_tracking ? #10B981 : #CBD5E1;
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Right Side: Window Control Buttons
                    HorizontalLayout {
                        spacing: 4px;
                        alignment: end;

                        // Pin Button (45-degree angled vector pushpin)
                        VerticalLayout {
                            alignment: center;
                            Rectangle {
                                width: 24px;
                                height: 24px;
                                border-radius: 4px;
                                background: pin_touch.has-hover ? #252839 : transparent;

                                Path {
                                    width: 14px;
                                    height: 14px;
                                    x: (parent.width - self.width) / 2;
                                    y: (parent.height - self.height) / 2;
                                    stroke: root.is_always_on_top ? #06B6D4 : #64748B;
                                    stroke-width: 1.5px;
                                    commands: "M 5 9 L 1 13 M 3 7 L 7 11 M 9 1 L 13 5";
                                }
                                Path {
                                    width: 14px;
                                    height: 14px;
                                    x: (parent.width - self.width) / 2;
                                    y: (parent.height - self.height) / 2;
                                    fill: root.is_always_on_top ? #06B6D4 : #64748B;
                                    commands: "M 5 9 L 9 5 L 11 7 L 7 11 Z M 9 5 L 8 4 L 10 2 L 11 3 Z";
                                }

                                pin_touch := TouchArea {
                                    clicked => { root.toggle_pin(); }
                                }
                            }
                        }

                        // Minimize Button
                        VerticalLayout {
                            alignment: center;
                            Rectangle {
                                width: 24px;
                                height: 24px;
                                border-radius: 4px;
                                background: min_touch.has-hover ? #252839 : transparent;

                                Rectangle {
                                    width: 10px;
                                    height: 2px;
                                    border-radius: 1px;
                                    background: min_touch.has-hover ? #FFFFFF : #94A3B8;
                                    x: (parent.width - self.width) / 2;
                                    y: (parent.height - self.height) / 2;
                                }

                                min_touch := TouchArea {
                                    clicked => { root.minimize_window(); }
                                }
                            }
                        }

                        // Close Button
                        VerticalLayout {
                            alignment: center;
                            Rectangle {
                                width: 24px;
                                height: 24px;
                                border-radius: 4px;
                                background: close_touch.has-hover ? #EF4444 : transparent;

                                Path {
                                    width: 10px;
                                    height: 10px;
                                    x: (parent.width - self.width) / 2;
                                    y: (parent.height - self.height) / 2;
                                    stroke: close_touch.has-hover ? #FFFFFF : #94A3B8;
                                    stroke-width: 1.5px;
                                    commands: "M 1 1 L 9 9 M 9 1 L 1 9";
                                }

                                close_touch := TouchArea {
                                    clicked => { root.close_window(); }
                                }
                            }
                        }
                    }
                }
            }

            // 2. Main Content Card Area
            Rectangle {
                background: #11121A;

                HorizontalLayout {
                    padding-left: 9px;
                    padding-right: 9px;
                    padding-top: 8px;
                    padding-bottom: 9px;

                    Rectangle {
                        background: #161824;
                        border-radius: 6px;
                        border-width: 1px;
                        border-color: #232738;

                        VerticalLayout {
                            padding: 12px;
                            spacing: 8px;

                            // Detection Row Box
                            Rectangle {
                                height: 32px;
                                background: #1C1F2E;
                                border-radius: 5px;
                                border-width: 1px;
                                border-color: #2A2F45;

                                HorizontalLayout {
                                    padding-left: 10px;
                                    padding-right: 8px;
                                    alignment: space-between;

                                    VerticalLayout {
                                        alignment: center;
                                        HorizontalLayout {
                                            spacing: 6px;
                                            alignment: start;
                                            Text {
                                                text: "Hubstaff:";
                                                font-size: 10px;
                                                font-weight: 700;
                                                color: #94A3B8;
                                                vertical-alignment: center;
                                            }
                                            Text {
                                                text: root.detect_status;
                                                font-size: 10px;
                                                font-weight: 700;
                                                color: root.detect_color;
                                                vertical-alignment: center;
                                            }
                                        }
                                    }

                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 68px;
                                            height: 22px;
                                            border-radius: 4px;
                                            border-width: 1px;
                                            border-color: #3B425C;
                                            background: detect_btn_touch.has-hover ? #323850 : #24283A;
                                            Text {
                                                text: root.detect_btn_text;
                                                font-size: 9px;
                                                font-weight: 700;
                                                color: #F8FAFC;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }
                                            detect_btn_touch := TouchArea {
                                                clicked => { root.handle_detect_action(); }
                                            }
                                        }
                                    }
                                }
                            }

                            // Subtitle
                            Text {
                                text: "Automation Schedule Times (12h format):";
                                font-size: 10px;
                                font-weight: 700;
                                color: #06B6D4;
                            }

                            // Row 1: Lunch Pause
                            HorizontalLayout {
                                alignment: space-between;
                                Text {
                                    text: "Lunch Pause:";
                                    font-size: 10px;
                                    font-weight: 500;
                                    color: #F8FAFC;
                                    vertical-alignment: center;
                                }
                                HorizontalLayout {
                                    spacing: 5px;
                                    Rectangle {
                                        width: 58px;
                                        height: 24px;
                                        background: #1C1F2E;
                                        border-radius: 4px;
                                        border-width: 1px;
                                        border-color: #2D3247;
                                        TextInput {
                                            text <=> root.lunch_pause_time;
                                            font-size: 10px;
                                            color: #F8FAFC;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }
                                    Rectangle {
                                        width: 44px;
                                        height: 24px;
                                        background: lp_ampm_touch.has-hover ? #2A2F45 : #1C1F2E;
                                        border-radius: 4px;
                                        border-width: 1px;
                                        border-color: #2D3247;
                                        Text {
                                            text: root.lunch_pause_ampm;
                                            font-size: 9px;
                                            font-weight: 700;
                                            color: #06B6D4;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                        lp_ampm_touch := TouchArea {
                                            clicked => { root.toggle_lunch_pause_ampm(); }
                                        }
                                    }
                                }
                            }

                            // Row 2: Lunch Resume
                            HorizontalLayout {
                                alignment: space-between;
                                Text {
                                    text: "Lunch Resume:";
                                    font-size: 10px;
                                    font-weight: 500;
                                    color: #F8FAFC;
                                    vertical-alignment: center;
                                }
                                HorizontalLayout {
                                    spacing: 5px;
                                    Rectangle {
                                        width: 58px;
                                        height: 24px;
                                        background: #1C1F2E;
                                        border-radius: 4px;
                                        border-width: 1px;
                                        border-color: #2D3247;
                                        TextInput {
                                            text <=> root.lunch_resume_time;
                                            font-size: 10px;
                                            color: #F8FAFC;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }
                                    Rectangle {
                                        width: 44px;
                                        height: 24px;
                                        background: lr_ampm_touch.has-hover ? #2A2F45 : #1C1F2E;
                                        border-radius: 4px;
                                        border-width: 1px;
                                        border-color: #2D3247;
                                        Text {
                                            text: root.lunch_resume_ampm;
                                            font-size: 9px;
                                            font-weight: 700;
                                            color: #06B6D4;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                        lr_ampm_touch := TouchArea {
                                            clicked => { root.toggle_lunch_resume_ampm(); }
                                        }
                                    }
                                }
                            }

                            // Row 3: Time Out (Stop) with Checkbox Toggle
                            HorizontalLayout {
                                alignment: space-between;
                                Rectangle {
                                    width: 140px;
                                    height: 24px;
                                    HorizontalLayout {
                                        spacing: 8px;
                                        alignment: start;
                                        VerticalLayout {
                                            alignment: center;
                                            Rectangle {
                                                width: 15px;
                                                height: 15px;
                                                border-radius: 3px;
                                                background: root.timeout_enabled ? #06B6D4 : #1C1F2E;
                                                border-width: 1px;
                                                border-color: root.timeout_enabled ? #06B6D4 : #2D3247;
                                                Text {
                                                    text: root.timeout_enabled ? "✓" : "";
                                                    font-size: 9px;
                                                    font-weight: 800;
                                                    color: #FFFFFF;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }
                                            }
                                        }
                                        VerticalLayout {
                                            alignment: center;
                                            Text {
                                                text: "Time Out (Stop):";
                                                font-size: 10px;
                                                font-weight: 500;
                                                color: root.timeout_enabled ? #F8FAFC : #64748B;
                                                vertical-alignment: center;
                                            }
                                        }
                                    }
                                    TouchArea {
                                        clicked => { root.timeout_enabled = !root.timeout_enabled; }
                                    }
                                }

                                HorizontalLayout {
                                    spacing: 5px;
                                    Rectangle {
                                        width: 58px;
                                        height: 24px;
                                        background: root.timeout_enabled ? #1C1F2E : #131520;
                                        border-radius: 4px;
                                        border-width: 1px;
                                        border-color: root.timeout_enabled ? #2D3247 : #1D202F;
                                        TextInput {
                                            enabled: root.timeout_enabled;
                                            text <=> root.timeout_time;
                                            font-size: 10px;
                                            color: root.timeout_enabled ? #F8FAFC : #475569;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }
                                    Rectangle {
                                        width: 44px;
                                        height: 24px;
                                        background: root.timeout_enabled ? (to_ampm_touch.has-hover ? #2A2F45 : #1C1F2E) : #131520;
                                        border-radius: 4px;
                                        border-width: 1px;
                                        border-color: root.timeout_enabled ? #2D3247 : #1D202F;
                                        Text {
                                            text: root.timeout_ampm;
                                            font-size: 9px;
                                            font-weight: 700;
                                            color: root.timeout_enabled ? #06B6D4 : #475569;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                        to_ampm_touch := TouchArea {
                                            enabled: root.timeout_enabled;
                                            clicked => { root.toggle_timeout_ampm(); }
                                        }
                                    }
                                }
                            }

                            // Subtle Divider
                            Rectangle {
                                height: 1px;
                                background: #232738;
                            }

                            // Checkbox 1: Enable auto-schedule
                            Rectangle {
                                height: 22px;
                                HorizontalLayout {
                                    spacing: 8px;
                                    alignment: start;
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 15px;
                                            height: 15px;
                                            border-radius: 3px;
                                            background: root.auto_schedule_enabled ? #06B6D4 : #1C1F2E;
                                            border-width: 1px;
                                            border-color: root.auto_schedule_enabled ? #06B6D4 : #2D3247;
                                            Text {
                                                text: root.auto_schedule_enabled ? "✓" : "";
                                                font-size: 9px;
                                                font-weight: 800;
                                                color: #FFFFFF;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }
                                        }
                                    }
                                    VerticalLayout {
                                        alignment: center;
                                        Text {
                                            text: "Enable auto-schedule automation";
                                            font-size: 10px;
                                            color: #F8FAFC;
                                            vertical-alignment: center;
                                        }
                                    }
                                }
                                TouchArea {
                                    clicked => { root.auto_schedule_enabled = !root.auto_schedule_enabled; }
                                }
                            }

                            // Checkbox 2: Hide window to notification tray on minimize
                            Rectangle {
                                height: 22px;
                                HorizontalLayout {
                                    spacing: 8px;
                                    alignment: start;
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 15px;
                                            height: 15px;
                                            border-radius: 3px;
                                            background: root.minimize_to_tray ? #06B6D4 : #1C1F2E;
                                            border-width: 1px;
                                            border-color: root.minimize_to_tray ? #06B6D4 : #2D3247;
                                            Text {
                                                text: root.minimize_to_tray ? "✓" : "";
                                                font-size: 9px;
                                                font-weight: 800;
                                                color: #FFFFFF;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }
                                        }
                                    }
                                    VerticalLayout {
                                        alignment: center;
                                        Text {
                                            text: "Hide window to notification tray on minimize";
                                            font-size: 10px;
                                            color: #F8FAFC;
                                            vertical-alignment: center;
                                        }
                                    }
                                }
                                TouchArea {
                                    clicked => { root.minimize_to_tray = !root.minimize_to_tray; }
                                }
                            }

                            // Checkbox 3: Launch widget on Windows Startup
                            Rectangle {
                                height: 22px;
                                HorizontalLayout {
                                    spacing: 8px;
                                    alignment: start;
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 15px;
                                            height: 15px;
                                            border-radius: 3px;
                                            background: root.launch_on_startup ? #06B6D4 : #1C1F2E;
                                            border-width: 1px;
                                            border-color: root.launch_on_startup ? #06B6D4 : #2D3247;
                                            Text {
                                                text: root.launch_on_startup ? "✓" : "";
                                                font-size: 9px;
                                                font-weight: 800;
                                                color: #FFFFFF;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }
                                        }
                                    }
                                    VerticalLayout {
                                        alignment: center;
                                        Text {
                                            text: "Launch widget on Windows Startup";
                                            font-size: 10px;
                                            color: #F8FAFC;
                                            vertical-alignment: center;
                                        }
                                    }
                                }
                                TouchArea {
                                    clicked => { root.launch_on_startup = !root.launch_on_startup; }
                                }
                            }

                            // Footnote
                            Text {
                                text: "* Time In starts automatically on PC boot";
                                font-size: 9px;
                                font-italic: true;
                                color: #64748B;
                            }

                            // Save Schedule Button
                            Rectangle {
                                height: 30px;
                                border-radius: 4px;
                                background: save_btn_touch.has-hover ? #0891B2 : root.save_btn_bg;
                                Text {
                                    text: root.save_btn_text;
                                    font-size: 11px;
                                    font-weight: 700;
                                    color: #FFFFFF;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }
                                save_btn_touch := TouchArea {
                                    clicked => { root.save_schedule(); }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn split_12h(raw: &str) -> (String, String) {
    let s = raw.trim().to_uppercase();
    if s.contains("PM") {
        (s.replace("PM", "").trim().to_string(), "PM".to_string())
    } else if s.contains("AM") {
        (s.replace("AM", "").trim().to_string(), "AM".to_string())
    } else {
        ("12:00".to_string(), "PM".to_string())
    }
}

fn parse_time_12h_to_hm(time_str: &str, ampm: &str) -> Option<(u32, u32)> {
    let clean = time_str.replace("AM", "").replace("PM", "").trim().to_string();
    let parts: Vec<&str> = clean.split(':').collect();
    if parts.len() != 2 {
        return None;
    }
    let mut h: u32 = parts[0].trim().parse().ok()?;
    let m: u32 = parts[1].trim().parse().ok()?;

    if h < 1 || h > 12 || m > 59 {
        return None;
    }

    let is_pm = if !ampm.is_empty() {
        ampm.to_uppercase().contains("PM")
    } else {
        time_str.to_uppercase().contains("PM")
    };

    if is_pm {
        if h != 12 {
            h += 12;
        }
    } else if h == 12 {
        h = 0;
    }

    Some((h, m))
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        log_step(&format!("PANIC: {:?}", info));
    }));
    log_step("Entering main()");
    if let Err(e) = run_app() {
        log_step(&format!("FATAL ERROR: {:?}", e));
    }
    log_step("Exiting main()");
}

fn run_app() -> Result<(), Box<dyn std::error::Error>> {
    log_step("Starting run_app()");

    let title_wide: Vec<u16> = std::ffi::OsStr::new("Hubstaff Automator")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mutex_name: Vec<u16> = std::ffi::OsStr::new("HubstaffAutomator_SingleInstance_Mutex")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let _mutex = unsafe {
        windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 1, mutex_name.as_ptr())
    };
    if unsafe { windows_sys::Win32::Foundation::GetLastError() }
        == windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS
    {
        log_step("Another instance is already running; checking for window.");
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), title_wide.as_ptr());
            if !hwnd.is_null() {
                log_step("Found existing window; unhiding and bringing to foreground.");
                ShowWindow(hwnd, SW_SHOW);
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
                return Ok(());
            } else {
                log_step("Existing window handle not found by title; exiting duplicate.");
                return Ok(());
            }
        }
    }
    let config_mgr = Arc::new(Mutex::new(ConfigManager::new()));
    let cfg = config_mgr.lock().unwrap().config.clone();

    let controller = Arc::new(Mutex::new(HubstaffController::new(
        cfg.hubstaff_app_path.clone(),
        cfg.hubstaff_cli_path.clone(),
    )));

    // Auto-detect project ID from Hubstaff local data if missing in config
    if cfg.project_id.is_empty() {
        let ctrl = controller.lock().unwrap();
        if let Some((id, name)) = ctrl.auto_detect_project() {
            log_step(&format!("Auto-detected Hubstaff project: {} ({})", name, id));
            let mut mgr = config_mgr.lock().unwrap();
            mgr.config.project_id = id;
            mgr.save();
        }
    }

    log_step("Before MainWindow::new()");
    let window = match MainWindow::new() {
        Ok(w) => {
            log_step("MainWindow created successfully");
            w
        }
        Err(e) => {
            log_step(&format!("MainWindow::new() failed with: {:?}", e));
            return Err(Box::new(e));
        }
    };
    log_step("Calling window.window().show()");
    let _ = window.window().show();
    window.window().set_minimized(false);

    let main_hwnd = get_current_window_hwnd();
    if let Some(hwnd) = main_hwnd {
        configure_native_window(hwnd, cfg.always_on_top);
    } else {
        log_step("get_current_window_hwnd() initial lookup returned None; will configure on event loop");
    }

    let top_en = cfg.always_on_top;
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hwnd) = get_current_window_hwnd() {
            configure_native_window(hwnd, top_en);
        }
    });

    // Initialize System Tray
    let (_tray_icon, show_item, exit_item) = tray::create_tray()?;
    let show_id = show_item.id().clone();
    let exit_id = exit_item.id().clone();
    log_step("System tray created");

    // Populate initial UI properties from config
    let (lp_time, lp_ampm) = split_12h(&cfg.lunch_pause);
    let (lr_time, lr_ampm) = split_12h(&cfg.lunch_resume);
    let (to_time, to_ampm) = split_12h(&cfg.time_out);

    window.set_lunch_pause_time(SharedString::from(lp_time));
    window.set_lunch_pause_ampm(SharedString::from(lp_ampm));
    window.set_lunch_resume_time(SharedString::from(lr_time));
    window.set_lunch_resume_ampm(SharedString::from(lr_ampm));
    window.set_timeout_time(SharedString::from(to_time));
    window.set_timeout_ampm(SharedString::from(to_ampm));

    window.set_timeout_enabled(cfg.timeout_enabled);
    window.set_auto_schedule_enabled(cfg.auto_schedule_enabled);
    window.set_minimize_to_tray(cfg.minimize_to_tray);
    window.set_launch_on_startup(startup::is_startup_enabled());
    window.set_is_always_on_top(cfg.always_on_top);

    // Auto-detect project ID if not already saved in config
    let initial_detected_project = {
        let ctrl = controller.lock().unwrap();
        ctrl.auto_detect_project()
    };
    if let Some((pid, _pname)) = initial_detected_project {
        let mut mgr = config_mgr.lock().unwrap();
        if mgr.config.project_id.is_empty() {
            mgr.config.project_id = pid;
            mgr.save();
        }
    }

    let initial_tracking = {
        let ctrl = controller.lock().unwrap();
        ctrl.get_tracking_status().0
    };
    if initial_tracking {
        window.set_is_tracking(true);
        window.set_status_text(SharedString::from("TRACKING"));
        window.set_status_bg(slint::Color::from_rgb_u8(5, 150, 105));
    } else {
        window.set_is_tracking(false);
        window.set_status_text(SharedString::from("IDLE"));
        window.set_status_bg(slint::Color::from_rgb_u8(37, 45, 61));
    }

    // Initial detection status
    {
        let ctrl = controller.lock().unwrap();
        let (status, label) = ctrl.check_installation();
        window.set_detect_status(SharedString::from(&label));
        match status {
            InstallationStatus::Running | InstallationStatus::Detected => {
                window.set_detect_color(slint::Color::from_rgb_u8(16, 185, 129));
                window.set_detect_btn_text(SharedString::from("Rescan"));
            }
            InstallationStatus::NotFound => {
                window.set_detect_color(slint::Color::from_rgb_u8(245, 158, 11));
                window.set_detect_btn_text(SharedString::from("Browse..."));
            }
        }
    }

    // Smooth 1:1 Hardware Windows Mouse Drag Handler
    let win_weak = window.as_weak();
    let drag_origin: Arc<Mutex<Option<(i32, i32, i32, i32)>>> = Arc::new(Mutex::new(None));

    let drag_start_ref = drag_origin.clone();
    let win_weak_start = win_weak.clone();
    window.on_drag_started(move || {
        if let Some(w) = win_weak_start.upgrade() {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
            }
            let win_pos = w.window().position();
            let mut orig = drag_start_ref.lock().unwrap();
            *orig = Some((pt.x, pt.y, win_pos.x, win_pos.y));
        }
    });

    let drag_move_ref = drag_origin.clone();
    let win_weak_move = win_weak.clone();
    window.on_drag_moved(move || {
        if let Some(w) = win_weak_move.upgrade() {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
            }
            let orig = drag_move_ref.lock().unwrap();
            if let Some((start_cursor_x, start_cursor_y, start_win_x, start_win_y)) = *orig {
                let dx = pt.x - start_cursor_x;
                let dy = pt.y - start_cursor_y;
                w.window().set_position(slint::PhysicalPosition::new(
                    start_win_x + dx,
                    start_win_y + dy,
                ));
            }
        }
    });

    // Pin Toggle
    let win_weak = window.as_weak();
    let cfg_mgr_pin = config_mgr.clone();
    window.on_toggle_pin(move || {
        if let Some(w) = win_weak.upgrade() {
            let cur = w.get_is_always_on_top();
            let next = !cur;
            w.set_is_always_on_top(next);
            let mut mgr = cfg_mgr_pin.lock().unwrap();
            mgr.config.always_on_top = next;
            mgr.save();

            if let Some(hwnd) = get_current_window_hwnd() {
                unsafe {
                    let insert_after = if next {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    };
                    SetWindowPos(
                        hwnd,
                        insert_after,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                    );
                }
            }
        }
    });

    // Minimize Handler
    let win_weak = window.as_weak();
    window.on_minimize_window(move || {
        if let Some(w) = win_weak.upgrade() {
            let to_tray = w.get_minimize_to_tray();
            log_step(&format!("Minimize clicked: minimize_to_tray={}", to_tray));
            if to_tray {
                let _ = w.window().hide();
                if let Some(hwnd) = get_current_window_hwnd() {
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                }
            } else {
                w.window().set_minimized(true);
                if let Some(hwnd) = get_current_window_hwnd() {
                    unsafe {
                        ShowWindow(hwnd, SW_MINIMIZE);
                    }
                }
            }
        }
    });

    // Close Handler
    let win_weak = window.as_weak();
    let cfg_mgr_close = config_mgr.clone();
    window.on_close_window(move || {
        log_step("Close window requested");
        if let Some(w) = win_weak.upgrade() {
            let pos = w.window().position();
            let mut mgr = cfg_mgr_close.lock().unwrap();
            mgr.config.window_x = Some(pos.x);
            mgr.config.window_y = Some(pos.y);
            mgr.save();
        }
        let _ = slint::quit_event_loop();
        std::process::exit(0);
    });

    // Toggle AM/PM for each time field
    let win_weak = window.as_weak();
    window.on_toggle_lunch_pause_ampm(move || {
        if let Some(w) = win_weak.upgrade() {
            let cur = w.get_lunch_pause_ampm();
            let next = if cur == "PM" { "AM" } else { "PM" };
            w.set_lunch_pause_ampm(SharedString::from(next));
        }
    });

    let win_weak = window.as_weak();
    window.on_toggle_lunch_resume_ampm(move || {
        if let Some(w) = win_weak.upgrade() {
            let cur = w.get_lunch_resume_ampm();
            let next = if cur == "PM" { "AM" } else { "PM" };
            w.set_lunch_resume_ampm(SharedString::from(next));
        }
    });

    let win_weak = window.as_weak();
    window.on_toggle_timeout_ampm(move || {
        if let Some(w) = win_weak.upgrade() {
            let cur = w.get_timeout_ampm();
            let next = if cur == "PM" { "AM" } else { "PM" };
            w.set_timeout_ampm(SharedString::from(next));
        }
    });

    // Browse or Rescan Handler
    let win_weak = window.as_weak();
    let ctrl_detect = controller.clone();
    let cfg_mgr_detect = config_mgr.clone();
    window.on_handle_detect_action(move || {
        if let Some(w) = win_weak.upgrade() {
            let is_browse = w.get_detect_btn_text() == "Browse...";
            if is_browse {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Hubstaff Executable", &["exe"])
                    .pick_file()
                {
                    let p_str = path.to_string_lossy().to_string();
                    let mut ctrl = ctrl_detect.lock().unwrap();
                    ctrl.set_paths(p_str.clone(), "auto".to_string());
                    let mut mgr = cfg_mgr_detect.lock().unwrap();
                    mgr.config.hubstaff_app_path = p_str;
                    mgr.save();
                }
            }

            let ctrl = ctrl_detect.lock().unwrap();
            let (status, label) = ctrl.check_installation();
            w.set_detect_status(SharedString::from(&label));
            match status {
                InstallationStatus::Running | InstallationStatus::Detected => {
                    w.set_detect_color(slint::Color::from_rgb_u8(16, 185, 129));
                    w.set_detect_btn_text(SharedString::from("Rescan"));
                }
                InstallationStatus::NotFound => {
                    w.set_detect_color(slint::Color::from_rgb_u8(245, 158, 11));
                    w.set_detect_btn_text(SharedString::from("Browse..."));
                }
            }
        }
    });

    // Save Schedule Handler with Instant Visual Feedback
    let win_weak = window.as_weak();
    let cfg_mgr_save = config_mgr.clone();
    window.on_save_schedule(move || {
        if let Some(w) = win_weak.upgrade() {
            let lp = format!("{} {}", w.get_lunch_pause_time(), w.get_lunch_pause_ampm());
            let lr = format!("{} {}", w.get_lunch_resume_time(), w.get_lunch_resume_ampm());
            let to = format!("{} {}", w.get_timeout_time(), w.get_timeout_ampm());

            let to_en = w.get_timeout_enabled();
            let auto_en = w.get_auto_schedule_enabled();
            let min_tray = w.get_minimize_to_tray();
            let startup_en = w.get_launch_on_startup();

            startup::set_startup_enabled(startup_en);

            let mut mgr = cfg_mgr_save.lock().unwrap();
            mgr.config.lunch_pause = lp;
            mgr.config.lunch_resume = lr;
            mgr.config.time_out = to;
            mgr.config.timeout_enabled = to_en;
            mgr.config.auto_schedule_enabled = auto_en;
            mgr.config.minimize_to_tray = min_tray;
            mgr.config.start_with_windows = startup_en;
            mgr.save();

            // Flash visual confirmation
            w.set_save_btn_text(SharedString::from("✓ Schedule Saved!"));
            w.set_save_btn_bg(slint::Color::from_rgb_u8(16, 185, 129));

            let win_reset = win_weak.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(1500));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = win_reset.upgrade() {
                        w.set_save_btn_text(SharedString::from("Save Schedule"));
                        w.set_save_btn_bg(slint::Color::from_rgb_u8(6, 182, 212));
                    }
                });
            });
        }
    });

    // Background System Tray Events Thread
    let win_weak = window.as_weak();
    thread::spawn(move || {
        let menu_channel = MenuEvent::receiver();
        let tray_channel = TrayIconEvent::receiver();

        loop {
            if let Ok(event) = tray_channel.try_recv() {
                if let tray_icon::TrayIconEvent::Click { .. } = event {
                    let win_weak_clone = win_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = win_weak_clone.upgrade() {
                            let _ = w.window().show();
                            w.window().set_minimized(false);
                            if let Some(hwnd) = get_current_window_hwnd() {
                                unsafe {
                                    ShowWindow(hwnd, SW_SHOW);
                                    ShowWindow(hwnd, SW_RESTORE);
                                    SetForegroundWindow(hwnd);
                                }
                            }
                        }
                    });
                }
            }

            if let Ok(event) = menu_channel.try_recv() {
                log_step(&format!("Menu event received: {:?}", event.id));
                if event.id == show_id {
                    let win_weak_clone = win_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = win_weak_clone.upgrade() {
                            let _ = w.window().show();
                            w.window().set_minimized(false);
                            if let Some(hwnd) = get_current_window_hwnd() {
                                unsafe {
                                    ShowWindow(hwnd, SW_SHOW);
                                    ShowWindow(hwnd, SW_RESTORE);
                                    SetForegroundWindow(hwnd);
                                }
                            }
                        }
                    });
                } else if event.id == exit_id {
                    log_step("Exit menu clicked -> exiting");
                    let _ = slint::quit_event_loop();
                    std::process::exit(0);
                }
            }

            thread::sleep(Duration::from_millis(50));
        }
    });

    // Background Scheduler Loop (100% In-Memory API, zero cmd console windows)
    let win_weak = window.as_weak();
    let ctrl_sched = controller.clone();
    let cfg_mgr_sched = config_mgr.clone();

    thread::spawn(move || {
        // Startup boot trigger: start Hubstaff tracking
        thread::sleep(Duration::from_secs(2));
        {
            let ctrl = ctrl_sched.lock().unwrap();
            let cfg = cfg_mgr_sched.lock().unwrap().config.clone();
            if cfg.auto_schedule_enabled {
                ctrl.start_tracking(&cfg.project_id);
            }
        }

        let mut last_fired_action = String::new();
        let mut loop_counter = 0u32;

        loop {
            thread::sleep(Duration::from_secs(1));
            loop_counter = loop_counter.wrapping_add(1);
            let now = Local::now();
            let cur_h = now.hour();
            let cur_m = now.minute();
            let cur_s = now.second();

            let cfg = cfg_mgr_sched.lock().unwrap().config.clone();

            if cfg.auto_schedule_enabled {
                // Lunch Pause
                if let Some((h, m)) = parse_time_12h_to_hm(&cfg.lunch_pause, "") {
                    if cur_h == h && cur_m == m && cur_s == 0 {
                        let key = format!("lp_{}_{}", cur_h, cur_m);
                        if last_fired_action != key {
                            last_fired_action = key;
                            let ctrl = ctrl_sched.lock().unwrap();
                            ctrl.pause_tracking();
                        }
                    }
                }

                // Lunch Resume
                if let Some((h, m)) = parse_time_12h_to_hm(&cfg.lunch_resume, "") {
                    if cur_h == h && cur_m == m && cur_s == 0 {
                        let key = format!("lr_{}_{}", cur_h, cur_m);
                        if last_fired_action != key {
                            last_fired_action = key;
                            let ctrl = ctrl_sched.lock().unwrap();
                            ctrl.resume_tracking(&cfg.project_id);
                        }
                    }
                }

                // Time Out (if enabled)
                if cfg.timeout_enabled {
                    if let Some((h, m)) = parse_time_12h_to_hm(&cfg.time_out, "") {
                        if cur_h == h && cur_m == m && cur_s == 0 {
                            let key = format!("to_{}_{}", cur_h, cur_m);
                            if last_fired_action != key {
                                last_fired_action = key;
                                let ctrl = ctrl_sched.lock().unwrap();
                                ctrl.stop_tracking(cfg.close_on_timeout);
                            }
                        }
                    }
                }
            }

            // Real-time tracking and process check every 2 seconds
            if loop_counter % 2 == 0 {
                let (is_tracking, is_running) = {
                    let ctrl = ctrl_sched.lock().unwrap();
                    let (tracking, _, _) = ctrl.get_tracking_status();
                    let running = ctrl.is_app_running();
                    (tracking, running)
                };

                let win_weak_clone = win_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = win_weak_clone.upgrade() {
                        if is_tracking {
                            w.set_is_tracking(true);
                            w.set_status_text(SharedString::from("TRACKING"));
                            w.set_status_bg(slint::Color::from_rgb_u8(5, 150, 105));
                        } else {
                            w.set_is_tracking(false);
                            w.set_status_text(SharedString::from("IDLE"));
                            w.set_status_bg(slint::Color::from_rgb_u8(37, 45, 61));
                        }
                        if is_running {
                            w.set_detect_status(SharedString::from("• Installed & Running"));
                            w.set_detect_color(slint::Color::from_rgb_u8(16, 185, 129));
                            w.set_detect_btn_text(SharedString::from("Rescan"));
                        }
                    }
                });
            }
        }
    });

    // Restore saved window position if any
    if let (Some(x), Some(y)) = (cfg.window_x, cfg.window_y) {
        window.window().set_position(slint::PhysicalPosition::new(x, y));
    }

    window.show()?;
    log_step("Calling slint::run_event_loop_until_quit()");
    let run_res = slint::run_event_loop_until_quit();
    log_step(&format!("run_event_loop_until_quit returned: {:?}", run_res));
    Ok(())
}
