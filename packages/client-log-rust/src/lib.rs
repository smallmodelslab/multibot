//! The client log of the monorepo's `docs/diagnostics.md` for Rust apps, the
//! native counterpart of `@wrkrsh/client-log`.
//!
//! [`init`] opens this process's rotating JSON Lines file in the platform log
//! directory, writes the start-up record and records panics. Each record names
//! its level, scope and message and picks its fields; the log stamps the
//! common fields, drops private ones and redacts the rest. CRITICAL records
//! are reported to admin.wrkrsh.com with the records before them, only from
//! releases, and [`export`] writes the file a person sends us. A process
//! that ends after a critical error calls [`flush`] first.

mod file;
mod record;
mod report;
mod system;

use std::backtrace::Backtrace;
use std::cell::Cell;
use std::future::Future;
use std::io;
use std::panic::Location;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{OnceLock, PoisonError, RwLock};
use std::task::{Context, Poll};
use std::time::SystemTime;

use serde_json::{Value, json};

pub use file::{directory, open_rotated};
pub use record::redact as redact_text;
pub use record::{Fields, Level, error_value, id};

use record::Record;

/// How a process logs.
pub struct Options {
    /// The app's slug on admin.wrkrsh.com (`infra/admin/shared/apps.ts`). It
    /// names exports and reports.
    pub product: &'static str,
    /// The build version and short commit, as `1.4.2+3f9c2ab`.
    pub version: &'static str,
    /// The process, which starts each record's `source`: `main`, `service`,
    /// `cli`, `sidecar`.
    pub process: &'static str,
    /// The log directory, usually [`directory`]. Without one, nothing is
    /// written, but critical records are still reported.
    pub directory: Option<PathBuf>,
    /// This process's file in `directory`, such as `tutor.jsonl`. Processes may
    /// share one.
    pub file: &'static str,
    /// The files in `directory` an export holds, in order; just `file` when
    /// empty. Several make a zip.
    pub export: &'static [&'static str],
    /// Start-up fields beyond the product, commit, platform, OS version, device
    /// model, architecture, locale and process ID, such as `packaged`.
    pub startup: Fields,
}

struct Logger {
    product: &'static str,
    version: &'static str,
    process: &'static str,
    session: String,
    directory: Option<PathBuf>,
    file: Option<file::LogFile>,
    file_name: &'static str,
    export: &'static [&'static str],
    startup: Record,
    reporter: Option<report::Reporter>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();
/// The feature flags on, by id, once an app with flags names them.
static FLAGS: RwLock<Option<Vec<String>>> = RwLock::new(None);
static OBSERVER: OnceLock<fn(&str)> = OnceLock::new();

/// Observes finalized, redacted JSON Lines, including forwarded records and
/// panics. The observer must not perform network I/O or write another log record.
pub fn observe(observer: fn(&str)) {
    let _ = OBSERVER.set(observer);
}

impl Logger {
    fn record(&self, level: Level, scope: &str, msg: &str, source: &str, fields: Fields) -> Record {
        let flags = FLAGS.read().unwrap_or_else(PoisonError::into_inner);
        record::record(
            level,
            scope,
            msg,
            source,
            fields,
            &record::Context {
                version: self.version,
                session: &self.session,
                flags: flags.as_deref(),
            },
        )
    }

    fn emit(&self, record: &Record) {
        if let Some(file) = &self.file {
            file.append(&record.line);
        }
        if let Some(reporter) = &self.reporter {
            reporter.observe(record);
        }
        if let Some(observer) = OBSERVER.get() {
            observer(&record.line);
        }
    }

    fn export_names(&self) -> &[&'static str] {
        if self.export.is_empty() {
            std::slice::from_ref(&self.file_name)
        } else {
            self.export
        }
    }
}

/// Opens the log for this process, writes its start-up record, records panics
/// as critical, and sends the reports earlier launches could not. Only the
/// first call has an effect.
pub fn init(options: Options) {
    let endpoint = release(options.version).then(|| report::ENDPOINT.to_owned());
    start(options, endpoint);
}

/// Whether this is a release: an optimized build with the version a release
/// stamps, not the `0.0.0` of development and unpublished candidates.
fn release(version: &str) -> bool {
    !cfg!(debug_assertions) && version.split('+').next() != Some("0.0.0")
}

