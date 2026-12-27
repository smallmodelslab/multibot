//! Records as `docs/diagnostics.md` defines them, with the field picking and
//! redaction rules of `packages/client-log/src/record.ts`.

use std::fmt::Write as _;
use std::hash::{BuildHasher as _, RandomState};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use regex_lite::Regex;
use serde_json::{Map, Value, json};

/// Severity from 0, the most severe, upwards. CRITICAL records are reported
/// to us as they happen; every other record stays on the device until someone
/// exports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Level(u8);

impl Level {
    pub const CRITICAL: Self = Self(0);
    pub const ERROR: Self = Self(1);
    pub const WARN: Self = Self(2);
    pub const INFO: Self = Self(3);
    pub const DEBUG: Self = Self(4);

    /// The level a record from another process names; anything else is INFO.
    #[must_use]
    pub fn from_number(number: u64) -> Self {
        u8::try_from(number)
            .ok()
            .filter(|number| *number <= Self::DEBUG.0)
            .map_or(Self::INFO, Self)
    }
}

/// The fields a call site picks for its record.
pub type Fields = Map<String, Value>;

/// What every record of a session is stamped with.
pub(crate) struct Context<'a> {
    pub(crate) version: &'a str,
    pub(crate) session: &'a str,
    /// The feature flags on, by id, in an app that has them.
    pub(crate) flags: Option<&'a [String]>,
}

/// One formatted record.
pub(crate) struct Record {
    /// The JSON line, newline included.
    pub(crate) line: String,
    /// For a critical record, its error as admin.wrkrsh.com groups them.
    pub(crate) key: Option<String>,
}

const RESERVED_KEYS: [&str; 8] = [
    "t", "level", "msg", "scope", "source", "version", "session", "flags",
];
const MAX_MSG_CHARS: usize = 200;
const MAX_STRING_CHARS: usize = 400;
const MAX_NAME_CHARS: usize = 80;
const MAX_ERROR_MESSAGE_CHARS: usize = 600;
const MAX_STACK_CHARS: usize = 4000;
const MAX_ARRAY_ITEMS: usize = 20;
const MAX_CAUSES: usize = 4;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("client log patterns are valid")
}

/// Field names that hold secrets or user content. Call sites pick fields, so
/// this is a backstop: their values are dropped even if a call site passes them.
static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)token|secret|passw|cookie|authorization|credential|api[-_]?key|private[-_]?key|^auth$|^headers?$|^(content|contents|text|body|bodies|prompt|prompts|message|messages|completion|response|request|payload|data|document|html|markdown|latex|input|output|value|values|selection|diff|patch|stdout|clipboard|email|query)$",
    )
});

static REDACTIONS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (r"(?i)\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]+", "${1} [redacted]"),
        (
            r"\beyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}",
            "[jwt]",
        ),
        (
            r"\b(?:sk|pk|rk|ghp|gho|ghs|ghu|github_pat|xox[abpr])[-_][A-Za-z0-9_-]{12,}",
            "[key]",
        ),
        (
            r#"(?i)((?:token|secret|passw(?:or)?d|api[-_]?key|access[-_]?key|client[-_]?secret|signature|cookie)["']?\s*[=:]\s*["']?)[^\s"'&,;}]+"#,
            "${1}[redacted]",
        ),
        (
            r#"(?i)([?&](?:code|state|sig|session)=)[^\s"'&#]+"#,
            "${1}[redacted]",
        ),
        (
            r#"(?i)\b(https?|wss?)://([^\s/?#"'@]+@)?([^\s?#"']+)[?#][^\s"')]*"#,
            "${1}://${3}?[redacted]",
        ),
        (r#"(?i)\b(https?|wss?)://[^\s/?#"'@]+@"#, "${1}://[redacted]@"),
        (
            r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}",
            "[email]",
        ),
        (r#"(?:/Users|/home)/[^/\s"']+"#, "~"),
        (r#"(?i)[A-Za-z]:\\Users\\[^\\\s"']+"#, "~"),
    ]
    .into_iter()
    .map(|(pattern, replacement)| (regex(pattern), replacement))
    .collect()
});

