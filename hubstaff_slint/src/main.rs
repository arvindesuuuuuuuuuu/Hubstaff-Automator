#![windows_subsystem = "windows"]

mod tray;

use chrono::Local;
use hubstaff_automator::config::ConfigManager;
use hubstaff_automator::hubstaff::{HubstaffController, InstallationStatus};
use hubstaff_automator::scheduler::{ScheduleAction, Scheduler, validate_config};
use hubstaff_automator::startup;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{ComponentHandle, SharedString};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tray_icon::menu::MenuEvent;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, POINT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetCursorPos, HWND_NOTOPMOST, HWND_TOPMOST, MB_ICONERROR,
    MB_OK, MessageBoxW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos,
};

fn wide(value: &str) -> Vec<u16> {
    std::ffi::OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct SingleInstance {
    mutex: HANDLE,
    show_event: HANDLE,
}

impl SingleInstance {
    fn new() -> std::io::Result<(Self, bool)> {
        // Create the event first so a second launch can request restoration during UI startup.
        let event_name = wide("Local\\HubstaffAutomator_ShowWidget");
        let show_event = unsafe { CreateEventW(std::ptr::null(), 0, 0, event_name.as_ptr()) };
        if show_event.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mutex_name = wide("Local\\HubstaffAutomator_SingleInstance_Mutex");
        let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
        let error = unsafe { GetLastError() };
        if mutex.is_null() {
            unsafe { CloseHandle(show_event) };
            return Err(std::io::Error::from_raw_os_error(error as i32));
        }
        Ok((Self { mutex, show_event }, error == ERROR_ALREADY_EXISTS))
    }

    fn request_show(&self) -> std::io::Result<()> {
        if unsafe { SetEvent(self.show_event) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn show_requested(&self) -> bool {
        unsafe { WaitForSingleObject(self.show_event, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.mutex);
            CloseHandle(self.show_event);
        }
    }
}

fn native_window(window: &MainWindow) -> Option<HWND> {
    let handle = window.window().window_handle();
    match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

fn configure_native_window(window: &MainWindow, activate: bool) {
    let Some(hwnd) = native_window(window) else {
        return;
    };
    unsafe {
        let insert_after = if window.get_is_always_on_top() {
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
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        if activate {
            SetForegroundWindow(hwnd);
        }
    }
}

fn log_step(msg: &str) {
    use std::io::Write;
    let directory = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("HubstaffAutomator");
    let _ = std::fs::create_dir_all(&directory);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("debug.log"))
    {
        let _ = writeln!(f, "[{}] {}", Local::now().to_rfc3339(), msg);
    }
}

slint::slint! {
    export component MainWindow inherits Window {
        title: "Hubstaff Automator";
        no-frame: true;
        width: 350px;
        height: 435px;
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
        in-out property <string> feedback_text: "";
        in-out property <bool> feedback_error: false;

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
                                text: root.feedback_text == "" ? "* Close hides to tray. Use tray Exit to quit." : root.feedback_text;
                                font-size: 9px;
                                font-italic: true;
                                color: root.feedback_error ? #EF4444 : #64748B;
                                height: 28px;
                                wrap: word-wrap;
                                overflow: elide;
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

fn feedback(window: &MainWindow, message: &str, error: bool) {
    window.set_feedback_text(message.into());
    window.set_feedback_error(error);
    if error {
        log_step(message);
    }
}

fn save_window_position(window: &MainWindow, config: &Arc<Mutex<ConfigManager>>) {
    if !window.window().is_visible() {
        return;
    }
    let position = window.window().position();
    let mut manager = config.lock().unwrap();
    let mut next = manager.config.clone();
    next.window_x = Some(position.x);
    next.window_y = Some(position.y);
    if let Err(error) = manager.commit(next) {
        feedback(
            window,
            &format!("Could not save window position: {error}"),
            true,
        );
    }
}

fn hide_widget(window: &MainWindow, config: &Arc<Mutex<ConfigManager>>) {
    save_window_position(window, config);
    if let Err(error) = window.hide() {
        feedback(window, &format!("Could not hide the widget: {error}"), true);
    }
}

fn restore_widget(window: &MainWindow) {
    if let Err(error) = window.show() {
        feedback(window, &format!("Could not open the widget: {error}"), true);
        return;
    }
    window.window().set_minimized(false);
    configure_native_window(window, true);
}

fn installation_status(window: &MainWindow, status: InstallationStatus, label: &str) {
    window.set_detect_status(label.into());
    let found = status != InstallationStatus::NotFound;
    window.set_detect_color(if found {
        slint::Color::from_rgb_u8(16, 185, 129)
    } else {
        slint::Color::from_rgb_u8(245, 158, 11)
    });
    window.set_detect_btn_text(if found { "Rescan" } else { "Browse..." }.into());
}

fn wait_for(duration: Duration, shutdown: &AtomicBool) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < duration {
        if shutdown.load(Ordering::Relaxed) {
            return false;
        }
        thread::sleep(Duration::from_millis(100).min(duration.saturating_sub(started.elapsed())));
    }
    !shutdown.load(Ordering::Relaxed)
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        log_step(&format!("PANIC: {:?}", info));
    }));
    log_step("Entering main()");
    if let Err(e) = run_app() {
        log_step(&format!("FATAL ERROR: {:?}", e));
        let message = wide(&format!("Hubstaff Automator could not start: {e}"));
        let title = wide("Hubstaff Automator");
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            )
        };
    }
    log_step("Exiting main()");
}

