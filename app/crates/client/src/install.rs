//! Getting the runtime going, as `packages/multibots-runtime/src/install.ts`
//! does for Multiwork: the one running for the data folder, else the installed
//! one started, else one installed from the release catalog and started.

use std::{
    collections::HashSet,
    fs,
    io::{Read as _, Write as _},
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, anyhow, bail};
use flate2::read::GzDecoder;
use futures::channel::mpsc;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tokio::{process::Command, time::sleep};

use crate::{
    connect::{Connection, Event, data_folder, set, user_home},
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
}

pub struct Options {
    /// The app, by name, as the runtime logs it.
    pub client: String,
    /// The channel to install from, and to update a runtime from that is older
    /// than the app needs.
    pub channel: &'static str,
    /// Whether a downloaded runtime must carry our signature: in every release
    /// of the app; builds from source take what the catalog has.
    pub verify: bool,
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
fn installed() -> Option<PathBuf> {
    let found = if cfg!(windows) {
        let command = fs::read_to_string(install_folder().join("bin/multibots.cmd")).ok()?;
        PathBuf::from(command.strip_prefix("@\"")?.split('"').next()?)
    } else if set("MULTIBOTS_INSTALL").is_some() {
        fs::read_link(install_folder().join("bin/multibots")).ok()?
    } else {
        fs::read_link(user_home().join(".local/bin/multibots")).ok()?
    };
    found.exists().then_some(found)
}

fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    command
}
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What a program printed; one that fails throws with what it said.
async fn output(command: &mut Command, limit: Duration) -> Result<String> {
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| anyhow!("It took longer than {} seconds.", limit.as_secs()))??;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(if said.is_empty() {
        anyhow!("It ended with {}.", output.status)
    } else {
        anyhow!(said)
    })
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

/// Connects to the runtime, waiting for one of the app's protocol to listen: an
/// older one may still be at work, as it hands over to the release it updates
/// to.
async fn reach(home: &Path, client: &str, limit: Duration) -> Result<Connected> {
    let (since, started) = (SystemTime::now(), Instant::now());
    loop {
        let error = match Connection::open(home, client).await {
            Ok((connection, events, None)) => return Ok((connection, events)),
            Ok((_, _, Some(mismatch))) if !mismatch.runtime_older() => bail!(mismatch),
            Ok((_, _, Some(mismatch))) => anyhow!(mismatch),
            Err(error) => error,
        };
        if let Some(reason) = failed_since(home, since, started.elapsed()) {
            bail!("Multibots' runtime didn't start: {reason}");
        }
        if started.elapsed() > limit {
            return Err(error);
        }
        sleep(Duration::from_millis(250)).await;
    }
}

/// The app's runtime, registered to start at login unless it is a runtime of
/// one's own.
pub async fn ensure(options: &Options, progress: impl Fn(Progress)) -> Result<Connected> {
    let home = data_folder();
    let minute = Duration::from_secs(60);
    progress(Progress::Connecting);
    if let Ok((connection, events, mismatch)) = Connection::open(&home, &options.client).await {
        let Some(mismatch) = mismatch else {
            return Ok((connection, events));
        };
        if !mismatch.runtime_older() || !options.runtime.is_empty() {
            bail!(mismatch);
        }
        progress(Progress::Updating);
        // It moves to the release it finds at once, as an app that can't use
        // this one asked.
        let ask = json!([{ "channel": options.channel, "protocol": PROTOCOL }]);
        connection.ask::<serde_json::Value>("update", ask).await?;
        return reach(&home, &options.client, 10 * minute).await;
    }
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
        command.creation_flags(CREATE_NO_WINDOW);
        #[cfg(unix)]
        command.process_group(0);
        command
            .spawn()
            .with_context(|| format!("{program} couldn't be run"))?;
        return reach(&home, &options.client, minute).await;
    }
    if installed().is_none() {
        install(options, &progress).await?;
    }
    progress(Progress::Starting);
    let runtime = installed().ok_or_else(|| anyhow!("Multibots' runtime isn't installed."))?;
    output(quiet(runtime).arg("up"), 2 * minute).await?;
    reach(&home, &options.client, minute).await
}

#[derive(Deserialize)]
struct Catalog {
    version: String,
    assets: Vec<Asset>,
}
#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    url: String,
    sha256: String,
    size: u64,
}

