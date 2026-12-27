//! One window for a data folder: the first app started listens on a socket of
//! its own beside the runtime's, and one started after says there what it was
//! opened with, and ends.

use std::path::Path;

use anyhow::Result;
use futures::channel::mpsc;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};

/// More than any link carries.
const LONGEST: u64 = 64 * 1024;

pub enum Claim {
    /// This is the one: what each app started after was opened with.
    First(mpsc::UnboundedReceiver<String>),
    /// The one that was here first has it.
    Told,
}

async fn hear(socket: impl AsyncRead + Unpin, heard: mpsc::UnboundedSender<String>) {
    let mut said = String::new();
    if socket.take(LONGEST).read_to_string(&mut said).await.is_ok() {
        heard.unbounded_send(said).ok();
    }
}

/// Another user of the computer may open the pipe only to read, so what is
/// heard is the user's own.
#[cfg(windows)]
pub async fn claim(home: &Path, said: &str) -> Result<Claim> {
    use std::{io::ErrorKind, time::Duration};
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

    let name = crate::connect::pipe_name("multibot-window", home);
    let mut options = ServerOptions::new();
    options.access_outbound(false).reject_remote_clients(true);
    let mut server = loop {
        match options.clone().first_pipe_instance(true).create(&name) {
            Ok(server) => break server,
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {}
            Err(error) => return Err(error.into()),
        }
        // The user just started this one, so it may hand the screen over.
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        if let Ok(mut client) = ClientOptions::new().read(false).open(&name) {
            client.write_all(said.as_bytes()).await?;
            client.flush().await?;
            return Ok(Claim::Told);
        }
        // The other is taking someone else's, or ending.
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let (heard, hearing) = mpsc::unbounded();
    tokio::spawn(async move {
        while server.connect().await.is_ok() {
            let Ok(next) = options.create(&name) else {
                return;
            };
            tokio::spawn(hear(std::mem::replace(&mut server, next), heard.clone()));
        }
    });
    Ok(Claim::First(hearing))
}

/// The socket is in the data folder, which only the user reaches.
#[cfg(unix)]
pub async fn claim(home: &Path, said: &str) -> Result<Claim> {
    use tokio::net::{UnixListener, UnixStream};

    let path = home.join("window.sock");
    if let Ok(mut socket) = UnixStream::connect(&path).await {
        socket.write_all(said.as_bytes()).await?;
        socket.shutdown().await?;
        return Ok(Claim::Told);
    }
    // One an app left as it crashed.
    std::fs::remove_file(&path).ok();
    std::fs::create_dir_all(home)?;
    let server = UnixListener::bind(&path)?;
    let (heard, hearing) = mpsc::unbounded();
    tokio::spawn(async move {
        while let Ok((socket, _)) = server.accept().await {
            tokio::spawn(hear(socket, heard.clone()));
        }
    });
    Ok(Claim::First(hearing))
}