fn start(options: Options, endpoint: Option<String>) {
    let mut started = false;
    let logger = LOGGER.get_or_init(|| {
        started = true;
        let session = id();
        let directory = options.directory;
        let mut startup = system::startup(options.product, options.version);
        startup.extend(options.startup);
        Logger {
            product: options.product,
            version: options.version,
            process: options.process,
            file: directory
                .as_ref()
                .and_then(|directory| file::LogFile::open(directory.join(options.file))),
            file_name: options.file,
            export: options.export,
            startup: record::record(
                Level::INFO,
                "app",
                "Session started.",
                options.process,
                startup,
                &record::Context {
                    version: options.version,
                    session: &session,
                    flags: None,
                },
            ),
            reporter: endpoint.map(|endpoint| {
                report::Reporter::new(&endpoint, options.product, directory.as_deref(), &session)
            }),
            directory,
            session,
        }
    });
    if !started {
        return;
    }
    logger.emit(&logger.startup);
    record_panics();
    if let Some(reporter) = &logger.reporter {
        reporter.send_pending();
    }
}

thread_local! {
    /// How many [`contained`] calls this thread is inside.
    static CONTAINED: Cell<usize> = const { Cell::new(0) };
}

/// Runs `work`, whose panics the caller catches and recovers from, so they are
/// recorded as errors rather than critical.
pub fn contained<R>(work: impl FnOnce() -> R) -> R {
    struct Inside;
    impl Drop for Inside {
        fn drop(&mut self) {
            CONTAINED.set(CONTAINED.get() - 1);
        }
    }
    CONTAINED.set(CONTAINED.get() + 1);
    let _inside = Inside;
    work()
}

/// [`contained`] for a future: its panics are errors on whichever thread polls it.
pub fn contained_future<F: Future>(future: F) -> impl Future<Output = F::Output> {
    struct Contained<F>(Pin<Box<F>>);
    impl<F: Future> Future for Contained<F> {
        type Output = F::Output;
        fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<F::Output> {
            contained(|| self.0.as_mut().poll(context))
        }
    }
    Contained(Box::pin(future))
}

/// Waits, up to three seconds, for critical reports being sent. A process that
/// is about to end after one calls this; what it cannot send in time goes at
/// the next launch.
pub fn flush() {
    if let Some(reporter) = LOGGER.get().and_then(|logger| logger.reporter.as_ref()) {
        reporter.flush();
    }
}

/// Records each panic, critical unless it is [`contained`], then lets the
/// previous hook run.
fn record_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|location| format!("{}:{}", location.file(), location.line()));
        let backtrace = Backtrace::force_capture().to_string();
        let fields = json!({
            "thread": std::thread::current().name(),
            "error": {
                "name": "Panic",
                "message": info.payload_as_str().unwrap_or("Box<dyn Any>"),
                "stack": panic_frames(&backtrace),
            },
        });
        let contained = CONTAINED.get() > 0;
        let level = if contained {
            Level::ERROR
        } else {
            Level::CRITICAL
        };
        write(level, "app", "Panic.", location.as_deref(), object(fields));
        // An uncontained panic may end the process.
        if !contained {
            flush();
        }
        previous(info);
    }));
}

/// The backtrace from the frame that panicked: capturing it and the panic
/// machinery come first and say nothing.
fn panic_frames(backtrace: &str) -> &str {
    const MACHINERY: [&str; 3] = [
        "core::panicking::",
        "rust_begin_unwind",
        "std::panicking::begin_panic",
    ];
    let (mut offset, mut start, mut frames) = (0, 0, 0);
    let mut after_machinery = false;
    for line in backtrace.split_inclusive('\n') {
        // Frames are numbered, `  12: crate::function`; their locations follow.
        let frame = line
            .trim_start()
            .split_once(": ")
            .is_some_and(|(number, _)| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            });
        if frame {
            frames += 1;
            if frames > 30 {
                break;
            }
            if after_machinery {
                start = offset;
            }
            after_machinery = MACHINERY.iter().any(|name| line.contains(name));
        }
        offset += line.len();
    }
    &backtrace[start..]
}

fn object(fields: Value) -> Fields {
    match fields {
        Value::Object(fields) => fields,
        _ => Fields::new(),
    }
}

/// Names the feature flags on from now on, by id. Every later record carries
/// them, so admin.wrkrsh.com can tell which flags an error happened under.
pub fn set_flags(mut flags: Vec<String>) {
    flags.sort();
    *FLAGS.write().unwrap_or_else(PoisonError::into_inner) = Some(flags);
}

