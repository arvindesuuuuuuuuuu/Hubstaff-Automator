use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MIN_CURSOR_INTERVAL_SECS: u64 = 5;
pub const MAX_CURSOR_INTERVAL_SECS: u64 = 60;
pub const DEFAULT_CURSOR_INTERVAL_SECS: u64 = 30;

static NUDGE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[cfg(windows)]
fn next_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let seq = NUDGE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id() as u64;
    splitmix64(nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ pid)
}

/// Chooses a subtle randomized relative `(dx, dy)` nudge of 2..=5px in varying directions.
pub fn pick_nudge_delta(seed: u64) -> (i32, i32) {
    let r1 = splitmix64(seed);
    let r2 = splitmix64(r1);
    let mag = 2 + (r1 % 4) as i32;
    let minor = (r2 % 4) as i32;
    let sx = if ((r1 >> 8) & 1) == 0 { 1 } else { -1 };
    let sy = if ((r2 >> 8) & 1) == 0 { 1 } else { -1 };
    if ((r1 >> 16) & 1) == 0 {
        (sx * mag, sy * minor)
    } else {
        (sx * minor, sy * mag)
    }
}

/// Chooses a natural dwell duration in milliseconds before returning the cursor.
pub fn pick_return_delay_ms(seed: u64) -> u64 {
    25 + (splitmix64(seed ^ 0xA5A5_5A5A_1234_5678) % 31)
}

/// Clamps an auto-cursor interval (in seconds) to the supported UI bounds.
pub fn clamp_interval(secs: u64) -> u64 {
    secs.clamp(MIN_CURSOR_INTERVAL_SECS, MAX_CURSOR_INTERVAL_SECS)
}

