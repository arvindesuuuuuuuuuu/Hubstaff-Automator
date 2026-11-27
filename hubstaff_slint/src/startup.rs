use std::io;

#[cfg(windows)]
use winreg::RegKey;
#[cfg(windows)]
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

#[cfg(windows)]
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const APP_REG_NAME: &str = "HubstaffAutomator";

#[cfg(windows)]
pub fn is_startup_enabled() -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(RUN_KEY_PATH, KEY_READ) {
        let val: Result<String, _> = key.get_value(APP_REG_NAME);
        val.is_ok()
    } else {
        false
    }
}

#[cfg(windows)]
pub fn set_startup_enabled(enable: bool) -> io::Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enable {
        let exe_path = std::env::current_exe()?;
        let mut command = std::ffi::OsString::from("\"");
        command.push(exe_path);
        command.push("\" --background");
        let (key, _) = hkcu.create_subkey_with_flags(RUN_KEY_PATH, KEY_SET_VALUE)?;
        key.set_value(APP_REG_NAME, &command)
    } else {
        let key = match hkcu.open_subkey_with_flags(RUN_KEY_PATH, KEY_SET_VALUE) {
            Ok(key) => key,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        match key.delete_value(APP_REG_NAME) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

#[cfg(not(windows))]
pub fn is_startup_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_startup_enabled(enable: bool) -> io::Result<()> {
    if enable {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Launch on Windows startup is only supported on Windows",
        ))
    } else {
        Ok(())
    }
}
