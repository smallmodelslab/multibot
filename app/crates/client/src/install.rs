//! Getting the runtime going, as `packages/multibots-runtime/src/install.ts`
//! does for Multiwork: the one running for the data folder, else the installed
//! one started, else one installed from the release catalog and started.

use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, anyhow, bail};
use flate2::read::GzDecoder;
use futures::{StreamExt as _, channel::mpsc};
use semver::Version;
use serde::Deserialize;
use serde_json::json;
use tokio::{process::Command, time::sleep};

use crate::{
    catalog::{Release, Transfer, check_signature, newest, output, published, quiet},
    connect::{Connection, Event, Mismatch, data_folder, set, user_home},
    protocol::PROTOCOL,
};

const PRODUCT: &str = "multibots-runtime";
const EXECUTABLE: &str = if cfg!(windows) {
    "multibots.exe"
} else {
    "multibots"
};

/// The release this computer runs; none for others, such as Arm Linux.
const TARGET: Option<&str> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("aarch64-apple-darwin")
} else if cfg!(target_os = "macos") {
    Some("x86_64-apple-darwin")
} else if cfg!(windows) {
    Some("x86_64-pc-windows-msvc")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("x86_64-unknown-linux-gnu")
} else {
    None
};

/// What getting the runtime going is doing, for the window to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    Connecting,
    Downloading { received: u64, total: u64 },
    Installing,
    Starting,
    Updating,
    WaitingForIdle,
}

pub struct Options {
    /// The app, by name, as the runtime logs it.
    pub client: String,
    /// The channel to install from when a build from source has no runtime.
    pub channel: &'static str,
    /// The signed app's own release. Builds from source take the channel's latest.
    pub release: Option<&'static str>,
    /// A runtime to run in place of the installed one, as development runs the
    /// source: its command, never installed or registered to start at login.
    pub runtime: Vec<String>,
}

fn install_folder() -> PathBuf {
    if let Some(folder) = set("MULTIBOTS_INSTALL") {
        return folder;
    }
    let base = if cfg!(target_os = "macos") {
        user_home().join("Library/Application Support")
    } else if cfg!(windows) {
        set("LOCALAPPDATA").unwrap_or_else(|| user_home().join("AppData/Local"))
    } else {
        set("XDG_DATA_HOME").unwrap_or_else(|| user_home().join(".local/share"))
    };
    base.join(PRODUCT)
}

/// The executable the runtime's command on the PATH leads to: a link's target,
/// or the one the .cmd names on Windows.
fn command_target() -> Option<PathBuf> {
    if cfg!(windows) {
        let command = fs::read_to_string(command_path()).ok()?;
        Some(PathBuf::from(
            command.strip_prefix("@\"")?.split_once('"')?.0,
        ))
    } else {
        fs::read_link(command_path()).ok()
    }
}

fn command_path() -> PathBuf {
    if cfg!(windows) {
        install_folder().join("bin/multibots.cmd")
    } else if set("MULTIBOTS_INSTALL").is_some() {
        install_folder().join("bin/multibots")
    } else {
        user_home().join(".local/bin/multibots")
    }
}

fn installed() -> Option<PathBuf> {
    command_target().filter(|target| target.exists())
}

fn release_at(target: &Path, versions: &Path) -> Option<Version> {
    let folder = target.parent()?;
    if target.file_name()? != EXECUTABLE || folder.parent()? != versions {
        return None;
    }
    Version::parse(folder.file_name()?.to_str()?).ok()
}

/// The command may already point to a release between the one running
/// and this app's. Match linked() in the runtime's release.ts.
fn linked(versions: &Path, current: &Version) -> Option<Version> {
    if let Some(target) = command_target() {
        match fs::canonicalize(&target) {
            Ok(path) => return release_at(&path, &fs::canonicalize(versions).ok()?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // A dangling link is ours to repair only if it named a release.
                release_at(&target, versions)?;
            }
            Err(_) => return None,
        }
    } else if !fs::symlink_metadata(command_path())
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return None;
    }
    // The service can outlive a lost command. Its last successful start
    // identifies the installation even when there is no link to follow.
    let healthy = fs::read_to_string(install_folder().join("healthy")).ok()?;
    let running = current.to_string();
    (healthy.trim() == running && versions.join(running).join(EXECUTABLE).is_file())
        .then(|| current.clone())
}