fn run_app() -> Result<(), Box<dyn std::error::Error>> {
    log_step("Starting run_app()");

    let background = std::env::args().any(|argument| argument == "--background");
    let (instance, already_running) = SingleInstance::new()?;
    if already_running {
        if !background {
            // Transfer activation permission from this user-launched process to the resident widget.
            unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            instance.request_show()?;
        }
        return Ok(());
    }
    let instance = Rc::new(instance);
    let mut manager = ConfigManager::new();
    let mut load_error = manager.load_error.clone();
    if let Err(error) = validate_config(&manager.config) {
        manager.config.auto_schedule_enabled = false;
        load_error = Some(format!("Check your saved schedule: {error}"));
    }
    let cfg = manager.config.clone();
    let config_mgr = Arc::new(Mutex::new(manager));
    let shutdown = Arc::new(AtomicBool::new(false));

    let controller = Arc::new(Mutex::new(HubstaffController::new(
        cfg.hubstaff_app_path.clone(),
        cfg.hubstaff_cli_path.clone(),
    )));

    let window = MainWindow::new()?;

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

    window.set_status_text("CHECKING".into());
    if let Some(error) = load_error {
        feedback(&window, &error, true);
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
            let next = !w.get_is_always_on_top();
            let mut mgr = cfg_mgr_pin.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.always_on_top = next;
            if let Err(error) = mgr.commit(updated) {
                feedback(&w, &format!("Could not save pin preference: {error}"), true);
                return;
            }
            w.set_is_always_on_top(next);
            configure_native_window(&w, false);
        }
    });

    // Minimize Handler
    let win_weak = window.as_weak();
    let cfg_mgr_minimize = config_mgr.clone();
    window.on_minimize_window(move || {
        if let Some(w) = win_weak.upgrade() {
            if w.get_minimize_to_tray() {
                hide_widget(&w, &cfg_mgr_minimize);
            } else {
                save_window_position(&w, &cfg_mgr_minimize);
                w.window().set_minimized(true);
            }
        }
    });

    // Both the custom X and native close requests keep automation running in the tray.
    let win_weak = window.as_weak();
    let cfg_mgr_close = config_mgr.clone();
    window.on_close_window(move || {
        if let Some(w) = win_weak.upgrade() {
            hide_widget(&w, &cfg_mgr_close);
        }
    });
    let win_weak = window.as_weak();
    let cfg_mgr_native_close = config_mgr.clone();
    window.window().on_close_requested(move || {
        if let Some(w) = win_weak.upgrade() {
            hide_widget(&w, &cfg_mgr_native_close);
        }
        slint::CloseRequestResponse::KeepWindowShown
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
                    let mut mgr = cfg_mgr_detect.lock().unwrap();
                    let mut updated = mgr.config.clone();
                    updated.hubstaff_app_path = p_str;
                    let cli_path = updated.hubstaff_cli_path.clone();
                    let app_path = updated.hubstaff_app_path.clone();
                    if let Err(error) = mgr.commit(updated) {
                        feedback(
                            &w,
                            &format!("Could not save Hubstaff location: {error}"),
                            true,
                        );
                        return;
                    }
                    drop(mgr);
                    ctrl_detect.lock().unwrap().set_paths(app_path, cli_path);
                }
            }

            let ctrl = ctrl_detect.lock().unwrap().clone();
            let win_weak = w.as_weak();
            thread::spawn(move || {
                let (status, label) = ctrl.check_installation();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = win_weak.upgrade() {
                        installation_status(&w, status, &label);
                    }
                });
            });
        }
    });

    // Save Schedule Handler with Instant Visual Feedback
    let win_weak = window.as_weak();
    let cfg_mgr_save = config_mgr.clone();
    window.on_save_schedule(move || {
        if let Some(w) = win_weak.upgrade() {
            let lp = format!("{} {}", w.get_lunch_pause_time(), w.get_lunch_pause_ampm());
            let lr = format!(
                "{} {}",
                w.get_lunch_resume_time(),
                w.get_lunch_resume_ampm()
            );
            let to = format!("{} {}", w.get_timeout_time(), w.get_timeout_ampm());

            let to_en = w.get_timeout_enabled();
            let auto_en = w.get_auto_schedule_enabled();
            let min_tray = w.get_minimize_to_tray();
            let startup_en = w.get_launch_on_startup();

            let mut mgr = cfg_mgr_save.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.lunch_pause = lp;
            updated.lunch_resume = lr;
            updated.time_out = to;
            updated.timeout_enabled = to_en;
            updated.auto_schedule_enabled = auto_en;
            updated.minimize_to_tray = min_tray;
            updated.start_with_windows = startup_en;
            if let Err(error) = validate_config(&updated) {
                feedback(&w, &error, true);
                return;
            }
            let old_startup = startup::is_startup_enabled();
            if let Err(error) = startup::set_startup_enabled(startup_en) {
                feedback(
                    &w,
                    &format!("Could not update Windows startup: {error}"),
                    true,
                );
                return;
            }
            if let Err(error) = mgr.commit(updated) {
                let rollback = startup::set_startup_enabled(old_startup);
                let message = if rollback.is_err() {
                    format!("Save failed: {error}. Windows startup also needs to be checked.")
                } else {
                    format!("Could not save schedule: {error}")
                };
                feedback(&w, &message, true);
                return;
            }
            drop(mgr);
            feedback(&w, "Schedule saved.", false);

            // Flash visual confirmation
            w.set_save_btn_text(SharedString::from("✓ Schedule Saved!"));
            w.set_save_btn_bg(slint::Color::from_rgb_u8(16, 185, 129));

            let win_reset = win_weak.clone();
            slint::Timer::single_shot(Duration::from_millis(1500), move || {
                if let Some(w) = win_reset.upgrade() {
                    w.set_save_btn_text(SharedString::from("Save Schedule"));
                    w.set_save_btn_bg(slint::Color::from_rgb_u8(6, 182, 212));
                }
            });
        }
    });

    // Process tray and second-launch requests on Slint's UI thread, including while hidden.
    let win_weak = window.as_weak();
    let cfg_mgr_tray = config_mgr.clone();
    let shutdown_tray = shutdown.clone();
    let tray_timer = slint::Timer::default();
    let mut last_native_window = 0usize;
    tray_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            let Some(w) = win_weak.upgrade() else { return };
            if instance.show_requested() {
                restore_widget(&w);
            }
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                ) {
                    restore_widget(&w);
                }
            }
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == show_id {
                    restore_widget(&w);
                } else if event.id == exit_id {
                    save_window_position(&w, &cfg_mgr_tray);
                    shutdown_tray.store(true, Ordering::Relaxed);
                    let _ = slint::quit_event_loop();
                    return;
                }
            }
            if w.window().is_visible() {
                if let Some(hwnd) = native_window(&w) {
                    if hwnd as usize != last_native_window {
                        configure_native_window(&w, true);
                        last_native_window = hwnd as usize;
                    }
                }
            } else {
                last_native_window = 0;
            }
        },
    );

    // CLI status polling is independent of schedule evaluation and never holds the controller lock.
    let win_weak = window.as_weak();
    let ctrl_status = controller.clone();
    let cfg_mgr_status = config_mgr.clone();
    let shutdown_status = shutdown.clone();
    let _status_worker = thread::spawn(move || {
        let mut last_error = None;
        while !shutdown_status.load(Ordering::Relaxed) {
            let ctrl = ctrl_status.lock().unwrap().clone();
            let (installation, label) = ctrl.check_installation();
            let tracking = ctrl.get_tracking_status();
            if let Ok((_, _, Some(project_id))) = &tracking {
                let mut mgr = cfg_mgr_status.lock().unwrap();
                if mgr.config.project_id.is_empty() {
                    let mut updated = mgr.config.clone();
                    updated.project_id = project_id.clone();
                    if let Err(error) = mgr.commit(updated) {
                        log_step(&format!("Could not save detected project: {error}"));
                    }
                }
            }
            let current_error = tracking.as_ref().err().cloned();
            if current_error != last_error {
                if let Some(error) = &current_error {
                    log_step(error);
                }
                last_error = current_error;
            }
            let weak = win_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak.upgrade() {
                    installation_status(&w, installation, &label);
                    match tracking {
                        Ok((true, _, _)) => {
                            w.set_is_tracking(true);
                            w.set_status_text("TRACKING".into());
                            w.set_status_bg(slint::Color::from_rgb_u8(5, 150, 105));
                        }
                        Ok((false, _, _)) => {
                            w.set_is_tracking(false);
                            w.set_status_text("IDLE".into());
                            w.set_status_bg(slint::Color::from_rgb_u8(37, 45, 61));
                        }
                        Err(_) => {
                            w.set_is_tracking(false);
                            w.set_status_text("UNKNOWN".into());
                            w.set_status_bg(slint::Color::from_rgb_u8(37, 45, 61));
                        }
                    }
                }
            });
            if !wait_for(Duration::from_secs(2), &shutdown_status) {
                break;
            }
        }
    });

    let win_weak = window.as_weak();
    let ctrl_sched = controller.clone();
    let cfg_mgr_sched = config_mgr.clone();
    let shutdown_sched = shutdown.clone();
    let _schedule_worker = thread::spawn(move || {
        let delay = cfg_mgr_sched.lock().unwrap().config.startup_delay_seconds;
        if !wait_for(Duration::from_secs(delay), &shutdown_sched) {
            return;
        }
        let mut scheduler = Scheduler::default();
        while !shutdown_sched.load(Ordering::Relaxed) {
            let cfg = cfg_mgr_sched.lock().unwrap().config.clone();
            let result = scheduler
                .next_action(&cfg, Local::now().naive_local())
                .and_then(|action| {
                    let Some(action) = action else { return Ok(()) };
                    let ctrl = ctrl_sched.lock().unwrap().clone();
                    log_step(&format!("Scheduled action: {action:?}"));
                    match action {
                        ScheduleAction::Start => ctrl.start_tracking(&cfg.project_id),
                        ScheduleAction::Pause => ctrl.pause_tracking(),
                        ScheduleAction::Resume => ctrl.resume_tracking(&cfg.project_id),
                        ScheduleAction::Stop => ctrl.stop_tracking(cfg.close_on_timeout),
                    }
                    .map_err(|error| format!("Hubstaff {action:?} failed: {error}"))
                });
            if let Err(error) = result {
                let weak = win_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak.upgrade() {
                        feedback(&w, &error, true);
                    }
                });
            }
            if !wait_for(Duration::from_secs(1), &shutdown_sched) {
                break;
            }
        }
    });

    // Restore saved window position if any
    if let (Some(x), Some(y)) = (cfg.window_x, cfg.window_y) {
        window
            .window()
            .set_position(slint::PhysicalPosition::new(x, y));
    }

    if !background {
        window.show()?;
    }
    let result = slint::run_event_loop_until_quit();
    shutdown.store(true, Ordering::Relaxed);
    result?;
    Ok(())
}
