//! A bot schedule's cron line, read by Gateway's own rules: five numeric fields (minute, hour, day, month, weekday),
//! each `*`, a number, a range, a step (`*/n`, `a-b/n`, `a/n`) or a comma list of those. Weekday 0 and 7 are both
//! Sunday. When both day fields are restricted, a day matches either. A line that never matches is refused.
//!
//! Gateway reads numbers only, so [`Cron::parse`] first turns month and weekday names (`MON-FRI`, `JAN`) and the
//! `@daily` shorthands into numbers: the line it keeps is the one to send. It also says the line in plain words and
//! lists its next runs on a wall clock, for the schedule editor.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};

/// One of the five fields, for an error that names the part to fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CronPart {
    Minute,
    Hour,
    Day,
    Month,
    Weekday,
}

impl CronPart {
    pub const ALL: [CronPart; 5] = [
        CronPart::Minute,
        CronPart::Hour,
        CronPart::Day,
        CronPart::Month,
        CronPart::Weekday,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CronPart::Minute => "minute",
            CronPart::Hour => "hour",
            CronPart::Day => "day",
            CronPart::Month => "month",
            CronPart::Weekday => "weekday",
        }
    }

    fn range(self) -> (u32, u32) {
        match self {
            CronPart::Minute => (0, 59),
            CronPart::Hour => (0, 23),
            CronPart::Day => (1, 31),
            CronPart::Month => (1, 12),
            CronPart::Weekday => (0, 7),
        }
    }
}

/// Why a line can't be saved, and the part to fix when one is to blame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronError {
    pub part: Option<CronPart>,
    pub line: String,
}

/// A line that reads: its numeric form and the values each field allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    line: String,
    fields: [String; 5],
    sets: [Vec<u32>; 5],
}

pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
pub const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const DAYS_LONG: [&str; 7] = [
    "Sundays",
    "Mondays",
    "Tuesdays",
    "Wednesdays",
    "Thursdays",
    "Fridays",
    "Saturdays",
];
const MONTH_DAYS: [u32; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// Names and shorthands to numbers; anything else stays as written.
fn numeric(line: &str) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    let short = match words.as_slice() {
        [one] => match one.to_ascii_lowercase().as_str() {
            "@hourly" => Some("0 * * * *"),
            "@daily" | "@midnight" => Some("0 0 * * *"),
            "@weekly" => Some("0 0 * * 0"),
            "@monthly" => Some("0 0 1 * *"),
            "@yearly" | "@annually" => Some("0 0 1 1 *"),
            _ => None,
        },
        _ => None,
    };
    if let Some(short) = short {
        return short.into();
    }
    let rename = |field: &str, names: &[&str], base: usize| {
        let mut out = field.to_string();
        for (at, name) in names.iter().enumerate() {
            for case in [name.to_ascii_uppercase(), name.to_ascii_lowercase(), name.to_string()] {
                out = out.replace(&case, &(at + base).to_string());
            }
        }
        out
    };
    let mut fields: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    if fields.len() == 5 {
        fields[3] = rename(&fields[3], &MONTHS, 1);
        fields[4] = rename(&fields[4], &DAYS, 0);
    }
    fields.join(" ")
}

fn field(part: CronPart, text: &str) -> Result<Vec<u32>, CronError> {
    let (low, high) = part.range();
    let name = part.label();
    let wrong = |line: String| CronError { part: Some(part), line };
    let mut values = Vec::new();
    for item in text.split(',') {
        let (base, step) = match item.split_once('/') {
            Some((base, step)) => (base, Some(step)),
            None => (item, None),
        };
        let step = match step {
            Some(step) => match step.parse::<u32>() {
                Ok(0) => return Err(wrong(format!("The {name} can't step by 0."))),
                Ok(step) => step,
                Err(_) => return Err(wrong(bad(name, item))),
            },
            None => 1,
        };
        let (from, to) = if base == "*" {
            (low, high)
        } else if let Some((from, to)) = base.split_once('-') {
            (
                number(from).ok_or_else(|| wrong(bad(name, item)))?,
                number(to).ok_or_else(|| wrong(bad(name, item)))?,
            )
        } else {
            let at = number(base).ok_or_else(|| wrong(bad(name, item)))?;
            (at, if base != item { high } else { at })
        };
        for value in [from, to] {
            if value < low || value > high {
                return Err(wrong(format!("The {name} can't be {value}. Use {low} to {high}.")));
            }
        }
        if from > to {
            return Err(wrong(format!(
                "The {name} {from}-{to} runs backwards. Put the smaller number first."
            )));
        }
        values.extend((from..=to).step_by(step as usize).map(|value| match part {
            CronPart::Weekday => value % 7,
            _ => value,
        }));
    }
    values.sort_unstable();
    values.dedup();
    Ok(values)
}