/// Formats an interval in seconds into a compact human-readable duration label.
pub fn format_interval(secs: u64) -> String {
    if secs <= 60 {
        format!("{secs}s")
    } else {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            format!("{mins}m")
        } else {
            format!("{mins}m {rem}s")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorTick {
    pub should_move: bool,
    pub seconds_until_next: Option<u64>,
}

/// Tracks elapsed time for the periodic auto-cursor loop.
#[derive(Default)]
pub struct CursorLoopState {
    last_anchor: Option<Instant>,
    enabled: bool,
}

impl CursorLoopState {
    /// Advances the loop state for `now` and returns whether a nudge is due.
    pub fn tick(&mut self, enabled: bool, interval_secs: u64, now: Instant) -> CursorTick {
        if !enabled {
            self.enabled = false;
            self.last_anchor = None;
            return CursorTick {
                should_move: false,
                seconds_until_next: None,
            };
        }

        let interval = clamp_interval(interval_secs);
        if !self.enabled || self.last_anchor.is_none() {
            self.enabled = true;
            self.last_anchor = Some(now);
            return CursorTick {
                should_move: false,
                seconds_until_next: Some(interval),
            };
        }

        let anchor = self.last_anchor.unwrap();
        let elapsed = now.saturating_duration_since(anchor);
        let target = Duration::from_secs(interval);
        if elapsed >= target {
            self.last_anchor = Some(now);
            return CursorTick {
                should_move: true,
                seconds_until_next: Some(interval),
            };
        }

        let remaining_ms = (target - elapsed).as_millis() as u64;
        let remaining_secs = remaining_ms.div_ceil(1000).max(1);
        CursorTick {
            should_move: false,
            seconds_until_next: Some(remaining_secs),
        }
    }
}

/// Performs a subtle back-and-forth cursor movement so activity is registered
/// without drifting the pointer or interrupting active mouse drags/clicks.
#[cfg(windows)]
pub fn nudge_cursor() -> Result<bool, String> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
        VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    unsafe {
        if GetAsyncKeyState(VK_LBUTTON as i32) < 0
            || GetAsyncKeyState(VK_RBUTTON as i32) < 0
            || GetAsyncKeyState(VK_MBUTTON as i32) < 0
        {
            return Ok(false);
        }
    }

    let make_move = |dx: i32, dy: i32| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let seed = next_seed();
    let (dx, dy) = pick_nudge_delta(seed);
    let dwell = Duration::from_millis(pick_return_delay_ms(seed));

    let mut original = POINT { x: 0, y: 0 };
    let has_pos = unsafe { GetCursorPos(&mut original) != 0 };

    let forward = make_move(dx, dy);
    let sent = unsafe { SendInput(1, &forward, std::mem::size_of::<INPUT>() as i32) };
    if sent > 0 {
        std::thread::sleep(dwell);
        let back = make_move(-dx, -dy);
        let back_sent = unsafe { SendInput(1, &back, std::mem::size_of::<INPUT>() as i32) };
        if back_sent == 0 && has_pos {
            unsafe {
                SetCursorPos(original.x, original.y);
            }
        }
        return Ok(true);
    }

    // Fallback when SendInput is blocked (e.g., an elevated window is focused).
    if has_pos {
        unsafe {
            if SetCursorPos(original.x + dx, original.y + dy) != 0 {
                std::thread::sleep(dwell);
                SetCursorPos(original.x, original.y);
                return Ok(true);
            }
        }
    }

    Err("Could not nudge cursor position.".to_string())
}

#[cfg(not(windows))]
pub fn nudge_cursor() -> Result<bool, String> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_interval_enforces_bounds() {
        assert_eq!(clamp_interval(0), MIN_CURSOR_INTERVAL_SECS);
        assert_eq!(clamp_interval(4), MIN_CURSOR_INTERVAL_SECS);
        assert_eq!(clamp_interval(5), 5);
        assert_eq!(clamp_interval(30), 30);
        assert_eq!(clamp_interval(60), 60);
        assert_eq!(clamp_interval(61), MAX_CURSOR_INTERVAL_SECS);
        assert_eq!(clamp_interval(999), MAX_CURSOR_INTERVAL_SECS);
    }

    #[test]
    fn format_interval_renders_compact_units() {
        assert_eq!(format_interval(5), "5s");
        assert_eq!(format_interval(30), "30s");
        assert_eq!(format_interval(60), "60s");
        assert_eq!(format_interval(90), "1m 30s");
    }

    #[test]
    fn loop_state_arms_fires_and_resets_cleanly() {
        let mut state = CursorLoopState::default();
        let t0 = Instant::now();

        assert_eq!(
            state.tick(false, 30, t0),
            CursorTick {
                should_move: false,
                seconds_until_next: None,
            }
        );

        // First enabled tick arms the timer without moving immediately.
        assert_eq!(
            state.tick(true, 15, t0),
            CursorTick {
                should_move: false,
                seconds_until_next: Some(15),
            }
        );

        // Halfway through the interval, countdown updates without firing.
        assert_eq!(
            state.tick(true, 15, t0 + Duration::from_secs(6)),
            CursorTick {
                should_move: false,
                seconds_until_next: Some(9),
            }
        );

        // At interval boundary, it fires and resets the countdown.
        let t_fire = t0 + Duration::from_secs(15);
        assert_eq!(
            state.tick(true, 15, t_fire),
            CursorTick {
                should_move: true,
                seconds_until_next: Some(15),
            }
        );

        // Lowering the interval below already-elapsed time triggers immediately on next tick.
        assert_eq!(
            state.tick(true, 5, t_fire + Duration::from_secs(6)),
            CursorTick {
                should_move: true,
                seconds_until_next: Some(5),
            }
        );

        // Toggling off resets the anchor so re-enabling starts a fresh countdown.
        assert_eq!(
            state.tick(false, 10, t_fire + Duration::from_secs(8)),
            CursorTick {
                should_move: false,
                seconds_until_next: None,
            }
        );
        assert_eq!(
            state.tick(true, 10, t_fire + Duration::from_secs(20)),
            CursorTick {
                should_move: false,
                seconds_until_next: Some(10),
            }
        );
    }

    #[test]
    fn nudge_delta_stays_within_bounds_and_varies() {
        let mut unique = std::collections::HashSet::new();
        let mut has_pos_x = false;
        let mut has_neg_x = false;
        let mut has_pos_y = false;
        let mut has_neg_y = false;

        for seed in 0..128u64 {
            let (dx, dy) = pick_nudge_delta(seed);
            let max_mag = dx.abs().max(dy.abs());
            assert!((2..=5).contains(&max_mag), "unexpected delta ({dx}, {dy})");
            assert!(dx.abs() <= 5 && dy.abs() <= 5);
            assert_ne!((dx, dy), (0, 0));
            unique.insert((dx, dy));
            if dx > 0 {
                has_pos_x = true;
            }
            if dx < 0 {
                has_neg_x = true;
            }
            if dy > 0 {
                has_pos_y = true;
            }
            if dy < 0 {
                has_neg_y = true;
            }
        }

        assert!(unique.len() >= 10);
        assert!(has_pos_x && has_neg_x && has_pos_y && has_neg_y);
    }

    #[test]
    fn return_delay_stays_within_bounds() {
        for seed in 0..64u64 {
            let ms = pick_return_delay_ms(seed);
            assert!((25..=55).contains(&ms), "unexpected dwell {ms}ms");
        }
    }
}
