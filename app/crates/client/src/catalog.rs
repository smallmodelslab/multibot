//! What is released at downloads.wrkrsh.com, checked as it is downloaded.

use std::{
    fs,
    io::{Read as _, Write as _},
    path::Path,
    process::Stdio,
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use tokio::process::Command;

use crate::connect::hex;
use Transfer::{Interrupted, InvalidSource};

/// A failed transfer can be retried. A missing release, local I/O error or
/// failed signature check shouldn't cause another download.
#[derive(Debug)]
pub(crate) enum Transfer {
    Interrupted(String),
    InvalidSource(&'static str),
}

impl std::fmt::Display for Transfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Interrupted(message) => message,
            InvalidSource(message) => message,
        })
    }
}

impl std::error::Error for Transfer {}

/// Where releases are, or `MULTIBOTS_DOWNLOADS`.
fn origin() -> String {
    std::env::var("MULTIBOTS_DOWNLOADS")
        .unwrap_or_else(|_| "https://downloads.wrkrsh.com".to_owned())
}

/// A channel's newest release.
#[derive(Deserialize)]
pub struct Release {
    pub version: String,
    assets: Vec<Asset>,
}
#[derive(Clone, Deserialize)]
pub struct Asset {
    name: String,
    url: String,
    sha256: String,
    size: u64,
}

/// What a product's channel has released last.
pub async fn newest(product: &str, channel: &str) -> Result<Release> {
    catalog(format!("{}/{product}/channels/{channel}.json", origin())).await
}

/// The release shipped alongside a particular app, even if the channel has moved on.
pub async fn published(product: &str, version: &semver::Version) -> Result<Release> {
    let release = catalog(format!(
        "{}/{product}/releases/{version}/release.json",
        origin()
    ))
    .await?;
    if release.version != version.to_string() {
        bail!("The catalog doesn't name {product} {version}.");
    }
    Ok(release)
}

async fn catalog(url: String) -> Result<Release> {
    tokio::task::spawn_blocking(move || {
        let bytes = match fetch(&url, 0)?.body_mut().read_to_vec() {
            Ok(bytes) => bytes,
            Err(error @ ureq::Error::BodyExceedsLimit(_)) => return Err(error.into()),
            Err(error) => {
                return Err(error).context(Interrupted(
                    "The release catalog download was interrupted.".into(),
                ));
            }
        };
        serde_json::from_slice(&bytes).context("The release catalog can't be read")
    })
    .await?
}

impl Release {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

impl Asset {
    /// Downloads it to `file`, telling how much of how much it has.
    pub async fn download(&self, file: &Path, progress: impl Fn(u64, u64)) -> Result<()> {
        progress(0, self.size);
        let (told, mut received) = tokio::sync::watch::channel(0);
        let (asset, file) = (self.clone(), file.to_owned());
        let mut download = tokio::task::spawn_blocking(move || {
            asset.fetch(&file, |bytes| {
                told.send_replace(bytes);
            })
        });
        loop {
            tokio::select! {
                done = &mut download => return done?,
                Ok(()) = received.changed() => progress(*received.borrow_and_update(), self.size),
            }
        }
    }

