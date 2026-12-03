#![windows_subsystem = "windows"]

mod tray;

use chrono::Local;
use hubstaff_automator::config::ConfigManager;
use hubstaff_automator::cursor::{
    self, CursorLoopState, clamp_interval, format_interval, next_seed, nudge_cursor_human,
    system_idle_seconds,
};
use hubstaff_automator::hubstaff::{HubstaffController, InstallationStatus};
use hubstaff_automator::scheduler::{ScheduleAction, Scheduler, parse_time_12h, validate_config};
use hubstaff_automator::startup;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{ComponentHandle, SharedString};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tray_icon::menu::MenuEvent;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, POINT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetCursorPos, GetSystemMetrics, HWND_NOTOPMOST,
    HWND_TOPMOST, MB_ICONERROR, MB_OK, MessageBoxW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowPos, WDA_EXCLUDEFROMCAPTURE,
    WDA_MONITOR, WDA_NONE,
};

const WINDOW_WIDTH: f32 = 376.0;
const WINDOW_HEIGHT_COMPACT: f32 = 550.0;
const WINDOW_HEIGHT_EXPANDED: f32 = 706.0;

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

fn set_window_topmost(hwnd: HWND, topmost: bool, activate: bool) {
    unsafe {
        let insert_after = if topmost {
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

fn apply_capture_protection(hwnd: HWND, hide: bool) {
    unsafe {
        if hide {
            if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0
                && SetWindowDisplayAffinity(hwnd, WDA_MONITOR) == 0
            {
                log_step(&format!(
                    "Could not enable screenshot protection: {}",
                    std::io::Error::last_os_error()
                ));
            }
        } else if SetWindowDisplayAffinity(hwnd, WDA_NONE) == 0 {
            log_step(&format!(
                "Could not disable screenshot protection: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
}

fn configure_native_window(window: &MainWindow, activate: bool) {
    let Some(hwnd) = native_window(window) else {
        return;
    };
    set_window_topmost(hwnd, window.get_is_always_on_top(), activate);
    apply_capture_protection(hwnd, window.get_hide_from_screenshots());
}

fn virtual_screen_bounds() -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw > 0 && vh > 0 {
            Some((vx, vy, vw, vh))
        } else {
            None
        }
    }
}

fn is_position_on_virtual_screen(x: i32, y: i32, width: i32) -> bool {
    let Some((vx, vy, vw, vh)) = virtual_screen_bounds() else {
        return true;
    };
    x >= vx - width + 40 && x <= vx + vw - 40 && y >= vy && y <= vy + vh - 40
}

fn clamp_position_to_virtual_screen(x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
    let Some((vx, vy, vw, vh)) = virtual_screen_bounds() else {
        return (x, y);
    };
    let max_x = (vx + vw - width).max(vx);
    let max_y = (vy + vh - height).max(vy);
    (x.clamp(vx, max_x), y.clamp(vy, max_y))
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
        width: 376px;
        height: root.auto_cursor_enabled ? 706px : 550px;
        background: #0F111A;

        // 0 = CHECKING / UNKNOWN, 1 = IDLE, 2 = TRACKING
        in-out property <int> status_state: 0;
        in-out property <string> status_text: "CHECKING";
        in-out property <string> detect_status: "Checking...";
        in-out property <color> detect_color: #F59E0B;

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
        in-out property <bool> hide_from_screenshots: true;
        in-out property <bool> is_always_on_top: true;

        in-out property <bool> auto_cursor_enabled: false;
        in-out property <int> auto_cursor_interval: 30;
        in-out property <bool> auto_cursor_only_when_tracking: true;
        in-out property <bool> auto_cursor_mix_key_tap: true;
        in-out property <string> cursor_interval_label: "30s";
        in-out property <string> cursor_countdown_text: "";
        in-out property <bool> cursor_paused_waiting: false;

        in-out property <string> save_btn_text: "Save Schedule";
        in-out property <color> save_btn_bg: #06B6D4;
        in-out property <string> feedback_text: "";
        in-out property <bool> feedback_error: false;

        callback drag_started();
        callback drag_moved();
        callback drag_ended();
        callback toggle_pin();
        callback minimize_window();
        callback close_window();
        callback rescan_hubstaff();
        callback browse_hubstaff();
        callback toggle_lunch_pause_ampm();
        callback toggle_lunch_resume_ampm();
        callback toggle_timeout_ampm();
        callback toggle_auto_cursor();
        callback toggle_cursor_only_when_tracking();
        callback toggle_cursor_mix_key_tap();
        callback toggle_hide_from_screenshots();
        callback cursor_interval_changed(int);
        callback cursor_interval_committed(int);
        callback save_schedule();

        Rectangle {
            width: 100%;
            height: 100%;
            background: #0F111A;
            border-width: 1px;
            border-color: #2A3145;

            VerticalLayout {
                padding: 0px;
                spacing: 0px;

                // 1. Draggable Header Bar
                Rectangle {
                    height: 44px;
                    background: #151824;

                    TouchArea {
                        pointer-event(event) => {
                            if (event.button == PointerEventButton.left) {
                                if (event.kind == PointerEventKind.down) {
                                    root.drag_started();
                                } else if (event.kind == PointerEventKind.up || event.kind == PointerEventKind.cancel) {
                                    root.drag_ended();
                                }
                            }
                        }
                        moved => {
                            if (self.pressed) {
                                root.drag_moved();
                            }
                        }
                    }

                    // Bottom hairline separator
                    Rectangle {
                        y: parent.height - 1px;
                        height: 1px;
                        width: 100%;
                        background: #23283B;
                    }

                    HorizontalLayout {
                        height: 100%;
                        padding-left: 14px;
                        padding-right: 10px;
                        alignment: space-between;

                        // Left Side: Bolt + Title + High-Contrast Status Pill
                        HorizontalLayout {
                            spacing: 8px;
                            alignment: start;

                            VerticalLayout {
                                alignment: center;
                                Path {
                                    width: 12px;
                                    height: 15px;
                                    fill: #06B6D4;
                                    commands: "M 6 0 L 0 8 L 5 8 L 4 14 L 11 5 L 6 5 Z";
                                }
                            }

                            VerticalLayout {
                                alignment: center;
                                Text {
                                    text: "Hubstaff Automator";
                                    font-size: 12px;
                                    font-weight: 700;
                                    color: #F8FAFC;
                                }
                            }

                            VerticalLayout {
                                alignment: center;
                                Rectangle {
                                    height: 22px;
                                    border-radius: 11px;
                                    background: root.status_state == 2 ? #0B2E24 : (root.status_state == 1 ? #1E2436 : #2C2214);
                                    border-width: 1px;
                                    border-color: root.status_state == 2 ? #10B981 : (root.status_state == 1 ? #3B455C : #D97706);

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
                                                background: root.status_state == 2 ? #34D399 : (root.status_state == 0 ? #F59E0B : transparent);
                                                border-width: root.status_state == 1 ? 1.5px : 0px;
                                                border-color: root.status_state == 1 ? #94A3B8 : transparent;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;
                                            Text {
                                                text: root.status_text;
                                                font-size: 9px;
                                                font-weight: 800;
                                                color: root.status_state == 2 ? #6CE7B7 : (root.status_state == 1 ? #CBD5E1 : #FCD34D);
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

                            // Pin Button
                            VerticalLayout {
                                alignment: center;
                                Rectangle {
                                    width: 26px;
                                    height: 26px;
                                    border-radius: 5px;
                                    background: pin_touch.has-hover ? #252B40 : (root.is_always_on_top ? #162634 : transparent);

                                    Path {
                                        width: 14px;
                                        height: 14px;
                                        x: (parent.width - self.width) / 2;
                                        y: (parent.height - self.height) / 2;
                                        stroke: root.is_always_on_top ? #22D3EE : #64748B;
                                        stroke-width: 1.5px;
                                        commands: "M 5 9 L 1 13 M 3 7 L 7 11 M 9 1 L 13 5";
                                    }
                                    Path {
                                        width: 14px;
                                        height: 14px;
                                        x: (parent.width - self.width) / 2;
                                        y: (parent.height - self.height) / 2;
                                        fill: root.is_always_on_top ? #22D3EE : #64748B;
                                        commands: "M 5 9 L 9 5 L 11 7 L 7 11 Z M 9 5 L 8 4 L 10 2 L 11 3 Z";
                                    }

                                    pin_touch := TouchArea {
                                        mouse-cursor: pointer;
                                        clicked => { root.toggle_pin(); }
                                    }
                                }
                            }

                            // Minimize Button
                            VerticalLayout {
                                alignment: center;
                                Rectangle {
                                    width: 26px;
                                    height: 26px;
                                    border-radius: 5px;
                                    background: min_touch.has-hover ? #252B40 : transparent;

                                    Rectangle {
                                        width: 10px;
                                        height: 2px;
                                        border-radius: 1px;
                                        background: min_touch.has-hover ? #FFFFFF : #94A3B8;
                                        x: (parent.width - self.width) / 2;
                                        y: (parent.height - self.height) / 2;
                                    }

                                    min_touch := TouchArea {
                                        mouse-cursor: pointer;
                                        clicked => { root.minimize_window(); }
                                    }
                                }
                            }

                            // Close Button
                            VerticalLayout {
                                alignment: center;
                                Rectangle {
                                    width: 26px;
                                    height: 26px;
                                    border-radius: 5px;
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
                                        mouse-cursor: pointer;
                                        clicked => { root.close_window(); }
                                    }
                                }
                            }
                        }
                    }
                }

                // 2. Main Content Body
                VerticalLayout {
                    padding: 12px;
                    spacing: 10px;

                    // Card A: Hubstaff Detection Row
                    Rectangle {
                        height: 40px;
                        background: #171B29;
                        border-radius: 8px;
                        border-width: 1px;
                        border-color: #262C42;

                        HorizontalLayout {
                            padding-left: 12px;
                            padding-right: 10px;
                            alignment: space-between;

                            VerticalLayout {
                                alignment: center;
                                HorizontalLayout {
                                    spacing: 7px;
                                    alignment: start;

                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 7px;
                                            height: 7px;
                                            border-radius: 3.5px;
                                            background: root.detect_color;
                                        }
                                    }

                                    Text {
                                        text: "Hubstaff:";
                                        font-size: 11px;
                                        font-weight: 600;
                                        color: #94A3B8;
                                        vertical-alignment: center;
                                    }
                                    Text {
                                        text: root.detect_status;
                                        font-size: 11px;
                                        font-weight: 700;
                                        color: root.detect_color;
                                        vertical-alignment: center;
                                    }
                                }
                            }

                            VerticalLayout {
                                alignment: center;
                                HorizontalLayout {
                                    spacing: 6px;

                                    Rectangle {
                                        width: 54px;
                                        height: 24px;
                                        border-radius: 5px;
                                        border-width: 1px;
                                        border-color: #353D56;
                                        background: rescan_touch.has-hover ? #2D344B : #212638;
                                        Text {
                                            text: "Rescan";
                                            font-size: 10px;
                                            font-weight: 600;
                                            color: #E2E8F0;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                        rescan_touch := TouchArea {
                                            mouse-cursor: pointer;
                                            clicked => { root.rescan_hubstaff(); }
                                        }
                                    }

                                    Rectangle {
                                        width: 56px;
                                        height: 24px;
                                        border-radius: 5px;
                                        border-width: 1px;
                                        border-color: #353D56;
                                        background: browse_touch.has-hover ? #2D344B : #212638;
                                        Text {
                                            text: "Browse";
                                            font-size: 10px;
                                            font-weight: 600;
                                            color: #E2E8F0;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                        browse_touch := TouchArea {
                                            mouse-cursor: pointer;
                                            clicked => { root.browse_hubstaff(); }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Card B: Automation Schedule Card
                    Rectangle {
                        background: #171B29;
                        border-radius: 8px;
                        border-width: 1px;
                        border-color: #262C42;

                        VerticalLayout {
                            padding: 12px;
                            spacing: 8px;

                            // Card Header
                            HorizontalLayout {
                                height: 18px;
                                alignment: space-between;
                                Text {
                                    text: "AUTOMATION SCHEDULE";
                                    font-size: 10px;
                                    font-weight: 800;
                                    color: #22D3EE;
                                    vertical-alignment: center;
                                }
                                Text {
                                    text: "12-hour format";
                                    font-size: 10px;
                                    color: #64748B;
                                    vertical-alignment: center;
                                }
                            }

                            // Row 1: Lunch Pause
                            HorizontalLayout {
                                height: 28px;
                                alignment: space-between;
                                Text {
                                    text: "Lunch Pause";
                                    font-size: 11px;
                                    font-weight: 500;
                                    color: #E2E8F0;
                                    vertical-alignment: center;
                                }
                                HorizontalLayout {
                                    spacing: 6px;
                                    Rectangle {
                                        width: 68px;
                                        height: 28px;
                                        clip: true;
                                        background: #111420;
                                        border-radius: 5px;
                                        border-width: 1px;
                                        border-color: lp_input.has-focus ? #06B6D4 : #2D334A;
                                        lp_input := TextInput {
                                            text <=> root.lunch_pause_time;
                                            single-line: true;
                                            font-size: 11px;
                                            font-weight: 600;
                                            color: #F8FAFC;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                            accepted => { root.save_schedule(); }
                                        }
                                    }
                                    Rectangle {
                                        width: 44px;
                                        height: 28px;
                                        background: lp_ampm_touch.has-hover ? #283047 : #1C2133;
                                        border-radius: 5px;
                                        border-width: 1px;
                                        border-color: #2D334A;
                                        Text {
                                            text: root.lunch_pause_ampm;
                                            font-size: 10px;
                                            font-weight: 700;
                                            color: #22D3EE;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                        lp_ampm_touch := TouchArea {
                                            mouse-cursor: pointer;
                                            clicked => { root.toggle_lunch_pause_ampm(); }
                                        }
                                    }
                                }
                            }

                            // Row 2: Lunch Resume
                            HorizontalLayout {
                                height: 28px;
                                alignment: space-between;
                                Text {
                                    text: "Lunch Resume";
                                    font-size: 11px;
                                    font-weight: 500;
                                    color: #E2E8F0;
                                    vertical-alignment: center;
                                }
                                HorizontalLayout {
                                    spacing: 6px;
                                    Rectangle {
                                        width: 68px;
                                        height: 28px;
                                        clip: true;
                                        background: #111420;
                                        border-radius: 5px;
                                        border-width: 1px;
                                        border-color: lr_input.has-focus ? #06B6D4 : #2D334A;
                                        lr_input := TextInput {
                                            text <=> root.lunch_resume_time;
                                            single-line: true;
                                            font-size: 11px;
                                            font-weight: 600;
                                            color: #F8FAFC;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                            accepted => { root.save_schedule(); }
                                        }
                                    }
                                    Rectangle {
                                        width: 44px;
                                        height: 28px;
                                        background: lr_ampm_touch.has-hover ? #283047 : #1C2133;
                                        border-radius: 5px;
                                        border-width: 1px;
                                        border-color: #2D334A;
                                        Text {
                                            text: root.lunch_resume_ampm;
                                            font-size: 10px;
                                            font-weight: 700;
                                            color: #22D3EE;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                        lr_ampm_touch := TouchArea {
                                            mouse-cursor: pointer;
                                            clicked => { root.toggle_lunch_resume_ampm(); }
                                        }
                                    }
                                }
                            }

                            // Row 3: Time Out (Stop) with Checkbox Toggle
                            HorizontalLayout {
                                height: 28px;
                                alignment: space-between;
                                Rectangle {
                                    width: 155px;
                                    height: 28px;
                                    border-radius: 5px;
                                    background: to_check_touch.has-hover ? #1F2437 : transparent;
                                    HorizontalLayout {
                                        padding-left: 2px;
                                        spacing: 8px;
                                        alignment: start;
                                        VerticalLayout {
                                            alignment: center;
                                            Rectangle {
                                                width: 16px;
                                                height: 16px;
                                                border-radius: 4px;
                                                background: root.timeout_enabled ? #06B6D4 : #111420;
                                                border-width: 1px;
                                                border-color: root.timeout_enabled ? #06B6D4 : #353D56;
                                                Text {
                                                    text: root.timeout_enabled ? "✓" : "";
                                                    font-size: 10px;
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
                                                text: "Time Out (Stop)";
                                                font-size: 11px;
                                                font-weight: 500;
                                                color: root.timeout_enabled ? #E2E8F0 : #64748B;
                                                vertical-alignment: center;
                                            }
                                        }
                                    }
                                    to_check_touch := TouchArea {
                                        mouse-cursor: pointer;
                                        clicked => { root.timeout_enabled = !root.timeout_enabled; }
                                    }
                                }

                                HorizontalLayout {
                                    spacing: 6px;
                                    Rectangle {
                                        width: 68px;
                                        height: 28px;
                                        clip: true;
                                        background: root.timeout_enabled ? #111420 : #131622;
                                        border-radius: 5px;
                                        border-width: 1px;
                                        border-color: root.timeout_enabled ? (to_input.has-focus ? #06B6D4 : #2D334A) : #212536;
                                        to_input := TextInput {
                                            enabled: root.timeout_enabled;
                                            text <=> root.timeout_time;
                                            single-line: true;
                                            font-size: 11px;
                                            font-weight: 600;
                                            color: root.timeout_enabled ? #F8FAFC : #475569;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                            accepted => { root.save_schedule(); }
                                        }
                                    }
                                    Rectangle {
                                        width: 44px;
                                        height: 28px;
                                        background: root.timeout_enabled ? (to_ampm_touch.has-hover ? #283047 : #1C2133) : #131622;
                                        border-radius: 5px;
                                        border-width: 1px;
                                        border-color: root.timeout_enabled ? #2D334A : #212536;
                                        Text {
                                            text: root.timeout_ampm;
                                            font-size: 10px;
                                            font-weight: 700;
                                            color: root.timeout_enabled ? #22D3EE : #475569;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                        to_ampm_touch := TouchArea {
                                            enabled: root.timeout_enabled;
                                            mouse-cursor: root.timeout_enabled ? pointer : default;
                                            clicked => { root.toggle_timeout_ampm(); }
                                        }
                                    }
                                }
                            }

                            // Divider
                            Rectangle {
                                height: 1px;
                                background: #24293D;
                            }

                            // Checkbox 1: Enable auto-schedule
                            Rectangle {
                                height: 24px;
                                border-radius: 4px;
                                background: cb1_touch.has-hover ? #1E2335 : transparent;
                                HorizontalLayout {
                                    padding-left: 2px;
                                    spacing: 8px;
                                    alignment: start;
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 16px;
                                            height: 16px;
                                            border-radius: 4px;
                                            background: root.auto_schedule_enabled ? #06B6D4 : #111420;
                                            border-width: 1px;
                                            border-color: root.auto_schedule_enabled ? #06B6D4 : #353D56;
                                            Text {
                                                text: root.auto_schedule_enabled ? "✓" : "";
                                                font-size: 10px;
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
                                            font-size: 11px;
                                            color: #E2E8F0;
                                            vertical-alignment: center;
                                        }
                                    }
                                }
                                cb1_touch := TouchArea {
                                    mouse-cursor: pointer;
                                    clicked => { root.auto_schedule_enabled = !root.auto_schedule_enabled; }
                                }
                            }

                            // Checkbox 2: Minimize to tray
                            Rectangle {
                                height: 24px;
                                border-radius: 4px;
                                background: cb2_touch.has-hover ? #1E2335 : transparent;
                                HorizontalLayout {
                                    padding-left: 2px;
                                    spacing: 8px;
                                    alignment: start;
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 16px;
                                            height: 16px;
                                            border-radius: 4px;
                                            background: root.minimize_to_tray ? #06B6D4 : #111420;
                                            border-width: 1px;
                                            border-color: root.minimize_to_tray ? #06B6D4 : #353D56;
                                            Text {
                                                text: root.minimize_to_tray ? "✓" : "";
                                                font-size: 10px;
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
                                            font-size: 11px;
                                            color: #E2E8F0;
                                            vertical-alignment: center;
                                        }
                                    }
                                }
                                cb2_touch := TouchArea {
                                    mouse-cursor: pointer;
                                    clicked => { root.minimize_to_tray = !root.minimize_to_tray; }
                                }
                            }

                            // Checkbox 3: Launch on Windows Startup
                            Rectangle {
                                height: 24px;
                                border-radius: 4px;
                                background: cb3_touch.has-hover ? #1E2335 : transparent;
                                HorizontalLayout {
                                    padding-left: 2px;
                                    spacing: 8px;
                                    alignment: start;
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 16px;
                                            height: 16px;
                                            border-radius: 4px;
                                            background: root.launch_on_startup ? #06B6D4 : #111420;
                                            border-width: 1px;
                                            border-color: root.launch_on_startup ? #06B6D4 : #353D56;
                                            Text {
                                                text: root.launch_on_startup ? "✓" : "";
                                                font-size: 10px;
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
                                            font-size: 11px;
                                            color: #E2E8F0;
                                            vertical-alignment: center;
                                        }
                                    }
                                }
                                cb3_touch := TouchArea {
                                    mouse-cursor: pointer;
                                    clicked => { root.launch_on_startup = !root.launch_on_startup; }
                                }
                            }

                            // Checkbox 4: Hide widget from screenshots
                            Rectangle {
                                height: 24px;
                                border-radius: 4px;
                                background: cb4_touch.has-hover ? #1E2335 : transparent;
                                HorizontalLayout {
                                    padding-left: 2px;
                                    spacing: 8px;
                                    alignment: start;
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 16px;
                                            height: 16px;
                                            border-radius: 4px;
                                            background: root.hide_from_screenshots ? #06B6D4 : #111420;
                                            border-width: 1px;
                                            border-color: root.hide_from_screenshots ? #06B6D4 : #353D56;
                                            Text {
                                                text: root.hide_from_screenshots ? "✓" : "";
                                                font-size: 10px;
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
                                            text: "Hide widget from screenshots";
                                            font-size: 11px;
                                            color: #E2E8F0;
                                            vertical-alignment: center;
                                        }
                                    }
                                }
                                cb4_touch := TouchArea {
                                    mouse-cursor: pointer;
                                    clicked => { root.toggle_hide_from_screenshots(); }
                                }
                            }
                        }
                    }

                    // Card C: Auto Cursor Move Toggle + Conditional Interval Slider Drawer
                    Rectangle {
                        background: #171B29;
                        border-radius: 8px;
                        border-width: 1px;
                        border-color: root.auto_cursor_enabled ? #0E7490 : #262C42;

                        VerticalLayout {
                            padding: 12px;
                            spacing: 8px;

                            // Header Toggle Row
                            HorizontalLayout {
                                height: 26px;
                                alignment: space-between;

                                HorizontalLayout {
                                    spacing: 8px;
                                    alignment: start;

                                    VerticalLayout {
                                        alignment: center;
                                        Path {
                                            width: 12px;
                                            height: 14px;
                                            fill: root.auto_cursor_enabled ? #22D3EE : #64748B;
                                            commands: "M 1 0 L 1 12 L 4 9 L 7 14 L 9 13 L 6 8 L 11 8 Z";
                                        }
                                    }

                                    VerticalLayout {
                                        alignment: center;
                                        Text {
                                            text: "Auto Cursor Move";
                                            font-size: 11px;
                                            font-weight: 700;
                                            color: root.auto_cursor_enabled ? #F8FAFC : #CBD5E1;
                                            vertical-alignment: center;
                                        }
                                    }
                                }

                                // Animated Pill Switch
                                VerticalLayout {
                                    alignment: center;
                                    Rectangle {
                                        width: 40px;
                                        height: 22px;
                                        border-radius: 11px;
                                        background: root.auto_cursor_enabled ? #06B6D4 : #252B40;
                                        border-width: 1px;
                                        border-color: root.auto_cursor_enabled ? #22D3EE : #38415F;

                                        Rectangle {
                                            width: 16px;
                                            height: 16px;
                                            border-radius: 8px;
                                            background: #FFFFFF;
                                            y: (parent.height - self.height) / 2;
                                            x: root.auto_cursor_enabled ? 21px : 3px;
                                            animate x {
                                                duration: 150ms;
                                                easing: ease-out;
                                            }
                                        }

                                        cursor_switch_touch := TouchArea {
                                            mouse-cursor: pointer;
                                            clicked => { root.toggle_auto_cursor(); }
                                        }
                                    }
                                }
                            }

                            // Conditional Slider Drawer (visible only when toggled ON)
                            if root.auto_cursor_enabled : VerticalLayout {
                                spacing: 8px;

                                Rectangle {
                                    height: 1px;
                                    background: #24293D;
                                }

                                // Interval & Countdown Row
                                HorizontalLayout {
                                    height: 18px;
                                    alignment: space-between;

                                    HorizontalLayout {
                                        spacing: 4px;
                                        alignment: start;
                                        Text {
                                            text: "Move every";
                                            font-size: 11px;
                                            color: #94A3B8;
                                            vertical-alignment: center;
                                        }
                                        Text {
                                            text: root.cursor_interval_label;
                                            font-size: 11px;
                                            font-weight: 800;
                                            color: #22D3EE;
                                            vertical-alignment: center;
                                        }
                                    }

                                    Text {
                                        text: root.cursor_countdown_text;
                                        font-size: 10px;
                                        font-weight: 600;
                                        color: root.cursor_paused_waiting ? #F59E0B : #64748B;
                                        vertical-alignment: center;
                                    }
                                }

                                // Slider Row (-5s button, interactive track, +5s button)
                                HorizontalLayout {
                                    height: 26px;
                                    spacing: 8px;

                                    // Step Down (-5s)
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 22px;
                                            height: 22px;
                                            border-radius: 5px;
                                            border-width: 1px;
                                            border-color: #313954;
                                            background: dec_touch.has-hover ? #2B334D : #1F2438;
                                            Text {
                                                text: "-";
                                                font-size: 12px;
                                                font-weight: 700;
                                                color: #E2E8F0;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }
                                            dec_touch := TouchArea {
                                                mouse-cursor: pointer;
                                                clicked => {
                                                    root.auto_cursor_interval = Math.max(5, root.auto_cursor_interval - 5);
                                                    root.cursor_interval_committed(root.auto_cursor_interval);
                                                }
                                            }
                                        }
                                    }

                                    // Interactive Slider Track (5s .. 60s)
                                    Rectangle {
                                        height: 24px;
                                        background: transparent;

                                        // Background rail
                                        Rectangle {
                                            height: 6px;
                                            width: 100%;
                                            border-radius: 3px;
                                            background: #242A3E;
                                            y: (parent.height - self.height) / 2;

                                            // Active cyan fill
                                            Rectangle {
                                                x: 0px;
                                                y: 0px;
                                                height: 100%;
                                                border-radius: 3px;
                                                background: #06B6D4;
                                                width: parent.width * ((root.auto_cursor_interval - 5) / 55.0);
                                            }
                                        }

                                        // Circular thumb
                                        Rectangle {
                                            width: 16px;
                                            height: 16px;
                                            border-radius: 8px;
                                            background: #FFFFFF;
                                            border-width: 2px;
                                            border-color: #06B6D4;
                                            y: (parent.height - self.height) / 2;
                                            x: Math.max(0px, Math.min(parent.width - self.width, (parent.width - self.width) * ((root.auto_cursor_interval - 5) / 55.0)));
                                        }

                                        slider_touch := TouchArea {
                                            mouse-cursor: pointer;
                                            pointer-event(event) => {
                                                if (event.button == PointerEventButton.left) {
                                                    if (event.kind == PointerEventKind.down) {
                                                        root.auto_cursor_interval = Math.max(5, Math.min(60, Math.round(5 + 55 * Math.max(0.0, Math.min(1.0, self.width > 0px ? self.mouse-x / self.width : 0.0)))));
                                                        root.cursor_interval_changed(root.auto_cursor_interval);
                                                    } else if (event.kind == PointerEventKind.up || event.kind == PointerEventKind.cancel) {
                                                        root.cursor_interval_committed(root.auto_cursor_interval);
                                                    }
                                                }
                                            }
                                            moved => {
                                                if (self.pressed) {
                                                    root.auto_cursor_interval = Math.max(5, Math.min(60, Math.round(5 + 55 * Math.max(0.0, Math.min(1.0, self.width > 0px ? self.mouse-x / self.width : 0.0)))));
                                                    root.cursor_interval_changed(root.auto_cursor_interval);
                                                }
                                            }
                                        }
                                    }

                                    // Step Up (+5s)
                                    VerticalLayout {
                                        alignment: center;
                                        Rectangle {
                                            width: 22px;
                                            height: 22px;
                                            border-radius: 5px;
                                            border-width: 1px;
                                            border-color: #313954;
                                            background: inc_touch.has-hover ? #2B334D : #1F2438;
                                            Text {
                                                text: "+";
                                                font-size: 12px;
                                                font-weight: 700;
                                                color: #E2E8F0;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }
                                            inc_touch := TouchArea {
                                                mouse-cursor: pointer;
                                                clicked => {
                                                    root.auto_cursor_interval = Math.min(60, root.auto_cursor_interval + 5);
                                                    root.cursor_interval_committed(root.auto_cursor_interval);
                                                }
                                            }
                                        }
                                    }
                                }

                                // Scale Ticks Row
                                HorizontalLayout {
                                    height: 14px;
                                    alignment: space-between;
                                    padding-left: 30px;
                                    padding-right: 30px;
                                    Text { text: "5s"; font-size: 9px; color: #64748B; }
                                    Text { text: "15s"; font-size: 9px; color: #64748B; }
                                    Text { text: "30s"; font-size: 9px; color: #64748B; }
                                    Text { text: "45s"; font-size: 9px; color: #64748B; }
                                    Text { text: "60s"; font-size: 9px; color: #64748B; }
                                }

                                // Gate Checkbox: Only move while Hubstaff is tracking
                                Rectangle {
                                    height: 24px;
                                    border-radius: 4px;
                                    background: cursor_gate_touch.has-hover ? #1E2335 : transparent;
                                    HorizontalLayout {
                                        padding-left: 2px;
                                        spacing: 8px;
                                        alignment: start;
                                        VerticalLayout {
                                            alignment: center;
                                            Rectangle {
                                                width: 16px;
                                                height: 16px;
                                                border-radius: 4px;
                                                background: root.auto_cursor_only_when_tracking ? #06B6D4 : #111420;
                                                border-width: 1px;
                                                border-color: root.auto_cursor_only_when_tracking ? #06B6D4 : #353D56;
                                                Text {
                                                    text: root.auto_cursor_only_when_tracking ? "✓" : "";
                                                    font-size: 10px;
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
                                                text: "Only move while Hubstaff is tracking";
                                                font-size: 11px;
                                                color: #E2E8F0;
                                                vertical-alignment: center;
                                            }
                                        }
                                    }
                                    cursor_gate_touch := TouchArea {
                                        mouse-cursor: pointer;
                                        clicked => { root.toggle_cursor_only_when_tracking(); }
                                    }
                                }

                                // Key-tap mix checkbox
                                Rectangle {
                                    height: 24px;
                                    border-radius: 4px;
                                    background: cursor_key_touch.has-hover ? #1E2335 : transparent;
                                    HorizontalLayout {
                                        padding-left: 2px;
                                        spacing: 8px;
                                        alignment: start;
                                        VerticalLayout {
                                            alignment: center;
                                            Rectangle {
                                                width: 16px;
                                                height: 16px;
                                                border-radius: 4px;
                                                background: root.auto_cursor_mix_key_tap ? #06B6D4 : #111420;
                                                border-width: 1px;
                                                border-color: root.auto_cursor_mix_key_tap ? #06B6D4 : #353D56;
                                                Text {
                                                    text: root.auto_cursor_mix_key_tap ? "✓" : "";
                                                    font-size: 10px;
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
                                                text: "Mix occasional harmless key tap (F15)";
                                                font-size: 11px;
                                                color: #E2E8F0;
                                                vertical-alignment: center;
                                            }
                                        }
                                    }
                                    cursor_key_touch := TouchArea {
                                        mouse-cursor: pointer;
                                        clicked => { root.toggle_cursor_mix_key_tap(); }
                                    }
                                }
                            }
                        }
                    }

                    // Feedback / Hint Line
                    Text {
                        text: root.feedback_text == "" ? "* Close hides to tray. Right-click tray icon -> Exit to quit." : root.feedback_text;
                        font-size: 10px;
                        font-italic: root.feedback_text == "";
                        color: root.feedback_error ? #F87171 : (root.feedback_text == "" ? #64748B : #34D399);
                        height: 28px;
                        wrap: word-wrap;
                        overflow: elide;
                        vertical-alignment: center;
                    }

                    // Primary Save Schedule Button
                    Rectangle {
                        height: 36px;
                        border-radius: 6px;
                        background: save_btn_touch.has-hover ? #0891B2 : root.save_btn_bg;
                        Text {
                            text: root.save_btn_text;
                            font-size: 12px;
                            font-weight: 700;
                            color: #FFFFFF;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }
                        save_btn_touch := TouchArea {
                            mouse-cursor: pointer;
                            clicked => { root.save_schedule(); }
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
    } else if !s.is_empty() {
        (raw.trim().to_string(), "PM".to_string())
    } else {
        ("12:00".to_string(), "PM".to_string())
    }
}

fn sync_window_size(window: &MainWindow) {
    let height = if window.get_auto_cursor_enabled() {
        WINDOW_HEIGHT_EXPANDED
    } else {
        WINDOW_HEIGHT_COMPACT
    };
    window
        .window()
        .set_size(slint::LogicalSize::new(WINDOW_WIDTH, height));
}

fn feedback(window: &MainWindow, feedback_timer: &Rc<slint::Timer>, message: &str, error: bool) {
    window.set_feedback_text(message.into());
    window.set_feedback_error(error);
    if error {
        feedback_timer.stop();
        log_step(message);
    } else if !message.is_empty() {
        let win_weak = window.as_weak();
        feedback_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(3500),
            move || {
                if let Some(w) = win_weak.upgrade() {
                    if !w.get_feedback_error() {
                        w.set_feedback_text("".into());
                    }
                }
            },
        );
    }
}

fn save_window_position(
    window: &MainWindow,
    config: &Arc<Mutex<ConfigManager>>,
    feedback_timer: &Rc<slint::Timer>,
) {
    if !window.window().is_visible() || window.window().is_minimized() {
        return;
    }
    let position = window.window().position();
    let size = window.window().size();
    let width = size.width.max(WINDOW_WIDTH as u32) as i32;
    if !is_position_on_virtual_screen(position.x, position.y, width) {
        return;
    }
    let mut manager = config.lock().unwrap();
    if manager.config.window_x == Some(position.x) && manager.config.window_y == Some(position.y) {
        return;
    }
    let mut next = manager.config.clone();
    next.window_x = Some(position.x);
    next.window_y = Some(position.y);
    if let Err(error) = manager.commit(next) {
        feedback(
            window,
            feedback_timer,
            &format!("Could not save window position: {error}"),
            true,
        );
    }
}

fn hide_widget(
    window: &MainWindow,
    config: &Arc<Mutex<ConfigManager>>,
    feedback_timer: &Rc<slint::Timer>,
) {
    save_window_position(window, config, feedback_timer);
    if let Err(error) = window.hide() {
        feedback(
            window,
            feedback_timer,
            &format!("Could not hide the widget: {error}"),
            true,
        );
    }
}

fn restore_widget(window: &MainWindow, feedback_timer: &Rc<slint::Timer>) {
    sync_window_size(window);
    if let Err(error) = window.show() {
        feedback(
            window,
            feedback_timer,
            &format!("Could not open the widget: {error}"),
            true,
        );
        return;
    }
    window.window().set_minimized(false);
    configure_native_window(window, true);
}

fn installation_status(window: &MainWindow, status: InstallationStatus, label: &str) {
    let clean = label.trim_start_matches('•').trim();
    window.set_detect_status(clean.into());
    let found = status != InstallationStatus::NotFound;
    window.set_detect_color(if found {
        slint::Color::from_rgb_u8(16, 185, 129)
    } else {
        slint::Color::from_rgb_u8(245, 158, 11)
    });
}

fn wait_for(duration: Duration, shutdown: &AtomicBool) -> bool {
    let started = Instant::now();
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
    manager.config.auto_cursor_interval_seconds =
        clamp_interval(manager.config.auto_cursor_interval_seconds);
    if let Err(error) = validate_config(&manager.config) {
        manager.config.auto_schedule_enabled = false;
        load_error = Some(format!("Check your saved schedule: {error}"));
    }
    let cfg = manager.config.clone();
    let config_mgr = Arc::new(Mutex::new(manager));
    let shutdown = Arc::new(AtomicBool::new(false));

    let initial_cursor_enabled = cfg.auto_cursor_enabled;
    let initial_cursor_interval = clamp_interval(cfg.auto_cursor_interval_seconds);
    let initial_only_when_tracking = cfg.auto_cursor_only_when_tracking;
    let initial_mix_key_tap = cfg.auto_cursor_mix_key_tap;
    let is_tracking = Arc::new(AtomicBool::new(false));
    let cursor_enabled = Arc::new(AtomicBool::new(initial_cursor_enabled));
    let cursor_interval_secs = Arc::new(AtomicU64::new(initial_cursor_interval));
    let cursor_only_when_tracking = Arc::new(AtomicBool::new(initial_only_when_tracking));
    let cursor_mix_key_tap = Arc::new(AtomicBool::new(initial_mix_key_tap));

    let controller = Arc::new(Mutex::new(HubstaffController::new(
        cfg.hubstaff_app_path.clone(),
        cfg.hubstaff_cli_path.clone(),
    )));

    let window = MainWindow::new()?;
    let feedback_timer = Rc::new(slint::Timer::default());
    let save_flash_timer = Rc::new(slint::Timer::default());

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
    window.set_hide_from_screenshots(cfg.hide_from_screenshots);
    window.set_is_always_on_top(cfg.always_on_top);

    window.set_auto_cursor_enabled(initial_cursor_enabled);
    window.set_auto_cursor_interval(initial_cursor_interval as i32);
    window.set_auto_cursor_only_when_tracking(initial_only_when_tracking);
    window.set_auto_cursor_mix_key_tap(initial_mix_key_tap);
    window.set_cursor_interval_label(SharedString::from(format_interval(initial_cursor_interval)));
    if !initial_cursor_enabled {
        window.set_cursor_paused_waiting(false);
        window.set_cursor_countdown_text(SharedString::from(""));
    } else if initial_only_when_tracking {
        window.set_cursor_paused_waiting(true);
        window.set_cursor_countdown_text(SharedString::from("Paused (not tracking)"));
    } else {
        window.set_cursor_paused_waiting(false);
        window.set_cursor_countdown_text(SharedString::from(format!(
            "Next in {}",
            format_interval(initial_cursor_interval)
        )));
    }
    sync_window_size(&window);

    window.set_status_state(0);
    window.set_status_text("CHECKING".into());
    if let Some(error) = load_error {
        feedback(&window, &feedback_timer, &error, true);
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

    let drag_end_ref = drag_origin.clone();
    let win_weak_end = win_weak.clone();
    let cfg_mgr_drag = config_mgr.clone();
    let fb_timer_drag = feedback_timer.clone();
    window.on_drag_ended(move || {
        let origin = drag_end_ref.lock().unwrap().take();
        if let (Some((_, _, start_win_x, start_win_y)), Some(w)) = (origin, win_weak_end.upgrade())
        {
            let pos = w.window().position();
            if pos.x != start_win_x || pos.y != start_win_y {
                save_window_position(&w, &cfg_mgr_drag, &fb_timer_drag);
            }
        }
    });

    // Pin Toggle
    let win_weak = window.as_weak();
    let cfg_mgr_pin = config_mgr.clone();
    let fb_timer_pin = feedback_timer.clone();
    window.on_toggle_pin(move || {
        if let Some(w) = win_weak.upgrade() {
            let next = !w.get_is_always_on_top();
            let mut mgr = cfg_mgr_pin.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.always_on_top = next;
            if let Err(error) = mgr.commit(updated) {
                feedback(
                    &w,
                    &fb_timer_pin,
                    &format!("Could not save pin preference: {error}"),
                    true,
                );
                return;
            }
            w.set_is_always_on_top(next);
            configure_native_window(&w, false);
        }
    });

    // Minimize Handler
    let win_weak = window.as_weak();
    let cfg_mgr_minimize = config_mgr.clone();
    let fb_timer_min = feedback_timer.clone();
    window.on_minimize_window(move || {
        if let Some(w) = win_weak.upgrade() {
            if w.get_minimize_to_tray() {
                hide_widget(&w, &cfg_mgr_minimize, &fb_timer_min);
            } else {
                save_window_position(&w, &cfg_mgr_minimize, &fb_timer_min);
                w.window().set_minimized(true);
            }
        }
    });

    // Both the custom X and native close requests keep automation running in the tray.
    let win_weak = window.as_weak();
    let cfg_mgr_close = config_mgr.clone();
    let fb_timer_close = feedback_timer.clone();
    window.on_close_window(move || {
        if let Some(w) = win_weak.upgrade() {
            hide_widget(&w, &cfg_mgr_close, &fb_timer_close);
        }
    });
    let win_weak = window.as_weak();
    let cfg_mgr_native_close = config_mgr.clone();
    let fb_timer_native_close = feedback_timer.clone();
    window.window().on_close_requested(move || {
        if let Some(w) = win_weak.upgrade() {
            hide_widget(&w, &cfg_mgr_native_close, &fb_timer_native_close);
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

    // Rescan Hubstaff
    let win_weak = window.as_weak();
    let ctrl_rescan = controller.clone();
    window.on_rescan_hubstaff(move || {
        if let Some(w) = win_weak.upgrade() {
            w.set_detect_status("Checking...".into());
            w.set_detect_color(slint::Color::from_rgb_u8(245, 158, 11));
            let ctrl = ctrl_rescan.lock().unwrap().clone();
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

    // Browse for Hubstaff Executable (temporarily drops topmost so dialog stays visible)
    let win_weak = window.as_weak();
    let ctrl_browse = controller.clone();
    let cfg_mgr_browse = config_mgr.clone();
    let fb_timer_browse = feedback_timer.clone();
    window.on_browse_hubstaff(move || {
        if let Some(w) = win_weak.upgrade() {
            if let Some(hwnd) = native_window(&w) {
                set_window_topmost(hwnd, false, false);
            }
            let picked = rfd::FileDialog::new()
                .add_filter("Hubstaff Executable", &["exe"])
                .pick_file();
            configure_native_window(&w, true);

            if let Some(path) = picked {
                let p_str = path.to_string_lossy().to_string();
                let mut mgr = cfg_mgr_browse.lock().unwrap();
                let mut updated = mgr.config.clone();
                updated.hubstaff_app_path = p_str;
                let cli_path = updated.hubstaff_cli_path.clone();
                let app_path = updated.hubstaff_app_path.clone();
                if let Err(error) = mgr.commit(updated) {
                    feedback(
                        &w,
                        &fb_timer_browse,
                        &format!("Could not save Hubstaff location: {error}"),
                        true,
                    );
                    return;
                }
                drop(mgr);
                ctrl_browse.lock().unwrap().set_paths(app_path, cli_path);

                let ctrl = ctrl_browse.lock().unwrap().clone();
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
        }
    });

    // Auto Cursor Move Toggle
    let win_weak = window.as_weak();
    let cfg_mgr_cursor_toggle = config_mgr.clone();
    let cursor_enabled_toggle = cursor_enabled.clone();
    let cursor_interval_toggle = cursor_interval_secs.clone();
    let is_tracking_cursor_toggle = is_tracking.clone();
    let fb_timer_cursor_toggle = feedback_timer.clone();
    window.on_toggle_auto_cursor(move || {
        if let Some(w) = win_weak.upgrade() {
            let next = !w.get_auto_cursor_enabled();
            let interval = clamp_interval(w.get_auto_cursor_interval().max(0) as u64);
            let only_tracking = w.get_auto_cursor_only_when_tracking();
            let tracking_now = is_tracking_cursor_toggle.load(Ordering::Relaxed);
            let paused_waiting = next && only_tracking && !tracking_now;
            w.set_auto_cursor_enabled(next);
            w.set_cursor_interval_label(SharedString::from(format_interval(interval)));
            w.set_cursor_paused_waiting(paused_waiting);
            w.set_cursor_countdown_text(if !next {
                SharedString::from("")
            } else if paused_waiting {
                SharedString::from("Paused (not tracking)")
            } else {
                SharedString::from(format!("Next in {}", format_interval(interval)))
            });
            sync_window_size(&w);
            cursor_interval_toggle.store(interval, Ordering::Relaxed);
            cursor_enabled_toggle.store(next, Ordering::Relaxed);

            let mut mgr = cfg_mgr_cursor_toggle.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.auto_cursor_enabled = next;
            updated.auto_cursor_interval_seconds = interval;
            updated.auto_cursor_only_when_tracking = only_tracking;
            if let Err(error) = mgr.commit(updated) {
                feedback(
                    &w,
                    &fb_timer_cursor_toggle,
                    &format!("Could not save auto cursor setting: {error}"),
                    true,
                );
            }
        }
    });

    // Only Move While Tracking Toggle
    let win_weak = window.as_weak();
    let cfg_mgr_cursor_gate = config_mgr.clone();
    let cursor_gate_atomic = cursor_only_when_tracking.clone();
    let is_tracking_cursor_gate = is_tracking.clone();
    let fb_timer_cursor_gate = feedback_timer.clone();
    window.on_toggle_cursor_only_when_tracking(move || {
        if let Some(w) = win_weak.upgrade() {
            let next = !w.get_auto_cursor_only_when_tracking();
            let enabled = w.get_auto_cursor_enabled();
            let interval = clamp_interval(w.get_auto_cursor_interval().max(0) as u64);
            let tracking_now = is_tracking_cursor_gate.load(Ordering::Relaxed);
            let paused_waiting = enabled && next && !tracking_now;
            w.set_auto_cursor_only_when_tracking(next);
            w.set_cursor_paused_waiting(paused_waiting);
            w.set_cursor_countdown_text(if !enabled {
                SharedString::from("")
            } else if paused_waiting {
                SharedString::from("Paused (not tracking)")
            } else {
                SharedString::from(format!("Next in {}", format_interval(interval)))
            });
            cursor_gate_atomic.store(next, Ordering::Relaxed);

            let mut mgr = cfg_mgr_cursor_gate.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.auto_cursor_only_when_tracking = next;
            if let Err(error) = mgr.commit(updated) {
                feedback(
                    &w,
                    &fb_timer_cursor_gate,
                    &format!("Could not save cursor tracking filter: {error}"),
                    true,
                );
            }
        }
    });

    // Mix Harmless Key Tap Toggle
    let win_weak = window.as_weak();
    let cfg_mgr_cursor_key = config_mgr.clone();
    let cursor_key_atomic = cursor_mix_key_tap.clone();
    let fb_timer_cursor_key = feedback_timer.clone();
    window.on_toggle_cursor_mix_key_tap(move || {
        if let Some(w) = win_weak.upgrade() {
            let next = !w.get_auto_cursor_mix_key_tap();
            w.set_auto_cursor_mix_key_tap(next);
            cursor_key_atomic.store(next, Ordering::Relaxed);

            let mut mgr = cfg_mgr_cursor_key.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.auto_cursor_mix_key_tap = next;
            if let Err(error) = mgr.commit(updated) {
                feedback(
                    &w,
                    &fb_timer_cursor_key,
                    &format!("Could not save key-tap preference: {error}"),
                    true,
                );
            }
        }
    });

    // Hide from screenshots toggle (live affinity update + persist)
    let win_weak = window.as_weak();
    let cfg_mgr_capture = config_mgr.clone();
    let fb_timer_capture = feedback_timer.clone();
    window.on_toggle_hide_from_screenshots(move || {
        if let Some(w) = win_weak.upgrade() {
            let next = !w.get_hide_from_screenshots();
            w.set_hide_from_screenshots(next);
            configure_native_window(&w, false);

            let mut mgr = cfg_mgr_capture.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.hide_from_screenshots = next;
            if let Err(error) = mgr.commit(updated) {
                feedback(
                    &w,
                    &fb_timer_capture,
                    &format!("Could not save screenshot privacy setting: {error}"),
                    true,
                );
            }
        }
    });

    // Auto Cursor Slider Dragging (live update without disk write)
    let win_weak = window.as_weak();
    let cursor_interval_live = cursor_interval_secs.clone();
    window.on_cursor_interval_changed(move |val| {
        if let Some(w) = win_weak.upgrade() {
            let clamped = clamp_interval(val.max(0) as u64);
            w.set_auto_cursor_interval(clamped as i32);
            w.set_cursor_interval_label(SharedString::from(format_interval(clamped)));
            cursor_interval_live.store(clamped, Ordering::Relaxed);
        }
    });

    // Auto Cursor Slider Release / Step Button Commit
    let win_weak = window.as_weak();
    let cfg_mgr_cursor_commit = config_mgr.clone();
    let cursor_interval_commit = cursor_interval_secs.clone();
    let fb_timer_cursor_commit = feedback_timer.clone();
    window.on_cursor_interval_committed(move |val| {
        if let Some(w) = win_weak.upgrade() {
            let clamped = clamp_interval(val.max(0) as u64);
            w.set_auto_cursor_interval(clamped as i32);
            w.set_cursor_interval_label(SharedString::from(format_interval(clamped)));
            cursor_interval_commit.store(clamped, Ordering::Relaxed);

            let mut mgr = cfg_mgr_cursor_commit.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.auto_cursor_interval_seconds = clamped;
            if let Err(error) = mgr.commit(updated) {
                feedback(
                    &w,
                    &fb_timer_cursor_commit,
                    &format!("Could not save cursor interval: {error}"),
                    true,
                );
            }
        }
    });

    // Save Schedule Handler with Normalization & Debounced Flash Timer
    let win_weak = window.as_weak();
    let cfg_mgr_save = config_mgr.clone();
    let fb_timer_save = feedback_timer.clone();
    let flash_timer_save = save_flash_timer.clone();
    window.on_save_schedule(move || {
        if let Some(w) = win_weak.upgrade() {
            let lp_time_raw = w.get_lunch_pause_time().trim().to_string();
            let lp_ampm = w.get_lunch_pause_ampm().to_string();
            let lr_time_raw = w.get_lunch_resume_time().trim().to_string();
            let lr_ampm = w.get_lunch_resume_ampm().to_string();
            let to_time_raw = w.get_timeout_time().trim().to_string();
            let to_ampm = w.get_timeout_ampm().to_string();

            let lp = format!("{lp_time_raw} {lp_ampm}");
            let lr = format!("{lr_time_raw} {lr_ampm}");
            let to = format!("{to_time_raw} {to_ampm}");

            let to_en = w.get_timeout_enabled();
            let auto_en = w.get_auto_schedule_enabled();
            let min_tray = w.get_minimize_to_tray();
            let startup_en = w.get_launch_on_startup();
            let hide_capture = w.get_hide_from_screenshots();
            let cur_en = w.get_auto_cursor_enabled();
            let cur_secs = clamp_interval(w.get_auto_cursor_interval().max(0) as u64);
            let cur_only_tracking = w.get_auto_cursor_only_when_tracking();
            let cur_mix_key = w.get_auto_cursor_mix_key_tap();

            let mut mgr = cfg_mgr_save.lock().unwrap();
            let mut updated = mgr.config.clone();
            updated.lunch_pause = parse_time_12h(&lp)
                .map(|t| t.format("%I:%M %p").to_string())
                .unwrap_or(lp);
            updated.lunch_resume = parse_time_12h(&lr)
                .map(|t| t.format("%I:%M %p").to_string())
                .unwrap_or(lr);
            updated.time_out = if to_en {
                parse_time_12h(&to)
                    .map(|t| t.format("%I:%M %p").to_string())
                    .unwrap_or(to)
            } else {
                to
            };
            updated.timeout_enabled = to_en;
            updated.auto_schedule_enabled = auto_en;
            updated.minimize_to_tray = min_tray;
            updated.start_with_windows = startup_en;
            updated.hide_from_screenshots = hide_capture;
            updated.auto_cursor_enabled = cur_en;
            updated.auto_cursor_interval_seconds = cur_secs;
            updated.auto_cursor_only_when_tracking = cur_only_tracking;
            updated.auto_cursor_mix_key_tap = cur_mix_key;

            if let Err(error) = validate_config(&updated) {
                feedback(&w, &fb_timer_save, &error, true);
                return;
            }
            let old_startup = startup::is_startup_enabled();
            if let Err(error) = startup::set_startup_enabled(startup_en) {
                feedback(
                    &w,
                    &fb_timer_save,
                    &format!("Could not update Windows startup: {error}"),
                    true,
                );
                return;
            }
            if let Err(error) = mgr.commit(updated.clone()) {
                let rollback = startup::set_startup_enabled(old_startup);
                let message = if rollback.is_err() {
                    format!("Save failed: {error}. Windows startup also needs to be checked.")
                } else {
                    format!("Could not save schedule: {error}")
                };
                feedback(&w, &fb_timer_save, &message, true);
                return;
            }
            drop(mgr);

            // Reflect normalized times back into the input fields
            let (norm_lp_t, norm_lp_a) = split_12h(&updated.lunch_pause);
            let (norm_lr_t, norm_lr_a) = split_12h(&updated.lunch_resume);
            let (norm_to_t, norm_to_a) = split_12h(&updated.time_out);
            w.set_lunch_pause_time(SharedString::from(norm_lp_t));
            w.set_lunch_pause_ampm(SharedString::from(norm_lp_a));
            w.set_lunch_resume_time(SharedString::from(norm_lr_t));
            w.set_lunch_resume_ampm(SharedString::from(norm_lr_a));
            w.set_timeout_time(SharedString::from(norm_to_t));
            w.set_timeout_ampm(SharedString::from(norm_to_a));

            feedback(&w, &fb_timer_save, "Schedule saved.", false);

            // Flash visual confirmation (debounced via shared Timer)
            w.set_save_btn_text(SharedString::from("✓ Schedule Saved!"));
            w.set_save_btn_bg(slint::Color::from_rgb_u8(16, 185, 129));

            let win_reset = win_weak.clone();
            flash_timer_save.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(1500),
                move || {
                    if let Some(w) = win_reset.upgrade() {
                        w.set_save_btn_text(SharedString::from("Save Schedule"));
                        w.set_save_btn_bg(slint::Color::from_rgb_u8(6, 182, 212));
                    }
                },
            );
        }
    });

    // Process tray and second-launch requests on Slint's UI thread, including while hidden.
    let win_weak = window.as_weak();
    let cfg_mgr_tray = config_mgr.clone();
    let shutdown_tray = shutdown.clone();
    let fb_timer_tray = feedback_timer.clone();
    let tray_timer = slint::Timer::default();
    let mut last_native_window = 0usize;
    tray_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            let Some(w) = win_weak.upgrade() else { return };
            if instance.show_requested() {
                restore_widget(&w, &fb_timer_tray);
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
                    restore_widget(&w, &fb_timer_tray);
                }
            }
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == show_id {
                    restore_widget(&w, &fb_timer_tray);
                } else if event.id == exit_id {
                    save_window_position(&w, &cfg_mgr_tray, &fb_timer_tray);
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
    let is_tracking_status = is_tracking.clone();
    let shutdown_status = shutdown.clone();
    let _status_worker = thread::spawn(move || {
        let mut last_error = None;
        while !shutdown_status.load(Ordering::Relaxed) {
            let ctrl = ctrl_status.lock().unwrap().clone();
            let (installation, label) = ctrl.check_installation();
            let tracking = ctrl.get_tracking_status();
            is_tracking_status.store(matches!(tracking, Ok((true, _, _))), Ordering::Relaxed);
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
                            w.set_status_state(2);
                            w.set_status_text("TRACKING".into());
                        }
                        Ok((false, _, _)) => {
                            w.set_status_state(1);
                            w.set_status_text("IDLE".into());
                        }
                        Err(_) => {
                            w.set_status_state(0);
                            w.set_status_text("UNKNOWN".into());
                        }
                    }
                }
            });
            if !wait_for(Duration::from_secs(2), &shutdown_status) {
                break;
            }
        }
    });

    // Schedule evaluation worker thread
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
        let mut last_error: Option<String> = None;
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
            match result {
                Ok(()) => {
                    last_error = None;
                }
                Err(error) => {
                    if last_error.as_deref() != Some(error.as_str()) {
                        log_step(&error);
                        last_error = Some(error.clone());
                        let weak = win_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = weak.upgrade() {
                                w.set_feedback_text(error.into());
                                w.set_feedback_error(true);
                            }
                        });
                    }
                }
            }
            if !wait_for(Duration::from_secs(1), &shutdown_sched) {
                break;
            }
        }
    });

    // Auto Cursor Move background loop worker
    let win_weak = window.as_weak();
    let cursor_enabled_worker = cursor_enabled.clone();
    let cursor_interval_worker = cursor_interval_secs.clone();
    let cursor_only_when_tracking_worker = cursor_only_when_tracking.clone();
    let cursor_mix_key_worker = cursor_mix_key_tap.clone();
    let is_tracking_cursor = is_tracking.clone();
    let shutdown_cursor = shutdown.clone();
    let _cursor_worker = thread::spawn(move || {
        let mut loop_state = CursorLoopState::default();
        let mut last_status: Option<(String, bool)> = None;
        let mut last_error: Option<String> = None;
        while !shutdown_cursor.load(Ordering::Relaxed) {
            let enabled = cursor_enabled_worker.load(Ordering::Relaxed);
            let interval = clamp_interval(cursor_interval_worker.load(Ordering::Relaxed));
            let only_tracking = cursor_only_when_tracking_worker.load(Ordering::Relaxed);
            let mix_key = cursor_mix_key_worker.load(Ordering::Relaxed);
            let tracking_now = is_tracking_cursor.load(Ordering::Relaxed);
            let active = enabled && (!only_tracking || tracking_now);
            let paused_waiting = enabled && !active;

            let tick = loop_state.tick_with_idle(
                active,
                interval,
                system_idle_seconds(),
                Instant::now(),
                next_seed(),
            );

            let next_countdown = if paused_waiting {
                "Paused (not tracking)".to_string()
            } else {
                match tick.seconds_until_next {
                    Some(secs) => format!("Next in {}", cursor::format_interval(secs)),
                    None => String::new(),
                }
            };
            let current_status = (next_countdown.clone(), paused_waiting);
            if last_status.as_ref() != Some(&current_status) {
                last_status = Some(current_status);
                let weak = win_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak.upgrade() {
                        w.set_cursor_paused_waiting(paused_waiting);
                        w.set_cursor_countdown_text(next_countdown.into());
                    }
                });
            }

            if tick.should_move {
                match nudge_cursor_human(mix_key) {
                    Ok(_) => {
                        last_error = None;
                    }
                    Err(error) => {
                        if last_error.as_deref() != Some(error.as_str()) {
                            log_step(&format!("Auto cursor move failed: {error}"));
                            last_error = Some(error);
                        }
                    }
                }
            }

            if !wait_for(Duration::from_millis(200), &shutdown_cursor) {
                break;
            }
        }
    });

    // Restore saved window position clamped to current virtual screen bounds
    if let (Some(x), Some(y)) = (cfg.window_x, cfg.window_y) {
        let win_h = if initial_cursor_enabled {
            WINDOW_HEIGHT_EXPANDED as i32
        } else {
            WINDOW_HEIGHT_COMPACT as i32
        };
        let (cx, cy) = clamp_position_to_virtual_screen(x, y, WINDOW_WIDTH as i32, win_h);
        window
            .window()
            .set_position(slint::PhysicalPosition::new(cx, cy));
    }

    if !background {
        window.show()?;
        configure_native_window(&window, false);
    }
    let result = slint::run_event_loop_until_quit();
    shutdown.store(true, Ordering::Relaxed);
    result?;
    Ok(())
}
