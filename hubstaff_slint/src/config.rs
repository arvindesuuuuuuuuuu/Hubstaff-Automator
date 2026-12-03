use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const CONFIG_FILE_NAME: &str = "hubstaff_widget_config.json";
static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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
    pub hide_from_screenshots: bool,
    pub auto_cursor_enabled: bool,
    pub auto_cursor_interval_seconds: u64,
    pub auto_cursor_only_when_tracking: bool,
    pub auto_cursor_mix_key_tap: bool,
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
            hide_from_screenshots: true,
            auto_cursor_enabled: false,
            auto_cursor_interval_seconds: crate::cursor::DEFAULT_CURSOR_INTERVAL_SECS,
            auto_cursor_only_when_tracking: true,
            auto_cursor_mix_key_tap: true,
            window_x: None,
            window_y: None,
        }
    }
}

pub struct ConfigManager {
    pub config_path: PathBuf,
    pub config: AppConfig,
    pub load_error: Option<String>,
    legacy_paths: Vec<PathBuf>,
}

impl ConfigManager {
    pub fn new() -> Self {
        let config_path = match default_config_path() {
            Ok(path) => path,
            Err(error) => {
                let mut manager = Self {
                    config_path: PathBuf::new(),
                    config: AppConfig::default(),
                    load_error: None,
                    legacy_paths: Vec::new(),
                };
                manager.record_load_error(&error);
                return manager;
            }
        };

        // An executable-adjacent config takes precedence over the launch directory.
        // After migration, the stable user config always takes precedence over both.
        let mut legacy_paths = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                legacy_paths.push(parent.join(CONFIG_FILE_NAME));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            let path = cwd.join(CONFIG_FILE_NAME);
            if !legacy_paths.contains(&path) {
                legacy_paths.push(path);
            }
        }
        Self::with_legacy_paths(config_path, legacy_paths)
    }

    /// Load exactly this path, without looking for or migrating other configs.
    pub fn with_path(config_path: impl Into<PathBuf>) -> Self {
        Self::with_legacy_paths(config_path.into(), Vec::new())
    }

    fn with_legacy_paths(config_path: PathBuf, legacy_paths: Vec<PathBuf>) -> Self {
        let mut manager = Self {
            config_path,
            config: AppConfig::default(),
            load_error: None,
            legacy_paths,
        };
        let _ = manager.load();
        manager
    }

    pub fn load(&mut self) -> io::Result<()> {
        match self.read_or_migrate() {
            Ok(config) => {
                self.config = config;
                self.load_error = None;
                Ok(())
            }
            Err(error) => {
                self.record_load_error(&error);
                Err(error)
            }
        }
    }

    fn read_or_migrate(&self) -> io::Result<AppConfig> {
        if let Some((config, _)) = read_config(&self.config_path)? {
            return Ok(config);
        }
        for path in &self.legacy_paths {
            if let Some((config, content)) = read_config(path)? {
                // Preserve all legacy fields, including those this version ignores.
                write_atomic(&self.config_path, content.as_bytes())?;
                return Ok(config);
            }
        }
        let config = AppConfig::default();
        write_config_atomic(&self.config_path, &config)?;
        Ok(config)
    }

    fn record_load_error(&mut self, error: &io::Error) {
        self.config = AppConfig {
            auto_schedule_enabled: false,
            timeout_enabled: false,
            start_with_windows: false,
            auto_cursor_enabled: false,
            ..AppConfig::default()
        };
        self.load_error = Some(error.to_string());
    }

    fn ensure_save_allowed(&self) -> io::Result<()> {
        if let Some(error) = &self.load_error {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Configuration was not loaded; repair the file and reload before saving: {error}"
                ),
            ));
        }
        Ok(())
    }

    pub fn save(&self) -> io::Result<()> {
        self.ensure_save_allowed()?;
        write_config_atomic(&self.config_path, &self.config)
    }

    /// Persist first so a failed write cannot change the running configuration.
    pub fn commit(&mut self, next: AppConfig) -> io::Result<()> {
        self.ensure_save_allowed()?;
        write_config_atomic(&self.config_path, &next)?;
        self.config = next;
        Ok(())
    }
}

fn default_config_path() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join("AppData").join("Local"))
        });

    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(".config"))
        });

    base.map(|path| path.join("HubstaffAutomator").join(CONFIG_FILE_NAME))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Could not locate a stable user configuration directory",
            )
        })
}

