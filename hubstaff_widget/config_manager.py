"""Configuration manager for Hubstaff Automation Widget."""

import json
from pathlib import Path
from typing import Any, Dict

DEFAULT_CONFIG: Dict[str, Any] = {
    # Automation Schedule in 12-hour format (e.g. 12:00 PM, 01:00 PM, 06:00 PM)
    "lunch_pause": "12:00 PM",
    "lunch_resume": "01:00 PM",
    "time_out": "06:00 PM",

    # Startup & Automation Toggles
    "auto_schedule_enabled": True,
    "timeout_enabled": True,
    "startup_delay_seconds": 10,
    "start_with_windows": True,

    # Tray & Minimize options
    "minimize_to_tray": True,

    # Active workdays
    "active_days": [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
    ],

    # Hubstaff paths and control mode
    "hubstaff_app_path": "auto",
    "hubstaff_cli_path": "auto",
    "project_id": "",
    "control_mode": "auto",
    "close_on_timeout": False,

    # UI preferences
    "sound_alerts": True,
    "always_on_top": True,
    "window_x": None,
    "window_y": None,
}

CONFIG_FILE_NAME = "hubstaff_widget_config.json"


class ConfigManager:
    """Handles loading, updating, and saving widget configuration."""

    def __init__(self, config_path: str | Path | None = None) -> None:
        if config_path is None:
            base_dir = Path(__file__).resolve().parent.parent
            self.config_path = base_dir / CONFIG_FILE_NAME
        else:
            self.config_path = Path(config_path)

        self._config: Dict[str, Any] = dict(DEFAULT_CONFIG)
        self.load()

    def load(self) -> Dict[str, Any]:
        """Loads configuration from JSON file with fallback to defaults."""
        if self.config_path.exists():
            try:
                with open(self.config_path, "r", encoding="utf-8") as f:
                    loaded_data = json.load(f)
                    if isinstance(loaded_data, dict):
                        for k, v in loaded_data.items():
                            self._config[k] = v
            except Exception as e:
                print(f"[ConfigManager] Warning loading config: {e}. Using defaults.")
        else:
            self.save()
        return self._config

    def save(self) -> bool:
        """Saves current configuration to JSON file safely."""
        try:
            temp_path = self.config_path.with_suffix(".tmp")
            with open(temp_path, "w", encoding="utf-8") as f:
                json.dump(self._config, f, indent=4)
            temp_path.replace(self.config_path)
            return True
        except Exception as e:
            print(f"[ConfigManager] Error saving config: {e}")
            return False

    def get(self, key: str, default: Any = None) -> Any:
        return self._config.get(key, default if default is not None else DEFAULT_CONFIG.get(key))

    def set(self, key: str, value: Any, auto_save: bool = True) -> None:
        self._config[key] = value
        if auto_save:
            self.save()

    def update(self, updates: Dict[str, Any], auto_save: bool = True) -> None:
        self._config.update(updates)
        if auto_save:
            self.save()

    @property
    def data(self) -> Dict[str, Any]:
        return dict(self._config)
