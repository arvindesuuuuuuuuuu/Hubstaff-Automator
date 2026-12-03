use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MIN_CURSOR_INTERVAL_SECS: u64 = 5;
pub const MAX_CURSOR_INTERVAL_SECS: u64 = 60;
pub const DEFAULT_CURSOR_INTERVAL_SECS: u64 = 30;

static NUDGE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

pub fn next_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let seq = NUDGE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id() as u64;
    splitmix64(nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ pid)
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

/// Picks the next idle wait duration in seconds using ~0.6x..1.5x jitter
/// around `base_secs`, plus an ~18% chance of a longer natural reading pause (55..=150s).
pub fn pick_next_wait_secs(base_secs: u64, allow_long_pause: bool, seed: u64) -> u64 {
    let base = clamp_interval(base_secs);
    let r1 = splitmix64(seed);
    let r2 = splitmix64(r1);
    if allow_long_pause && (r1 % 100) < 18 {
        let min_pause = base.saturating_mul(2).clamp(55, 110);
        let max_pause = 150u64;
        let span = max_pause - min_pause + 1;
        return min_pause + (r2 % span);
    }

    let min_wait = ((base as f64 * 0.6).round() as u64).max(MIN_CURSOR_INTERVAL_SECS);
    let max_wait = ((base as f64 * 1.5).round() as u64).max(min_wait + 1);
    let span = max_wait - min_wait + 1;
    min_wait + (r2 % span)
}

/// Returns true ~30% of the time to mix a harmless non-printing key tap.
pub fn should_mix_key_tap(seed: u64) -> bool {
    (splitmix64(seed ^ 0x517C_C1B7_2722_0A95) % 100) < 30
}

/// Chooses a natural cursor excursion `(dx, dy)` spanning 8..=24px on the primary axis.
pub fn pick_curved_target(seed: u64) -> (i32, i32) {
    let r1 = splitmix64(seed);
    let r2 = splitmix64(r1);
    let r3 = splitmix64(r2);
    let mag = 8 + (r1 % 17) as i32; // 8..=24px
    let minor = ((r2 % 21) as i32) - 10; // -10..=10px
    let sx = if ((r3 >> 4) & 1) == 0 { 1 } else { -1 };
    let sy = if ((r3 >> 9) & 1) == 0 { 1 } else { -1 };
    if ((r3 >> 14) & 1) == 0 {
        (sx * mag, if minor == 0 { sy * 3 } else { minor })
    } else {
        (if minor == 0 { sx * 3 } else { minor }, sy * mag)
    }
}

/// Builds 8..=14 smoothstep-eased quadratic Bézier micro-steps whose sum equals `(dx, dy)`.
pub fn build_curved_steps(dx: i32, dy: i32, seed: u64) -> Vec<(i32, i32, u64)> {
    let r1 = splitmix64(seed);
    let r2 = splitmix64(r1);
    let steps = (8 + (r1 % 7)) as usize; // 8..=14

    // Subtle perpendicular bulge (-6..=6px, avoiding flat 0 when possible).
    let raw_bulge = ((r2 % 13) as i32) - 6;
    let bulge = if raw_bulge == 0 { 3 } else { raw_bulge } as f64;
    let dist = ((dx * dx + dy * dy) as f64).sqrt().max(1.0);
    let nx = -(dy as f64) / dist;
    let ny = (dx as f64) / dist;

    let cx = (dx as f64) * 0.5 + nx * bulge;
    let cy = (dy as f64) * 0.5 + ny * bulge;

    let mut out = Vec::with_capacity(steps);
    let mut prev_x = 0i32;
    let mut prev_y = 0i32;

    for i in 1..=steps {
        let u = (i as f64) / (steps as f64);
        // Smoothstep easing for natural acceleration/deceleration.
        let t = u * u * (3.0 - 2.0 * u);
        let one_minus_t = 1.0 - t;

        let target_x = if i == steps {
            dx
        } else {
            (2.0 * one_minus_t * t * cx + t * t * (dx as f64)).round() as i32
        };
        let target_y = if i == steps {
            dy
        } else {
            (2.0 * one_minus_t * t * cy + t * t * (dy as f64)).round() as i32
        };

        let step_dx = target_x - prev_x;
        let step_dy = target_y - prev_y;
        prev_x = target_x;
        prev_y = target_y;

        let step_rand = splitmix64(r2 ^ ((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)));
        let delay_ms = 14 + (step_rand % 19); // 14..=32ms
        out.push((step_dx, step_dy, delay_ms));
    }

    out
}