fn number(text: &str) -> Option<u32> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn bad(name: &str, item: &str) -> String {
    format!("The {name} can't be “{item}”. Use numbers, *, commas, dashes or slashes.")
}

impl Cron {
    /// Read a line as Gateway would, after names and shorthands become numbers.
    pub fn parse(text: &str) -> Result<Cron, CronError> {
        let line = numeric(text.trim());
        let parts: Vec<&str> = line.split(' ').filter(|part| !part.is_empty()).collect();
        if parts.is_empty() {
            return Err(CronError {
                part: None,
                line: "Write a cron line, such as 0 9 * * 1-5.".into(),
            });
        }
        if parts.len() != 5 {
            return Err(CronError {
                part: None,
                line: format!(
                    "A cron line has 5 parts: minute, hour, day, month, weekday. This one has {}.",
                    parts.len()
                ),
            });
        }
        let mut sets: [Vec<u32>; 5] = Default::default();
        for (at, part) in CronPart::ALL.into_iter().enumerate() {
            sets[at] = field(part, parts[at])?;
        }
        let fields = std::array::from_fn(|at| parts[at].to_string());
        let cron = Cron {
            line: parts.join(" "),
            fields,
            sets,
        };
        if cron.fields[4] == "*"
            && !cron.sets[3]
                .iter()
                .any(|month| cron.sets[2][0] <= MONTH_DAYS[*month as usize - 1])
        {
            let months: Vec<&str> = cron.sets[3].iter().map(|month| MONTHS[*month as usize - 1]).collect();
            return Err(CronError {
                part: Some(CronPart::Day),
                line: format!("Day {} never comes in {}.", cron.sets[2][0], join(&months, "or")),
            });
        }
        Ok(cron)
    }

    /// The numeric line to send.
    pub fn line(&self) -> &str {
        &self.line
    }

    /// The most runs it makes in one hour: the minutes it lists.
    pub fn runs_per_hour(&self) -> usize {
        self.sets[0].len()
    }

    fn day_matches(&self, date: NaiveDate) -> bool {
        if !self.sets[3].contains(&date.month()) {
            return false;
        }
        let day = self.sets[2].contains(&date.day());
        let weekday = self.sets[4].contains(&date.weekday().num_days_from_sunday());
        match (self.fields[2] == "*", self.fields[4] == "*") {
            (false, false) => day || weekday,
            _ => day && weekday,
        }
    }

    /// Its next `count` runs after `after`, on the wall clock of its time zone.
    pub fn next_runs(&self, after: NaiveDateTime, count: usize) -> Vec<NaiveDateTime> {
        let mut runs = Vec::new();
        let mut date = after.date();
        // Nine years covers a leap day on a given weekday.
        for _ in 0..366 * 9 {
            if runs.len() >= count {
                break;
            }
            if self.day_matches(date) {
                for hour in &self.sets[1] {
                    for minute in &self.sets[0] {
                        let Some(at) = date.and_hms_opt(*hour, *minute, 0) else {
                            continue;
                        };
                        if at > after && runs.len() < count {
                            runs.push(at);
                        }
                    }
                }
            }
            date += Duration::days(1);
        }
        runs
    }