/// A Convex function error reads "[CONVEX M(path)] [Request ID: …] Server
/// Error …", and the rest can echo call arguments, so only the function and
/// request ID are kept, up to any stack frames. Where that prefix is gone, the
/// "Object:" and "Value:" lines on which validation errors quote the arguments
/// lose their values.
static CONVEX: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(\[CONVEX [A-Z?]+\([^)\n]*\)\](?: \[Request ID: [^\]\n]+\])?)|((?:^|\n)[ \t]*(?:Object|Value):)[^\n]*",
    )
});

fn redact_convex(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(found) = CONVEX.captures_at(text, at) {
        let (Some(whole), Some(kept)) = (found.get(0), found.get(1).or_else(|| found.get(2)))
        else {
            break;
        };
        result.push_str(&text[at..whole.start()]);
        result.push_str(kept.as_str());
        at = if found.get(1).is_some() {
            // The first stack frame, a line of spaces and `at `, or the end.
            text[kept.end()..]
                .match_indices('\n')
                .map(|(newline, _)| kept.end() + newline)
                .find(|newline| {
                    let line = &text[newline + 1..];
                    let frame = line.trim_start_matches(' ');
                    frame.len() < line.len() && frame.starts_with("at ")
                })
                .unwrap_or(text.len())
        } else {
            whole.end()
        };
    }
    result.push_str(&text[at..]);
    result
}

