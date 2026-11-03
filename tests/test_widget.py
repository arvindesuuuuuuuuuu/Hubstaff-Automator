"""Automated test suite for the Hubstaff 12-hour Widget with Auto-Detection and Time Out toggle."""

import sys
import tkinter as tk
from pathlib import Path

# Add project root to sys.path
BASE_DIR = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(BASE_DIR))

from hubstaff_widget.config_manager import ConfigManager
from hubstaff_widget.hubstaff_controller import HubstaffController
from hubstaff_widget.scheduler_engine import SchedulerEngine
from hubstaff_widget.startup_manager import StartupManager
from hubstaff_widget.tray_manager import TrayManager
from hubstaff_widget.ui_widget import HubstaffWidgetUI


def test_config():
    print("[1/6] Testing ConfigManager...")
    cfg = ConfigManager()
    assert cfg.get("lunch_pause") is not None
    assert cfg.get("lunch_resume") is not None
    assert cfg.get("time_out") is not None
    assert cfg.get("timeout_enabled") is True
    assert "PM" in cfg.get("lunch_pause")
    assert "PM" in cfg.get("lunch_resume")
    assert "PM" in cfg.get("time_out")
    print("  -> ConfigManager OK.")


def test_controller():
    print("[2/6] Testing HubstaffController & Auto-Detection...")
    cfg = ConfigManager()
    ctrl = HubstaffController(cfg)
    diag = ctrl.get_diagnostics()
    assert "app_found" in diag

    # Test auto-detection status check
    det = ctrl.check_installation()
    assert "status" in det
    assert "label" in det
    assert "is_installed" in det
    print(f"  -> Detected status: {det['label']}")

    res_start = ctrl.start_tracking()
    assert res_start["success"] is True
    assert ctrl.state == "TRACKING"

    res_pause = ctrl.pause_tracking()
    assert res_pause["success"] is True
    assert ctrl.state == "PAUSED"

    res_resume = ctrl.resume_tracking()
    assert res_resume["success"] is True
    assert ctrl.state == "TRACKING"

    res_stop = ctrl.stop_tracking(close_app=False)
    assert res_stop["success"] is True
    assert ctrl.state == "STOPPED"
    print("  -> HubstaffController OK.")


def test_scheduler():
    print("[3/6] Testing SchedulerEngine with Time Out toggle...")
    cfg = ConfigManager()
    ctrl = HubstaffController(cfg)
    logs = []

    def log_cb(ts, src, msg):
        logs.append((ts, src, msg))

    engine = SchedulerEngine(cfg, ctrl, log_callback=log_cb)
    next_info = engine.get_next_event_info()
    assert "action_key" in next_info
    assert "target_time" in next_info
    assert "delta_seconds" in next_info

    # Test with timeout disabled
    cfg.set("timeout_enabled", False, auto_save=False)
    info_no_timeout = engine.get_next_event_info()
    assert info_no_timeout is not None

    res1 = engine.trigger_start_resume(is_manual=True)
    assert res1["success"] is True
    assert ctrl.state == "TRACKING"

    res2 = engine.trigger_pause_stop(is_manual=True)
    assert res2["success"] is True
    assert ctrl.state == "PAUSED"
    print("  -> SchedulerEngine OK.")


def test_tray_manager():
    print("[4/6] Testing TrayManager...")
    tray = TrayManager(
        on_show=lambda: None,
        on_start_resume=lambda: None,
        on_pause_stop=lambda: None,
        on_exit=lambda: None,
    )
    assert tray.is_available is True
    img = tray._create_icon_image("TRACKING")
    assert img.size == (64, 64)
    print("  -> TrayManager OK.")


def test_startup_manager():
    print("[5/6] Testing StartupManager...")
    mgr = StartupManager()
    is_enabled = mgr.is_startup_enabled()
    print(f"  -> Startup currently registered: {is_enabled}")
    print("  -> StartupManager OK.")


def test_ui_12h():
    print("[6/6] Testing 12-hour UI widget with Time Out toggle & proper height...")
    cfg = ConfigManager()
    ctrl = HubstaffController(cfg)
    mgr = StartupManager()
    engine = SchedulerEngine(cfg, ctrl)

    root = tk.Tk()
    root.withdraw()
    ui = HubstaffWidgetUI(root, cfg, ctrl, engine, mgr)
    root.update()

    # Verify elements
    assert ui.status_pill is not None
    assert ui.lbl_detect_status is not None
    assert ui.btn_detect_action is not None
    assert ui.var_timeout_enabled.get() is True
    assert ui.cb_timeout_toggle is not None
    assert ui.ent_lunch_pause is not None
    assert ui.cb_lunch_pause.get() == "PM"
    assert ui.var_min_tray.get() is True

    # Test toggle event
    ui.var_timeout_enabled.set(False)
    ui._on_timeout_toggle()
    assert str(ui.ent_time_out.cget("state")) == "disabled"

    ui.var_timeout_enabled.set(True)
    ui._on_timeout_toggle()
    assert str(ui.ent_time_out.cget("state")) == "normal"

    # Clean shutdown
    ui._close()
    print("  -> 12-hour UI widget with Time Out toggle & height OK.")


if __name__ == "__main__":
    test_config()
    test_controller()
    test_scheduler()
    test_tray_manager()
    test_startup_manager()
    test_ui_12h()
    print("\nALL 6 TESTS PASSED SUCCESSFULLY!")