/// Why the runtime failed to start since `since`, or 10 seconds after it, by
/// which one that failed before has had time to start.
fn failed_since(home: &Path, since: SystemTime, waited: Duration) -> Option<String> {
    #[derive(Deserialize)]
    struct Failed {
        at: f64,
        reason: String,
    }
    let failed = fs::read(home.join("runtime-failed.json")).ok()?;
    let Failed { at, reason } = serde_json::from_slice(&failed).ok()?;
    let since = since.duration_since(UNIX_EPOCH).ok()?.as_millis() as f64;
    (at >= since || waited > Duration::from_secs(10)).then_some(reason)
}

type Connected = (Connection, mpsc::UnboundedReceiver<Event>);

/// Wait for startup or the release being replaced to finish its work.
/// Recheck compatibility as soon as a different release takes over.
async fn reach(
    home: &Path,
    client: &str,
    leaving: Option<&str>,
) -> Result<(Connection, mpsc::UnboundedReceiver<Event>, Option<Mismatch>)> {
    let (since, started) = (SystemTime::now(), Instant::now());
    let limit = Duration::from_secs(if leaving.is_some() { 600 } else { 60 });
    loop {
        let error = match Connection::open(home, client).await {
            Ok((_, _, Some(mismatch))) if leaving == Some(&mismatch.runtime.version) => {
                anyhow!(mismatch)
            }
            Ok(opened) => return Ok(opened),
            Err(error) => error,
        };
        if let Some(reason) = failed_since(home, since, started.elapsed()) {
            bail!("Multibot's runtime didn't start: {reason}");
        }
        if started.elapsed() > limit {
            return Err(error);
        }
        sleep(Duration::from_millis(250)).await;
    }
}

/// The app's runtime, registered to start at login unless it is a runtime of
/// one's own.
pub async fn ensure(
    options: &Options,
    switch_from: Option<&str>,
    progress: impl Fn(Progress),
) -> Result<Connected> {
    let home = data_folder();
    progress(Progress::Connecting);
    let (connection, mut events, mismatch) = match Connection::open(&home, &options.client).await {
        Ok(opened) => opened,
        Err(_) => {
            start(options, &progress).await?;
            reach(&home, &options.client, None).await?
        }
    };
    let Some(mismatch) = mismatch else {
        return Ok((connection, events));
    };
    if !mismatch.runtime_older() || !options.runtime.is_empty() {
        bail!(mismatch);
    }
    let running = &mismatch.runtime.version;
    let leaving = if options.release.is_some() {
        // An older protocol must respect the same channel choice, rollback
        // markers and active threads as a compatible runtime missing features.
        match catch_up(options, running, switch_from == Some(running), &progress).await? {
            CatchUp::Staged => progress(Progress::WaitingForIdle),
            CatchUp::AnotherChannel(change) => bail!(change),
            CatchUp::Rejected => bail!(Rejected),
            CatchUp::Current | CatchUp::Unmanaged => bail!(mismatch),
        }
        // The service closes our connection when its last thread finishes.
        // Only time out starting its replacement, not the work still running.
        while events.next().await.is_some() {}
        None
    } else {
        // Source builds don't have a paired release. Ask the runtime for
        // an update on the channel it already follows.
        progress(Progress::Updating);
        let channel = channel(&Version::parse(running)?).to_lowercase();
        let ask = json!([{ "channel": channel, "protocol": PROTOCOL }]);
        connection.ask::<serde_json::Value>("update", ask).await?;
        Some(running.as_str())
    };
    drop(connection);
    let (connection, events, mismatch) = reach(&home, &options.client, leaving).await?;
    if let Some(mismatch) = mismatch {
        if options.release.is_some_and(rejected) && mismatch.runtime_older() {
            bail!(Rejected);
        }
        bail!(mismatch);
    }
    Ok((connection, events))
}