/// Installs the catalog's newest release: checks the archive's checksum,
/// unpacks and checks it, then has that runtime install itself from it.
async fn install(options: &Options, progress: &impl Fn(Progress)) -> Result<()> {
    let target = TARGET.ok_or_else(|| {
        anyhow!(
            "Multibots' runtime has no release for {} on {} yet.",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let downloads = std::env::var("MULTIBOTS_DOWNLOADS")
        .unwrap_or_else(|_| "https://downloads.wrkrsh.com".to_owned());
    let folder = tempfile::Builder::new()
        .prefix("multibots-runtime-")
        .tempdir()?;
    let (archive, unpacked) = (
        folder.path().join("release.tar.gz"),
        folder.path().join("release"),
    );

    let catalog = {
        let url = format!("{downloads}/{PRODUCT}/channels/{}.json", options.channel);
        let downloads = downloads.clone();
        tokio::task::spawn_blocking(move || {
            fetch(&url)
                .map_err(|error| offline(error, &downloads))?
                .read_json::<Catalog>()
                .context("The release catalog can't be read")
        })
        .await??
    };
    let name = format!("{PRODUCT}-{}-{target}.tar.gz", catalog.version);
    let asset = catalog
        .assets
        .iter()
        .find(|asset| asset.name == name)
        .cloned()
        .ok_or_else(|| {
            anyhow!(
                "Multibots' runtime {} has no release for this computer.",
                catalog.version
            )
        })?;

    let total = asset.size;
    let (told, mut received) = tokio::sync::watch::channel(0);
    let mut download = {
        let archive = archive.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut body = fetch(&asset.url)
                .map_err(|error| offline(error, &downloads))?
                .into_reader();
            let (mut hash, mut kept) = (Sha256::new(), fs::File::create(&archive)?);
            let mut chunk = vec![0; 128 * 1024];
            let mut received = 0;
            loop {
                let length = body.read(&mut chunk)?;
                if length == 0 {
                    break;
                }
                hash.update(&chunk[..length]);
                kept.write_all(&chunk[..length])?;
                received += length as u64;
                told.send_replace(received);
            }
            let found: String = hash
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            if found != asset.sha256 {
                bail!("The runtime's download is not the one released. Try again.");
            }
            Ok(())
        })
    };
    loop {
        tokio::select! {
            done = &mut download => break done??,
            Ok(()) = received.changed() => {
                let received = *received.borrow_and_update();
                progress(Progress::Downloading { received, total });
            }
        }
    }

    progress(Progress::Installing);
    {
        let (archive, unpacked, version) =
            (archive.clone(), unpacked.clone(), catalog.version.clone());
        tokio::task::spawn_blocking(move || unpack(&archive, &unpacked, &version)).await??;
    }
    verify(&unpacked, &catalog.version, options.verify).await?;
    output(
        quiet(unpacked.join(EXECUTABLE))
            .arg("install")
            .arg(&archive),
        Duration::from_secs(120),
    )
    .await?;
    Ok(())
}

fn fetch(url: &str) -> Result<ureq::Body, ureq::Error> {
    ureq::get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .build()
        .call()
        .map(|response| response.into_body())
}

fn offline(error: ureq::Error, downloads: &str) -> anyhow::Error {
    match error {
        ureq::Error::StatusCode(status) => anyhow!("The runtime's download answered {status}."),
        _ => anyhow!(
            "Multibots couldn't reach {} to install its runtime. Check that this computer is online, then try again.",
            downloads.trim_start_matches("https://")
        ),
    }
}

/// Unpacks a release into `folder`, which it makes: plain files and folders
/// only, each inside it. Anything else, such as a link, refuses the whole
/// archive before a file is written.
fn unpack(archive: &Path, folder: &Path, version: &str) -> Result<()> {
    let refuse = |why: String| anyhow!("Multibots' runtime {version} can't be installed: {why}");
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
        verify_signature(&file).await?;
    }
    let reported = output(quiet(&file).arg("--version"), Duration::from_secs(60))
        .await
        .unwrap_or_else(|error| error.to_string());
    if reported != format!("multibots {version}") {
        bail!("Multibots' runtime {version} cannot run here: {reported}");
    }
    Ok(())
}

/// Our Developer ID team on macOS; on Windows a valid, timestamped signature by
/// the publisher that signed this app. Linux has only the catalog's checksum.
async fn verify_signature(file: &Path) -> Result<()> {
    let limit = Duration::from_secs(120);
    let ours = if cfg!(target_os = "macos") {
        let ours = r#"-R=anchor apple generic and certificate leaf[subject.OU] = "XXNRV4ZNU8""#;
        output(
            quiet("codesign")
                .args(["--verify", "--strict", ours])
                .arg(file),
            limit,
        )
        .await
        .is_ok()
    } else if cfg!(windows) {
        let script = [
            "$name = { param($s) $s.SignerCertificate.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false) }",
            "$theirs = Get-AuthenticodeSignature -LiteralPath $env:MULTIBOTS_SIGNED",
            "$ours = Get-AuthenticodeSignature -LiteralPath $env:MULTIBOTS_SIGNER",
            "if ($theirs.Status -eq 'Valid' -and $ours.Status -eq 'Valid' -and $theirs.TimeStamperCertificate -and [string]::Equals((& $name $theirs), (& $name $ours), [StringComparison]::Ordinal)) { 'ours' }",
        ]
        .join("; ");
        output(
            quiet("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .env("MULTIBOTS_SIGNED", file)
                .env("MULTIBOTS_SIGNER", std::env::current_exe()?),
            limit,
        )
        .await
        .is_ok_and(|said| said == "ours")
    } else {
        true
    };
    if !ours {
        bail!("The downloaded runtime does not carry Multibots' signature.");
    }
    Ok(())
}