    /// The line in plain words: "Weekdays at 09:00", "Every 15 minutes", "On day 1, or on Mondays at 08:00".
    pub fn words(&self) -> String {
        let [minute, hour, day, month, weekday] = &self.fields;
        let [minutes, hours, days, months, weekdays] = &self.sets;
        let step = |text: &str| text.strip_prefix("*/").and_then(number);
        let past = match minutes.as_slice() {
            [0] => String::new(),
            [at] => format!(", {at} min past"),
            _ => String::new(),
        };
        let mut clock = false;
        let when = if minute == "*" {
            if hour == "*" {
                "Every minute".to_string()
            } else {
                let from: Vec<String> = hours.iter().take(4).map(|at| format!("{at:02}:00")).collect();
                format!("Every minute from {}", join(&from, "and"))
            }
        } else if let (Some(every), "*") = (step(minute), hour.as_str()) {
            format!("Every {every} minutes")
        } else if hour == "*" {
            match minutes.as_slice() {
                [_] => format!("Every hour{past}"),
                many => {
                    let at: Vec<String> = many.iter().map(|at| format!(":{at:02}")).collect();
                    format!("Every hour at {}", join(&at, "and"))
                }
            }
        } else if let (Some(every), [_]) = (step(hour), minutes.as_slice()) {
            format!("Every {every} hours{past}")
        } else {
            clock = true;
            let times: Vec<String> = hours
                .iter()
                .flat_map(|hour| minutes.iter().map(move |minute| format!("{hour:02}:{minute:02}")))
                .collect();
            if times.len() <= 4 {
                format!("at {}", join(&times, "and"))
            } else {
                format!(
                    "{} times a day, {} to {}",
                    times.len(),
                    times[0],
                    times[times.len() - 1]
                )
            }
        };
        let on_days = {
            let list: Vec<String> = days.iter().take(6).map(u32::to_string).collect();
            format!("day {}", join(&list, "and"))
        };
        let day_words = match (day == "*", weekday == "*") {
            (false, false) => Some(format!("On {on_days}, or on {}", lower(&weekday_words(weekdays)))),
            (false, true) if month == "*" => Some(format!("Monthly on {on_days}")),
            (false, true) => Some(format!("On {on_days}")),
            (true, false) => Some(weekday_words(weekdays)),
            (true, true) if clock => Some("Every day".to_string()),
            (true, true) => None,
        };
        let in_months = if month == "*" {
            String::new()
        } else {
            let names: Vec<&str> = months.iter().map(|month| MONTHS[*month as usize - 1]).collect();
            format!(" in {}", join(&names, "and"))
        };
        match day_words {
            Some(days) if clock => {
                let comma = if when.starts_with("at ") { "" } else { "," };
                format!("{days}{comma} {when}{in_months}")
            }
            Some(days) => {
                let joiner = if day == "*" { " on " } else { ", " };
                format!("{when}{joiner}{}{in_months}", lower(&days))
            }
            None => format!("{when}{in_months}"),
        }
    }
}

fn weekday_words(days: &[u32]) -> String {
    match days {
        [0, 1, 2, 3, 4, 5, 6] => "Every day".into(),
        [1, 2, 3, 4, 5] => "Weekdays".into(),
        [0, 6] => "Weekends".into(),
        [one] => DAYS_LONG[*one as usize].into(),
        many => {
            let names: Vec<&str> = many.iter().map(|day| DAYS[*day as usize]).collect();
            join(&names, "and")
        }
    }
}

/// "Weekdays" mid-sentence is "weekdays"; a day's name keeps its capital.
fn lower(text: &str) -> String {
    let starts = ["Every", "Weekdays", "Weekends", "On ", "Monthly"];
    if starts.iter().any(|start| text.starts_with(start)) {
        let mut chars = text.chars();
        chars
            .next()
            .map(|first| first.to_lowercase().chain(chars).collect())
            .unwrap_or_default()
    } else {
        text.into()
    }
}

/// "a, b and c".
pub fn join<S: AsRef<str>>(items: &[S], last: &str) -> String {
    match items {
        [] => String::new(),
        [one] => one.as_ref().into(),
        [rest @ .., end] => {
            let rest: Vec<&str> = rest.iter().map(AsRef::as_ref).collect();
            format!("{} {last} {}", rest.join(", "), end.as_ref())
        }
    }
}

/// A run on the wall clock, as the editor lists it: "Today 12:30", "Wed, Dec 16, 09:00", "Fri, Jan 1 2027, 09:00".
pub fn stamp(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let time = format!("{:02}:{:02}", at.hour(), at.minute());
    if at.date() == now.date() {
        return format!("Today {time}");
    }
    let year = if at.year() == now.year() {
        String::new()
    } else {
        format!(" {}", at.year())
    };
    format!(
        "{}, {} {}{year}, {time}",
        DAYS[at.weekday().num_days_from_sunday() as usize],
        MONTHS[at.month0() as usize],
        at.day()
    )
}

#[cfg(test)]
#[path = "bot_cron_tests.rs"]
mod tests;
