"""Streamlined Scheduler Engine for Hubstaff Auto Startup, Lunch Pause/Resume, and Time Out."""

import datetime
import threading
import time
import winsound
from typing import Any, Callable, Dict, List, Optional, Set, Tuple


def parse_time_str(time_str: str) -> Tuple[int, int]:
    """Parses 12-hour or 24-hour time string into (hour, minute)."""
    s = str(time_str).strip().upper()
    for fmt in ("%I:%M %p", "%I:%M%p", "%H:%M"):
        try:
            dt = datetime.datetime.strptime(s, fmt)
            return dt.hour, dt.minute
        except ValueError:
            pass
    return 0, 0


def format_to_12h(hour: int, minute: int) -> str:
    """Formats (hour, minute) into 12-hour string (e.g. '12:00 PM', '01:00 PM')."""
    dummy = datetime.time(hour, minute)
    return dummy.strftime("%I:%M %p")


class SchedulerEngine:
    """Evaluates time, automates startup time-in, lunch pause/resume, and optional time-out."""

    ACTION_LUNCH_PAUSE = "lunch_pause"
    ACTION_LUNCH_RESUME = "lunch_resume"
    ACTION_TIME_OUT = "time_out"

    ACTION_LABELS = {
        ACTION_LUNCH_PAUSE: "Lunch Break (Pause)",
        ACTION_LUNCH_RESUME: "Lunch Resume (Start)",
        ACTION_TIME_OUT: "Time Out (Stop)",
    }

    def __init__(
        self,
        config_manager,
        controller,
        log_callback: Optional[Callable[[str, str, str], None]] = None,
        status_callback: Optional[Callable[[Dict[str, Any]], None]] = None,
    ) -> None:
        self.config_manager = config_manager
        self.controller = controller
        self.log_callback = log_callback
        self.status_callback = status_callback

        self._running = False
        self._thread: Optional[threading.Thread] = None
        self._fired_today_actions: Set[str] = set()
        self._current_tracking_date: Optional[datetime.date] = None
        self._startup_executed = False

    def start(self, is_windows_startup: bool = True) -> None:
        """Starts the scheduler background thread."""
        if self._running:
            return
        self._running = True
        self._thread = threading.Thread(
            target=self._run_loop,
            args=(is_windows_startup,),
            daemon=True,
            name="HubstaffSchedulerThread",
        )
        self._thread.start()

    def stop(self) -> None:
        """Stops the scheduler loop."""
        self._running = False
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=1.0)

    def trigger_start_resume(self, is_manual: bool = False) -> Dict[str, Any]:
        """Starts or resumes tracking."""
        source = "Manual" if is_manual else "Auto"
        now = datetime.datetime.now()
        result = self.controller.start_tracking()
        if self.config_manager.get("sound_alerts", True):
            self._play_chime()
        if self.log_callback:
            self.log_callback(
                now.strftime("%I:%M:%S %p"),
                source,
                f"Start / Resume executed ({result.get('method', 'OK')})",
            )
        return result

    def trigger_pause_stop(self, is_manual: bool = False) -> Dict[str, Any]:
        """Pauses or stops tracking."""
        source = "Manual" if is_manual else "Auto"
        now = datetime.datetime.now()
        result = self.controller.pause_tracking()
        if self.config_manager.get("sound_alerts", True):
            self._play_chime()
        if self.log_callback:
            self.log_callback(
                now.strftime("%I:%M:%S %p"),
                source,
                f"Pause / Stop executed ({result.get('method', 'OK')})",
            )
        return result

    def trigger_scheduled_action(self, action_key: str) -> Dict[str, Any]:
        """Fires a scheduled event: lunch pause, lunch resume, or time out."""
        now = datetime.datetime.now()
        result = {"success": False}
        action_name = self.ACTION_LABELS.get(action_key, action_key)

        if action_key == self.ACTION_LUNCH_PAUSE:
            result = self.controller.pause_tracking()
        elif action_key == self.ACTION_LUNCH_RESUME:
            result = self.controller.resume_tracking()
        elif action_key == self.ACTION_TIME_OUT:
            result = self.controller.stop_tracking()

        if self.config_manager.get("sound_alerts", True):
            self._play_chime()

        if self.log_callback:
            self.log_callback(
                now.strftime("%I:%M:%S %p"),
                "Auto-Schedule",
                f"{action_name} executed ({result.get('method', 'OK')})",
            )
        return result

    def get_next_event_info(self) -> Dict[str, Any]:
        """Calculates upcoming scheduled event and countdown delta in 12h format."""
        if not self.config_manager.get("auto_schedule_enabled", True):
            return {
                "action_key": "disabled",
                "label": "Auto-schedule paused",
                "target_time": "--:--",
                "delta_seconds": 0,
            }

        now = datetime.datetime.now()
        today = now.date()
        today_name = now.strftime("%A")
        active_days: List[str] = self.config_manager.get("active_days", [])

        schedule_events = [
            (self.ACTION_LUNCH_PAUSE, self.config_manager.get("lunch_pause", "12:00 PM")),
            (self.ACTION_LUNCH_RESUME, self.config_manager.get("lunch_resume", "01:00 PM")),
        ]
        if self.config_manager.get("timeout_enabled", True):
            schedule_events.append((self.ACTION_TIME_OUT, self.config_manager.get("time_out", "06:00 PM")))

        if today_name in active_days:
            for action_key, time_str in schedule_events:
                hour, minute = parse_time_str(time_str)
                target_dt = datetime.datetime.combine(today, datetime.time(hour, minute, 0))
                if target_dt > now:
                    delta = target_dt - now
                    formatted_12h = format_to_12h(hour, minute)
                    return {
                        "action_key": action_key,
                        "label": self.ACTION_LABELS.get(action_key, action_key),
                        "target_time": formatted_12h,
                        "target_dt": target_dt,
                        "delta_seconds": int(delta.total_seconds()),
                    }

        return {
            "action_key": "none",
            "label": "Shift complete (Auto-starts on boot)",
            "target_time": "--:--",
            "delta_seconds": 0,
        }

    def _run_loop(self, is_windows_startup: bool) -> None:
        """Main background loop."""
        if is_windows_startup and not self._startup_executed:
            delay = int(self.config_manager.get("startup_delay_seconds", 10))
            if self.log_callback:
                self.log_callback(
                    datetime.datetime.now().strftime("%I:%M:%S %p"),
                    "Startup",
                    f"Startup detected. Initializing Hubstaff in {delay}s...",
                )
            for _ in range(delay):
                if not self._running:
                    return
                time.sleep(1.0)

            today_name = datetime.datetime.now().strftime("%A")
            active_days: List[str] = self.config_manager.get("active_days", [])
            if today_name in active_days and not self._startup_executed:
                self._startup_executed = True
                self.trigger_start_resume(is_manual=False)

        while self._running:
            try:
                now = datetime.datetime.now()
                today = now.date()

                if self._current_tracking_date != today:
                    self._current_tracking_date = today
                    self._fired_today_actions.clear()
                    self._startup_executed = False

                if self.config_manager.get("auto_schedule_enabled", True):
                    today_name = now.strftime("%A")
                    active_days: List[str] = self.config_manager.get("active_days", [])

                    if today_name in active_days:
                        cur_hour = now.hour
                        cur_min = now.minute

                        schedule_events = [
                            (self.ACTION_LUNCH_PAUSE, self.config_manager.get("lunch_pause", "12:00 PM")),
                            (self.ACTION_LUNCH_RESUME, self.config_manager.get("lunch_resume", "01:00 PM")),
                        ]
                        if self.config_manager.get("timeout_enabled", True):
                            schedule_events.append(
                                (self.ACTION_TIME_OUT, self.config_manager.get("time_out", "06:00 PM"))
                            )

                        for action_key, time_str in schedule_events:
                            t_hour, t_min = parse_time_str(time_str)
                            if cur_hour == t_hour and cur_min == t_min:
                                latch_key = f"{today}_{action_key}"
                                if latch_key not in self._fired_today_actions:
                                    self._fired_today_actions.add(latch_key)
                                    self.trigger_scheduled_action(action_key)

                if self.status_callback:
                    next_info = self.get_next_event_info()
                    self.status_callback({
                        "controller_state": self.controller.state,
                        "next_event": next_info,
                        "now": now,
                    })

            except Exception as e:
                if self.log_callback:
                    self.log_callback(
                        datetime.datetime.now().strftime("%I:%M:%S %p"),
                        "Error",
                        f"Loop error: {e}",
                    )

            time.sleep(1.0)

    def _play_chime(self) -> None:
        def _chime():
            try:
                winsound.MessageBeep(winsound.MB_ICONASTERISK)
            except Exception:
                pass
        threading.Thread(target=_chime, daemon=True).start()