/// The feature flags last named with [`set_flags`], for reporters outside the log.
#[must_use]
pub fn flags() -> Option<Vec<String>> {
    FLAGS.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Writes a record. `detail` follows the process in its `source`: a module or
/// `file:line`. For adapters from `log` or `tracing`; call sites use [`log`].
pub fn write(level: Level, scope: &str, msg: &str, detail: Option<&str>, fields: Fields) {
    if let Some(logger) = LOGGER.get() {
        let source = match detail {
            Some(detail) => format!("{} {detail}", logger.process),
            None => logger.process.to_owned(),
        };
        logger.emit(&logger.record(level, scope, msg, &source, fields));
    }
}

/// Writes a record another process shaped, such as a sidecar's or a
/// renderer's: `level`, `msg`, `scope` and `source` come from it and the rest
/// are its fields. It gets this session's time, version and session.
pub fn forward(mut record: Fields) {
    let Some(logger) = LOGGER.get() else { return };
    let level = record
        .remove("level")
        .and_then(|level| level.as_u64())
        .map_or(Level::INFO, Level::from_number);
    let mut text = |key| match record.remove(key) {
        Some(Value::String(text)) => Some(text),
        _ => None,
    };
    let msg = text("msg").unwrap_or_default();
    let scope = text("scope").unwrap_or_else(|| "app".to_owned());
    let source = text("source").unwrap_or_else(|| logger.process.to_owned());
    logger.emit(&logger.record(level, &scope, &msg, &source, record));
}

/// Writes a record with `fields`, a JSON object, from the caller's `file:line`.
#[track_caller]
pub fn log(level: Level, scope: &str, msg: &str, fields: Value) {
    let location = Location::caller();
    let detail = format!("{}:{}", location.file(), location.line());
    write(level, scope, msg, Some(&detail), object(fields));
}

/// The app cannot go on or the person lost work; reported as it is logged.
#[track_caller]
pub fn critical(scope: &str, msg: &str, fields: Value) {
    log(Level::CRITICAL, scope, msg, fields);
}

#[track_caller]
pub fn error(scope: &str, msg: &str, fields: Value) {
    log(Level::ERROR, scope, msg, fields);
}

#[track_caller]
pub fn warn(scope: &str, msg: &str, fields: Value) {
    log(Level::WARN, scope, msg, fields);
}

#[track_caller]
pub fn info(scope: &str, msg: &str, fields: Value) {
    log(Level::INFO, scope, msg, fields);
}

/// `<product>-logs-<UTC timestamp>.jsonl`, or `.zip` when the export holds
/// several files.
#[must_use]
pub fn export_file_name() -> String {
    let logger = LOGGER.get();
    let extension = if logger.is_some_and(|logger| logger.export_names().len() > 1) {
        "zip"
    } else {
        "jsonl"
    };
    format!(
        "{}-logs-{}.{extension}",
        logger.map_or("app", |logger| logger.product),
        record::file_stamp(SystemTime::now())
    )
}

/// Writes every retained record of the export's files to `destination`,
/// oldest first, this process's file led by its start-up record. Returns the
/// files it holds.
///
/// # Errors
/// Returns an error when the log is not open or a file cannot be read or written.
pub fn export(destination: &Path) -> io::Result<Vec<String>> {
    let logger = LOGGER
        .get()
        .ok_or_else(|| io::Error::other("The log is not open."))?;
    let directory = logger
        .directory
        .as_deref()
        .ok_or_else(|| io::Error::other("This platform has no log directory."))?;
    let entries = file::export(
        directory,
        logger.export_names(),
        (logger.file_name, &logger.startup.line),
        destination,
    )?;
    write(
        Level::INFO,
        "app",
        "Logs exported.",
        None,
        object(json!({ "count": entries.len() })),
    );
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    const CHILD: &str = "CLIENT_LOG_TEST_CHILD";

    /// The app run by `crashes_are_reported_at_once_or_at_the_next_launch`:
    /// it crashes and exits at once, or it only starts.
    #[test]
    fn child() {
        let Ok(mode) = std::env::var(CHILD) else {
            return;
        };
        let variable = |name| std::env::var(name).expect("the parent sets it");
        let directory = PathBuf::from(variable("CLIENT_LOG_TEST_DIRECTORY"));
        let options = Options {
            product: "tutor",
            version: "1.0.0+abc1234",
            process: "main",
            directory: Some(directory.clone()),
            file: "tutor.jsonl",
            export: &[],
            startup: Fields::new(),
        };
        start(options, Some(variable("CLIENT_LOG_TEST_ENDPOINT")));
        if mode == "crash" {
            info("app", "About to crash.", json!({ "count": 1 }));
            let _ = std::panic::catch_unwind(|| contained(|| panic!("Recovered.")));
            let _ = std::panic::catch_unwind(|| panic!("Crashed in /Users/ada/thesis."));
        } else {
            // Gives the pending reports time to go.
            for _ in 0..100 {
                if fs::read_dir(directory.join("reports"))
                    .map_or(true, |mut reports| reports.next().is_none())
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        std::process::exit(0);
    }

    fn launch(mode: &str, directory: &Path, endpoint: &str) {
        let status = Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", "tests::child", "--nocapture"])
            .env(CHILD, mode)
            .env("CLIENT_LOG_TEST_DIRECTORY", directory)
            .env("CLIENT_LOG_TEST_ENDPOINT", endpoint)
            .env("NO_PROXY", "*")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("the child runs");
        assert!(status.success(), "the child exits cleanly");
    }

    /// An endpoint that answers each report and passes on its request line
    /// and body, or one that never answers.
    fn endpoint(answers: bool) -> (String, mpsc::Receiver<(String, String)>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let url = format!(
            "http://{}/v1/reports",
            listener.local_addr().expect("an address")
        );
        let (reports, received) = mpsc::channel();
        std::thread::spawn(move || {
            let mut stalled: Vec<TcpStream> = Vec::new();
            for stream in listener.incoming().flatten() {
                if !answers {
                    stalled.push(stream);
                    continue;
                }
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                    if request.is_empty() {
                        request = line.trim_end().to_owned();
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let _ =
                    (&stream).write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n");
                let _ = reports.send((request, String::from_utf8_lossy(&body).into_owned()));
            }
        });
        (url, received)
    }

    fn pending(directory: &Path) -> Vec<PathBuf> {
        fs::read_dir(directory.join("reports"))
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn crashes_are_reported_at_once_or_at_the_next_launch() {
        let directory = std::env::temp_dir().join(format!("client-log-{}", id()));
        let wait = Duration::from_secs(5);

        let (url, reports) = endpoint(true);
        launch("crash", &directory, &url);
        let (request, body) = reports.recv_timeout(wait).expect("the crash is reported");
        assert_eq!(request, "POST /v1/reports?product=tutor HTTP/1.1");
        let records: Vec<Value> = body
            .lines()
            .map(|line| serde_json::from_str(line).expect("JSON Lines"))
            .collect();
        let [startup, before, recovered, panic] = records.as_slice() else {
            panic!("the report holds the session's records: {body}");
        };
        assert_eq!(startup["msg"], "Session started.");
        assert_eq!(before["msg"], "About to crash.");
        assert_eq!(recovered["level"], 1, "a contained panic is an error");
        assert_eq!(panic["level"], 0);
        assert_eq!(panic["msg"], "Panic.");
        assert_eq!(panic["error"]["message"], "Crashed in ~/thesis.");
        assert!(
            panic["source"]
                .as_str()
                .is_some_and(|source| source.starts_with("main src/lib.rs:"))
        );
        assert!(pending(&directory).is_empty(), "a sent report is not kept");

        let (url, _stalled) = endpoint(false);
        launch("crash", &directory, &url);
        let [kept] = pending(&directory)
            .try_into()
            .expect("an unsent report is kept");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| {
                fs::metadata(path).map(|metadata| metadata.permissions().mode() & 0o777)
            };
            assert_eq!(
                mode(&kept).ok(),
                Some(0o600),
                "only the user reads a kept report"
            );
            assert_eq!(mode(&directory.join("reports")).ok(), Some(0o700));
        }
        let kept = fs::read_to_string(kept).expect("the kept report");

        let (url, reports) = endpoint(true);
        launch("launch", &directory, &url);
        let (_, body) = reports
            .recv_timeout(wait)
            .expect("the next launch sends it");
        assert_eq!(body, kept);
        assert!(pending(&directory).is_empty(), "a sent report is not kept");

        let _ = fs::remove_dir_all(&directory);
    }
}
