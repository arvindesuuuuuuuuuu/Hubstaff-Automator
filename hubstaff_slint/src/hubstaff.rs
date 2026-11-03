use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, PartialEq)]
pub enum InstallationStatus {
    Running,
    Detected,
    NotFound,
}

pub struct HubstaffController {
    custom_app_path: String,
    custom_cli_path: String,
}

impl HubstaffController {
    pub fn new(app_path: String, cli_path: String) -> Self {
        Self {
            custom_app_path: app_path,
            custom_cli_path: cli_path,
        }
    }

    pub fn set_paths(&mut self, app_path: String, cli_path: String) {
        self.custom_app_path = app_path;
        self.custom_cli_path = cli_path;
    }

    pub fn check_installation(&self) -> (InstallationStatus, String) {
        let is_running = self.is_app_running();
        let app_path = self.get_app_path();
        let protocol = self.is_protocol_registered();

        if is_running {
            (InstallationStatus::Running, "• Installed & Running".to_string())
        } else if app_path.is_some() || protocol {
            (InstallationStatus::Detected, "• Detected & Ready".to_string())
        } else {
            (InstallationStatus::NotFound, "• Not Detected".to_string())
        }
    }

    pub fn get_app_path(&self) -> Option<PathBuf> {
        if self.custom_app_path != "auto" && !self.custom_app_path.is_empty() {
            let p = PathBuf::from(&self.custom_app_path);
            if p.exists() {
                return Some(p);
            }
        }

        let candidates = [
            PathBuf::from(r"C:\Program Files\Hubstaff\HubstaffClient.exe"),
            PathBuf::from(r"C:\Program Files\Hubstaff\Hubstaff.exe"),
            PathBuf::from(r"C:\Program Files (x86)\Hubstaff\HubstaffClient.exe"),
            PathBuf::from(r"C:\Program Files (x86)\Hubstaff\Hubstaff.exe"),
        ];

        for cand in candidates {
            if cand.exists() {
                return Some(cand);
            }
        }

        let dyn_candidates = [
            ("LOCALAPPDATA", r"Programs\Hubstaff\HubstaffClient.exe"),
            ("LOCALAPPDATA", r"Programs\Hubstaff\Hubstaff.exe"),
            ("LOCALAPPDATA", r"Hubstaff\HubstaffClient.exe"),
            ("LOCALAPPDATA", r"Hubstaff\Hubstaff.exe"),
            ("APPDATA", r"Hubstaff\HubstaffClient.exe"),
            ("APPDATA", r"Hubstaff\Hubstaff.exe"),
        ];

        for (env, rel) in dyn_candidates {
            if let Some(p) = dirs_candidate(env, rel) {
                if p.exists() {
                    return Some(p);
                }
            }
        }

        if let Some(p) = self.find_in_registry("HubstaffClient.exe") {
            return Some(p);
        }
        self.find_in_registry("Hubstaff.exe")
    }

    pub fn get_cli_path(&self) -> Option<PathBuf> {
        if self.custom_cli_path != "auto" && !self.custom_cli_path.is_empty() {
            let p = PathBuf::from(&self.custom_cli_path);
            if p.exists() {
                return Some(p);
            }
        }

        if let Some(app_path) = self.get_app_path() {
            if let Some(parent) = app_path.parent() {
                let cli = parent.join("HubstaffCLI.exe");
                if cli.exists() {
                    return Some(cli);
                }
            }
        }

        let candidates = [
            PathBuf::from(r"C:\Program Files\Hubstaff\HubstaffCLI.exe"),
            PathBuf::from(r"C:\Program Files (x86)\Hubstaff\HubstaffCLI.exe"),
        ];

        for cand in candidates {
            if cand.exists() {
                return Some(cand);
            }
        }

        let dyn_candidates = [
            ("LOCALAPPDATA", r"Programs\Hubstaff\HubstaffCLI.exe"),
            ("LOCALAPPDATA", r"Hubstaff\HubstaffCLI.exe"),
            ("APPDATA", r"Hubstaff\HubstaffCLI.exe"),
        ];

        for (env, rel) in dyn_candidates {
            if let Some(p) = dirs_candidate(env, rel) {
                if p.exists() {
                    return Some(p);
                }
            }
        }

        None
    }

    pub fn is_protocol_registered(&self) -> bool {
        let hkcr = RegKey::predef(winreg::enums::HKEY_CLASSES_ROOT);
        hkcr.open_subkey(r"hubstaff\shell\open\command").is_ok()
    }