    fn fetch(&self, file: &Path, received: impl Fn(u64)) -> Result<()> {
        let response = fetch(&self.url, 0)?;
        let resumable = response
            .headers()
            .get("Accept-Ranges")
            .is_some_and(|v| v == "bytes");
        let mut body = response.into_body().into_reader();
        let (mut hash, mut kept) = (Sha256::new(), fs::File::create(file)?);
        let mut chunk = vec![0; 128 * 1024];
        let (mut bytes, mut start, mut resumes) = (0, 0, 0);
        loop {
            let length = match body.read(&mut chunk) {
                Ok(0) if bytes == self.size => break,
                Ok(n) if n > 0 => n,
                // The timeout applies to the whole request. Keep the downloaded
                // prefix of a slow transfer, but only retry if it made progress.
                _ if resumable && bytes > start && bytes < self.size && resumes < 2 => {
                    start = bytes;
                    resumes += 1;
                    let response = fetch(&self.url, start)?;
                    let range = format!("bytes {start}-{}/{}", self.size - 1, self.size);
                    if response.status() != 206
                        || !response
                            .headers()
                            .get("Content-Range")
                            .is_some_and(|v| v == range.as_str())
                    {
                        // The server may have ignored Range. Discard the
                        // partial file and let the next attempt start fresh.
                        bail!(Interrupted(
                            "The download couldn't resume. Try again.".into()
                        ));
                    }
                    body = response.into_body().into_reader();
                    continue;
                }
                Err(error) => {
                    return Err(error).context(Interrupted("The download was interrupted.".into()));
                }
                _ => bail!(Interrupted("The download ended early.".into())),
            };
            if bytes + length as u64 > self.size {
                bail!("The download is larger than the release catalog says.");
            }
            hash.update(&chunk[..length]);
            kept.write_all(&chunk[..length])?;
            bytes += length as u64;
            received(bytes);
        }
        if hex(&hash.finalize()) != self.sha256 {
            bail!("The download is not the one released. Try again.");
        }
        Ok(())
    }
}

fn fetch(url: &str, start: u64) -> Result<ureq::http::Response<ureq::Body>> {
    let mut request = ureq::get(url).header("Accept-Encoding", "identity");
    if start > 0 {
        request = request.header("Range", format!("bytes={start}-"));
    }
    let response = request
        .config()
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .build()
        .call();
    match response {
        Ok(response) => Ok(response),
        Err(ureq::Error::StatusCode(status)) => {
            let message = format!("The download answered {status}.");
            if status >= 500
                || matches!(status, 408 | 429)
                || (start > 0 && matches!(status, 412 | 416))
            {
                bail!(Interrupted(message));
            }
            Err(anyhow!(message))
        }
        Err(ureq::Error::BadUri(_) | ureq::Error::Http(_) | ureq::Error::InvalidProxyUrl) => {
            bail!(InvalidSource(
                "Check the Multibot download address and proxy settings."
            ))
        }
        Err(ureq::Error::Io(ref error))
            if matches!(
                error.kind(),
                std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput
            ) =>
        {
            bail!(InvalidSource(
                "Multibot couldn't verify the download connection."
            ))
        }
        Err(
            error @ (ureq::Error::Io(_)
            | ureq::Error::Timeout(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::BodyStalled),
        ) => Err(error).context(Interrupted(
            "Multibot couldn't reach the download server. Check your connection and try again."
                .into(),
        )),
        Err(ureq::Error::Tls(_) | ureq::Error::Rustls(_)) => {
            bail!(InvalidSource(
                "Multibot couldn't verify the download connection."
            ))
        }
        Err(_) => bail!(InvalidSource(
            "The download server sent an invalid response."
        )),
    }
}

/// A program run out of sight, which ends with the app.
pub(crate) fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    command
}
#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What a program printed; one that fails throws with what it said.
pub(crate) async fn output(command: &mut Command, limit: Duration) -> Result<String> {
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

/// Whether what was downloaded is ours: signed by our Developer ID team on
/// macOS, and on Windows with a timestamp by the publisher that signed this
/// app. Linux has only the catalog's checksum.
pub(crate) async fn check_signature(file: &Path) -> Result<()> {
    let limit = Duration::from_secs(120);
    let ours = if cfg!(target_os = "macos") {
        let ours = r#"-R=anchor apple generic and certificate leaf[subject.OU] = "XXNRV4ZNU8""#;
        output(
            quiet("codesign")
                .args(["--verify", "--deep", "--strict", ours])
                .arg(file),
            limit,
        )
        .await
        .is_ok()
    } else if cfg!(windows) {
        let script = [
            // An inherited PowerShell 7 module path can hide Windows
            // PowerShell's own Get-AuthenticodeSignature.
            r"$env:PSModulePath = $PSHOME + '\Modules'",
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
        bail!("The download does not carry Multibot's signature.");
    }
    Ok(())
}
