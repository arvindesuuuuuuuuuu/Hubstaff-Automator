use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OUTPUT_BYTES: u64 = 1024 * 1024;
static CAPTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Runs a short-lived command without pipe readers or an unbounded output wait.
/// Files also let us finish if a descendant inherits stdout or stderr and stays open.
pub(crate) fn run_command(
    program: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<Output, String> {
    let mut command = Command::new(program);
    command.args(args);
    run_command_inner(&mut command, timeout)
}

fn run_command_inner(command: &mut Command, timeout: Duration) -> Result<Output, String> {
    if timeout.is_zero() {
        return Err("Command timeout must be greater than zero.".to_string());
    }
    let mut stdout = CaptureFile::new()?;
    let mut stderr = CaptureFile::new()?;
    command
        .stdin(Stdio::null())
        .stdout(stdout.file.try_clone().map_err(capture_error)?)
        .stderr(stderr.file.try_clone().map_err(capture_error)?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let started = Instant::now();
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start command: {error}"))?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                let cleanup = terminate_and_reap(&mut child).err();
                return Err(with_cleanup_error(
                    format!("Could not check command status: {error}"),
                    cleanup,
                ));
            }
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            let cleanup = terminate_and_reap(&mut child).err();
            return Err(with_cleanup_error(
                format!("Command timed out after {} ms.", timeout.as_millis()),
                cleanup,
            ));
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    };

    let output = Output {
        status,
        stdout: stdout.read()?,
        stderr: stderr.read()?,
    };
    if !output.status.success() {
        let diagnostic = if output.stderr.is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        let detail: String = String::from_utf8_lossy(diagnostic)
            .chars()
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .take(512)
            .collect();
        return Err(
            format!("Command failed ({}). {}", output.status, detail.trim())
                .trim()
                .to_string(),
        );
    }
    Ok(output)
}

fn terminate_and_reap(child: &mut Child) -> Result<(), String> {
    if let Err(error) = child.kill() {
        // The process may have exited between try_wait and kill. Do not wait
        // indefinitely if termination actually failed and it is still running.
        return match child.try_wait() {
            Ok(Some(_)) => Ok(()),
            _ => Err(format!("Could not terminate command: {error}")),
        };
    }
    child
        .wait()
        .map(|_| ())
        .map_err(|error| format!("Could not reap terminated command: {error}"))
}

fn with_cleanup_error(message: String, cleanup: Option<String>) -> String {
    match cleanup {
        Some(error) => format!("{message} {error}"),
        None => message,
    }
}

struct CaptureFile {
    file: File,
    path: PathBuf,
}

impl CaptureFile {
    fn new() -> Result<Self, String> {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for _ in 0..16 {
            let sequence = CAPTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "hubstaff-command-{}-{timestamp}-{sequence}.tmp",
                std::process::id()
            ));
            let mut options = OpenOptions::new();
            options.read(true).write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(file) => return Ok(Self { file, path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(capture_error(error)),
            }
        }
        Err("Could not create a unique command output file.".to_string())
    }

    fn read(&mut self) -> Result<Vec<u8>, String> {
        self.file.seek(SeekFrom::Start(0)).map_err(capture_error)?;
        let mut bytes = Vec::new();
        Read::by_ref(&mut self.file)
            .take(MAX_OUTPUT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(capture_error)?;
        if bytes.len() as u64 > MAX_OUTPUT_BYTES {
            return Err("Command output exceeded the 1 MiB limit.".to_string());
        }
        Ok(bytes)
    }
}

impl Drop for CaptureFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn capture_error(error: std::io::Error) -> String {
    format!("Could not capture command output: {error}")
}

/// IDs are used both as CLI arguments and in protocol query parameters.
pub(crate) fn validate_project_id(project_id: &str) -> Result<&str, String> {
    let project_id = project_id.trim();
    if project_id.is_empty() || !project_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Project ID must contain only ASCII digits.".to_string());
    }
    Ok(project_id)
}

