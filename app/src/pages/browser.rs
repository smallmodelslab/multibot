//! A page in the user's browser, where the app's window can't hold it: served
//! on this computer alone, at an address only the browser is given.

use std::{
    io::{self, BufRead as _, BufReader, Read as _, Write as _},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use futures::channel::mpsc::UnboundedSender;
use serde_json::Value;
use uuid::Uuid;

use super::{
    frame::Heard,
    serve::{self, Served},
};

/// The longest a page may say at once, and a request's head may be.
const SAID: u64 = 1 << 20;
const HEAD: u64 = 1 << 14;

const WAIT: Duration = Duration::from_secs(30);

pub struct View(Arc<Site>);

struct Site {
    host: SocketAddr,
    title: String,
    /// Where the shell is, and where the page in it is, which knows only that.
    key: String,
    at: String,
    tell: UnboundedSender<Heard>,
    /// The tabs that listen.
    told: Mutex<Vec<mpsc::Sender<String>>>,
    closed: AtomicBool,
}

impl View {
    pub fn open(title: &str, key: &str, tell: UnboundedSender<Heard>) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let site = Arc::new(Site {
            host: listener.local_addr()?,
            title: title.to_owned(),
            key: key.to_owned(),
            at: format!("/{}/", Uuid::new_v4().simple()),
            tell,
            told: Mutex::default(),
            closed: AtomicBool::new(false),
        });
        let serves = site.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if serves.closed.load(Ordering::Relaxed) {
                    return;
                }
                let site = serves.clone();
                thread::spawn(move || site.answer(&stream));
            }
        });
        Ok(Self(site))
    }

    pub fn address(&self) -> String {
        format!("http://{}/{}/", self.0.host, self.0.key)
    }

    /// Where the browser prints it, which can save it as a PDF.
    pub fn prints(&self) -> String {
        format!("{}print", self.address())
    }

    pub fn run(&self, message: &Value) {
        let message = message.to_string();
        if let Ok(mut told) = self.0.told.lock() {
            told.retain(|tab| tab.send(message.clone()).is_ok());
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.0.closed.store(true, Ordering::Relaxed);
        if let Ok(mut told) = self.0.told.lock() {
            told.clear();
        }
        // Wakes the thread that waits for the next one.
        TcpStream::connect(self.0.host).ok();
    }
}

impl Site {
    fn answer(&self, stream: &TcpStream) -> io::Result<()> {
        stream.set_read_timeout(Some(WAIT))?;
        stream.set_write_timeout(Some(WAIT))?;
        let mut reads = BufReader::new(stream);
        let mut head = Vec::new();
        for line in (&mut reads).take(HEAD).lines() {
            let line = line?;
            if line.is_empty() {
                break;
            }
            head.push(line);
        }
        let mut lines = head.iter();
        let mut first = lines.next().map_or("", String::as_str).split(' ');
        let (method, path) = (
            first.next().unwrap_or_default(),
            first.next().unwrap_or_default(),
        );
        let header = |name: &str| {
            lines
                .clone()
                .filter_map(|line| line.split_once(':'))
                .find(|(each, _)| each.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.trim())
        };
        // Another site's name may lead here.
        if header("host") != Some(self.host.to_string().as_str()) {
            return send(stream, &serve::nothing());
        }
        if let Some(version) = path.strip_prefix(&self.at) {
            let (reply, html) = mpsc::channel();
            let reply = Box::new(move |html| drop(reply.send(html)));
            self.tell.unbounded_send(Heard::Document(reply)).ok();
            let html = html.recv_timeout(WAIT).ok().flatten();
            return send(stream, &serve::page(html, version == "print"));
        }
        let ours = path
            .strip_prefix('/')
            .and_then(|path| path.strip_prefix(&self.key));
        match (method, ours) {
            ("GET", Some("/")) => send(stream, &self.shell(false)),
            ("GET", Some("/print")) => send(stream, &self.shell(true)),
            ("GET", Some("/told")) => self.listen(stream),
            ("POST", Some("/said")) => {
                let length = header("content-length").and_then(|length| length.parse().ok());
                let length = length.unwrap_or(0).min(SAID);
                let mut said = String::new();
                reads.take(length).read_to_string(&mut said)?;
                self.tell.unbounded_send(Heard::Said(said)).ok();
                send(stream, &serve::page(Some(String::new()), false))
            }
            _ => send(stream, &serve::nothing()),
        }
    }

    fn shell(&self, prints: bool) -> Served {
        let frames = format!("http://{}{}", self.host, self.at);
        serve::shell(&self.title, &self.key, &self.at, &frames, prints)
    }

    /// Tells a tab what the app says, until either is gone.
    fn listen(&self, mut stream: &TcpStream) -> io::Result<()> {
        let (tell, told) = mpsc::channel();
        if let Ok(mut all) = self.told.lock() {
            all.push(tell);
        }
        stream.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
            cache-control: no-store\r\nconnection: close\r\n\r\n",
        )?;
        loop {
            match told.recv_timeout(Duration::from_secs(15)) {
                Ok(message) => write!(stream, "data: {message}\n\n")?,
                Err(mpsc::RecvTimeoutError::Timeout) => stream.write_all(b":\n\n")?,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }
}

fn send(mut stream: &TcpStream, served: &Served) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {} \r\n", served.status);
    for (name, value) in &served.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "content-length: {}\r\nconnection: close\r\n\r\n",
        served.body.len()
    ));
    stream.write_all(head.as_bytes())?;
    stream.write_all(&served.body)
}
