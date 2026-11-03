"""Windows Startup Manager for Hubstaff Automation Widget."""

import os
import sys
import winreg
from pathlib import Path
from typing import Optional

RUN_KEY_PATH = r"Software\Microsoft\Windows\CurrentVersion\Run"
APP_REG_NAME = "HubstaffAutomationWidget"


class StartupManager:
    """Manages Windows startup registry entry and shortcuts."""

    def __init__(self, script_path: Optional[str | Path] = None) -> None:
        if script_path is None:
            # Default to launch_hubstaff_widget.py in root workspace
            base_dir = Path(__file__).resolve().parent.parent
            self.script_path = base_dir / "launch_hubstaff_widget.py"
        else:
            self.script_path = Path(script_path)

    def is_startup_enabled(self) -> bool:
        """Checks if the widget is registered in Windows startup registry."""
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY_PATH, 0, winreg.KEY_READ) as key:
                val, _ = winreg.QueryValueEx(key, APP_REG_NAME)
                return bool(val)
        except (OSError, WindowsError):
            return False

    def enable_startup(self) -> bool:
        """Registers the widget to run on Windows startup with --startup flag."""
        pythonw_path = self._get_pythonw_path()
        if not pythonw_path or not self.script_path.exists():
            return False

        # Command: "C:\path\to\pythonw.exe" "D:\path\to\launch_hubstaff_widget.py" --startup
        cmd = f'"{pythonw_path}" "{self.script_path.resolve()}" --startup'
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY_PATH, 0, winreg.KEY_SET_VALUE) as key:
                winreg.SetValueEx(key, APP_REG_NAME, 0, winreg.REG_SZ, cmd)
            return True
        except Exception as e:
            print(f"[StartupManager] Error setting registry Run key: {e}")
            return False

    def disable_startup(self) -> bool:
        """Removes the widget from Windows startup registry."""
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY_PATH, 0, winreg.KEY_SET_VALUE) as key:
                try:
                    winreg.DeleteValue(key, APP_REG_NAME)
                except FileNotFoundError:
                    pass
            return True
        except Exception as e:
            print(f"[StartupManager] Error deleting registry Run key: {e}")
            return False

    def _get_pythonw_path(self) -> str:
        """Finds pythonw.exe to run without a background cmd console."""
        # Check current python environment
        curr_dir = Path(sys.executable).parent
        candidate = curr_dir / "pythonw.exe"
        if candidate.exists():
            return str(candidate)

        # Fallback to sys.executable
        return sys.executable