fn json_project_id(value: &serde_json::Value) -> Result<String, String> {
    match value {
        serde_json::Value::String(id) => validate_project_id(id).map(str::to_string),
        serde_json::Value::Number(number) => number
            .as_u64()
            .map(|id| id.to_string())
            .ok_or_else(|| "Hubstaff returned an invalid project ID.".to_string()),
        _ => Err("Hubstaff returned an invalid project ID.".to_string()),
    }
}

pub(crate) fn parse_tracking_status(
    stdout: &[u8],
) -> Result<(bool, Option<String>, Option<String>), String> {
    let status: serde_json::Value = serde_json::from_slice(stdout)
        .map_err(|error| format!("Hubstaff returned invalid status JSON: {error}"))?;
    let tracking = status
        .get("tracking")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| "Hubstaff status is missing a boolean tracking field.".to_string())?;
    let project = match status.get("active_project") {
        None | Some(serde_json::Value::Null) => return Ok((tracking, None, None)),
        Some(project) if project.is_object() => project,
        Some(_) => return Err("Hubstaff returned an invalid active project.".to_string()),
    };
    let id = match project.get("id") {
        None | Some(serde_json::Value::Null) => None,
        Some(id) => Some(json_project_id(id)?),
    };
    let name = match project.get("name") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(name)) => Some(name.clone()),
        Some(_) => return Err("Hubstaff returned an invalid project name.".to_string()),
    };
    Ok((tracking, name, id))
}