/// Strips Convex call arguments, credentials, URL queries, emails and home
/// directories, then truncates to `max_chars`.
/// Redacts credentials, URL queries, emails and home paths, then truncates.
#[must_use]
pub fn redact(text: &str, max_chars: usize) -> String {
    let mut result = redact_convex(text);
    for (pattern, replacement) in REDACTIONS.iter() {
        result = pattern.replace_all(&result, *replacement).into_owned();
    }
    let chars = result.chars().count();
    if chars <= max_chars {
        return result;
    }
    let suffix = format!(" [+{} chars]", chars - max_chars);
    let mut truncated: String = result
        .chars()
        .take(max_chars.saturating_sub(suffix.len()))
        .collect();
    truncated.push_str(&suffix);
    truncated
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The stack of an error and of each error in its `cause` chain.
fn cause_chain_stack(error: &Value) -> Option<String> {
    let mut parts = Vec::new();
    let mut current = Some(error);
    for depth in 0..=MAX_CAUSES {
        let Some(error) = current else { break };
        let stack = text(error, "stack")
            .map(str::to_owned)
            .or_else(|| {
                text(error, "message")
                    .map(|message| format!("{}: {message}", text(error, "name").unwrap_or("Error")))
            })
            .or_else(|| error.as_str().map(str::to_owned));
        if let Some(stack) = stack {
            parts.push(if depth == 0 {
                stack
            } else {
                format!("Caused by: {stack}")
            });
        }
        current = error.get("cause");
    }
    (!parts.is_empty()).then(|| redact(&parts.join("\n"), MAX_STACK_CHARS))
}

/// `{name, message, stack}` with the stack covering the cause chain.
fn serialize_error(error: &Value) -> Value {
    if !error.is_object() {
        let message = error
            .as_str()
            .map_or_else(|| error.to_string(), str::to_owned);
        return json!({ "name": "Error", "message": redact(&message, MAX_ERROR_MESSAGE_CHARS) });
    }
    let mut serialized = Map::new();
    let name = text(error, "name").filter(|name| !name.is_empty());
    serialized.insert(
        "name".into(),
        redact(name.unwrap_or("Error"), MAX_NAME_CHARS).into(),
    );
    serialized.insert(
        "message".into(),
        redact(
            text(error, "message").unwrap_or_default(),
            MAX_ERROR_MESSAGE_CHARS,
        )
        .into(),
    );
    if let Some(stack) = cause_chain_stack(error) {
        serialized.insert("stack".into(), stack.into());
    }
    match error.get("code") {
        Some(Value::String(code)) => {
            serialized.insert("code".into(), redact(code, MAX_NAME_CHARS).into());
        }
        Some(code @ Value::Number(_)) => {
            serialized.insert("code".into(), code.clone());
        }
        _ => {}
    }
    Value::Object(serialized)
}

fn sanitize_primitive(value: Value) -> Option<Value> {
    match value {
        Value::String(text) => Some(redact(&text, MAX_STRING_CHARS).into()),
        Value::Array(_) | Value::Object(_) => None,
        primitive => Some(primitive),
    }
}

/// Keeps picked fields only: primitives, arrays of primitives, and `error`.
/// Nested objects are dropped, so a model passed whole cannot leak into logs.
fn sanitize(fields: Fields) -> Vec<(String, Value)> {
    fields
        .into_iter()
        .filter_map(|(key, value)| {
            if value.is_null()
                || RESERVED_KEYS.contains(&key.as_str())
                || PRIVATE_KEY.is_match(&key)
            {
                return None;
            }
            let value = match value {
                error if key == "error" => serialize_error(&error),
                Value::Array(items) => {
                    let total = items.len();
                    let mut kept: Vec<Value> = items
                        .into_iter()
                        .take(MAX_ARRAY_ITEMS)
                        .filter_map(sanitize_primitive)
                        .collect();
                    if total > MAX_ARRAY_ITEMS {
                        kept.push(format!("+{} items", total - MAX_ARRAY_ITEMS).into());
                    }
                    Value::Array(kept)
                }
                value => sanitize_primitive(value)?,
            };
            Some((key, value))
        })
        .collect()
}

fn is_scope(scope: &str) -> bool {
    let mut chars = scope.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && scope.len() <= 48
        && chars.all(|char| char.is_ascii_alphanumeric() || matches!(char, '.' | '_' | '-'))
}

/// The scope, message and error that identify a critical error, with every
/// word holding a digit (ids, counts) masked in the error message, as
/// admin.wrkrsh.com groups them.
fn error_key(scope: &str, msg: &str, error: Option<&Value>) -> String {
    let field = |key| error.and_then(|error| text(error, key)).unwrap_or_default();
    let mut message = String::new();
    let mut rest = field("message");
    // Words are runs of ASCII letters, digits, `_` and `-`, as `[\w-]+` in JavaScript.
    while !rest.is_empty() {
        let end = rest
            .find(|char: char| !(char.is_ascii_alphanumeric() || matches!(char, '_' | '-')))
            .unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        message.push_str(if word.bytes().any(|byte| byte.is_ascii_digit()) {
            "#"
        } else {
            word
        });
        let mut after = after.chars();
        message.extend(after.next());
        rest = after.as_str();
    }
    format!("{scope}\n{msg}\n{}\n{message}", field("name"))
}

pub(crate) fn record(
    level: Level,
    scope: &str,
    msg: &str,
    source: &str,
    fields: Fields,
    context: &Context,
) -> Record {
    let scope = if is_scope(scope) { scope } else { "app" };
    let msg = redact(msg, MAX_MSG_CHARS);
    let fields = sanitize(fields);
    let key = (level == Level::CRITICAL).then(|| {
        let error = fields.iter().find(|(key, _)| key == "error");
        error_key(scope, &msg, error.map(|(_, error)| error))
    });
    let mut line = format!(
        "{{\"t\":\"{}\",\"level\":{},\"msg\":{},\"scope\":{},\"source\":{},\"version\":{},\"session\":{}",
        timestamp(SystemTime::now()),
        level.0,
        Value::from(msg),
        Value::from(scope),
        Value::from(redact(source, MAX_STRING_CHARS)),
        Value::from(context.version),
        Value::from(context.session),
    );
    if let Some(flags) = context.flags {
        let _ = write!(line, ",\"flags\":{}", Value::from(flags.to_vec()));
    }
    for (key, value) in &fields {
        let _ = write!(line, ",{}:{value}", Value::from(key.as_str()));
    }
    line.push_str("}\n");
    Record { line, key }
}

/// The standard `error` field for a Rust error: its message, and a stack that
/// lists the cause chain. `name` is the kind of failure, such as `IoError`.
#[must_use]
pub fn error_value(name: &str, error: &dyn std::error::Error) -> Value {
    let message = error.to_string();
    let mut stack = format!("{name}: {message}");
    let mut cause = error.source();
    while let Some(error) = cause {
        let _ = write!(stack, "\nCaused by: {error}");
        cause = error.source();
    }
    json!({ "name": name, "message": message, "stack": stack })
}

/// A random ID for one launch (`session`) or one operation (`trace`).
#[must_use]
pub fn id() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    // Each `RandomState` has fresh random keys.
    let random = RandomState::new();
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    format!(
        "{:016x}{:016x}",
        random.hash_one((count, 0)),
        random.hash_one((count, 1))
    )
}

