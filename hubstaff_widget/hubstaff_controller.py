"""Controller for Hubstaff Desktop Application and CLI automation."""

import json
import os
import subprocess
import time
import winreg
from pathlib import Path
from typing import Any, Dict, Optional, Tuple


class HubstaffController:
    """Automates starting, pausing, resuming, and stopping Hubstaff."""

    COMMON_APP_PATHS = [
        Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "Hubstaff" / "Hubstaff.exe",
        Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Hubstaff" / "Hubstaff.exe",
        Path(os.environ.get("LOCALAPPDATA", "")) / "Programs" / "Hubstaff" / "Hubstaff.exe",
        Path(os.environ.get("LOCALAPPDATA", "")) / "Hubstaff" / "Hubstaff.exe",
        Path(os.environ.get("APPDATA", "")) / "Hubstaff" / "Hubstaff.exe",
    ]

    COMMON_CLI_PATHS = [
        Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "Hubstaff" / "HubstaffCLI.exe",
        Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Hubstaff" / "HubstaffCLI.exe",
        Path(os.environ.get("LOCALAPPDATA", "")) / "Programs" / "Hubstaff" / "HubstaffCLI.exe",
        Path(os.environ.get("LOCALAPPDATA", "")) / "Hubstaff" / "HubstaffCLI.exe",
    ]

    def __init__(self, config_manager=None) -> None:
        self.config_manager = config_manager
        self.state: str = "IDLE"  # IDLE, TRACKING, PAUSED, STOPPED
        self.last_action_message: str = "Controller initialized"
        self.last_action_time: Optional[float] = None
        self._cached_app_path: Optional[str] = None
        self._cached_cli_path: Optional[str] = None

    def refresh_paths(self) -> None:
        """Clears cached paths to re-detect paths on next check."""
        self._cached_app_path = None
        self._cached_cli_path = None

    def get_app_path(self) -> Optional[str]:
        """Resolves the Hubstaff.exe executable path."""
        if self.config_manager:
            custom = self.config_manager.get("hubstaff_app_path", "auto")
            if custom and custom != "auto" and os.path.exists(custom):
                return custom

        if self._cached_app_path and os.path.exists(self._cached_app_path):
            return self._cached_app_path

        # Check common paths
        for path in self.COMMON_APP_PATHS:
            if path and path.exists() and path.is_file():
                self._cached_app_path = str(path)
                return self._cached_app_path

        # Check Windows registry for uninstall key
        reg_path = self._find_in_registry("Hubstaff.exe")
        if reg_path and os.path.exists(reg_path):
            self._cached_app_path = reg_path
            return self._cached_app_path

        return None

    def get_cli_path(self) -> Optional[str]:
        """Resolves the HubstaffCLI.exe binary path."""
        if self.config_manager:
            custom = self.config_manager.get("hubstaff_cli_path", "auto")
            if custom and custom != "auto" and os.path.exists(custom):
                return custom

        if self._cached_cli_path and os.path.exists(self._cached_cli_path):
            return self._cached_cli_path

        # If app path is known, check beside it
        app_path = self.get_app_path()
        if app_path:
            sibling = Path(app_path).parent / "HubstaffCLI.exe"
            if sibling.exists():
                self._cached_cli_path = str(sibling)
                return self._cached_cli_path

        for path in self.COMMON_CLI_PATHS:
            if path and path.exists() and path.is_file():
                self._cached_cli_path = str(path)
                return self._cached_cli_path

        return None

    def is_protocol_registered(self) -> bool:
        """Checks if hubstaff:// protocol handler is registered in Windows registry."""
        try:
            with winreg.OpenKey(winreg.HKEY_CLASSES_ROOT, r"hubstaff\shell\open\command"):
                return True
        except (OSError, WindowsError):
            return False

    def check_installation(self) -> Dict[str, Any]:
        """Auto-detects whether Hubstaff is installed, running, and where."""
        self.refresh_paths()
        app_path = self.get_app_path()
        cli_path = self.get_cli_path()
        protocol = self.is_protocol_registered()
        running = self.is_app_running()

        is_installed = bool(app_path or protocol)

        if running:
            status = "RUNNING"
            label = "Installed & Running"
            color = "#10B981"
        elif is_installed:
            status = "DETECTED"
            label = "Detected & Ready"
            color = "#10B981"
        else:
            status = "NOT_FOUND"
            label = "Not Detected"
            color = "#F59E0B"

        return {
            "status": status,
            "label": label,
            "color": color,
            "is_installed": is_installed,
            "is_running": running,
            "app_path": app_path,
            "cli_path": cli_path,
            "protocol": protocol,
        }

    def is_app_running(self) -> bool:
        """Checks if Hubstaff.exe is currently running in Windows."""
        try:
            res = subprocess.run(
                ["tasklist", "/FI", "IMAGENAME eq Hubstaff.exe", "/NH"],
                capture_output=True,
                text=True,
                creationflags=subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0,
            )
            return "hubstaff.exe" in res.stdout.lower()
        except Exception:
            return False

    def launch_app(self, wait_seconds: float = 3.0) -> bool:
        """Launches Hubstaff.exe if not running."""
        if self.is_app_running():
            return True

        app_path = self.get_app_path()
        if not app_path:
            return False

        try:
            subprocess.Popen([app_path], close_fds=True)
            if wait_seconds > 0:
                time.sleep(wait_seconds)
            return True
        except Exception as e:
            self.last_action_message = f"Failed to launch Hubstaff: {e}"
            return False

    def start_tracking(self, project_id: Optional[str] = None) -> Dict[str, Any]:
        """Starts time tracking (Time In or Resume)."""
        # Ensure Hubstaff desktop app is running first
        if not self.is_app_running():
            launched = self.launch_app(wait_seconds=4.0)
            if not launched and not self.get_app_path():
                # Hubstaff not installed on machine, note simulation fallback
                pass

        mode = self._get_effective_mode()
        res = self._execute_command(action="start", mode=mode, project_id=project_id)
        if res["success"]:
            self.state = "TRACKING"
            self.last_action_message = f"Time In / Tracking started ({res['method']})"
        else:
            self.last_action_message = f"Start failed: {res.get('message', 'unknown error')}"
        self.last_action_time = time.time()
        return res

    def pause_tracking(self) -> Dict[str, Any]:
        """Pauses time tracking (e.g. for Lunch Break)."""
        mode = self._get_effective_mode()
        res = self._execute_command(action="stop", mode=mode)
        if res["success"]:
            self.state = "PAUSED"
            self.last_action_message = f"Paused for Lunch Break ({res['method']})"
        else:
            self.last_action_message = f"Pause failed: {res.get('message', 'unknown error')}"
        self.last_action_time = time.time()
        return res

    def resume_tracking(self, project_id: Optional[str] = None) -> Dict[str, Any]:
        """Resumes time tracking after lunch break."""
        res = self.start_tracking(project_id=project_id)
        if res["success"]:
            self.state = "TRACKING"
            self.last_action_message = f"Resumed tracking after lunch ({res['method']})"
        return res

    def stop_tracking(self, close_app: Optional[bool] = None) -> Dict[str, Any]:
        """Stops time tracking (Time Out)."""
        mode = self._get_effective_mode()
        res = self._execute_command(action="stop", mode=mode)
        if res["success"]:
            self.state = "STOPPED"
            self.last_action_message = f"Time Out / Shift stopped ({res['method']})"
        else:
            self.last_action_message = f"Stop failed: {res.get('message', 'unknown error')}"
        self.last_action_time = time.time()

        # Check if user requested closing app on time out
        should_close = close_app
        if should_close is None and self.config_manager:
            should_close = self.config_manager.get("close_on_timeout", False)

        if should_close and self.is_app_running():
            try:
                subprocess.run(
                    ["taskkill", "/IM", "Hubstaff.exe"],
                    capture_output=True,
                    creationflags=subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0,
                )
                self.last_action_message += " (App closed)"
            except Exception as e:
                self.last_action_message += f" (App close error: {e})"

        return res

    def query_status(self) -> Dict[str, Any]:
        """Queries HubstaffCLI status or returns current state."""
        cli_path = self.get_cli_path()
        if cli_path and os.path.exists(cli_path):
            try:
                out = subprocess.run(
                    [cli_path, "status"],
                    capture_output=True,
                    text=True,
                    timeout=5,
                    creationflags=subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0,
                )
                if out.returncode == 0 and out.stdout.strip():
                    try:
                        data = json.loads(out.stdout.strip())
                        is_tracking = data.get("tracking", False)
                        self.state = "TRACKING" if is_tracking else (
                            "PAUSED" if self.state == "PAUSED" else "STOPPED"
                        )
                        return {
                            "source": "cli",
                            "state": self.state,
                            "cli_data": data,
                            "raw": out.stdout.strip(),
                        }
                    except json.JSONDecodeError:
                        return {
                            "source": "cli_text",
                            "state": self.state,
                            "raw": out.stdout.strip(),
                        }
            except Exception as e:
                pass

        return {
            "source": "internal",
            "state": self.state,
            "running": self.is_app_running(),
            "last_action": self.last_action_message,
        }

    def get_diagnostics(self) -> Dict[str, Any]:
        """Returns environment and Hubstaff detection diagnostic info."""
        app_path = self.get_app_path()
        cli_path = self.get_cli_path()
        has_protocol = self.is_protocol_registered()
        running = self.is_app_running()

        return {
            "app_path": app_path or "Not found (Set in Settings)",
            "app_found": bool(app_path),
            "cli_path": cli_path or "Not found (Optional)",
            "cli_found": bool(cli_path),
            "protocol_registered": has_protocol,
            "is_running": running,
            "state": self.state,
            "effective_mode": self._get_effective_mode(),
            "last_action": self.last_action_message,
        }

    def _get_effective_mode(self) -> str:
        """Determines control mode: 'cli', 'deeplink', or 'simulate'."""
        if self.config_manager:
            user_mode = self.config_manager.get("control_mode", "auto")
            if user_mode in ("cli", "deeplink", "simulate"):
                return user_mode

        # Auto detection priority: CLI > Deep Link > Simulate
        if self.get_cli_path():
            return "cli"
        if self.is_protocol_registered() or self.get_app_path():
            return "deeplink"
        return "simulate"

    def _execute_command(
        self, action: str, mode: str, project_id: Optional[str] = None
    ) -> Dict[str, Any]:
        """Executes the start/stop action via CLI, deep link, or simulation."""
        pid = project_id or (self.config_manager.get("project_id", "") if self.config_manager else "")

        if mode == "cli":
            cli_path = self.get_cli_path()
            if cli_path and os.path.exists(cli_path):
                args = [cli_path, action]
                if action == "start" and pid:
                    args.append(str(pid))
                try:
                    res = subprocess.run(
                        args,
                        capture_output=True,
                        text=True,
                        timeout=8,
                        creationflags=subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0,
                    )
                    return {
                        "success": res.returncode == 0,
                        "method": "CLI",
                        "output": res.stdout.strip(),
                        "error": res.stderr.strip(),
                    }
                except Exception as e:
                    # Fallback to deeplink on error
                    pass

        if mode in ("deeplink", "cli"):
            # Deep link: hubstaff://start-timer or hubstaff://stop-timer
            url = f"hubstaff://{action}-timer"
            if action == "start" and pid:
                url += f"?projectId={pid}"

            try:
                # Use os.startfile in Windows
                os.startfile(url)
                return {
                    "success": True,
                    "method": "Deep Link Protocol",
                    "url": url,
                }
            except Exception as e:
                # Try shell start command as secondary Windows fallback
                try:
                    subprocess.run(
                        ["cmd", "/c", "start", "", url],
                        check=False,
                        creationflags=subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0,
                    )
                    return {
                        "success": True,
                        "method": "Deep Link (cmd)",
                        "url": url,
                    }
                except Exception as sub_e:
                    if mode != "auto":
                        return {
                            "success": False,
                            "method": "Deep Link",
                            "message": f"Deep link call failed: {sub_e}",
                        }

        # Simulation mode (when Hubstaff is not installed or dry-run requested)
        return {
            "success": True,
            "method": "Simulated (Dry Run)",
            "message": f"Action '{action}' executed in simulation mode (Hubstaff not found on machine).",
        }

    def _find_in_registry(self, target_exe: str) -> Optional[str]:
        """Scans Windows Uninstall registry keys for Hubstaff install folder."""
        roots = [
            (winreg.HKEY_LOCAL_MACHINE, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
            (winreg.HKEY_LOCAL_MACHINE, r"Software\Wow6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
            (winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
        ]
        for root, subkey_path in roots:
            try:
                with winreg.OpenKey(root, subkey_path) as parent_key:
                    num_subkeys = winreg.QueryInfoKey(parent_key)[0]
                    for i in range(num_subkeys):
                        try:
                            sub_name = winreg.EnumKey(parent_key, i)
                            with winreg.OpenKey(parent_key, sub_name) as sub_key:
                                try:
                                    disp_name = winreg.QueryValueEx(sub_key, "DisplayName")[0]
                                    if "hubstaff" in disp_name.lower():
                                        loc = winreg.QueryValueEx(sub_key, "InstallLocation")[0]
                                        candidate = Path(loc) / target_exe
                                        if candidate.exists():
                                            return str(candidate)
                                except (OSError, WindowsError):
                                    pass
                        except (OSError, WindowsError):
                            continue
            except (OSError, WindowsError):
                continue
        return None