/// The command can be missing after a failed release was rolled back.
/// A fresh launch should offer app updates without reinstalling it in a loop.
#[derive(Debug)]
pub struct Rejected;

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This runtime couldn't start. Install a newer Multibot release.")
    }
}

impl std::error::Error for Rejected {}

fn rejected(app: &str) -> bool {
    install_folder()
        .join("versions")
        .join(format!("{app}.rejected"))
        .exists()
}

async fn start(options: &Options, progress: &impl Fn(Progress)) -> Result<()> {
    if let [program, args @ ..] = options.runtime.as_slice() {
        progress(Progress::Starting);
        let mut command = Command::new(program);
        command
            .args(args)
            .arg("run")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        command.creation_flags(crate::catalog::CREATE_NO_WINDOW);
        #[cfg(unix)]
        command.process_group(0);
        command
            .spawn()
            .with_context(|| format!("{program} couldn't be run"))?;
        return Ok(());
    }
    if installed().is_none() {
        let release = match options.release {
            Some(app) if rejected(app) => bail!(Rejected),
            Some(app) => published(PRODUCT, &Version::parse(app)?).await?,
            None => newest(PRODUCT, options.channel).await?,
        };
        install(&release, options.release.is_some(), progress).await?;
    }
    progress(Progress::Starting);
    let runtime = installed().ok_or_else(|| anyhow!("Multibot's runtime isn't installed."))?;
    output(quiet(runtime).arg("up"), Duration::from_secs(120)).await?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct ChannelChange {
    pub running: String,
    pub from: &'static str,
    pub to: &'static str,
}

impl std::fmt::Display for ChannelChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Multibot needs a newer runtime than {} to connect.",
            self.running
        )
    }
}

impl std::error::Error for ChannelChange {}

fn channel(version: &Version) -> &'static str {
    if version.pre.starts_with("nightly.") {
        "Nightly"
    } else {
        "Stable"
    }
}

pub enum CatchUp {
    Current,
    Unmanaged,
    AnotherChannel(ChannelChange),
    Rejected,
    Staged,
}

pub fn interrupted(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<Transfer>(),
        Some(Transfer::Interrupted(_))
    )
}

pub fn failure_hint(error: &anyhow::Error) -> &'static str {
    match error.downcast_ref::<Transfer>() {
        Some(Transfer::InvalidSource(message)) => message,
        _ => "Couldn't install the runtime. Check for a newer Multibot release.",
    }
}

/// A newer window can need features (like board prompts) added within the
/// same protocol. Stage its matching runtime without asking the running one
/// to stop. The service switches over once all threads are idle.
pub async fn catch_up(
    options: &Options,
    running: &str,
    change_channel: bool,
    progress: impl Fn(Progress),
) -> Result<CatchUp> {
    let Some(app) = options.release else {
        return Ok(CatchUp::Unmanaged);
    };
    if !options.runtime.is_empty() || running == "0.0.0" {
        return Ok(CatchUp::Unmanaged);
    }
    let version = Version::parse(app)?;
    let current = Version::parse(running)?;
    if version <= current {
        return Ok(CatchUp::Current);
    }
    let versions = install_folder().join("versions");
    let linked = linked(&versions, &current);
    // Match the app that's running. Picking a different channel for the
    // next app update mustn't move the service to that channel.
    if linked
        .as_ref()
        .is_some_and(|next| next > &current && channel(&current) != channel(next))
    {
        // Already switching channels. Recheck when that release takes over.
        return Ok(CatchUp::Staged);
    }
    if linked.as_ref().is_none_or(|next| next <= &version) && rejected(app) {
        return Ok(CatchUp::Rejected);
    }
    let Some(linked) = linked else {
        return Ok(CatchUp::Unmanaged);
    };
    if linked >= version {
        return Ok(CatchUp::Staged);
    }
    let to = channel(&version);
    if !change_channel
        && let Some(from) = [channel(&current), channel(&linked)]
            .into_iter()
            .find(|from| *from != to)
    {
        return Ok(CatchUp::AnotherChannel(ChannelChange {
            running: running.to_owned(),
            from,
            to,
        }));
    }
    progress(Progress::Updating);
    let release = published(PRODUCT, &version).await?;
    install(&release, true, &progress).await?;
    Ok(CatchUp::Staged)
}