/// UTC calendar time: year, month, day, hour, minute, second, millisecond.
pub(crate) fn utc(time: SystemTime) -> [u64; 7] {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs();
    // Howard Hinnant's `civil_from_days`, for days since 1970-01-01.
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let second_of_day = seconds % 86_400;
    [
        year,
        month,
        day,
        second_of_day / 3600,
        second_of_day / 60 % 60,
        second_of_day % 60,
        u64::from(since.subsec_millis()),
    ]
}

/// UTC ISO 8601 with milliseconds.
fn timestamp(time: SystemTime) -> String {
    let [year, month, day, hour, minute, second, milli] = utc(time);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z")
}

/// The UTC time in a file name, safe on every file system.
pub(crate) fn file_stamp(time: SystemTime) -> String {
    let [year, month, day, hour, minute, second, _] = utc(time);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}-{minute:02}-{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(record: &Record) -> Fields {
        serde_json::from_str(&record.line).expect("records are JSON")
    }

    // The same case as `record.test.ts`, so both implementations redact alike.
    #[test]
    fn records_keep_picked_diagnostics_but_drop_secrets_content_and_objects() {
        let private_text = "CONFIDENTIAL paper about Montréal";
        let fields = json!({
            "session": "spoofed",
            "token": "secret-token",
            "authorization": "Bearer secret-token",
            "prompt": private_text,
            "messages": [private_text],
            "stdout": private_text,
            "project": { "title": private_text, "id": "p1" },
            "endpoint": "https://turbotex.app/review?token=abc#frag",
            "stderr": "texlab: reading /home/ada/thesis/main.tex",
            "launchArgs": ["--log", 3, { "nested": true }],
            "jwt": "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.c2lnbmF0dXJlLXZhbHVl",
            "durationMs": 812,
            "ok": false,
            "error": {
                "name": "Error",
                "message": "fetch https://api.example.com/v1?key=abc failed in /Users/ada/paper",
                "stack": "Error: fetch https://api.example.com/v1?key=abc failed in /Users/ada/paper\n    at compile (/Users/ada/app.js:1:1)",
                "code": "ENOSPC",
                "cause": { "name": "Error", "message": "connect ECONNREFUSED to ada@example.com" },
            },
        });
        let Value::Object(fields) = fields else {
            unreachable!()
        };
        let record = record(
            Level::ERROR,
            "compile",
            "Compile failed with Bearer abc.def.ghi",
            "main",
            fields,
            &Context {
                version: "1.4.2+3f9c2ab",
                session: "s1",
                flags: None,
            },
        );
        let mut parsed = parse(&record);
        assert!(parsed.remove("t").is_some_and(|t| t.is_string()));
        let error = parsed.remove("error").expect("the error is kept");
        assert_eq!(
            Value::Object(parsed),
            json!({
                "level": 1,
                "msg": "Compile failed with Bearer [redacted]",
                "scope": "compile",
                "source": "main",
                "version": "1.4.2+3f9c2ab",
                "session": "s1",
                "endpoint": "https://turbotex.app/review?[redacted]",
                "stderr": "texlab: reading ~/thesis/main.tex",
                "launchArgs": ["--log", 3],
                "jwt": "[jwt]",
                "durationMs": 812,
                "ok": false,
            })
        );
        assert_eq!(error["name"], "Error");
        assert_eq!(
            error["message"],
            "fetch https://api.example.com/v1?[redacted] failed in ~/paper"
        );
        assert_eq!(error["code"], "ENOSPC");
        let stack = error["stack"].as_str().unwrap_or_default();
        assert!(stack.starts_with("Error: fetch"));
        assert!(stack.ends_with("Caused by: Error: connect ECONNREFUSED to [email]"));
        assert!(!stack.contains("ada") && !stack.contains("key=abc"));
        assert_eq!(record.key, None);
    }

    #[test]
    fn convex_errors_keep_the_function_and_request_id_but_not_the_arguments_they_echo() {
        // As the Convex client throws and prints a failed call.
        let message = "[CONVEX M(keys/actions:create)] [Request ID: 8f2c1d3e4b5a6978] Server Error\nArgumentValidationError: Value does not match validator.\nPath: .name\nValue: \"Acme merger plan\"\nValidator: v.string()\n\n  Called by client";
        let Value::Object(fields) = json!({
            "error": {
                "name": "Error",
                "message": message,
                "stack": format!("Error: {message}\n    at create (client.js:1:1)"),
            },
            "console": "[CONVEX A(decisions/run:run)] ConvexError {\"input\": \"Acme merger plan\"}",
        }) else {
            unreachable!()
        };
        let record = record(
            Level::CRITICAL,
            "convex",
            "Convex call failed.",
            "main",
            fields,
            &Context {
                version: "1.4.2+3f9c2ab",
                session: "s1",
                flags: None,
            },
        );
        let parsed = parse(&record);
        assert_eq!(parsed["console"], "[CONVEX A(decisions/run:run)]");
        assert_eq!(
            parsed["error"]["message"],
            "[CONVEX M(keys/actions:create)] [Request ID: 8f2c1d3e4b5a6978]"
        );
        assert_eq!(
            parsed["error"]["stack"],
            "Error: [CONVEX M(keys/actions:create)] [Request ID: 8f2c1d3e4b5a6978]\n    at create (client.js:1:1)"
        );
        assert!(!record.line.contains("Acme"));
        // Grouped as admin.wrkrsh.com groups it, whatever the request ID.
        assert_eq!(
            record.key.as_deref(),
            Some(
                "convex\nConvex call failed.\nError\n[CONVEX M(keys/actions:create)] [Request ID: #]"
            )
        );
        // A validation error that lost its Convex prefix still drops the arguments.
        assert_eq!(
            redact(
                "ArgumentValidationError: Object is missing the required field `name`.\n\nObject: {title: \"Acme merger plan\"}\nValidator: v.object({name: v.string()})",
                MAX_STRING_CHARS
            ),
            "ArgumentValidationError: Object is missing the required field `name`.\n\nObject:\nValidator: v.object({name: v.string()})"
        );
    }

    #[test]
    fn malformed_scopes_and_levels_fall_back_and_long_strings_are_truncated() {
        let record = record(
            Level::from_number(9),
            "private document title",
            &"x".repeat(1000),
            "main",
            Fields::new(),
            &Context {
                version: "1.4.2+3f9c2ab",
                session: "s1",
                flags: None,
            },
        );
        let parsed = parse(&record);
        assert_eq!(parsed["level"], 3);
        assert_eq!(parsed["scope"], "app");
        assert_eq!(parsed["msg"].as_str().map(str::len), Some(200));
    }
}