    pub fn is_app_running(&self) -> bool {
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return false;
            }

            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

            let mut found = false;
            if Process32FirstW(snapshot, &mut entry) != 0 {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let exe_name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    if exe_name.eq_ignore_ascii_case("hubstaff.exe")
                        || exe_name.eq_ignore_ascii_case("hubstaffclient.exe")
                    {
                        found = true;
                        break;
                    }
                    if Process32NextW(snapshot, &mut entry) == 0 {
                        break;
                    }
                }
            }

            CloseHandle(snapshot);
            found
        }
    }

    pub fn launch_app(&self) -> bool {
        if self.is_app_running() {
            return true;
        }

        if let Some(app_path) = self.get_app_path() {
            let mut cmd = Command::new(app_path);
            cmd.creation_flags(CREATE_NO_WINDOW);
            let _ = cmd.spawn();
            std::thread::sleep(std::time::Duration::from_millis(2000));
            return true;
        }
        false
    }

    pub fn get_tracking_status(&self) -> (bool, Option<String>, Option<String>) {
        if let Some(cli) = self.get_cli_path() {
            let mut cmd = Command::new(cli);
            cmd.arg("status");
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout);
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&s) {
                        let tracking = val.get("tracking").and_then(|v| v.as_bool()).unwrap_or(false);
                        let proj_id = val
                            .get("active_project")
                            .and_then(|p| p.get("id"))
                            .map(|id| id.to_string());
                        let proj_name = val
                            .get("active_project")
                            .and_then(|p| p.get("name"))
                            .and_then(|n| n.as_str())
                            .map(|n| n.to_string());
                        return (tracking, proj_name, proj_id);
                    }
                }
            }
        }
        (false, None, None)
    }

    pub fn start_tracking(&self, project_id: &str) -> bool {
        let mut target_pid = project_id.trim().to_string();

        // If target_pid is empty, try to resolve via CLI or local XML files
        if target_pid.is_empty() {
            if let Some((detected_id, _)) = self.auto_detect_project() {
                target_pid = detected_id;
            }
        }

        if let Some(cli) = self.get_cli_path() {
            // 1. Try starting with specific project_id via HubstaffCLI
            if !target_pid.is_empty() {
                let mut cmd = Command::new(&cli);
                cmd.args(["--autostart", "start_project", &target_pid]);
                cmd.creation_flags(CREATE_NO_WINDOW);
                if let Ok(out) = cmd.output() {
                    let s = String::from_utf8_lossy(&out.stdout);
                    if s.contains("Started") || out.status.success() {
                        return true;
                    }
                }
            }

            // 2. Try resuming active project via HubstaffCLI
            let mut cmd = Command::new(&cli);
            cmd.args(["--autostart", "resume"]);
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Ok(out) = cmd.output() {
                let s = String::from_utf8_lossy(&out.stdout);
                if s.contains("Started") || out.status.success() {
                    return true;
                }
            }
        }

        // 3. Fallback: Only call protocol if we have a valid project ID
        // Calling hubstaff://start-timer without a projectId triggers the Hubstaff error dialog
        if !target_pid.is_empty() {
            let url = format!("hubstaff://start-timer?projectId={}", target_pid);
            open_protocol_url(&url);
            return true;
        }

        // 4. If no project ID and no CLI, ensure the app is open so the user can select their project
        self.launch_app()
    }

    pub fn auto_detect_project(&self) -> Option<(String, String)> {
        // 1. Check CLI status for active project
        if let Some(cli) = self.get_cli_path() {
            let mut cmd = Command::new(&cli);
            cmd.arg("status");
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout);
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&s) {
                        if let Some(p) = val.get("active_project") {
                            if let (Some(id), Some(name)) = (p.get("id"), p.get("name").and_then(|n| n.as_str())) {
                                return Some((id.to_string(), name.to_string()));
                            }
                        }
                    }
                }
            }

            // 2. Check CLI projects list
            let mut cmd = Command::new(&cli);
            cmd.arg("projects");
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout);
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&s) {
                        if let Some(arr) = val.get("projects").and_then(|a| a.as_array()) {
                            if let Some(first) = arr.first() {
                                if let (Some(id), Some(name)) = (first.get("id"), first.get("name").and_then(|n| n.as_str())) {
                                    return Some((id.to_string(), name.to_string()));
                                }
                            }
                        }
                    }
                }
            }
        }

        // 3. Fallback: Parse local Hubstaff data files in AppData
        let appdata = std::env::var_os("APPDATA")?;
        let base = PathBuf::from(appdata).join(r"Hubstaff\data\hubstaff.com");
        if !base.exists() {
            return None;
        }

        if let Ok(entries) = std::fs::read_dir(&base) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    // Try ProjectMRU.xml first
                    let mru_file = path.join("ProjectMRU.xml");
                    if mru_file.exists() {
                        if let Ok(content) = std::fs::read_to_string(&mru_file) {
                            if let Some(id) = extract_tag_content(&content, "item") {
                                let id_clean = id.trim();
                                if !id_clean.is_empty() && id_clean.chars().all(|c| c.is_ascii_digit()) {
                                    let proj_name = self
                                        .find_project_name(&path, id_clean)
                                        .unwrap_or_else(|| "Project".to_string());
                                    return Some((id_clean.to_string(), proj_name));
                                }
                            }
                        }
                    }

                    // Try Project.xml directly
                    let proj_file = path.join("Project.xml");
                    if proj_file.exists() {
                        if let Ok(content) = std::fs::read_to_string(&proj_file) {
                            if let Some(id) = extract_tag_content(&content, "id") {
                                let name = extract_tag_content(&content, "name")
                                    .unwrap_or_else(|| "Project".to_string());
                                return Some((id.trim().to_string(), name.trim().to_string()));
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn find_project_name(&self, profile_path: &std::path::Path, target_id: &str) -> Option<String> {
        let proj_file = profile_path.join("Project.xml");
        if let Ok(content) = std::fs::read_to_string(proj_file) {
            if content.contains(&format!("<id>{}</id>", target_id)) {
                return extract_tag_content(&content, "name").map(|s| s.trim().to_string());
            }
        }
        None
    }

    pub fn pause_tracking(&self) -> bool {
        if let Some(cli) = self.get_cli_path() {
            let mut cmd = Command::new(cli);
            cmd.arg("stop");
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Ok(out) = cmd.output() {
                let s = String::from_utf8_lossy(&out.stdout);
                if s.contains("Stopped") || out.status.success() {
                    return true;
                }
            }
        }

        let url = "hubstaff://stop-timer";
        open_protocol_url(url);
        true
    }

    pub fn resume_tracking(&self, project_id: &str) -> bool {
        self.start_tracking(project_id)
    }

    pub fn stop_tracking(&self, close_app: bool) -> bool {
        let res = self.pause_tracking();
        if close_app && self.is_app_running() {
            let mut cmd = Command::new("taskkill");
            cmd.args(["/IM", "HubstaffClient.exe", "/IM", "Hubstaff.exe", "/F"]);
            cmd.creation_flags(CREATE_NO_WINDOW);
            let _ = cmd.spawn();
        }
        res
    }

    fn find_in_registry(&self, target_exe: &str) -> Option<PathBuf> {
        let roots = [
            (HKEY_LOCAL_MACHINE, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
            (HKEY_LOCAL_MACHINE, r"Software\Wow6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
            (HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
        ];

        for (root, subkey) in roots {
            let hkey = RegKey::predef(root);
            if let Ok(parent) = hkey.open_subkey_with_flags(subkey, KEY_READ) {
                for name in parent.enum_keys().flatten() {
                    if let Ok(sub) = parent.open_subkey_with_flags(&name, KEY_READ) {
                        let disp_name: Result<String, _> = sub.get_value("DisplayName");
                        if let Ok(d_name) = disp_name {
                            if d_name.to_lowercase().contains("hubstaff") {
                                if let Ok(loc) = sub.get_value::<String, _>("InstallLocation") {
                                    let cand = PathBuf::from(loc).join(target_exe);
                                    if cand.exists() {
                                        return Some(cand);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        None
    }
}

fn open_protocol_url(url: &str) {
    let wide_url: Vec<u16> = std::ffi::OsStr::new(url)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let wide_op: Vec<u16> = std::ffi::OsStr::new("open")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide_op.as_ptr(),
            wide_url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

fn dirs_candidate(env_var: &str, relative: &str) -> Option<PathBuf> {
    std::env::var_os(env_var).map(|val| PathBuf::from(val).join(relative))
}

fn extract_tag_content(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].to_string())
}
