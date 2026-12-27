//! Critical records reported to admin.wrkrsh.com as they are logged, as
//! `packages/client-log/src/report.ts` reports them.

use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File, TryLockError};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::file::{create_private_dir, private};
use crate::record::Record;

/// admin.wrkrsh.com's report endpoint, outside Cloudflare Access.
pub(crate) const ENDPOINT: &str = "https://logs.wrkrsh.com/v1/reports";
/// Records of the session sent ahead of the critical one.
const CONTEXT_RECORDS: usize = 50;
/// The endpoint reads at most 64 KiB.
const MAX_BODY_BYTES: usize = 60_000;
const MAX_REPORTS_PER_SESSION: usize = 10;
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a process about to end waits for its reports. One it could not
/// send in time is sent at the next launch.
const WAIT: Duration = Duration::from_secs(3);

thread_local! {
    /// Set on the threads that send reports, so their own failures never report.
    static SENDING: Cell<bool> = const { Cell::new(false) };
}

pub(crate) struct Reporter {
    url: String,
    /// Reports kept until they are sent, by every process of the app.
    pending: Option<PathBuf>,
    session: String,
    state: Mutex<State>,
    /// How many reports are being sent, and their signal when that changes.
    sending: Arc<(Mutex<usize>, Condvar)>,
}

#[derive(Default)]
struct State {
    /// The session's latest records, sent ahead of a critical one.
    recent: VecDeque<String>,
    sent: HashSet<String>,
}

impl Reporter {
    pub(crate) fn new(
        endpoint: &str,
        product: &str,
        directory: Option<&Path>,
        session: &str,
    ) -> Self {
        Self {
            url: format!("{endpoint}?product={product}"),
            pending: directory.map(|directory| directory.join("reports")),
            session: session.to_owned(),
            state: Mutex::default(),
            sending: Arc::default(),
        }
    }

    /// Sees every record of the session and sends each critical one, after the
    /// records that led up to it, as JSON Lines. Each error is sent once and a
    /// session sends at most ten, so a crash loop cannot flood the endpoint.
    pub(crate) fn observe(&self, record: &Record) {
        let report = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let report = record
                .key
                .as_ref()
                .filter(|key| {
                    !SENDING.get()
                        && state.sent.len() < MAX_REPORTS_PER_SESSION
                        && !state.sent.contains(*key)
                })
                .map(|key| {
                    state.sent.insert(key.clone());
                    (state.sent.len(), body(&state.recent, &record.line))
                });
            state.recent.push_back(record.line.clone());
            if state.recent.len() > CONTEXT_RECORDS {
                state.recent.pop_front();
            }
            report
        };
        if let Some((index, body)) = report {
            self.send(index, body);
        }
    }

    /// Sends a report in the background, kept on disk until it is sent.
    fn send(&self, index: usize, body: String) {
        let name = format!("{}-{index}", self.session);
        let pending = self
            .pending
            .as_deref()
            .and_then(|directory| keep(directory, &name, &body));
        let url = self.url.clone();
        let sending = Arc::clone(&self.sending);
        *sending.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        let done = move |sending: &(Mutex<usize>, Condvar)| {
            *sending.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
            sending.1.notify_all();
        };
        let spawned = thread::Builder::new()
            .name("client-log-report".into())
            .spawn({
                let sending = Arc::clone(&sending);
                move || {
                    SENDING.set(true);
                    post(&url, body.as_bytes());
                    if let Some((path, _lock)) = pending {
                        let _ = fs::remove_file(path);
                    }
                    done(&sending);
                }
            });
        if spawned.is_err() {
            done(&sending);
        }
    }

    /// Waits, up to a few seconds, for the reports being sent.
    pub(crate) fn flush(&self) {
        let (count, sent) = &*self.sending;
        let count = count.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = sent.wait_timeout_while(count, WAIT, |count| *count > 0);
    }

    /// Sends, in the background, the reports of processes that ended before
    /// they could.
    pub(crate) fn send_pending(&self) {
        let Some(entries) = self
            .pending
            .as_deref()
            .and_then(|directory| fs::read_dir(directory).ok())
        else {
            return;
        };
        let paths: Vec<PathBuf> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "jsonl" || extension == "tmp")
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        let url = self.url.clone();
        let _ = thread::Builder::new()
            .name("client-log-report".into())
            .spawn(move || {
                SENDING.set(true);
                for path in paths {
                    let Ok(mut file) = File::open(&path) else {
                        continue;
                    };
                    // Its process is still keeping it, and sending it.
                    if let Err(TryLockError::WouldBlock) = file.try_lock() {
                        continue;
                    }
                    let mut body = Vec::new();
                    let read = file.read_to_end(&mut body);
                    // Claimed before it is sent, so each report goes once: another
                    // launch that opened it too finds it gone once it has the lock.
                    if !path.exists() || fs::remove_file(&path).is_err() {
                        continue;
                    }
                    // A `.tmp` report was still being written when its process ended.
                    let written = path
                        .extension()
                        .is_some_and(|extension| extension == "jsonl");
                    if written && read.is_ok() && !body.is_empty() {
                        post(&url, &body);
                    }
                }
            });
    }
}

/// The records before a critical one and that one, oldest dropped first to
/// fit the endpoint.
fn body(recent: &VecDeque<String>, critical: &str) -> String {
    let lines: Vec<&str> = recent
        .iter()
        .map(String::as_str)
        .chain([critical])
        .collect();
    let mut bytes: usize = lines.iter().map(|line| line.len()).sum();
    let mut start = 0;
    while bytes > MAX_BODY_BYTES && start + 1 < lines.len() {
        bytes -= lines[start].len();
        start += 1;
    }
    lines[start..].concat()
}

/// Keeps a report on disk, locked while this process sends it, so the next
/// launch sends it if this process ends first. It is written and locked under
/// another name, so no launch takes it before it is locked and whole.
fn keep(directory: &Path, name: &str, body: &str) -> Option<(PathBuf, File)> {
    create_private_dir(directory).ok()?;
    let writing = directory.join(format!("{name}.tmp"));
    let path = directory.join(format!("{name}.jsonl"));
    let mut file = private().write(true).create_new(true).open(&writing).ok()?;
    if file.lock().is_err()
        || file.write_all(body.as_bytes()).is_err()
        || fs::rename(&writing, &path).is_err()
    {
        let _ = fs::remove_file(&writing);
        return None;
    }
    Some((path, file))
}

/// Posts one report. A report that cannot be sent is dropped: reporting must
/// never fail the app or log about itself.
fn post(url: &str, body: &[u8]) {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(SEND_TIMEOUT))
        .build();
    let _ = ureq::Agent::new_with_config(config)
        .post(url)
        .content_type("text/plain")
        .send(body);
}
