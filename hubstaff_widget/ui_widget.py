"""Compact and Minimal 12-Hour Schedule Control Widget for Hubstaff."""

import ctypes
import datetime
import threading
import tkinter as tk
from tkinter import filedialog, messagebox, ttk
from typing import Any, Dict, Tuple

from hubstaff_widget.tray_manager import TrayManager

# Color Palette (Sleek Dark Slate)
BG_MAIN = "#11121A"
BG_CARD = "#191B26"
BG_CARD_LIGHT = "#222534"
BORDER_COLOR = "#2A2D40"

TEXT_PRIMARY = "#F8FAFC"
TEXT_SECONDARY = "#94A3B8"
TEXT_MUTED = "#64748B"

COLOR_GREEN = "#10B981"
COLOR_AMBER = "#F59E0B"
COLOR_RED = "#EF4444"
COLOR_CYAN = "#06B6D4"
COLOR_CYAN_HOVER = "#0891B2"

FONT_FAMILY = "Segoe UI"


def split_12h_time(time_str: str) -> Tuple[str, str]:
    """Splits a time string into ('HH:MM', 'AM'|'PM')."""
    s = str(time_str).strip().upper()
    ampm = "PM"
    if "AM" in s:
        ampm = "AM"
        s = s.replace("AM", "").strip()
    elif "PM" in s:
        ampm = "PM"
        s = s.replace("PM", "").strip()
    else:
        try:
            parts = s.split(":")
            h = int(parts[0])
            m = int(parts[1])
            if h >= 12:
                ampm = "PM"
                h_12 = h - 12 if h > 12 else 12
            else:
                ampm = "AM"
                h_12 = 12 if h == 0 else h
            return f"{h_12:02d}:{m:02d}", ampm
        except Exception:
            return "12:00", "PM"

    try:
        parts = s.split(":")
        h = int(parts[0])
        m = int(parts[1])
        return f"{h:02d}:{m:02d}", ampm
    except Exception:
        return "12:00", ampm


