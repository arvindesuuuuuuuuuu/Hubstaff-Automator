"""System Tray / Notification Area Manager for Hubstaff Automator."""

import threading
from typing import Callable, Optional

try:
    import pystray
    from PIL import Image, ImageDraw
    PYSTRAY_AVAILABLE = True
except ImportError:
    PYSTRAY_AVAILABLE = False


class TrayManager:
    """Manages the Windows Notification Area (System Tray) icon and menu."""

    COLOR_MAP = {
        "TRACKING": (16, 185, 129),   # Emerald green
        "PAUSED": (245, 158, 11),     # Amber
        "STOPPED": (239, 68, 68),     # Rose red
        "IDLE": (100, 116, 139),      # Slate gray
    }

    def __init__(
        self,
        on_show: Callable[[], None],
        on_start_resume: Callable[[], None],
        on_pause_stop: Callable[[], None],
        on_exit: Callable[[], None],
    ) -> None:
        self.on_show = on_show
        self.on_start_resume = on_start_resume
        self.on_pause_stop = on_pause_stop
        self.on_exit = on_exit

        self._icon: Optional[Any] = None
        self._current_state = "IDLE"
        self._lock = threading.Lock()

    @property
    def is_available(self) -> bool:
        return PYSTRAY_AVAILABLE

    def start(self) -> None:
        """Initializes and starts tray icon in background."""
        if not PYSTRAY_AVAILABLE:
            return

        with self._lock:
            if self._icon is not None:
                return

            image = self._create_icon_image(self._current_state)
            menu = pystray.Menu(
                pystray.MenuItem("Open Widget", lambda: self.on_show(), default=True),
                pystray.Menu.SEPARATOR,
                pystray.MenuItem("▶ Start / Resume", lambda: self.on_start_resume()),
                pystray.MenuItem("⏸ Pause / Stop", lambda: self.on_pause_stop()),
                pystray.Menu.SEPARATOR,
                pystray.MenuItem("Exit", lambda: self.on_exit()),
            )

            self._icon = pystray.Icon(
                name="HubstaffAutomator",
                icon=image,
                title="Hubstaff Automator",
                menu=menu,
            )
            self._icon.run_detached()

    def stop(self) -> None:
        """Stops and removes the tray icon."""
        with self._lock:
            if self._icon:
                try:
                    self._icon.stop()
                except Exception:
                    pass
                self._icon = None

    def update_status(self, state: str, tooltip_text: str = "") -> None:
        """Updates the icon color and tooltip based on state."""
        if not PYSTRAY_AVAILABLE or not self._icon:
            return

        with self._lock:
            if state != self._current_state:
                self._current_state = state
                try:
                    self._icon.icon = self._create_icon_image(state)
                except Exception:
                    pass

            if tooltip_text:
                try:
                    self._icon.title = f"Hubstaff - {state}\n{tooltip_text}"[:120]
                except Exception:
                    pass

    def notify(self, message: str, title: str = "Hubstaff Automator") -> None:
        """Shows a balloon notification in Windows notification tray."""
        if not PYSTRAY_AVAILABLE or not self._icon:
            return
        try:
            self._icon.notify(message, title)
        except Exception:
            pass

    def _create_icon_image(self, state: str) -> Image.Image:
        """Draws a clean 64x64 icon with a status badge."""
        size = 64
        image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        draw = ImageDraw.Draw(image)

        color = self.COLOR_MAP.get(state, (100, 116, 139))

        # Outer rounded dark disc
        draw.ellipse((4, 4, size - 4, size - 4), fill=(25, 27, 38, 255))
        # Inner active color ring
        draw.ellipse((8, 8, size - 8, size - 8), outline=color, width=4)
        # Center colored badge
        draw.ellipse((18, 18, size - 18, size - 18), fill=color)

        return image
