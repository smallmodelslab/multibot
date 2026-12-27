//! Rotating log files in the platform log directory, and their export.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};

use crate::record::utc;

/// A file rotates once it would grow past this.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Rotated predecessors kept per file, so each stays within a few MB.
const ROTATED: usize = 2;

/// The platform log directory of the app `name`: `~/Library/Logs/<name>` on
/// macOS, `%LOCALAPPDATA%\<name>\logs` on Windows, and elsewhere
/// `$XDG_STATE_HOME/<name>/logs` (by default under `~/.local/state`) in lowercase.
#[must_use]
pub fn directory(name: &str) -> Option<PathBuf> {
    let variable = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = || variable("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library/Logs").join(name))
    } else if cfg!(windows) {
        variable("LOCALAPPDATA").map(|data| PathBuf::from(data).join(name).join("logs"))
    } else {
        variable("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|home| home.join(".local/state")))
            .map(|state| state.join(name.to_lowercase()).join("logs"))
    }
}

/// Opens a log file that something else fills, such as a child process's
/// stderr, for appending. It rotates like the record files, and an export can
/// name it too.
///
/// # Errors
/// Returns the error of opening the file.
pub fn open_rotated(path: &Path) -> io::Result<File> {
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() >= MAX_FILE_BYTES) {
        rotate(path);
    }
    open_append(path)
}

/// Options for a file readable only by the current user.
pub(crate) fn private() -> OpenOptions {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options
}

/// Creates `path` and its parents, readable only by the current user.
pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(path)
}

/// Opens `path` for appending, readable only by the current user.
fn open_append(path: &Path) -> io::Result<File> {
    private().create(true).append(true).open(path)
}

fn rotated(path: &Path, index: usize) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    match path.extension() {
        Some(extension) => {
            path.with_file_name(format!("{stem}.{index}.{}", extension.to_string_lossy()))
        }
        None => path.with_file_name(format!("{stem}.{index}")),
    }
}

fn rotate(path: &Path) {
    for index in (1..ROTATED).rev() {
        let _ = fs::rename(rotated(path, index), rotated(path, index + 1));
    }
    let _ = fs::rename(path, rotated(path, 1));
}

/// This process's JSON Lines file. Several processes may share one.
pub(crate) struct LogFile {
    path: PathBuf,
    /// Held around every append, so processes sharing the file rotate it once
    /// and never interleave a record.
    lock: Mutex<File>,
}

impl LogFile {
    pub(crate) fn open(path: PathBuf) -> Option<Self> {
        create_private_dir(path.parent()?).ok()?;
        // Windows locks only files opened to read or write, not to append.
        let lock = private()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
            .ok()?;
        Some(Self {
            path,
            lock: Mutex::new(lock),
        })
    }

    pub(crate) fn append(&self, line: &str) {
        let lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if lock.lock().is_err() {
            return;
        }
        let size = fs::metadata(&self.path).map_or(0, |metadata| metadata.len());
        if size > 0 && size + line.len() as u64 > MAX_FILE_BYTES {
            rotate(&self.path);
        }
        if let Ok(mut file) = open_append(&self.path) {
            let _ = file.write_all(line.as_bytes());
        }
        let _ = lock.unlock();
    }
}

/// A log's retained lines, oldest first, after `lead` when given; `None` when
/// there are none.
fn contents(path: &Path, lead: Option<&str>) -> io::Result<Option<Vec<u8>>> {
    let mut contents = lead.map(|lead| lead.as_bytes().to_vec());
    let lead = lead.map(|lead| lead.trim_end().as_bytes());
    let files = (1..=ROTATED)
        .rev()
        .map(|index| rotated(path, index))
        .chain([path.to_owned()]);
    for file in files {
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let contents = contents.get_or_insert_default();
        for line in bytes.split(|byte| *byte == b'\n') {
            if !line.is_empty() && Some(line) != lead {
                contents.extend_from_slice(line);
                contents.push(b'\n');
            }
        }
    }
    Ok(contents)
}

/// Writes the logs `names` in `directory` to `destination`: one file as it
/// is, several as a zip. The file `own` leads with `startup`, this session's
/// start-up record. Returns the names of the logs written.
pub(crate) fn export(
    directory: &Path,
    names: &[&str],
    (own, startup): (&str, &str),
    destination: &Path,
) -> io::Result<Vec<String>> {
    let mut logs = Vec::new();
    for name in names {
        let lead = (*name == own).then_some(startup);
        if let Some(contents) = contents(&directory.join(name), lead)? {
            logs.push((*name, contents));
        }
    }
    let mut file = File::create(destination)?;
    if let [_] = names {
        file.write_all(logs.first().map_or(&[], |(_, contents)| contents))?;
    } else {
        let mut archive = zip::ZipWriter::new(file);
        let mut options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let [year, month, day, hour, minute, second, _] = utc(SystemTime::now());
        let time = [month, day, hour, minute, second].map(|part| u8::try_from(part).unwrap_or(0));
        if let Ok(time) = zip::DateTime::from_date_and_time(
            u16::try_from(year).unwrap_or(0),
            time[0],
            time[1],
            time[2],
            time[3],
            time[4],
        ) {
            options = options.last_modified_time(time);
        }
        for (name, contents) in &logs {
            archive.start_file(*name, options)?;
            archive.write_all(contents)?;
        }
        archive.finish()?;
    }
    Ok(logs.into_iter().map(|(name, _)| name.to_owned()).collect())
}
