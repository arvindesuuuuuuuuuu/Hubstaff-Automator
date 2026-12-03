use crate::config::AppConfig;
use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScheduleAction {
    Start,
    Pause,
    Resume,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Settings {
    lunch_pause: String,
    lunch_resume: String,
    time_out: String,
    timeout_enabled: bool,
    enabled: bool,
    active_days: Vec<String>,
}

impl From<&AppConfig> for Settings {
    fn from(config: &AppConfig) -> Self {
        Self {
            lunch_pause: config.lunch_pause.clone(),
            lunch_resume: config.lunch_resume.clone(),
            time_out: config.time_out.clone(),
            timeout_enabled: config.timeout_enabled,
            enabled: config.auto_schedule_enabled,
            active_days: config.active_days.clone(),
        }
    }
}

#[derive(Default)]
pub struct Scheduler {
    previous: Option<NaiveDateTime>,
    settings: Option<Settings>,
    fired: HashSet<(NaiveDate, ScheduleAction, NaiveTime)>,
}

pub fn parse_time_12h(raw: &str) -> Option<NaiveTime> {
    let mut fields = raw.split_whitespace();
    let (time, period) = (fields.next()?, fields.next()?);
    if fields.next().is_some() {
        return None;
    }
    let (hour, minute) = time.split_once(':')?;
    let hour = hour.parse::<u32>().ok()?;
    let minute = minute.parse::<u32>().ok()?;
    if !(1..=12).contains(&hour) || minute > 59 {
        return None;
    }
    let hour = if period.eq_ignore_ascii_case("AM") {
        hour % 12
    } else if period.eq_ignore_ascii_case("PM") {
        hour % 12 + 12
    } else {
        return None;
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

pub fn validate_config(config: &AppConfig) -> Result<(), String> {
    for (label, value) in [
        ("Lunch Pause", config.lunch_pause.as_str()),
        ("Lunch Resume", config.lunch_resume.as_str()),
    ] {
        if parse_time_12h(value).is_none() {
            return Err(format!("{label} must be a valid time, such as 12:00 PM."));
        }
    }
    if config.timeout_enabled && parse_time_12h(&config.time_out).is_none() {
        return Err("Time Out must be a valid time, such as 06:00 PM.".into());
    }
    const DAYS: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    if config
        .active_days
        .iter()
        .any(|day| !DAYS.iter().any(|valid| day.eq_ignore_ascii_case(valid)))
    {
        return Err("Active days must contain full weekday names.".into());
    }
    if !(crate::cursor::MIN_CURSOR_INTERVAL_SECS..=crate::cursor::MAX_CURSOR_INTERVAL_SECS)
        .contains(&config.auto_cursor_interval_seconds)
    {
        return Err(format!(
            "Auto cursor interval must be between {} and {} seconds.",
            crate::cursor::MIN_CURSOR_INTERVAL_SECS,
            crate::cursor::MAX_CURSOR_INTERVAL_SECS
        ));
    }
    Ok(())
}

fn is_active_day(config: &AppConfig, date: NaiveDate) -> bool {
    let day = date.format("%A").to_string();
    config
        .active_days
        .iter()
        .any(|active| active.eq_ignore_ascii_case(&day))
}

impl Scheduler {
    pub fn next_action(
        &mut self,
        config: &AppConfig,
        now: NaiveDateTime,
    ) -> Result<Option<ScheduleAction>, String> {
        let settings = Settings::from(config);
        let changed = self.settings.as_ref() != Some(&settings);
        self.settings = Some(settings);
        let previous = self.previous.replace(now);
        let week_ago = now
            .date()
            .checked_sub_days(Days::new(7))
            .unwrap_or(NaiveDate::MIN);
        self.fired.retain(|(date, _, _)| *date >= week_ago);

        if !config.auto_schedule_enabled {
            return Ok(None);
        }

        validate_config(config)?;

        let pause = parse_time_12h(&config.lunch_pause).unwrap();
        let resume = parse_time_12h(&config.lunch_resume).unwrap();
        let cutoff = config
            .timeout_enabled
            .then(|| parse_time_12h(&config.time_out).unwrap());

        if changed || previous.is_none() {
            if !is_active_day(config, now.date()) {
                return Ok(None);
            }
            // Reconcile the current state instead of starting blindly after boot or a settings change.
            let action = if cutoff.is_some_and(|time| now.time() >= time) {
                ScheduleAction::Stop
            } else if (pause <= resume && now.time() >= pause && now.time() < resume)
                || (pause > resume && (now.time() >= pause || now.time() < resume))
            {
                ScheduleAction::Pause
            } else {
                ScheduleAction::Start
            };
            // Reconciliation is not a future scheduled occurrence, particularly for overnight breaks.
            return Ok(Some(action));
        }

        let previous = previous.unwrap();
        if now < previous {
            // A backwards clock change must not replay already handled occurrences.
            return Ok(None);
        }
        let mut due = Vec::new();
        // A weekly schedule's latest occurrence is always within the last seven days.
        // Include earlier active dates so an overdue Friday cutoff still fires after weekend sleep.
        let earliest = previous.date().max(week_ago);
        let mut date = now.date();
        loop {
            if is_active_day(config, date) {
                for (time, action) in [
                    (pause, ScheduleAction::Pause),
                    (resume, ScheduleAction::Resume),
                ]
                .into_iter()
                .chain(cutoff.map(|time| (time, ScheduleAction::Stop)))
                {
                    let occurrence = date.and_time(time);
                    if occurrence > previous
                        && occurrence <= now
                        && !self.fired.contains(&(date, action, time))
                    {
                        due.push((occurrence, action));
                    }
                }
            }
            if date <= earliest {
                break;
            }
            date = date.pred_opt().unwrap();
        }
        // With equal times the stop event takes precedence. After sleep only the latest state is useful.
        due.sort_by_key(|(time, action)| {
            (
                *time,
                match action {
                    ScheduleAction::Pause => 0,
                    ScheduleAction::Resume => 1,
                    _ => 2,
                },
            )
        });
        let Some(&(occurrence, mut action)) = due.last() else {
            return Ok(None);
        };
        let effective_time =
            if let Some(cutoff) = cutoff.filter(|cutoff| occurrence.time() >= *cutoff) {
                action = ScheduleAction::Stop;
                cutoff
            } else {
                occurrence.time()
            };
        let key = (occurrence.date(), action, effective_time);
        let already_fired = self.fired.contains(&key);
        for (occurrence, action) in due {
            self.fired
                .insert((occurrence.date(), action, occurrence.time()));
        }
        if already_fired || (action == ScheduleAction::Resume && !is_active_day(config, now.date()))
        {
            return Ok(None);
        }
        self.fired.insert(key);
        Ok(Some(action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    fn at(day: u32, time: &str) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, day)
            .unwrap()
            .and_time(NaiveTime::parse_from_str(time, "%H:%M:%S").unwrap())
    }

    #[test]
    fn delayed_poll_still_pauses_once() {
        let config = AppConfig::default();
        let mut scheduler = Scheduler::default();
        assert_eq!(
            scheduler.next_action(&config, at(23, "11:59:59")).unwrap(),
            Some(ScheduleAction::Start)
        );
        assert_eq!(
            scheduler.next_action(&config, at(23, "12:00:02")).unwrap(),
            Some(ScheduleAction::Pause)
        );
        assert_eq!(
            scheduler.next_action(&config, at(23, "12:00:03")).unwrap(),
            None
        );
    }

    #[test]
    fn startup_respects_lunch_and_cutoff() {
        let config = AppConfig::default();
        assert_eq!(
            Scheduler::default()
                .next_action(&config, at(23, "12:30:00"))
                .unwrap(),
            Some(ScheduleAction::Pause)
        );
        assert_eq!(
            Scheduler::default()
                .next_action(&config, at(23, "20:00:00"))
                .unwrap(),
            Some(ScheduleAction::Stop)
        );
    }

    #[test]
    fn weekends_and_disabled_automation_do_nothing() {
        let mut config = AppConfig::default();
        assert_eq!(
            Scheduler::default()
                .next_action(&config, at(28, "09:00:00"))
                .unwrap(),
            None
        );
        config.active_days.clear();
        assert_eq!(
            Scheduler::default()
                .next_action(&config, at(23, "09:00:00"))
                .unwrap(),
            None
        );
        config = AppConfig::default();
        config.auto_schedule_enabled = false;
        assert_eq!(
            Scheduler::default()
                .next_action(&config, at(23, "09:00:00"))
                .unwrap(),
            None
        );
    }

    #[test]
    fn next_days_timeout_is_independent() {
        let config = AppConfig::default();
        let mut scheduler = Scheduler::default();
        scheduler.next_action(&config, at(23, "17:59:57")).unwrap();
        assert_eq!(
            scheduler.next_action(&config, at(23, "18:00:01")).unwrap(),
            Some(ScheduleAction::Stop)
        );
        // Sleep through the following day's lunch, then observe both sides of its cutoff.
        scheduler.next_action(&config, at(24, "17:59:57")).unwrap();
        assert_eq!(
            scheduler.next_action(&config, at(24, "18:00:01")).unwrap(),
            Some(ScheduleAction::Stop)
        );
    }

    #[test]
    fn resume_after_sleep_uses_latest_due_state() {
        let config = AppConfig::default();
        let mut scheduler = Scheduler::default();
        scheduler.next_action(&config, at(23, "11:59:00")).unwrap();
        assert_eq!(
            scheduler.next_action(&config, at(23, "13:30:00")).unwrap(),
            Some(ScheduleAction::Resume)
        );
        assert_eq!(
            scheduler.next_action(&config, at(23, "19:00:00")).unwrap(),
            Some(ScheduleAction::Stop)
        );
    }

    #[test]
    fn lunch_resume_never_restarts_after_early_timeout() {
        let config = AppConfig {
            time_out: "11:00 AM".into(),
            ..Default::default()
        };
        let mut scheduler = Scheduler::default();
        scheduler.next_action(&config, at(23, "10:59:00")).unwrap();
        assert_eq!(
            scheduler.next_action(&config, at(23, "11:00:01")).unwrap(),
            Some(ScheduleAction::Stop)
        );
        assert_eq!(
            scheduler.next_action(&config, at(23, "13:00:01")).unwrap(),
            None
        );
    }

    #[test]
    fn catch_up_preserves_early_cutoff_when_lunch_events_are_also_due() {
        let config = AppConfig {
            time_out: "11:00 AM".into(),
            ..Default::default()
        };
        let mut scheduler = Scheduler::default();
        scheduler.next_action(&config, at(23, "10:59:00")).unwrap();
        assert_eq!(
            scheduler.next_action(&config, at(23, "13:30:00")).unwrap(),
            Some(ScheduleAction::Stop)
        );
        assert_eq!(
            scheduler.next_action(&config, at(23, "13:30:01")).unwrap(),
            None
        );
    }

    #[test]
    fn catch_up_stops_after_sleep_crosses_into_an_inactive_day() {
        let config = AppConfig::default();
        let mut scheduler = Scheduler::default();
        scheduler.next_action(&config, at(27, "17:59:00")).unwrap();
        assert_eq!(
            scheduler.next_action(&config, at(28, "09:00:00")).unwrap(),
            Some(ScheduleAction::Stop)
        );
        assert_eq!(
            scheduler.next_action(&config, at(28, "10:00:00")).unwrap(),
            None
        );
    }

    #[test]
    fn catch_up_does_not_resume_tracking_on_an_inactive_day() {
        let config = AppConfig {
            timeout_enabled: false,
            ..Default::default()
        };
        let mut scheduler = Scheduler::default();
        scheduler.next_action(&config, at(27, "11:59:00")).unwrap();
        assert_eq!(
            scheduler.next_action(&config, at(28, "09:00:00")).unwrap(),
            None
        );
    }

    #[test]
    fn overnight_reconciliation_does_not_consume_tonights_pause() {
        let config = AppConfig {
            lunch_pause: "11:00 PM".into(),
            lunch_resume: "01:00 AM".into(),
            timeout_enabled: false,
            ..Default::default()
        };
        let mut scheduler = Scheduler::default();
        assert_eq!(
            scheduler.next_action(&config, at(24, "00:30:00")).unwrap(),
            Some(ScheduleAction::Pause)
        );
        assert_eq!(
            scheduler.next_action(&config, at(24, "01:00:01")).unwrap(),
            Some(ScheduleAction::Resume)
        );
        assert_eq!(
            scheduler.next_action(&config, at(24, "23:00:01")).unwrap(),
            Some(ScheduleAction::Pause)
        );
    }

    #[test]
    fn timeout_toggle_and_schedule_changes_take_effect() {
        let mut config = AppConfig::default();
        let mut scheduler = Scheduler::default();
        assert_eq!(
            scheduler.next_action(&config, at(23, "19:00:00")).unwrap(),
            Some(ScheduleAction::Stop)
        );
        config.timeout_enabled = false;
        assert_eq!(
            scheduler.next_action(&config, at(23, "19:00:01")).unwrap(),
            Some(ScheduleAction::Start)
        );
    }

    #[test]
    fn validates_12_hour_times_and_enabled_timeout() {
        assert_eq!(parse_time_12h("12:00 AM").unwrap().hour(), 0);
        assert_eq!(parse_time_12h("12:00 PM").unwrap().hour(), 12);
        for invalid in [
            "25:99 PM",
            "13:00 PM",
            "00:00 AM",
            "06:99 PM",
            "",
            "12:00",
            "12:00 PM extra",
        ] {
            assert!(parse_time_12h(invalid).is_none(), "{invalid}");
        }
        let mut config = AppConfig {
            time_out: "invalid".into(),
            ..Default::default()
        };
        assert!(validate_config(&config).is_err());
        config.timeout_enabled = false;
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn disabled_automation_with_invalid_time_does_not_error_and_reconciles_when_fixed() {
        let mut config = AppConfig {
            lunch_pause: "not-a-time".into(),
            auto_schedule_enabled: false,
            ..Default::default()
        };
        let mut scheduler = Scheduler::default();
        assert_eq!(
            scheduler.next_action(&config, at(23, "10:00:00")).unwrap(),
            None
        );

        config.lunch_pause = "12:00 PM".into();
        config.auto_schedule_enabled = true;
        assert_eq!(
            scheduler.next_action(&config, at(23, "10:00:01")).unwrap(),
            Some(ScheduleAction::Start)
        );
    }

    #[test]
    fn validates_auto_cursor_interval_bounds() {
        let mut config = AppConfig::default();
        config.auto_cursor_interval_seconds = 0;
        assert!(validate_config(&config).is_err());

        config.auto_cursor_interval_seconds = 61;
        assert!(validate_config(&config).is_err());

        config.auto_cursor_interval_seconds = 5;
        assert!(validate_config(&config).is_ok());

        config.auto_cursor_interval_seconds = 60;
        assert!(validate_config(&config).is_ok());
    }
}