/// Check the archive's checksum, unpack and verify it, then have that runtime
/// install itself. Its installer identifies the release by the archive name.
async fn install(release: &Release, signed: bool, progress: &impl Fn(Progress)) -> Result<()> {
    let target = TARGET.ok_or_else(|| {
        anyhow!(
            "Multibot's runtime has no release for {} on {} yet.",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let folder = tempfile::Builder::new()
        .prefix("multibots-runtime-")
        .tempdir()?;
    let version = release.version.as_str();
    Version::parse(version)?;
    let name = format!("{PRODUCT}-{version}-{target}.tar.gz");
    let archive = folder.path().join(&name);
    let unpacked = folder.path().join("release");
    let asset = release
        .asset(&name)
        .ok_or_else(|| anyhow!("Multibot's runtime {version} has no release for this computer."))?;
    asset
        .download(&archive, |received, total| {
            progress(Progress::Downloading { received, total });
        })
        .await?;

    progress(Progress::Installing);
    {
        let (archive, unpacked, version) = (archive.clone(), unpacked.clone(), version.to_owned());
        tokio::task::spawn_blocking(move || unpack(&archive, &unpacked, &version)).await??;
    }
    verify(&unpacked, version, signed).await?;
    let mut command = quiet(unpacked.join(EXECUTABLE));
    command.arg("install").arg(&archive).arg("--automatic");
    output(&mut command, Duration::from_secs(120)).await?;
    Ok(())
}

/// Unpacks a release into `folder`, which it makes: plain files and folders
/// only, each inside it. Anything else, such as a link, refuses the whole
/// archive before a file is written.
fn unpack(archive: &Path, folder: &Path, version: &str) -> Result<()> {
    let refuse = |why: String| anyhow!("Multibot's runtime {version} can't be installed: {why}");
    let open = || -> Result<_> { Ok(tar::Archive::new(GzDecoder::new(fs::File::open(archive)?))) };
    let mut paths = HashSet::new();
    for entry in open()?.entries()? {
        let entry = entry?;
        let path = entry.path()?.into_owned();
        let name = path.display();
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(refuse(format!("{name} is not a file or a folder.")));
        }
        let inside = path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if !inside || path.to_string_lossy().contains('\\') {
            return Err(refuse(format!("{name} is outside the release.")));
        }
        if kind.is_file() && !paths.insert(path.clone()) {
            return Err(refuse(format!("{name} is in it twice.")));
        }
    }
    fs::create_dir_all(folder)?;
    let mut archive = open()?;
    archive.set_preserve_mtime(false);
    archive.unpack(folder)?;
    Ok(())
}

/// Checks a release before it is run: only plain files and folders, the runtime
/// carrying our signature when `signed`, and running here as `version`. It
/// checks the rest of what it carries as it installs itself.
async fn verify(folder: &Path, version: &str, signed: bool) -> Result<()> {
    let file = folder.join(EXECUTABLE);
    if signed {
        check_signature(&file).await?;
    }
    let reported = output(quiet(&file).arg("--version"), Duration::from_secs(60))
        .await
        .unwrap_or_else(|error| error.to_string());
    if reported != format!("multibots {version}") {
        bail!("Multibot's runtime {version} cannot run here: {reported}");
    }
    Ok(())
}
