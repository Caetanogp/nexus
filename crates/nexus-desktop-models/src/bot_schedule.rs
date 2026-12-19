//! A bot schedule as its editor sets it: Hourly, On days, Monthly or a cron line, at a time, in a time zone. Every
//! mode saves one cron line ([`super::bot_cron`]), so the Gateway reads them all the same way. A schedule that runs
//! more often than the bot's hourly limit is refused here: it would pause the bot within the hour.

use chrono::NaiveDateTime;
use nexus_client::bot_triggers::TriggerSchedule;

use crate::bot_cron::{Cron, CronPart, stamp};
use crate::bots_triggers::parse_time;

/// Gateway's default for a bot's `runsPerHour`.
pub const RUNS_PER_HOUR: usize = 20;

/// How the editor sets a schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    Hourly,
    #[default]
    OnDays,
    Monthly,
    Cron,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Hourly, Mode::OnDays, Mode::Monthly, Mode::Cron];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Hourly => "Hourly",
            Mode::OnDays => "On days",
            Mode::Monthly => "Monthly",
            Mode::Cron => "Cron",
        }
    }
}

/// Hourly's choices: minutes between runs, each a divisor of a day so the runs fall at the same times every day.
pub const EVERY: [(u32, &str); 8] = [
    (15, "15 minutes"),
    (30, "30 minutes"),
    (60, "hour"),
    (120, "2 hours"),
    (180, "3 hours"),
    (240, "4 hours"),
    (360, "6 hours"),
    (720, "12 hours"),
];

/// What the editor holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleDraft {
    pub mode: Mode,
    /// Hourly: minutes between runs, one of [`EVERY`].
    pub every: u32,
    /// On days: Sunday first.
    pub days: [bool; 7],
    /// Monthly: 1 to 31.
    pub day_of_month: u32,
    /// `HH:MM`, for On days and Monthly.
    pub at: String,
    /// Cron mode's line, as typed.
    pub cron: String,
    /// An IANA name.
    pub timezone: String,
}

/// Why a schedule can't be saved yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    NoDay,
    BadTime,
    Cron { part: Option<CronPart>, line: String },
    TooOften { per_hour: usize, cap: usize },
}

impl ScheduleError {
    pub fn line(&self) -> String {
        match self {
            ScheduleError::NoDay => "Pick at least one day.".into(),
            ScheduleError::BadTime => "Write the time as 09:00.".into(),
            ScheduleError::Cron { line, .. } => line.clone(),
            ScheduleError::TooOften { per_hour, cap } => {
                format!("That runs {per_hour} times an hour. This bot can run {cap}.")
            }
        }
    }

    /// The cron part to mark, in Cron mode.
    pub fn part(&self) -> Option<CronPart> {
        match self {
            ScheduleError::Cron { part, .. } => *part,
            ScheduleError::TooOften { .. } => Some(CronPart::Minute),
            _ => None,
        }
    }
}

impl ScheduleDraft {
    /// A new schedule: weekdays at 09:00 in `timezone`.
    pub fn new(timezone: &str) -> Self {
        Self {
            mode: Mode::OnDays,
            every: 60,
            days: [false, true, true, true, true, true, false],
            day_of_month: 1,
            at: "09:00".into(),
            cron: "0 9 * * 1-5".into(),
            timezone: timezone.into(),
        }
    }

    /// The editor for a saved schedule: the friendly mode that writes the same line, else Cron with the line. An
    /// `everySeconds` schedule (an older bot's "Every hour") opens as Hourly and saves as a cron line.
    pub fn from_schedule(schedule: &TriggerSchedule) -> Self {
        let mut draft = Self::new(&schedule.timezone);
        let Some(line) = schedule.cron.as_deref() else {
            let minutes = schedule.every_seconds.unwrap_or(3600) / 60;
            draft.mode = Mode::Hourly;
            draft.every = EVERY
                .iter()
                .map(|(every, _)| *every)
                .find(|every| u64::from(*every) >= minutes)
                .unwrap_or(720);
            draft.cron = draft.line().unwrap_or_default();
            return draft;
        };
        draft.cron = line.into();
        draft.mode = Mode::Cron;
        for mode in [Mode::OnDays, Mode::Monthly, Mode::Hourly] {
            if let Some(friendly) = draft.as_mode(mode, line)
                && friendly.line().as_deref() == Ok(line)
            {
                return friendly;
            }
        }
        draft
    }

