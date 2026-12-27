//! The private socket the runtime listens on, as
//! `packages/multibots-runtime/src/connect.ts` describes it: a line of JSON for
//! each message, once both ends have proven they know the token in the data
//! folder.

use std::{
    collections::HashMap,
    fmt,
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail};
use futures::channel::{mpsc, oneshot};
use hmac::{Hmac, KeyInit as _, Mac as _};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader, ReadHalf, WriteHalf,
};

use crate::protocol::{Change, PROTOCOL, RuntimeState};

/// The runtime's data folder, or `MULTIBOTS_HOME`, so more runtimes run beside
/// the first.
pub fn data_folder() -> PathBuf {
    if let Some(home) = set("MULTIBOTS_HOME") {
        return home;
    }
    let base = if cfg!(target_os = "macos") {
        user_home().join("Library/Application Support")
    } else if cfg!(windows) {
        set("APPDATA").unwrap_or_else(|| user_home().join("AppData/Roaming"))
    } else {
        set("XDG_CONFIG_HOME").unwrap_or_else(|| user_home().join(".config"))
    };
    base.join("OpenBots")
}

pub(crate) fn set(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn user_home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A named pipe of a data folder's own.
pub(crate) fn pipe_name(of: &str, home: &Path) -> String {
    let name = home.to_string_lossy().to_lowercase();
    let hash = hex(&Sha256::digest(name.as_bytes()));
    format!(r"\\.\pipe\{of}-{}", &hash[..16])
}

/// Where the runtime of a data folder listens: a Unix socket in it, which only
/// the user reaches, or on Windows a named pipe, which others may open only to
/// read.
fn socket_path(home: &Path) -> PathBuf {
    if cfg!(windows) {
        pipe_name("multibots", home).into()
    } else {
        home.join("runtime.sock")
    }
}

/// What a runtime says to an app that connects.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub minimum: u32,
    pub version: String,
}

/// One end's proof that it knows the token, without sending it.
fn proof(token: &str, by: &str, theirs: &str, ours: &str) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("any key will do");
    mac.update(format!("multibots {by}\n{theirs}\n{ours}").as_bytes());
    mac
}

fn proven(expected: Hmac<Sha256>, given: &str) -> bool {
    let bytes: Option<Vec<u8>> = (0..given.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(given.get(at..at + 2)?, 16).ok())
        .collect();
    bytes.is_some_and(|bytes| expected.verify_slice(&bytes).is_ok())
}

/// The runtime speaks another protocol than the app: an older one, which an
/// update of the runtime fixes, or a newer one.
#[derive(Debug)]
pub struct Mismatch {
    pub runtime: Hello,
}

impl Mismatch {
    pub fn runtime_older(&self) -> bool {
        self.runtime.protocol < PROTOCOL
    }
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Hello { version, .. } = &self.runtime;
        if self.runtime_older() {
            write!(
                f,
                "Multibot's runtime {version} is older than this app needs."
            )
        } else {
            write!(
                f,
                "Multibot's runtime {version} needs a newer app. Choose Check for Updates in Multibot."
            )
        }
    }
}

impl std::error::Error for Mismatch {}

/// What the runtime tells the app as it happens.
#[derive(Debug)]
pub enum Event {
    State(Box<RuntimeState>),
    Change(Change),
    /// A page for the user to open in the browser, such as a sign-in.
    Open(String),
}

type Pending = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Result<Value>>>>>>;

/// The app's connection to the runtime. Dropping the last of its clones closes
/// it; its events end once it is closed, from either side.
#[derive(Clone)]
pub struct Connection {
    pub runtime: Hello,
    outgoing: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: Arc<AtomicU64>,
}

fn stopped() -> anyhow::Error {
    anyhow!("Multibot's runtime stopped.")
}

impl Connection {
    /// Connects to the runtime of a data folder once it has proven it is that
    /// runtime. One of another protocol answers `Mismatch`, though an older one
    /// may still be asked to update.
    pub async fn open(
        home: &Path,
        client: &str,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Event>, Option<Mismatch>)> {
        let opening = Self::shake(home, client);
        let (connection, events) = tokio::time::timeout(Duration::from_secs(5), opening)
            .await
            .map_err(|_| anyhow!("Multibot's runtime did not answer."))??;
        let Hello {
            minimum, protocol, ..
        } = connection.runtime;
        let mismatch = (protocol < PROTOCOL || minimum > PROTOCOL).then(|| Mismatch {
            runtime: connection.runtime.clone(),
        });
        Ok((connection, events, mismatch))
    }

