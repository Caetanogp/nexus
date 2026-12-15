use super::*;

fn at(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("a time")
}

fn words(line: &str) -> String {
    Cron::parse(line).expect("reads").words()
}

fn wrong(line: &str) -> (Option<CronPart>, String) {
    let error = Cron::parse(line).expect_err("refused");
    (error.part, error.line)
}

#[test]
fn a_line_reads_in_plain_words() {
    assert_eq!(words("0 9 * * 1-5"), "Weekdays at 09:00");
    assert_eq!(words("30 16 * * 1,4"), "Mon and Thu at 16:30");
    assert_eq!(words("5 4 * * 0"), "Sundays at 04:05");
    assert_eq!(words("0 9 * * *"), "Every day at 09:00");
    assert_eq!(words("0 9,17 * * 6,0"), "Weekends at 09:00 and 17:00");
    assert_eq!(words("*/15 * * * *"), "Every 15 minutes");
    assert_eq!(words("0 * * * *"), "Every hour");
    assert_eq!(words("7 * * * 1-5"), "Every hour, 7 min past on weekdays");
    assert_eq!(words("0 */2 * * *"), "Every 2 hours");
    assert_eq!(words("0 10 1 * *"), "Monthly on day 1 at 10:00");
    assert_eq!(words("0 9 1 * 1"), "On day 1, or on Mondays at 09:00");
    assert_eq!(words("30 8-18/2 * * 1-5"), "Weekdays, 6 times a day, 08:30 to 18:30");
    assert_eq!(words("0 0 * 1 1"), "Mondays at 00:00 in Jan");
    assert_eq!(words("* * * * *"), "Every minute");
}

#[test]
fn names_and_shorthands_become_the_numbers_gateway_reads() {
    assert_eq!(Cron::parse("0 9 * * MON-FRI").expect("reads").line(), "0 9 * * 1-5");
    assert_eq!(Cron::parse("0 0 * jan,Jul sun").expect("reads").line(), "0 0 * 1,7 0");
    assert_eq!(Cron::parse("@daily").expect("reads").line(), "0 0 * * *");
    assert_eq!(Cron::parse("  0   9 * *  1-5 ").expect("reads").line(), "0 9 * * 1-5");
    assert_eq!(words("0 9 * * 7"), "Sundays at 09:00");
}

#[test]
fn an_error_names_the_part_to_fix() {
    assert_eq!(
        wrong("0 25 * * 1-5"),
        (Some(CronPart::Hour), "The hour can't be 25. Use 0 to 23.".into())
    );
    assert_eq!(wrong("0 9 * *").0, None);
    assert!(wrong("0 9 * *").1.contains("This one has 4."));
    assert_eq!(wrong("0 9 * * 1#1").0, Some(CronPart::Weekday));
    assert_eq!(wrong("0 9 L * *").0, Some(CronPart::Day));
    assert_eq!(wrong("*/0 * * * *").0, Some(CronPart::Minute));
    assert_eq!(wrong("0 18-9 * * *").0, Some(CronPart::Hour));
    assert_eq!(
        wrong("0 9 30 2 *"),
        (Some(CronPart::Day), "Day 30 never comes in Feb.".into())
    );
    assert_eq!(wrong("").0, None);
    // Either day field may match, so a weekday rescues a day that never comes.
    assert!(Cron::parse("0 9 30 2 1").is_ok());
}

#[test]
fn next_runs_follow_the_wall_clock() {
    let now = at("2026-12-15 10:42");
    let weekdays = Cron::parse("0 9 * * 1-5").expect("reads");
    let runs: Vec<String> = weekdays
        .next_runs(now, 3)
        .into_iter()
        .map(|run| stamp(run, now))
        .collect();
    assert_eq!(runs, ["Wed, Dec 16, 09:00", "Thu, Dec 17, 09:00", "Fri, Dec 18, 09:00"]);
    let often = Cron::parse("30 8-18/2 * * 1-5").expect("reads");
    let runs: Vec<String> = often.next_runs(now, 2).into_iter().map(|run| stamp(run, now)).collect();
    assert_eq!(runs, ["Today 12:30", "Today 14:30"]);
    let leap = Cron::parse("0 9 29 2 *").expect("reads");
    assert_eq!(leap.next_runs(now, 1), [at("2028-02-29 09:00")]);
    assert_eq!(stamp(at("2027-01-01 06:15"), now), "Fri, Jan 1 2027, 06:15");
}

#[test]
fn runs_an_hour_count_the_minutes() {
    assert_eq!(Cron::parse("* * * * *").expect("reads").runs_per_hour(), 60);
    assert_eq!(Cron::parse("*/15 9-17 * * *").expect("reads").runs_per_hour(), 4);
    assert_eq!(Cron::parse("0 9 * * *").expect("reads").runs_per_hour(), 1);
}