    /// `self` set in `mode` to match `line`, when the line has that mode's shape.
    fn as_mode(&self, mode: Mode, line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split(' ').collect();
        let [minute, hour, day, month, weekday] = fields.as_slice() else {
            return None;
        };
        let mut draft = Self { mode, ..self.clone() };
        let clock = |hour: &str, minute: &str| {
            Some(format!(
                "{:02}:{:02}",
                hour.parse::<u32>().ok()?,
                minute.parse::<u32>().ok()?
            ))
        };
        match mode {
            Mode::OnDays if *day == "*" && *month == "*" => {
                draft.at = clock(hour, minute)?;
                draft.days = [false; 7];
                let cron = Cron::parse(&format!("0 0 * * {weekday}")).ok()?;
                for (at, on) in draft.days.iter_mut().enumerate() {
                    *on = cron
                        .next_runs(sunday(at), 1)
                        .first()
                        .is_some_and(|run| *run == sunday(at) + chrono::Duration::minutes(1));
                }
            }
            Mode::Monthly if *weekday == "*" && *month == "*" => {
                draft.at = clock(hour, minute)?;
                draft.day_of_month = day.parse().ok()?;
            }
            Mode::Hourly => {
                draft.every = EVERY.iter().map(|(every, _)| *every).find(|every| {
                    Self {
                        every: *every,
                        mode: Mode::Hourly,
                        ..self.clone()
                    }
                    .line()
                    .as_deref()
                        == Ok(line)
                })?;
            }
            _ => return None,
        }
        Some(draft)
    }

    /// The cron line the editor's mode writes.
    pub fn line(&self) -> Result<String, ScheduleError> {
        let time = || parse_time(&self.at).ok_or(ScheduleError::BadTime);
        Ok(match self.mode {
            Mode::Hourly => match self.every {
                every if every < 60 => format!("*/{every} * * * *"),
                60 => "0 * * * *".into(),
                every => format!("0 */{} * * *", every / 60),
            },
            Mode::OnDays => {
                let (hour, minute) = time()?;
                let picked: Vec<String> = (0..7).filter(|at| self.days[*at]).map(|at| at.to_string()).collect();
                let days = match picked.len() {
                    0 => return Err(ScheduleError::NoDay),
                    7 => "*".into(),
                    _ if picked == ["1", "2", "3", "4", "5"] => "1-5".into(),
                    _ => picked.join(","),
                };
                format!("{minute} {hour} * * {days}")
            }
            Mode::Monthly => {
                let (hour, minute) = time()?;
                format!("{minute} {hour} {} * *", self.day_of_month.clamp(1, 31))
            }
            Mode::Cron => self.cron.clone(),
        })
    }

    /// The schedule to save, read and checked against `cap` runs an hour.
    pub fn check(&self, cap: usize) -> Result<Cron, ScheduleError> {
        let cron = Cron::parse(&self.line()?).map_err(|error| ScheduleError::Cron {
            part: error.part,
            line: error.line,
        })?;
        if cron.runs_per_hour() > cap {
            return Err(ScheduleError::TooOften {
                per_hour: cron.runs_per_hour(),
                cap,
            });
        }
        Ok(cron)
    }

    /// The schedule Gateway stores.
    pub fn schedule(&self, cap: usize) -> Result<TriggerSchedule, ScheduleError> {
        Ok(TriggerSchedule {
            every_seconds: None,
            cron: Some(self.check(cap)?.line().into()),
            timezone: self.timezone.clone(),
        })
    }

    /// Switch modes. Cron starts from the line the friendly mode wrote, so a person sees what they had.
    pub fn switch(&mut self, mode: Mode) {
        if mode == Mode::Cron
            && self.mode != Mode::Cron
            && let Ok(line) = self.line()
        {
            self.cron = line;
        }
        self.mode = mode;
    }
}

/// A Sunday at midnight, `at` days on: the week the day chips are read against.
fn sunday(at: usize) -> NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 1, 4)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|start| start + chrono::Duration::days(at as i64) - chrono::Duration::minutes(1))
        .unwrap_or_default()
}

/// What the editor shows over its fields: the plain words and the next three runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub title: String,
    /// "Next: Wed, Dec 16, 09:00 · Thu, Dec 17, 09:00 · Fri, Dec 18, 09:00", or empty when no clock in the schedule's
    /// zone is known here.
    pub next: String,
}

/// Read a checked schedule. `now`: the wall clock in the schedule's time zone, when this computer knows it.
pub fn reading(cron: &Cron, now: Option<NaiveDateTime>) -> Reading {
    let next = now
        .map(|now| {
            let runs: Vec<String> = cron.next_runs(now, 3).into_iter().map(|run| stamp(run, now)).collect();
            if runs.is_empty() {
                String::new()
            } else {
                format!("Next: {}", runs.join(" · "))
            }
        })
        .unwrap_or_default();
    Reading {
        title: cron.words(),
        next,
    }
}

#[cfg(test)]
#[path = "bot_schedule_tests.rs"]
mod tests;