/// Chooses a natural dwell pause (in ms) before curving back to the starting point.
pub fn pick_return_pause_ms(seed: u64) -> u64 {
    40 + (splitmix64(seed ^ 0xA5A5_5A5A_1234_5678) % 71) // 40..=110ms
}

/// Chooses a natural key-hold duration in milliseconds for an `F15` tap.
pub fn pick_key_hold_ms(seed: u64) -> u64 {
    35 + (splitmix64(seed ^ 0xC6A4_A793_5BD1_E995) % 36) // 35..=70ms
}

/// Returns the system-wide user idle time in seconds via Win32 `GetLastInputInfo`.
#[cfg(windows)]
pub fn system_idle_seconds() -> Option<f64> {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut lii = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        if GetLastInputInfo(&mut lii) == 0 {
            return None;
        }
        let now_tick = GetTickCount();
        Some(now_tick.wrapping_sub(lii.dwTime) as f64 / 1000.0)
    }
}

#[cfg(not(windows))]
pub fn system_idle_seconds() -> Option<f64> {
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorTick {
    pub should_move: bool,
    pub seconds_until_next: Option<u64>,
}

/// Tracks idle-gated, jittered timing for the periodic auto-cursor loop.
#[derive(Default)]
pub struct CursorLoopState {
    enabled: bool,
    base_interval_secs: u64,
    target_wait_secs: u64,
    last_anchor: Option<Instant>,
    last_move_at: Option<Instant>,
}

impl CursorLoopState {
    /// Advances the loop state for `now`, honoring system idle time and randomized waits.
    pub fn tick_with_idle(
        &mut self,
        enabled: bool,
        base_interval_secs: u64,
        system_idle_secs: Option<f64>,
        now: Instant,
        seed: u64,
    ) -> CursorTick {
        if !enabled {
            self.enabled = false;
            self.base_interval_secs = 0;
            self.target_wait_secs = 0;
            self.last_anchor = None;
            self.last_move_at = None;
            return CursorTick {
                should_move: false,
                seconds_until_next: None,
            };
        }

        let base = clamp_interval(base_interval_secs);
        if !self.enabled || self.last_anchor.is_none() || self.base_interval_secs != base {
            self.enabled = true;
            self.base_interval_secs = base;
            self.target_wait_secs = pick_next_wait_secs(base, false, seed);
            self.last_anchor = Some(now);
            return CursorTick {
                should_move: false,
                seconds_until_next: Some(self.target_wait_secs),
            };
        }

        let anchor = self.last_anchor.unwrap();
        let elapsed_secs = now.saturating_duration_since(anchor).as_secs_f64();

        // If the user interacted recently (outside our own recent nudge window), reset countdown.
        if let Some(idle) = system_idle_secs {
            if idle < 1.5 && elapsed_secs >= 2.0 {
                self.target_wait_secs = pick_next_wait_secs(base, false, seed);
                self.last_anchor = Some(now);
                return CursorTick {
                    should_move: false,
                    seconds_until_next: Some(self.target_wait_secs),
                };
            }
        }

        let effective_idle = match system_idle_secs {
            Some(idle) => idle.min(elapsed_secs),
            None => elapsed_secs,
        };

        let target = self.target_wait_secs as f64;
        if effective_idle >= target {
            self.last_anchor = Some(now);
            self.last_move_at = Some(now);
            self.target_wait_secs = pick_next_wait_secs(base, true, seed);
            return CursorTick {
                should_move: true,
                seconds_until_next: Some(self.target_wait_secs),
            };
        }

        let remaining_secs = (target - effective_idle).ceil().max(1.0) as u64;
        CursorTick {
            should_move: false,
            seconds_until_next: Some(remaining_secs),
        }
    }

    /// Convenience wrapper using only monotonic elapsed time.
    pub fn tick(&mut self, enabled: bool, interval_secs: u64, now: Instant) -> CursorTick {
        self.tick_with_idle(enabled, interval_secs, None, now, next_seed())
    }
}

/// Performs a smooth, multi-step curved cursor movement (and optional harmless F15 tap)
/// without drifting the pointer or interrupting active mouse clicks/drags.
#[cfg(windows)]
pub fn nudge_cursor_human(mix_key_tap: bool) -> Result<bool, String> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
        MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput, VK_F15, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    let any_mouse_button_down = || unsafe {
        GetAsyncKeyState(VK_LBUTTON as i32) < 0
            || GetAsyncKeyState(VK_RBUTTON as i32) < 0
            || GetAsyncKeyState(VK_MBUTTON as i32) < 0
    };

    if any_mouse_button_down() {
        return Ok(false);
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
    let (dx, dy) = pick_curved_target(seed);
    let out_steps = build_curved_steps(dx, dy, seed);
    let return_steps = build_curved_steps(-dx, -dy, splitmix64(seed ^ 1));
    let pause = Duration::from_millis(pick_return_pause_ms(seed));

    let mut original = POINT { x: 0, y: 0 };
    let has_pos = unsafe { GetCursorPos(&mut original) != 0 };

    let mut moved_via_send_input = false;
    for (idx, (step_dx, step_dy, delay_ms)) in out_steps.iter().copied().enumerate() {
        if any_mouse_button_down() {
            return Ok(false);
        }
        if step_dx != 0 || step_dy != 0 {
            let input = make_move(step_dx, step_dy);
            let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
            if sent == 0 {
                if idx == 0 {
                    // Fallback when SendInput is blocked by UIPI (e.g., elevated window focused).
                    if has_pos {
                        let mut cur_x = original.x;
                        let mut cur_y = original.y;
                        for (fb_dx, fb_dy, fb_delay) in &out_steps {
                            if any_mouse_button_down() {
                                return Ok(false);
                            }
                            cur_x += fb_dx;
                            cur_y += fb_dy;
                            unsafe {
                                SetCursorPos(cur_x, cur_y);
                            }
                            std::thread::sleep(Duration::from_millis(*fb_delay));
                        }
                        std::thread::sleep(pause);
                        for (fb_dx, fb_dy, fb_delay) in &return_steps {
                            if any_mouse_button_down() {
                                return Ok(false);
                            }
                            cur_x += fb_dx;
                            cur_y += fb_dy;
                            unsafe {
                                SetCursorPos(cur_x, cur_y);
                            }
                            std::thread::sleep(Duration::from_millis(*fb_delay));
                        }
                        unsafe {
                            SetCursorPos(original.x, original.y);
                        }
                        return Ok(true);
                    }
                    return Err("Could not nudge cursor position.".to_string());
                }
                break;
            }
            moved_via_send_input = true;
        }
        std::thread::sleep(Duration::from_millis(delay_ms));
    }

    if !moved_via_send_input {
        return Err("Could not nudge cursor position.".to_string());
    }

    std::thread::sleep(pause);

    for (step_dx, step_dy, delay_ms) in return_steps {
        if any_mouse_button_down() {
            return Ok(true);
        }
        if step_dx != 0 || step_dy != 0 {
            let input = make_move(step_dx, step_dy);
            let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
            if sent == 0 && has_pos {
                unsafe {
                    SetCursorPos(original.x, original.y);
                }
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(delay_ms));
    }

    if mix_key_tap && should_mix_key_tap(seed) && !any_mouse_button_down() {
        let key_down = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_F15,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let key_up = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_F15,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        if unsafe { SendInput(1, &key_down, std::mem::size_of::<INPUT>() as i32) } > 0 {
            std::thread::sleep(Duration::from_millis(pick_key_hold_ms(seed)));
            unsafe {
                SendInput(1, &key_up, std::mem::size_of::<INPUT>() as i32);
            }
        }
    }

    Ok(true)
}

#[cfg(not(windows))]
pub fn nudge_cursor_human(_mix_key_tap: bool) -> Result<bool, String> {
    Ok(false)
}

/// Compatibility helper for callers that do not pass `mix_key_tap`.
pub fn nudge_cursor() -> Result<bool, String> {
    nudge_cursor_human(false)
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
    fn wait_secs_jitter_and_occasional_long_pause() {
        let mut normal_values = std::collections::HashSet::new();
        let mut saw_long_pause = false;
        for seed in 0..200u64 {
            let wait_no_long = pick_next_wait_secs(30, false, seed);
            assert!(
                (18..=45).contains(&wait_no_long),
                "unexpected normal wait {wait_no_long}"
            );
            normal_values.insert(wait_no_long);

            let wait_with_long = pick_next_wait_secs(30, true, seed);
            assert!(
                (18..=150).contains(&wait_with_long),
                "unexpected wait {wait_with_long}"
            );
            if wait_with_long >= 55 {
                saw_long_pause = true;
            }
        }
        assert!(normal_values.len() >= 10);
        assert!(saw_long_pause);
    }

    #[test]
    fn curved_steps_sum_to_target_with_human_timing() {
        let mut unique_targets = std::collections::HashSet::new();
        for seed in 0..100u64 {
            let (dx, dy) = pick_curved_target(seed);
            assert!((8..=24).contains(&dx.abs().max(dy.abs())));
            unique_targets.insert((dx, dy));

            let steps = build_curved_steps(dx, dy, seed);
            assert!((8..=14).contains(&steps.len()));
            let sum_x: i32 = steps.iter().map(|(sx, _, _)| *sx).sum();
            let sum_y: i32 = steps.iter().map(|(_, sy, _)| *sy).sum();
            assert_eq!((sum_x, sum_y), (dx, dy));
            for (_, _, delay_ms) in steps {
                assert!((14..=32).contains(&delay_ms));
            }
        }
        assert!(unique_targets.len() >= 25);
    }

    #[test]
    fn should_mix_key_tap_has_mixed_outcomes() {
        let hits = (0..200u64).filter(|&s| should_mix_key_tap(s)).count();
        assert!(hits > 20 && hits < 100, "unexpected hit rate: {hits}/200");
    }

    #[test]
    fn loop_state_respects_idle_gate_and_resets_on_user_activity() {
        let mut state = CursorLoopState::default();
        let t0 = Instant::now();

        assert_eq!(
            state.tick_with_idle(false, 30, Some(0.0), t0, 1),
            CursorTick {
                should_move: false,
                seconds_until_next: None,
            }
        );

        let first = state.tick_with_idle(true, 20, Some(0.0), t0, 7);
        assert!(!first.should_move);
        let initial_target = first.seconds_until_next.unwrap();
        assert!((12..=30).contains(&initial_target));

        // User was active at +10s (system_idle = 0.2s), so timer resets cleanly without firing.
        let reset = state.tick_with_idle(true, 20, Some(0.2), t0 + Duration::from_secs(10), 9);
        assert!(!reset.should_move);
        let next_target = reset.seconds_until_next.unwrap();

        // Still below target while idle -> should not move.
        let waiting = state.tick_with_idle(
            true,
            20,
            Some((next_target - 2) as f64),
            t0 + Duration::from_secs(10 + next_target - 2),
            11,
        );
        assert!(!waiting.should_move);
        assert_eq!(waiting.seconds_until_next, Some(2));

        // Reaches target idle -> fires and schedules next jittered wait.
        let fired = state.tick_with_idle(
            true,
            20,
            Some(next_target as f64),
            t0 + Duration::from_secs(10 + next_target),
            13,
        );
        assert!(fired.should_move);
        assert!(fired.seconds_until_next.is_some());
    }
}