fn read_config(path: &Path) -> io::Result<Option<(AppConfig, String)>> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "No configuration path is available",
        ));
    }
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("Could not read configuration {}: {error}", path.display()),
            ));
        }
    };
    serde_json::from_str::<AppConfig>(&content)
        .map(|config| Some((config, content)))
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid configuration {}: {error}", path.display()),
            )
        })
}

struct TemporaryConfig(PathBuf);

impl Drop for TemporaryConfig {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn write_config_atomic(path: &Path, config: &AppConfig) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(config)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    write_atomic(path, &json)
}

fn write_atomic(path: &Path, content: &[u8]) -> io::Result<()> {
    let file_name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid configuration file path",
        )
    })?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;

    for _ in 0..64 {
        let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = file_name.to_os_string();
        temp_name.push(format!(".{}.{}.tmp", std::process::id(), sequence));
        let temp_path = parent.join(temp_name);
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let temporary = TemporaryConfig(temp_path);
        let written = file.write_all(content).and_then(|()| file.sync_all());
        // Windows requires the temporary file handle to be closed before renaming.
        drop(file);
        written?;
        // std::fs::rename uses MoveFileExW with REPLACE_EXISTING on Windows.
        // Keeping both paths in one directory also makes replacement atomic on Unix.
        fs::rename(&temporary.0, path)?;
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Could not create a unique temporary configuration file",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "hubstaff-config-test-{}-{sequence}",
                std::process::id()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn config_path(&self) -> PathBuf {
            self.0.join(CONFIG_FILE_NAME)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_fields_keep_saved_values_and_use_defaults() {
        let directory = TestDirectory::new();
        let path = directory.config_path();
        let source = r#"{"project_id":"legacy-project","lunch_pause":"11:45 AM","auto_schedule_enabled":false}"#;
        fs::write(&path, source).unwrap();

        let manager = ConfigManager::with_path(&path);
        assert!(manager.load_error.is_none());
        assert_eq!(
            manager.config,
            AppConfig {
                project_id: "legacy-project".into(),
                lunch_pause: "11:45 AM".into(),
                auto_schedule_enabled: false,
                ..AppConfig::default()
            }
        );
        assert_eq!(fs::read_to_string(path).unwrap(), source);
    }

    #[test]
    fn malformed_config_is_preserved_and_disables_automation() {
        let directory = TestDirectory::new();
        let path = directory.config_path();
        let source = "{\"auto_schedule_enabled\":true,";
        fs::write(&path, source).unwrap();

        let mut manager = ConfigManager::with_path(&path);
        assert!(manager.load_error.is_some());
        assert!(!manager.config.auto_schedule_enabled);
        assert!(!manager.config.timeout_enabled);
        assert!(!manager.config.start_with_windows);
        let safe_config = manager.config.clone();
        assert!(manager.save().is_err());
        assert!(manager.commit(AppConfig::default()).is_err());
        assert_eq!(manager.config, safe_config);
        assert_eq!(fs::read_to_string(&path).unwrap(), source);

        fs::write(&path, r#"{"project_id":"repaired"}"#).unwrap();
        manager.load().unwrap();
        assert!(manager.load_error.is_none());
        assert_eq!(manager.config.project_id, "repaired");
        manager.save().unwrap();
    }

    #[test]
    fn creates_parent_directories_and_commit_roundtrips_all_fields() {
        let directory = TestDirectory::new();
        let path = directory.0.join("settings").join(CONFIG_FILE_NAME);
        let mut manager = ConfigManager::with_path(&path);
        assert!(manager.load_error.is_none());
        assert!(path.exists());
        let next = AppConfig {
            lunch_pause: "11:30 AM".into(),
            lunch_resume: "12:30 PM".into(),
            time_out: "05:30 PM".into(),
            timeout_enabled: false,
            auto_schedule_enabled: false,
            startup_delay_seconds: 45,
            start_with_windows: false,
            minimize_to_tray: false,
            close_on_timeout: true,
            active_days: vec!["Sunday".into()],
            hubstaff_app_path: "C:\\Hubstaff App\\Hubstaff.exe".into(),
            hubstaff_cli_path: "/home/user/Hubstaff CLI".into(),
            project_id: "project-42".into(),
            sound_alerts: false,
            always_on_top: false,
            hide_from_screenshots: false,
            auto_cursor_enabled: true,
            auto_cursor_interval_seconds: 45,
            auto_cursor_only_when_tracking: false,
            auto_cursor_mix_key_tap: false,
            window_x: Some(-200),
            window_y: Some(400),
        };

        manager.commit(next.clone()).unwrap();
        assert_eq!(manager.config, next);
        let loaded = ConfigManager::with_path(&path);
        assert!(loaded.load_error.is_none());
        assert_eq!(loaded.config, next);

        // Exercise replacement of an existing file, including on Windows.
        let replacement = AppConfig::default();
        manager.commit(replacement.clone()).unwrap();
        assert_eq!(ConfigManager::with_path(path).config, replacement);
    }

    #[test]
    fn failed_commit_keeps_live_config_and_cleans_up_temporary_file() {
        let directory = TestDirectory::new();
        let path = directory.config_path();
        let mut manager = ConfigManager::with_path(&path);
        manager.commit(AppConfig::default()).unwrap();
        let original = manager.config.clone();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let sentinel = path.join("keep.txt");
        fs::write(&sentinel, "original destination").unwrap();

        let next = AppConfig {
            project_id: "unsaved-project".into(),
            ..original.clone()
        };
        assert!(manager.commit(next).is_err());
        assert_eq!(manager.config, original);
        assert_eq!(
            fs::read_to_string(sentinel).unwrap(),
            "original destination"
        );
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    }

    #[test]
    fn migration_preserves_sources_and_stable_config_wins_later() {
        let directory = TestDirectory::new();
        let executable_config = directory.0.join("exe.json");
        let working_config = directory.0.join("cwd.json");
        let source =
            r#"{"project_id":"from-executable","always_on_top":false,"control_mode":"cli"}"#;
        fs::write(&executable_config, source).unwrap();
        fs::write(
            &working_config,
            r#"{"project_id":"from-working-directory"}"#,
        )
        .unwrap();
        let stable_path = directory.0.join("user").join(CONFIG_FILE_NAME);

        let manager = ConfigManager::with_legacy_paths(
            stable_path.clone(),
            vec![executable_config.clone(), working_config.clone()],
        );
        assert!(manager.load_error.is_none());
        assert_eq!(manager.config.project_id, "from-executable");
        assert!(!manager.config.always_on_top);
        assert_eq!(fs::read_to_string(&stable_path).unwrap(), source);
        assert_eq!(fs::read_to_string(&executable_config).unwrap(), source);
        assert_eq!(
            fs::read_to_string(&working_config).unwrap(),
            r#"{"project_id":"from-working-directory"}"#
        );

        let reloaded = ConfigManager::with_legacy_paths(stable_path, vec![working_config]);
        assert!(reloaded.load_error.is_none());
        assert_eq!(reloaded.config, manager.config);
    }

    #[test]
    fn malformed_legacy_config_does_not_create_or_overwrite_any_config() {
        let directory = TestDirectory::new();
        let source_path = directory.config_path();
        let source = "malformed legacy config";
        fs::write(&source_path, source).unwrap();
        let stable_path = directory.0.join("user").join(CONFIG_FILE_NAME);

        let manager =
            ConfigManager::with_legacy_paths(stable_path.clone(), vec![source_path.clone()]);
        assert!(manager.load_error.is_some());
        assert!(!manager.config.auto_schedule_enabled);
        assert!(manager.save().is_err());
        assert!(!stable_path.exists());
        assert_eq!(fs::read_to_string(source_path).unwrap(), source);
    }

    #[test]
    fn failed_read_preserves_destination_and_disables_automation() {
        let directory = TestDirectory::new();
        let path = directory.config_path();
        fs::create_dir(&path).unwrap();
        let sentinel = path.join("keep.txt");
        fs::write(&sentinel, "preserve this directory").unwrap();

        let mut manager = ConfigManager::with_path(&path);
        assert!(manager.load_error.is_some());
        assert!(!manager.config.auto_schedule_enabled);
        assert!(!manager.config.timeout_enabled);
        assert!(!manager.config.start_with_windows);
        assert!(manager.load().is_err());
        assert!(manager.save().is_err());
        assert_eq!(
            fs::read_to_string(sentinel).unwrap(),
            "preserve this directory"
        );
    }

    #[test]
    fn malformed_stable_config_does_not_fall_back_to_valid_legacy_settings() {
        let directory = TestDirectory::new();
        let stable_path = directory.config_path();
        let legacy_path = directory.0.join("legacy.json");
        let source = "broken stable config";
        fs::write(&stable_path, source).unwrap();
        fs::write(&legacy_path, r#"{"auto_schedule_enabled":true}"#).unwrap();

        let manager = ConfigManager::with_legacy_paths(stable_path.clone(), vec![legacy_path]);
        assert!(manager.load_error.is_some());
        assert!(!manager.config.auto_schedule_enabled);
        assert!(manager.save().is_err());
        assert_eq!(fs::read_to_string(stable_path).unwrap(), source);
    }
}
