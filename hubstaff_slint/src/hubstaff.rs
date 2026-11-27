use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

use crate::command::{
    COMMAND_TIMEOUT, parse_single_project, parse_tracking_status, run_command, validate_project_id,
};

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, PartialEq)]
pub enum InstallationStatus {
    Running,
    Detected,
    NotFound,
}

#[derive(Clone)]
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
            (
                InstallationStatus::Running,
                "• Installed & Running".to_string(),
            )
        } else if app_path.is_some() || protocol {
            (
                InstallationStatus::Detected,
                "• Detected & Ready".to_string(),
            )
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
        self.running_app_process_ids()
            .is_ok_and(|process_ids| !process_ids.is_empty())
    }

    fn running_app_process_ids(&self) -> Result<Vec<u32>, String> {
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(format!(
                    "Could not inspect running Hubstaff processes: {}",
                    std::io::Error::last_os_error()
                ));
            }

            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

            let mut process_ids = Vec::new();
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
                        process_ids.push(entry.th32ProcessID);
                    }
                    if Process32NextW(snapshot, &mut entry) == 0 {
                        break;
                    }
                }
            }

            CloseHandle(snapshot);
            Ok(process_ids)
        }
    }

    pub fn launch_app(&self) -> Result<(), String> {
        if self.is_app_running() {
            return Ok(());
        }

        if let Some(app_path) = self.get_app_path() {
            let mut cmd = Command::new(app_path);
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            cmd.spawn()
                .map_err(|error| format!("Could not launch Hubstaff: {error}"))?;
            return Ok(());
        }
        Err("Hubstaff was not found. Click Browse to select its executable.".to_string())
    }

    pub fn get_tracking_status(&self) -> Result<(bool, Option<String>, Option<String>), String> {
        let cli = self.get_cli_path().ok_or_else(|| {
            "Hubstaff CLI was not found. Check the Hubstaff installation.".to_string()
        })?;
        let output = run_command(&cli, &["status"], COMMAND_TIMEOUT)
            .map_err(|error| format!("Could not read Hubstaff tracking status: {error}"))?;
        parse_tracking_status(&output.stdout)
    }

    pub fn start_tracking(&self, project_id: &str) -> Result<(), String> {
        let target_pid = if project_id.trim().is_empty() {
            self.auto_detect_project().map(|(id, _)| id)
        } else {
            Some(validate_project_id(project_id)?.to_string())
        };
        let cli = self.get_cli_path();

        if let Some(target_pid) = target_pid {
            let target_pid = validate_project_id(&target_pid)?;
            let cli_error = if let Some(cli) = cli {
                match run_command(
                    &cli,
                    &["--autostart", "start_project", target_pid],
                    COMMAND_TIMEOUT,
                ) {
                    Ok(_) => return Ok(()),
                    Err(error) => Some(error),
                }
            } else {
                None
            };

            // Keep the selected project on fallback; unrestricted resume could
            // silently track a different project after start_project fails.
            let url = format!("hubstaff://start-timer?projectId={target_pid}");
            return open_protocol_url(&url).map_err(|error| match cli_error {
                Some(cli_error) => {
                    format!("Could not start Hubstaff project {target_pid}: {cli_error} {error}")
                }
                None => error,
            });
        }

        let resume_error = match cli {
            Some(cli) => match run_command(&cli, &["--autostart", "resume"], COMMAND_TIMEOUT) {
                Ok(_) => return Ok(()),
                Err(error) => error,
            },
            None => "Hubstaff CLI was not found.".to_string(),
        };
        let selection = "Select a project in Hubstaff before enabling automation.";
        match self.launch_app() {
            Ok(()) => Err(format!(
                "Tracking was not started. {selection} {resume_error}"
            )),
            Err(error) => Err(format!(
                "Tracking was not started. {selection} {resume_error} {error}"
            )),
        }
    }

    pub fn auto_detect_project(&self) -> Option<(String, String)> {
        if let Ok((_, name, Some(id))) = self.get_tracking_status() {
            return Some((id, name.unwrap_or_else(|| "Project".to_string())));
        }

        let (recent, single_local) = self.local_project_candidates();
        if recent.is_some() {
            return recent;
        }

        if let Some(cli) = self.get_cli_path() {
            if let Ok(project) = run_command(&cli, &["projects"], COMMAND_TIMEOUT)
                .and_then(|output| parse_single_project(&output.stdout))
            {
                // An authoritative list containing multiple projects must not
                // fall back to the first project in an older local cache.
                return project;
            }
        }
        single_local
    }

    fn local_project_candidates(&self) -> (Option<(String, String)>, Option<(String, String)>) {
        let mut projects = Vec::new();
        let mut recent = Vec::new();
        let Some(appdata) = std::env::var_os("APPDATA") else {
            return (None, None);
        };
        let base = PathBuf::from(appdata).join(r"Hubstaff\data\hubstaff.com");
        if let Ok(entries) = std::fs::read_dir(base) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let local = std::fs::read_to_string(path.join("Project.xml"))
                    .map(|xml| local_projects_from_xml(&xml))
                    .unwrap_or_default();
                let mru_file = path.join("ProjectMRU.xml");
                if let Ok(content) = std::fs::read_to_string(&mru_file) {
                    if let Some(id) = extract_tag_content(&content, "item") {
                        if let Ok(id) = validate_project_id(&id) {
                            let name = local
                                .iter()
                                .find(|(project_id, _)| project_id == id)
                                .map(|(_, name)| name.clone())
                                .unwrap_or_else(|| "Project".to_string());
                            let modified = std::fs::metadata(&mru_file)
                                .and_then(|metadata| metadata.modified())
                                .ok();
                            recent.push((modified, (id.to_string(), name)));
                        }
                    }
                }
                for project in local {
                    if !projects.iter().any(|(id, _)| id == &project.0) {
                        projects.push(project);
                    }
                }
            }
        }
        let latest = recent.iter().map(|(modified, _)| *modified).max();
        let mut latest_projects = recent
            .into_iter()
            .filter(|(modified, _)| Some(*modified) == latest)
            .map(|(_, project)| project);
        let most_recent = latest_projects
            .next()
            .filter(|project| latest_projects.all(|other| other.0 == project.0));
        let single = if projects.len() == 1 {
            projects.pop()
        } else {
            None
        };
        (most_recent, single)
    }

    pub fn pause_tracking(&self) -> Result<(), String> {
        let cli_error = if let Some(cli) = self.get_cli_path() {
            match run_command(&cli, &["stop"], COMMAND_TIMEOUT) {
                Ok(_) => return Ok(()),
                Err(error) => Some(error),
            }
        } else {
            None
        };
        open_protocol_url("hubstaff://stop-timer").map_err(|error| match cli_error {
            Some(cli_error) => format!("Could not pause Hubstaff: {cli_error} {error}"),
            None => error,
        })
    }

    pub fn resume_tracking(&self, project_id: &str) -> Result<(), String> {
        self.start_tracking(project_id)
    }

    pub fn stop_tracking(&self, close_app: bool) -> Result<(), String> {
        self.pause_tracking()?;
        if close_app {
            // Target only running instances. taskkill with both image names
            // fails whenever either executable name is absent.
            for process_id in self.running_app_process_ids()? {
                run_command(
                    std::path::Path::new("taskkill"),
                    &["/PID", &process_id.to_string(), "/F"],
                    COMMAND_TIMEOUT,
                )
                .map_err(|error| {
                    format!("Tracking stopped, but Hubstaff could not be closed: {error}")
                })?;
            }
        }
        Ok(())
    }

    fn find_in_registry(&self, target_exe: &str) -> Option<PathBuf> {
        let roots = [
            (
                HKEY_LOCAL_MACHINE,
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"Software\Wow6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_CURRENT_USER,
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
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

fn open_protocol_url(url: &str) -> Result<(), String> {
    let wide_url: Vec<u16> = std::ffi::OsStr::new(url)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let wide_op: Vec<u16> = std::ffi::OsStr::new("open")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide_op.as_ptr(),
            wide_url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        ) as isize
    };
    if result <= 32 {
        return Err(format!(
            "Windows could not open the Hubstaff link (error {result}). Check that Hubstaff and its URL handler are installed."
        ));
    }
    Ok(())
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

fn local_projects_from_xml(xml: &str) -> Vec<(String, String)> {
    let mut projects = Vec::new();
    let mut remaining = xml;
    while let Some((_, after_open)) = remaining.split_once("<id>") {
        let Some((id, after_id)) = after_open.split_once("</id>") else {
            break;
        };
        let record = after_id
            .split_once("<id>")
            .map_or(after_id, |(record, _)| record);
        if let Ok(id) = validate_project_id(id) {
            let name = extract_tag_content(record, "name")
                .map(|name| name.trim().to_string())
                .unwrap_or_else(|| "Project".to_string());
            projects.push((id.to_string(), name));
        }
        remaining = after_id;
    }
    projects
}
