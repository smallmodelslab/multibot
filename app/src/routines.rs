//! What starts a routine, in the user's words.

use std::sync::LazyLock;

use chrono::{TimeZone as _, Utc};
use chrono_tz::Tz;
use multibot_client::protocol::{Condition, Millis, Narrowed, Schedule, Trigger};

use crate::time::{clock, day_time, now};

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// This computer's own time zone, by name.
static HERE: LazyLock<String> =
    LazyLock::new(|| iana_time_zone::get_timezone().unwrap_or_default());

fn listed(names: &[String]) -> String {
    match names {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

fn day_phrase(days: &[u8]) -> String {
    let name = |day: &u8| DAYS[usize::from(*day) % 7];
    match days {
        _ if days.len() == 7 => "Every day".into(),
        [1, 2, 3, 4, 5] => "Weekdays".into(),
        [0, 6] => "Weekends".into(),
        [day] => format!("Every {}", name(day)),
        _ => listed(
            &days
                .iter()
                .map(|day| format!("{}s", name(day)))
                .collect::<Vec<_>>(),
        ),
    }
}

/// What a time in another zone than this computer's says after it.
fn zone(name: &str, at: Millis) -> String {
    if *name == **HERE {
        return String::new();
    }
    let short = name
        .parse::<Tz>()
        .ok()
        .and_then(|zone| Some((zone, Utc.timestamp_millis_opt(at as i64).single()?)))
        .map_or_else(
            || name.to_owned(),
            |(zone, at)| at.with_timezone(&zone).format("%Z").to_string(),
        );
    format!(" {short}")
}

/// When a routine runs: "Weekdays at 8:30 AM", "Once, Tue, Oct 13, 7:59 AM",
/// "Every hour, 8:00 AM – 11:00 PM", "When its webhook is called".
pub fn schedule(schedule: &Schedule, next_run_at: Option<Millis>) -> String {
    let at = next_run_at.unwrap_or_else(now);
    match schedule {
        Schedule::Webhook => "When its webhook is called".into(),
        Schedule::Once { at } => format!("Once, {}", day_time(*at)),
        Schedule::Weekly {
            days,
            hour,
            minute,
            time_zone,
        } => format!(
            "{} at {}{}",
            day_phrase(days),
            clock(hour * 60 + minute),
            zone(time_zone, at)
        ),
        Schedule::Every {
            minutes,
            days,
            from,
            until,
            time_zone,
        } => {
            let zone = zone(time_zone, at);
            // All day, the time zone still says when its days begin.
            let all_day = *from == 0 && *until == 24 * 60;
            let mut when = Vec::new();
            if days.len() < 7 {
                let mut days = day_phrase(days);
                if ["Every", "Weekdays", "Weekends"]
                    .iter()
                    .any(|word| days.starts_with(word))
                {
                    days[..1].make_ascii_lowercase();
                }
                when.push(if all_day {
                    format!("{days}{zone}")
                } else {
                    days
                });
            }
            if !all_day {
                when.push(format!("{} – {}{zone}", clock(*from), clock(*until)));
            }
            let every = match minutes {
                60 => "Every hour".into(),
                _ if minutes % 60 == 0 => format!("Every {} hours", minutes / 60),
                _ => format!("Every {minutes} min"),
            };
            if when.is_empty() {
                every
            } else {
                format!("{every}, {}", when.join(" "))
            }
        }
    }
}

fn condition(Condition { field, is, values }: &Condition) -> String {
    let is = match is.as_str() {
        "contains" => "has",
        "isNot" => "is not",
        "lacks" => "has no",
        _ => "is",
    };
    let values: Vec<_> = values.iter().map(|value| format!("“{value}”")).collect();
    format!("{field} {is} {}", values.join(" or "))
}

/// What narrows a trigger: "Only when body.action is “opened”", "Only: a
/// customer complains".
pub fn narrowed(narrowed: &Narrowed) -> Vec<String> {
    let mut lines = Vec::new();
    if !narrowed.conditions.is_empty() {
        let all: Vec<_> = narrowed.conditions.iter().map(condition).collect();
        lines.push(format!("Only when {}", all.join(" and ")));
    }
    if let Some(only) = &narrowed.only {
        lines.push(format!("Only: {only}"));
    }
    lines
}

/// A trigger, and what narrows it, in a line.
pub fn trigger(trigger: &Trigger, next_run_at: Option<Millis>) -> String {
    let (says, narrows) = match trigger {
        Trigger::Schedule { schedule: when } => (schedule(when, next_run_at), Vec::new()),
        Trigger::Webhook { narrowed: by } => ("Webhook".into(), narrowed(by)),
        Trigger::Event {
            words,
            narrowed: by,
            ..
        } => (words.clone(), narrowed(by)),
    };
    [vec![says], narrows].concat().join(" · ")
}
