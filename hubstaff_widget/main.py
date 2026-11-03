"""Main entry point for Hubstaff Automator Desktop Widget."""

import argparse
import sys
import tkinter as tk
from pathlib import Path

# Ensure package directory is on sys.path
BASE_DIR = Path(__file__).resolve().parent.parent
if str(BASE_DIR) not in sys.path:
    sys.path.insert(0, str(BASE_DIR))

from hubstaff_widget.config_manager import ConfigManager
from hubstaff_widget.hubstaff_controller import HubstaffController
from hubstaff_widget.scheduler_engine import SchedulerEngine
from hubstaff_widget.startup_manager import StartupManager
from hubstaff_widget.ui_widget import HubstaffWidgetUI


def main() -> None:
    parser = argparse.ArgumentParser(description="Hubstaff Automation Widget")
    parser.add_argument(
        "--startup",
        action="store_true",
        help="Flag indicating the application was launched automatically on Windows boot",
    )
    parser.add_argument(
        "--compact",
        action="store_true",
        help="Force launch in mini compact widget mode",
    )
    args = parser.parse_args()

    config_mgr = ConfigManager()
    if args.compact:
        config_mgr.set("compact_mode", True, auto_save=False)

    controller = HubstaffController(config_mgr)
    startup_mgr = StartupManager(BASE_DIR / "launch_hubstaff_widget.py")
    scheduler = SchedulerEngine(config_mgr, controller)

    # Initialize Tkinter GUI
    root = tk.Tk()
    ui = HubstaffWidgetUI(
        root=root,
        config_manager=config_mgr,
        controller=controller,
        scheduler=scheduler,
        startup_manager=startup_mgr,
    )

    # Start the scheduler thread
    scheduler.start(is_windows_startup=args.startup)

    try:
        root.mainloop()
    except KeyboardInterrupt:
        pass
    finally:
        scheduler.stop()


if __name__ == "__main__":
    main()