pub(crate) fn parse_single_project(stdout: &[u8]) -> Result<Option<(String, String)>, String> {
    let value: serde_json::Value = serde_json::from_slice(stdout)
        .map_err(|error| format!("Hubstaff returned invalid projects JSON: {error}"))?;
    let projects = value
        .get("projects")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Hubstaff returned an invalid projects list.".to_string())?;
    if projects.len() != 1 {
        return Ok(None);
    }
    let project = &projects[0];
    let id = project
        .get("id")
        .ok_or_else(|| "Hubstaff project is missing its ID.".to_string())?;
    let name = project
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Project");
    Ok(Some((json_project_id(id)?, name.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn fixture_args(name: &str) -> Vec<String> {
        let module = module_path!().split_once("::").unwrap().1;
        vec![
            "--exact".to_string(),
            format!("{module}::{name}"),
            "--ignored".to_string(),
            "--nocapture".to_string(),
        ]
    }

    fn run_fixture(name: &str, timeout: Duration) -> Result<Output, String> {
        let args = fixture_args(name);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run_command(&std::env::current_exe().unwrap(), &args, timeout)
    }

    #[test]
    fn validates_project_ids_before_cli_or_protocol_use() {
        assert_eq!(validate_project_id(" 12345 ").unwrap(), "12345");
        for id in [
            "",
            " ",
            "--help",
            "1&projectId=2",
            "1\n2",
            "-1",
            "1.0",
            "１２",
        ] {
            assert!(validate_project_id(id).is_err(), "accepted {id:?}");
        }
    }

    #[test]
    fn accepts_numeric_and_string_json_ids_without_quotes() {
        for json in [
            br#"{"tracking":true,"active_project":{"id":123,"name":"Work"}}"#.as_slice(),
            br#"{"tracking":true,"active_project":{"id":"123","name":"Work"}}"#.as_slice(),
        ] {
            assert_eq!(
                parse_tracking_status(json).unwrap(),
                (true, Some("Work".to_string()), Some("123".to_string()))
            );
        }
    }

    #[test]
    fn failed_or_malformed_status_is_not_idle() {
        for json in [
            b"invalid".as_slice(),
            br#"{}"#.as_slice(),
            br#"{"tracking":"false"}"#.as_slice(),
            br#"{"tracking":true,"active_project":{"id":"--help"}}"#.as_slice(),
            br#"{"tracking":true,"active_project":{"id":1.5}}"#.as_slice(),
        ] {
            assert!(parse_tracking_status(json).is_err());
        }
        assert_eq!(
            parse_tracking_status(br#"{"tracking":false,"active_project":null}"#).unwrap(),
            (false, None, None)
        );
    }

    #[test]
    fn only_selects_a_single_available_project() {
        assert_eq!(
            parse_single_project(br#"{"projects":[{"id":"42","name":"Work"}]}"#).unwrap(),
            Some(("42".to_string(), "Work".to_string()))
        );
        assert_eq!(
            parse_single_project(br#"{"projects":[{"id":42},{"id":43}]}"#).unwrap(),
            None
        );
        assert_eq!(parse_single_project(br#"{"projects":[]}"#).unwrap(), None);
    }

    #[test]
    fn reports_spawn_failures() {
        let missing = std::env::temp_dir().join(format!(
            "missing-hubstaff-test-{}-{}.exe",
            std::process::id(),
            CAPTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let error = run_command(&missing, &[], COMMAND_TIMEOUT).unwrap_err();
        assert!(error.contains("Could not start command"), "{error}");
    }

    #[test]
    fn trusts_exit_status_instead_of_success_words() {
        let error = run_fixture("fixture_failed_success_words", COMMAND_TIMEOUT).unwrap_err();
        assert!(error.contains("Command failed"), "{error}");
        assert!(error.contains("Started and Stopped"), "{error}");
        assert!(run_fixture("fixture_success", COMMAND_TIMEOUT).is_ok());
    }

    #[test]
    fn captures_large_stdout_and_stderr_without_pipe_deadlock() {
        let output = run_fixture("fixture_large_output", COMMAND_TIMEOUT).unwrap();
        assert!(output.stdout.len() >= 128 * 1024);
        assert!(output.stderr.len() >= 128 * 1024);
    }

    #[test]
    fn rejects_excessive_output() {
        let error = run_fixture("fixture_excessive_output", COMMAND_TIMEOUT).unwrap_err();
        assert!(error.contains("output exceeded"), "{error}");
    }

    #[test]
    fn rejects_zero_timeout_before_spawning() {
        let error = run_command(Path::new("unused-command"), &[], Duration::ZERO).unwrap_err();
        assert!(
            error.contains("timeout must be greater than zero"),
            "{error}"
        );
    }

    #[test]
    fn timeout_kills_and_reaps_a_running_command() {
        let started = Instant::now();
        let error = run_fixture("fixture_sleep", Duration::from_millis(100)).unwrap_err();
        assert!(error.contains("timed out"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn inherited_output_handles_do_not_delay_completion() {
        let started = Instant::now();
        run_fixture("fixture_inherited_output", COMMAND_TIMEOUT).unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    #[ignore = "Subprocess fixture used by command tests"]
    fn fixture_failed_success_words() {
        eprintln!("Started and Stopped, but the command failed");
        std::process::exit(7);
    }

    #[test]
    #[ignore = "Subprocess fixture used by command tests"]
    fn fixture_success() {
        println!("OK");
    }

    #[test]
    #[ignore = "Subprocess fixture used by command tests"]
    fn fixture_large_output() {
        let bytes = vec![b'x'; 128 * 1024];
        std::io::stdout().write_all(&bytes).unwrap();
        std::io::stderr().write_all(&bytes).unwrap();
    }

    #[test]
    #[ignore = "Subprocess fixture used by command tests"]
    fn fixture_excessive_output() {
        std::io::stdout()
            .write_all(&vec![b'x'; MAX_OUTPUT_BYTES as usize + 1])
            .unwrap();
    }

    #[test]
    #[ignore = "Subprocess fixture used by command tests"]
    fn fixture_sleep() {
        std::thread::sleep(Duration::from_secs(3));
    }

    #[test]
    #[ignore = "Subprocess fixture used by command tests"]
    fn fixture_inherited_output() {
        Command::new(std::env::current_exe().unwrap())
            .args(fixture_args("fixture_sleep"))
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
    }
}
