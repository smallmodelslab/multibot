//! The app's own releases: found in the catalog, downloaded and checked while
//! the app runs, then put in its place as it restarts. The first releases
//! followed an Electron app whose updater installs the same files, from feeds
//! beside the catalog.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Result, anyhow};
use semver::Version;
use tempfile::TempDir;

use crate::catalog::{Release, check_signature, newest};

const PRODUCT: &str = "multibot";

/// The file this computer's app updates from.
fn name(version: &str) -> Option<String> {
    let file = if cfg!(all(windows, target_arch = "x86_64")) {
        "win-x64.exe"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "mac-arm64.zip"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x86_64.AppImage"
    } else {
        return None;
    };
    Some(format!("{PRODUCT}-{version}-{file}"))
}

/// A release to move to.
pub struct Found(Release);

/// A channel's newest release when it is one to move to: a newer one on the
/// channel the app is of, and on another its newest, even an older one, as the
/// user picked it.
pub async fn find(channel: &str, own: bool, current: &str) -> Result<Option<Found>> {
    let release = newest(PRODUCT, channel).await?;
    let moves = if own {
        Version::parse(&release.version)? > Version::parse(current)?
    } else {
        release.version != current
    };
    Ok(moves.then_some(Found(release)))
}

/// A release on this computer, ready to take the app's place.
#[derive(Clone, Debug)]
pub struct Update {
    pub version: String,
    /// Its own folder, gone with the last of it, and its name there.
    folder: Arc<TempDir>,
    name: OsString,
}

impl PartialEq for Update {
    fn eq(&self, other: &Self) -> bool {
        self.path() == other.path()
    }
}

impl Found {
    pub fn version(&self) -> &str {
        &self.0.version
    }

    /// Downloads it into a folder of its own in `folder`, and checks it: for
    /// our signature too when `signed`, as each release of the app does.
    pub async fn download(
        self,
        folder: &Path,
        signed: bool,
        progress: impl Fn(u64, u64),
    ) -> Result<Update> {
        let Release { version, .. } = &self.0;
        let asset = name(version)
            .and_then(|name| self.0.asset(&name))
            .ok_or_else(|| anyhow!("Multibot {version} has no release for this computer."))?;
        fs::create_dir_all(folder)?;
        let folder = tempfile::tempdir_in(folder)?;
        let path = folder.path().join(name(version).unwrap_or_default());
        asset.download(&path, progress).await?;
        #[cfg(target_os = "macos")]
        let path = unzip(&path, folder.path()).await?;
        if signed {
            check_signature(&path).await?;
        }
        Ok(Update {
            version: version.clone(),
            name: path.file_name().unwrap_or_default().to_owned(),
            folder: Arc::new(folder),
        })
    }
}

/// The app in a release's archive.
#[cfg(target_os = "macos")]
async fn unzip(archive: &Path, folder: &Path) -> Result<PathBuf> {
    use crate::catalog::{output, quiet};
    output(
        quiet("ditto").args(["-x", "-k"]).arg(archive).arg(folder),
        std::time::Duration::from_secs(120),
    )
    .await?;
    fs::remove_file(archive)?;
    fs::read_dir(folder)?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|kind| kind == "app"))
        .ok_or_else(|| anyhow!("The download has no app in it."))
}

/// The app's bundle, which its executable is in.
#[cfg(target_os = "macos")]
fn installed() -> Result<PathBuf> {
    let executable = std::env::current_exe()?.canonicalize()?;
    let app = executable
        .ancestors()
        .nth(3)
        .filter(|app| app.extension().is_some_and(|kind| kind == "app"))
        .ok_or_else(|| anyhow!("Multibot isn't running from an app that can be updated."))?;
    // macOS runs a downloaded app nobody moved from a copy it can't change.
    if app.to_string_lossy().contains("/AppTranslocation/") {
        anyhow::bail!("Move Multibot to the Applications folder, and open it there, to update it.");
    }
    Ok(app.to_owned())
}

/// The AppImage the app runs from.
#[cfg(target_os = "linux")]
fn installed() -> Result<PathBuf> {
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("Multibot isn't running from its AppImage, so it can't be updated."))
}

impl Update {
    fn path(&self) -> PathBuf {
        self.folder.path().join(&self.name)
    }

    /// Whether what was downloaded is still there.
    pub fn there(&self) -> bool {
        self.path().exists()
    }

    /// Puts it in the app's place and answers what to open once this app has
    /// ended; on Windows the installer does both, so there is nothing to open.
    #[cfg(windows)]
    pub fn install(&self) -> Result<Option<PathBuf>> {
        if !self.there() {
            anyhow::bail!("The download is gone. Check for updates again.");
        }
        std::process::Command::new(self.path())
            .args(["--updated", "/S", "--force-run"])
            .spawn()?;
        // It outlives this app, whose next start clears it away.
        std::mem::forget(self.folder.clone());
        Ok(None)
    }

    #[cfg(not(windows))]
    pub fn install(&self) -> Result<Option<PathBuf>> {
        use std::io::ErrorKind;

        let app = installed()?;
        let name = app.file_name().unwrap_or_default().to_string_lossy();
        let new = app.with_file_name(format!(".{name}.new"));
        remove(&new)?;
        bring(&self.path(), &new)
            .and_then(|()| replace(&new, &app))
            .map_err(|error| match error.kind() {
                ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => anyhow!(
                    "Multibot can't be replaced where it is, in {}. Move it somewhere you can change, or install the new version yourself.",
                    app.parent().unwrap_or(&app).display()
                ),
                _ => error.into(),
            })?;
        Ok(Some(app))
    }
}

#[cfg(not(windows))]
fn remove(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(_) => Ok(()),
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    }
}

/// Swaps the two at once, so there is a whole app however this ends.
#[cfg(target_os = "macos")]
fn replace(new: &Path, app: &Path) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, new, CWD, app, RenameFlags::EXCHANGE)?;
    remove(new).ok();
    Ok(())
}

#[cfg(target_os = "linux")]
fn replace(new: &Path, app: &Path) -> std::io::Result<()> {
    fs::rename(new, app)
}

/// Copies the new app beside the one it replaces, so that it takes its place at
/// once.
#[cfg(target_os = "macos")]
fn bring(from: &Path, to: &Path) -> std::io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let copied = std::process::Command::new("ditto")
        .arg(from)
        .arg(to)
        .output()?;
    if copied.status.success() {
        return Ok(());
    }
    // As ditto says it only in words.
    let said = String::from_utf8_lossy(&copied.stderr).into_owned();
    Err(
        if said.contains("Permission denied") || said.contains("not permitted") {
            std::io::ErrorKind::PermissionDenied.into()
        } else {
            std::io::Error::other(said)
        },
    )
}

#[cfg(target_os = "linux")]
fn bring(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::copy(from, to)?;
    fs::set_permissions(to, fs::Permissions::from_mode(0o755))
}