    async fn shake(home: &Path, client: &str) -> Result<(Self, mpsc::UnboundedReceiver<Event>)> {
        let token = std::fs::read_to_string(home.join("runtime.token"))?;
        let token = token.trim();
        let path = socket_path(home);
        #[cfg(windows)]
        let socket = tokio::net::windows::named_pipe::ClientOptions::new().open(&path)?;
        #[cfg(unix)]
        let socket = tokio::net::UnixStream::connect(&path).await?;
        let (read, mut write) = tokio::io::split(socket);
        let mut read = BufReader::new(read);

        let mut random = [0; 32];
        getrandom::fill(&mut random).context("The system has no random numbers.")?;
        let ours = hex(&random);
        say(
            &mut write,
            &json!({ "challenge": ours, "client": client, "protocol": PROTOCOL }),
        )
        .await?;

        #[derive(Deserialize)]
        struct Answer {
            hello: Greeting,
        }
        #[derive(Deserialize)]
        struct Greeting {
            #[serde(flatten)]
            hello: Hello,
            #[serde(default)]
            challenge: String,
            #[serde(default)]
            proof: String,
        }
        let mut line = Vec::new();
        if read.read_until(b'\n', &mut line).await? == 0 {
            bail!("Multibot's runtime closed the connection.");
        }
        let Answer { hello } = serde_json::from_slice(&line)?;
        let theirs = &hello.challenge;
        if theirs.len() != ours.len()
            || !proven(proof(token, "runtime", &ours, theirs), &hello.proof)
        {
            bail!(
                "Something other than Multibot's runtime answered at {}.",
                path.display()
            );
        }
        let ours = hex(&proof(token, "gui", theirs, &ours).finalize().into_bytes());
        say(&mut write, &json!({ "proof": ours })).await?;

        let (outgoing, lines) = mpsc::unbounded();
        let (events, heard) = mpsc::unbounded();
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        tokio::spawn(run(read, write, lines, events, pending.clone()));
        let connection = Self {
            runtime: hello.hello,
            outgoing,
            pending,
            next: Arc::default(),
        };
        Ok((connection, heard))
    }

    /// Asks the runtime for one of its methods (`Runtime` in protocol.ts).
    pub fn ask<T: DeserializeOwned>(
        &self,
        method: &str,
        args: Value,
    ) -> impl Future<Output = Result<T>> + Send + use<T> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        let sent = self
            .pending
            .lock()
            .unwrap()
            .as_mut()
            .map(|pending| pending.insert(id, answer))
            .is_some()
            && self
                .outgoing
                .unbounded_send(json!({ "id": id, "method": method, "args": args }).to_string())
                .is_ok();
        let method = method.to_owned();
        async move {
            if !sent {
                return Err(stopped());
            }
            let value = answered.await.map_err(|_| stopped())??;
            serde_json::from_value(value)
                .with_context(|| format!("Multibot's runtime answered {method} unexpectedly"))
        }
    }
}

async fn say(write: &mut (impl AsyncWrite + Unpin), message: &Value) -> std::io::Result<()> {
    write.write_all(format!("{message}\n").as_bytes()).await?;
    write.flush().await
}

/// Sends what is asked and hands on what is said, until either end closes.
async fn run<S: AsyncRead + AsyncWrite>(
    mut read: BufReader<ReadHalf<S>>,
    mut write: WriteHalf<S>,
    mut lines: mpsc::UnboundedReceiver<String>,
    events: mpsc::UnboundedSender<Event>,
    pending: Pending,
) {
    use futures::StreamExt as _;

    let sending = async {
        while let Some(line) = lines.next().await {
            write.write_all(line.as_bytes()).await?;
            write.write_all(b"\n").await?;
            write.flush().await?;
        }
        anyhow::Ok(())
    };
    let hearing = async {
        #[derive(Deserialize)]
        struct Said {
            id: Option<u64>,
            #[serde(default)]
            result: Value,
            error: Option<String>,
            event: Option<String>,
            #[serde(default)]
            value: Value,
        }
        let mut line = Vec::new();
        while read.read_until(b'\n', &mut line).await? > 0 {
            let said: Said = serde_json::from_slice(&line)?;
            line.clear();
            if let Some(event) = said.event {
                let event = match event.as_str() {
                    "state" => Event::State(serde_json::from_value(said.value)?),
                    "change" => Event::Change(serde_json::from_value(said.value)?),
                    "open" => Event::Open(serde_json::from_value(said.value)?),
                    _ => continue,
                };
                if events.unbounded_send(event).is_err() {
                    break;
                }
            } else if let Some(id) = said.id {
                let waiter = pending
                    .lock()
                    .unwrap()
                    .as_mut()
                    .and_then(|pending| pending.remove(&id));
                if let Some(waiter) = waiter {
                    let _ = waiter.send(match said.error {
                        Some(error) => Err(anyhow!(error)),
                        None => Ok(said.result),
                    });
                }
            }
        }
        anyhow::Ok(())
    };
    let ended = tokio::select! {
        ended = sending => ended,
        ended = hearing => ended,
    };
    if let Err(error) = ended {
        eprintln!("The connection to Multibot's runtime ended: {error:#}");
    }
    // Those still waiting hear that it stopped, and no more are taken.
    pending.lock().unwrap().take();
}