class HubstaffWidgetUI:
    """Minimal 12-Hour Automation Schedule Control Window with Auto-Detection."""

    def __init__(self, root: tk.Tk, config_manager, controller, scheduler, startup_manager) -> None:
        self.root = root
        self.config_manager = config_manager
        self.controller = controller
        self.scheduler = scheduler
        self.startup_manager = startup_manager

        self.root.title("Hubstaff Automator")
        self.root.configure(bg=BG_MAIN)
        self.root.overrideredirect(True)  # Frameless floating card

        self.is_topmost = bool(self.config_manager.get("always_on_top", True))
        self.root.attributes("-topmost", self.is_topmost)

        self._offset_x = 0
        self._offset_y = 0

        # Base dimensions (generous height so Save button is never clipped)
        self.WINDOW_WIDTH = 340
        self.WINDOW_HEIGHT = 360

        # Connect scheduler callback
        self.scheduler.status_callback = self._on_status_update

        # System Tray Manager
        self.tray = TrayManager(
            on_show=lambda: self.root.after(0, self._restore_from_tray),
            on_start_resume=lambda: self.root.after(0, self._cmd_start_resume),
            on_pause_stop=lambda: self.root.after(0, self._cmd_pause_stop),
            on_exit=lambda: self.root.after(0, self._close),
        )
        self.tray.start()

        # Build UI layout
        self._build_header()
        self._build_schedule_card()

        # Check installation status on startup
        self._refresh_detect_status()

        # Apply geometry dynamically based on rendered widgets
        self._setup_window_geometry()

    def _setup_window_geometry(self) -> None:
        self.root.update_idletasks()
        req_h = self.root.winfo_reqheight()
        w = self.WINDOW_WIDTH
        h = max(self.WINDOW_HEIGHT, req_h)

        x = self.config_manager.get("window_x")
        y = self.config_manager.get("window_y")

        sw = self.root.winfo_screenwidth()
        sh = self.root.winfo_screenheight()

        if x is None or y is None or x < 0 or x > sw - 100 or y < 0 or y > sh - 100:
            x = sw - w - 30
            y = 50

        self.root.geometry(f"{w}x{h}+{int(x)}+{int(y)}")

    def _build_header(self) -> None:
        """Draggable top header with status badge and window controls."""
        self.header = tk.Frame(self.root, bg=BG_CARD, height=34)
        self.header.pack(fill=tk.X, side=tk.TOP)
        self.header.pack_propagate(False)

        self.header.bind("<Button-1>", self._start_drag)
        self.header.bind("<B1-Motion>", self._do_drag)

        # Title & Icon
        title_box = tk.Frame(self.header, bg=BG_CARD)
        title_box.pack(side=tk.LEFT, padx=(8, 0))
        title_box.bind("<Button-1>", self._start_drag)
        title_box.bind("<B1-Motion>", self._do_drag)

        lbl_icon = tk.Label(title_box, text="⚡", font=(FONT_FAMILY, 9, "bold"), fg=COLOR_CYAN, bg=BG_CARD)
        lbl_icon.pack(side=tk.LEFT, padx=(0, 4))
        lbl_icon.bind("<Button-1>", self._start_drag)
        lbl_icon.bind("<B1-Motion>", self._do_drag)

        lbl_title = tk.Label(
            title_box,
            text="Hubstaff Automator",
            font=(FONT_FAMILY, 8, "bold"),
            fg=TEXT_PRIMARY,
            bg=BG_CARD,
        )
        lbl_title.pack(side=tk.LEFT)
        lbl_title.bind("<Button-1>", self._start_drag)
        lbl_title.bind("<B1-Motion>", self._do_drag)

        # Live status pill in header
        self.status_pill = tk.Label(
            title_box,
            text="⚪ IDLE",
            font=(FONT_FAMILY, 7, "bold"),
            fg="#FFFFFF",
            bg=TEXT_MUTED,
            padx=5,
            pady=1,
        )
        self.status_pill.pack(side=tk.LEFT, padx=(6, 0))
        self.status_pill.bind("<Button-1>", self._start_drag)
        self.status_pill.bind("<B1-Motion>", self._do_drag)

        # Right Controls
        ctrl_box = tk.Frame(self.header, bg=BG_CARD)
        ctrl_box.pack(side=tk.RIGHT, padx=4)

        # Pin
        self.btn_pin = tk.Button(
            ctrl_box,
            text="📌" if self.is_topmost else "📍",
            font=(FONT_FAMILY, 8),
            fg=COLOR_CYAN if self.is_topmost else TEXT_MUTED,
            bg=BG_CARD,
            activebackground=BG_CARD_LIGHT,
            bd=0,
            cursor="hand2",
            command=self._toggle_pin,
        )
        self.btn_pin.pack(side=tk.LEFT, padx=2)

        # Minimize
        btn_min = tk.Button(
            ctrl_box,
            text="—",
            font=(FONT_FAMILY, 8, "bold"),
            fg=TEXT_SECONDARY,
            bg=BG_CARD,
            activebackground=BG_CARD_LIGHT,
            bd=0,
            cursor="hand2",
            command=self._minimize,
        )
        btn_min.pack(side=tk.LEFT, padx=2)

        # Close
        btn_close = tk.Button(
            ctrl_box,
            text="✕",
            font=(FONT_FAMILY, 8, "bold"),
            fg=TEXT_SECONDARY,
            bg=BG_CARD,
            activebackground=COLOR_RED,
            activeforeground="#FFFFFF",
            bd=0,
            cursor="hand2",
            command=self._close,
        )
        btn_close.pack(side=tk.LEFT, padx=2)

    def _build_schedule_card(self) -> None:
        """Main card showing detection status, 12-hour schedule inputs, checkboxes, and save button."""
        card = tk.Frame(self.root, bg=BG_CARD, bd=1, relief=tk.SOLID)
        card.pack(fill=tk.BOTH, expand=True, padx=8, pady=(4, 6))
        card.configure(highlightbackground=BORDER_COLOR, highlightthickness=1)

        f = tk.Frame(card, bg=BG_CARD, padx=8, pady=6)
        f.pack(fill=tk.BOTH, expand=True)

        # Hubstaff Auto-Detection Status Row
        detect_frame = tk.Frame(f, bg=BG_CARD_LIGHT, bd=1, relief=tk.SOLID)
        detect_frame.pack(fill=tk.X, pady=(0, 6))
        detect_frame.configure(highlightbackground=BORDER_COLOR, highlightthickness=1)

        row_det = tk.Frame(detect_frame, bg=BG_CARD_LIGHT)
        row_det.pack(fill=tk.X, padx=6, pady=3)

        tk.Label(
            row_det,
            text="Hubstaff:",
            font=(FONT_FAMILY, 8, "bold"),
            fg=TEXT_SECONDARY,
            bg=BG_CARD_LIGHT,
        ).pack(side=tk.LEFT)

        self.lbl_detect_status = tk.Label(
            row_det,
            text="● Checking...",
            font=(FONT_FAMILY, 8, "bold"),
            fg=COLOR_AMBER,
            bg=BG_CARD_LIGHT,
        )
        self.lbl_detect_status.pack(side=tk.LEFT, padx=(4, 0))

        self.btn_detect_action = tk.Button(
            row_det,
            text="Browse...",
            font=(FONT_FAMILY, 7, "bold"),
            fg=TEXT_PRIMARY,
            bg=BORDER_COLOR,
            activebackground=BG_CARD,
            activeforeground=TEXT_PRIMARY,
            bd=0,
            padx=5,
            pady=1,
            cursor="hand2",
            command=self._handle_detect_action,
        )
        self.btn_detect_action.pack(side=tk.RIGHT)

        tk.Label(
            f,
            text="Automation Schedule Times (12h format):",
            font=(FONT_FAMILY, 8, "bold"),
            fg=COLOR_CYAN,
            bg=BG_CARD,
        ).pack(anchor="w", pady=(0, 4))

        # Times Grid
        grid = tk.Frame(f, bg=BG_CARD)
        grid.pack(fill=tk.X, pady=2)

        def create_12h_row(parent, row_idx, label_widget, raw_val):
            label_widget.grid(row=row_idx, column=0, sticky="w", pady=3)
            time_hm, ampm = split_12h_time(raw_val)

            box_frame = tk.Frame(parent, bg=BG_CARD)
            box_frame.grid(row=row_idx, column=1, sticky="e", pady=3)

            ent = tk.Entry(
                box_frame,
                width=6,
                font=(FONT_FAMILY, 9),
                bg=BG_CARD_LIGHT,
                fg=TEXT_PRIMARY,
                insertbackground=TEXT_PRIMARY,
                justify="center",
            )
            ent.insert(0, time_hm)
            ent.pack(side=tk.LEFT, padx=(0, 3))

            cb = ttk.Combobox(box_frame, values=["AM", "PM"], width=4, state="readonly", font=(FONT_FAMILY, 8))
            cb.set(ampm)
            cb.pack(side=tk.LEFT)

            return ent, cb

        # Row 0: Lunch Pause
        lbl_lp = tk.Label(grid, text="Lunch Pause:", font=(FONT_FAMILY, 8), fg=TEXT_PRIMARY, bg=BG_CARD)
        self.ent_lunch_pause, self.cb_lunch_pause = create_12h_row(
            grid, 0, lbl_lp, self.config_manager.get("lunch_pause", "12:00 PM")
        )

        # Row 1: Lunch Resume
        lbl_lr = tk.Label(grid, text="Lunch Resume:", font=(FONT_FAMILY, 8), fg=TEXT_PRIMARY, bg=BG_CARD)
        self.ent_lunch_resume, self.cb_lunch_resume = create_12h_row(
            grid, 1, lbl_lr, self.config_manager.get("lunch_resume", "01:00 PM")
        )

        # Row 2: Time Out (Stop) with ON/OFF Checkbox Toggle
        self.var_timeout_enabled = tk.BooleanVar(value=self.config_manager.get("timeout_enabled", True))
        self.cb_timeout_toggle = tk.Checkbutton(
            grid,
            text="Time Out (Stop):",
            variable=self.var_timeout_enabled,
            font=(FONT_FAMILY, 8),
            fg=TEXT_PRIMARY,
            bg=BG_CARD,
            selectcolor=BG_CARD_LIGHT,
            activebackground=BG_CARD,
            activeforeground=TEXT_PRIMARY,
            bd=0,
            command=self._on_timeout_toggle,
        )
        self.ent_time_out, self.cb_time_out = create_12h_row(
            grid, 2, self.cb_timeout_toggle, self.config_manager.get("time_out", "06:00 PM")
        )

        # Apply initial enabled/disabled state to Time Out fields
        self._on_timeout_toggle()

        grid.grid_columnconfigure(0, weight=1)

        tk.Frame(f, bg=BORDER_COLOR, height=1).pack(fill=tk.X, pady=5)

        # General Checkboxes
        self.var_auto_enabled = tk.BooleanVar(value=self.config_manager.get("auto_schedule_enabled", True))
        cb_auto = tk.Checkbutton(
            f,
            text="Enable auto-schedule automation",
            variable=self.var_auto_enabled,
            font=(FONT_FAMILY, 8),
            fg=TEXT_PRIMARY,
            bg=BG_CARD,
            selectcolor=BG_CARD_LIGHT,
            activebackground=BG_CARD,
            activeforeground=TEXT_PRIMARY,
            bd=0,
        )
        cb_auto.pack(anchor="w", pady=1)

        self.var_min_tray = tk.BooleanVar(value=self.config_manager.get("minimize_to_tray", True))
        cb_min_tray = tk.Checkbutton(
            f,
            text="Hide window to notification tray on minimize",
            variable=self.var_min_tray,
            font=(FONT_FAMILY, 8),
            fg=TEXT_PRIMARY,
            bg=BG_CARD,
            selectcolor=BG_CARD_LIGHT,
            activebackground=BG_CARD,
            activeforeground=TEXT_PRIMARY,
            bd=0,
        )
        cb_min_tray.pack(anchor="w", pady=1)

        self.var_startup = tk.BooleanVar(value=self.startup_manager.is_startup_enabled())
        cb_start = tk.Checkbutton(
            f,
            text="Launch widget on Windows Startup",
            variable=self.var_startup,
            font=(FONT_FAMILY, 8),
            fg=TEXT_PRIMARY,
            bg=BG_CARD,
            selectcolor=BG_CARD_LIGHT,
            activebackground=BG_CARD,
            activeforeground=TEXT_PRIMARY,
            bd=0,
        )
        cb_start.pack(anchor="w", pady=1)

        tk.Label(
            f,
            text="* Time In starts automatically on PC boot",
            font=(FONT_FAMILY, 7, "italic"),
            fg=TEXT_MUTED,
            bg=BG_CARD,
        ).pack(anchor="w", pady=(1, 5))

        # Save Button
        btn_save = tk.Button(
            f,
            text="Save Schedule",
            font=(FONT_FAMILY, 8, "bold"),
            fg="#FFFFFF",
            bg=COLOR_CYAN,
            activebackground=COLOR_CYAN_HOVER,
            activeforeground="#FFFFFF",
            bd=0,
            pady=4,
            cursor="hand2",
            command=self._save_settings,
        )
        btn_save.pack(fill=tk.X, pady=(2, 2))

    # ==========================
    # Event Handlers & Window
    # ==========================

    def _on_timeout_toggle(self) -> None:
        """Enables or disables Time Out input controls based on checkbox."""
        is_en = self.var_timeout_enabled.get()
        if is_en:
            self.ent_time_out.config(state="normal", fg=TEXT_PRIMARY, bg=BG_CARD_LIGHT)
            self.cb_time_out.config(state="readonly")
        else:
            self.ent_time_out.config(state="disabled", fg=TEXT_MUTED, bg=BG_CARD)
            self.cb_time_out.config(state="disabled")

    def _refresh_detect_status(self) -> None:
        """Queries controller to auto-detect Hubstaff installation status."""
        diag = self.controller.check_installation()
        label = diag.get("label", "Not Detected")
        color = diag.get("color", COLOR_AMBER)
        is_installed = diag.get("is_installed", False)

        self.lbl_detect_status.config(text=f"● {label}", fg=color)
        if is_installed:
            self.btn_detect_action.config(text="Rescan")
        else:
            self.btn_detect_action.config(text="Browse...")

    def _handle_detect_action(self) -> None:
        """Handles Browse or Rescan click for Hubstaff executable."""
        if self.btn_detect_action.cget("text") == "Browse...":
            path = filedialog.askopenfilename(
                title="Select Hubstaff.exe",
                filetypes=[
                    ("Hubstaff Executable", "Hubstaff.exe"),
                    ("Executable Files", "*.exe"),
                    ("All Files", "*.*"),
                ],
            )
            if path:
                self.config_manager.set("hubstaff_app_path", path)
                self.controller.refresh_paths()
                self._refresh_detect_status()
        else:
            self.controller.refresh_paths()
            self._refresh_detect_status()

    def _start_drag(self, event) -> None:
        """Starts window drag using native Windows DWM message for 0-latency tracking."""
        try:
            hwnd = ctypes.windll.user32.GetParent(self.root.winfo_id()) or self.root.winfo_id()
            ctypes.windll.user32.ReleaseCapture()
            ctypes.windll.user32.SendMessageW(hwnd, 0xA1, 2, 0)
            self.config_manager.set("window_x", self.root.winfo_x(), auto_save=False)
            self.config_manager.set("window_y", self.root.winfo_y(), auto_save=True)
            return
        except Exception:
            pass

        self._offset_x = event.x_root - self.root.winfo_x()
        self._offset_y = event.y_root - self.root.winfo_y()

    def _do_drag(self, event) -> None:
        """Fallback drag handler using absolute screen coordinates (jitter-free)."""
        if hasattr(self, "_offset_x") and hasattr(self, "_offset_y"):
            new_x = event.x_root - self._offset_x
            new_y = event.y_root - self._offset_y
            self.root.geometry(f"+{new_x}+{new_y}")

    def _toggle_pin(self) -> None:
        self.is_topmost = not self.is_topmost
        self.root.attributes("-topmost", self.is_topmost)
        self.config_manager.set("always_on_top", self.is_topmost)
        self.btn_pin.config(
            text="📌" if self.is_topmost else "📍",
            fg=COLOR_CYAN if self.is_topmost else TEXT_MUTED,
        )

    def _minimize(self) -> None:
        """Minimizes window; hides to system tray if checked."""
        if self.config_manager.get("minimize_to_tray", True) and self.tray.is_available:
            self.root.withdraw()
            self.tray.notify(
                "Hubstaff Automator is running in the notification area. Click tray icon to open.",
                "Minimized to Tray",
            )
        else:
            self.root.overrideredirect(False)
            self.root.iconify()
            self.root.bind("<Map>", self._on_restore)

    def _restore_from_tray(self) -> None:
        self.root.deiconify()
        self.root.overrideredirect(True)
        self.root.lift()
        self.root.attributes("-topmost", self.is_topmost)

    def _on_restore(self, event=None) -> None:
        self.root.unbind("<Map>")
        self.root.overrideredirect(True)

    def _close(self) -> None:
        try:
            self.config_manager.set("window_x", self.root.winfo_x(), auto_save=False)
            self.config_manager.set("window_y", self.root.winfo_y(), auto_save=True)
            self.tray.stop()
            self.scheduler.stop()
        except Exception:
            pass
        self.root.destroy()

    def _cmd_start_resume(self) -> None:
        threading.Thread(target=lambda: self.scheduler.trigger_start_resume(is_manual=True), daemon=True).start()

    def _cmd_pause_stop(self) -> None:
        threading.Thread(target=lambda: self.scheduler.trigger_pause_stop(is_manual=True), daemon=True).start()

    def _save_settings(self) -> None:
        """Validates 12h inputs and saves schedule."""
        p_hm = self.ent_lunch_pause.get().strip()
        p_ampm = self.cb_lunch_pause.get()
        r_hm = self.ent_lunch_resume.get().strip()
        r_ampm = self.cb_lunch_resume.get()
        o_hm = self.ent_time_out.get().strip()
        o_ampm = self.cb_time_out.get()

        for label, hm, ampm in [
            ("Lunch Pause", p_hm, p_ampm),
            ("Lunch Resume", r_hm, r_ampm),
            ("Time Out", o_hm, o_ampm),
        ]:
            try:
                parts = hm.split(":")
                if len(parts) != 2:
                    raise ValueError()
                h, m = int(parts[0]), int(parts[1])
                if not (1 <= h <= 12 and 0 <= m <= 59):
                    raise ValueError()
            except ValueError:
                messagebox.showerror(
                    "Invalid Time",
                    f"'{label}' must be a valid 12-hour time between 01:00 and 12:59 (e.g. 12:00 {ampm}).",
                )
                return

        p_str = f"{int(p_hm.split(':')[0]):02d}:{int(p_hm.split(':')[1]):02d} {p_ampm}"
        r_str = f"{int(r_hm.split(':')[0]):02d}:{int(r_hm.split(':')[1]):02d} {r_ampm}"
        o_str = f"{int(o_hm.split(':')[0]):02d}:{int(o_hm.split(':')[1]):02d} {o_ampm}"

        win_startup = self.var_startup.get()
        if win_startup:
            self.startup_manager.enable_startup()
        else:
            self.startup_manager.disable_startup()

        self.config_manager.update({
            "lunch_pause": p_str,
            "lunch_resume": r_str,
            "time_out": o_str,
            "timeout_enabled": self.var_timeout_enabled.get(),
            "auto_schedule_enabled": self.var_auto_enabled.get(),
            "minimize_to_tray": self.var_min_tray.get(),
            "start_with_windows": win_startup,
        })

        messagebox.showinfo("Saved", "Schedule updated.")

    def _on_status_update(self, data: Dict[str, Any]) -> None:
        def _update():
            state = data.get("controller_state", "IDLE")
            if state == "TRACKING":
                self.status_pill.config(text="🟢 TRACKING", bg=COLOR_GREEN)
            elif state == "PAUSED":
                self.status_pill.config(text="🟡 PAUSED", bg=COLOR_AMBER)
            elif state == "STOPPED":
                self.status_pill.config(text="🔴 STOPPED", bg=COLOR_RED)
            else:
                self.status_pill.config(text="⚪ IDLE", bg=TEXT_MUTED)

            next_event = data.get("next_event", {})
            label = next_event.get("label", "Idle")
            target_time = next_event.get("target_time", "--:--")
            delta_sec = next_event.get("delta_seconds", 0)

            if delta_sec > 0:
                hours = delta_sec // 3600
                minutes = (delta_sec % 3600) // 60
                seconds = delta_sec % 60
                countdown_str = f"{hours:02d}:{minutes:02d}:{seconds:02d}"
                next_desc = f"{label} ({target_time})"
            else:
                countdown_str = "--:--:--"
                next_desc = label

            self.tray.update_status(state, f"Next: {next_desc} in {countdown_str}")

        self.root.after(0, _update)
