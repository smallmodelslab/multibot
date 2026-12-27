//! When things happened, as the user's system says times and days.

use std::{
    sync::LazyLock,
    time::{SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Local, TimeZone as _, Timelike as _};

/// Milliseconds since 1970.
pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0., |since| since.as_secs_f64() * 1000.)
}

fn local(at: f64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(at as i64)
        .single()
        .unwrap_or_default()
}

/// Whether the user's region tells time by twelve hours, and writes a date's
/// month before its day.
static REGION: LazyLock<(bool, bool)> = LazyLock::new(|| {
    let locale = sys_locale::get_locale().unwrap_or_default();
    let region = locale.rsplit(['-', '_']).next().unwrap_or_default();
    let twelve = [
        "US", "CA", "AU", "NZ", "IN", "PH", "PK", "EG", "SA", "MY", "CO",
    ];
    (
        twelve.contains(&region) && !locale.starts_with("fr"),
        region == "US" || region == "PH",
    )
});

/// A time of day, from minutes after midnight.
pub fn clock(minutes: u32) -> String {
    let (hour, minute) = (minutes / 60 % 24, minutes % 60);
    if REGION.0 {
        let half = if hour < 12 { "AM" } else { "PM" };
        format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
    } else {
        format!("{hour:02}:{minute:02}")
    }
}

pub fn time_of(at: f64) -> String {
    let at = local(at);
    clock(at.hour() * 60 + at.minute())
}

/// How many days before `now`'s day `at` fell.
pub fn days_ago(at: f64, now: f64) -> i64 {
    (local(now).date_naive() - local(at).date_naive()).num_days()
}

/// When a thread last spoke, as a list says it.
pub fn list_time(at: f64, now: f64) -> String {
    match days_ago(at, now) {
        ..=0 => time_of(at),
        1 => "Yesterday".into(),
        2..7 => local(at).format("%A").to_string(),
        _ => short_date(at),
    }
}

pub fn short_date(at: f64) -> String {
    let format = if REGION.1 { "%-m/%-d/%y" } else { "%-d/%-m/%y" };
    local(at).format(format).to_string()
}

/// When a stretch of messages began, or anything else a line tells the time of.
pub fn moment(at: f64) -> String {
    let time = time_of(at);
    if days_ago(at, now()) == 0 {
        time
    } else {
        format!("{} at {time}", local(at).format("%b %-d"))
    }
}

/// A day of this year or near it.
pub fn day_month(at: f64) -> String {
    local(at).format("%b %-d").to_string()
}

/// A moment to come, which may be any day.
pub fn day_time(at: f64) -> String {
    format!("{}, {}", local(at).format("%a, %b %-d"), time_of(at))
}
