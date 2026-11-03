use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub lunch_pause: String,
    pub lunch_resume: String,
    pub time_out: String,
    pub timeout_enabled: bool,
    pub auto_schedule_enabled: bool,
    pub startup_delay_seconds: u64,
    pub start_with_windows: bool,
    pub minimize_to_tray: bool,
    pub close_on_timeout: bool,
    pub active_days: Vec<String>,
    pub hubstaff_app_path: String,
    pub hubstaff_cli_path: String,
    pub project_id: String,
    pub sound_alerts: bool,
    pub always_on_top: bool,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            lunch_pause: "12:00 PM".to_string(),
            lunch_resume: "01:00 PM".to_string(),
            time_out: "06:00 PM".to_string(),
            timeout_enabled: true,
            auto_schedule_enabled: true,
            startup_delay_seconds: 10,
            start_with_windows: true,
            minimize_to_tray: true,
            close_on_timeout: false,
            active_days: vec![
                "Monday".to_string(),
                "Tuesday".to_string(),
                "Wednesday".to_string(),
                "Thursday".to_string(),
                "Friday".to_string(),
            ],
            hubstaff_app_path: "auto".to_string(),
            hubstaff_cli_path: "auto".to_string(),
            project_id: "".to_string(),
            sound_alerts: true,
            always_on_top: true,
            window_x: None,
            window_y: None,
        }
    }
}

pub struct ConfigManager {
    pub config_path: PathBuf,
    pub config: AppConfig,
}

impl ConfigManager {
    pub fn new() -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));

        let cwd_path = PathBuf::from("hubstaff_widget_config.json");
        let exe_path = exe_dir.join("hubstaff_widget_config.json");

        let target_path = if cwd_path.exists() {
            cwd_path
        } else {
            exe_path
        };

        let mut mgr = Self {
            config_path: target_path,
            config: AppConfig::default(),
        };
        mgr.load();
        mgr
    }

    pub fn load(&mut self) {
        if self.config_path.exists() {
            if let Ok(content) = fs::read_to_string(&self.config_path) {
                if let Ok(loaded) = serde_json::from_str::<AppConfig>(&content) {
                    self.config = loaded;
                    return;
                }
            }
        }
        self.save();
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string_pretty(&self.config) {
            let _ = fs::write(&self.config_path, json);
        }
    }
}
