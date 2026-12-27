//! One WebRTC connection, on a thread of its own: a voice, or a screen with
//! what is said over its control channel. It offers, and whoever the runtime
//! asked answers.

use std::{
    collections::VecDeque,
    io::ErrorKind,
    net::{SocketAddr, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};
use futures::channel::oneshot;
use polling::{PollMode, Poller};
use socket2::SockRef;
use str0m::{
    Candidate, Event as Happened, Input, Output, Rtc, RtcConfig,
    change::{SdpAnswer, SdpPendingOffer},
    channel::ChannelId,
    media::{Direction, Frequency, KeyframeRequestKind, MediaKind, MediaTime, Mid},
    net::{Protocol, Receive},
};

use crate::opus;

/// How long connecting may take, once answered.
const CONNECT: Duration = Duration::from_secs(30);
/// How long a connection may be gone before it is over.
const GONE: Duration = Duration::from_secs(10);
/// A picture comes in more packets at once than the system holds for a socket
/// by itself.
const HELD: usize = 1 << 21;
/// The longest message sent, such as a clipboard's text.
const LONGEST: usize = 1 << 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Carries {
    Voice,
    Screen,
}

pub enum Event {
    Connected,
    /// It couldn't connect, or the connection is gone: nothing follows.
    Failed,
    /// Opus, and when it plays, in samples.
    Sound {
        at: u64,
        packet: Arc<[u8]>,
    },
    /// A frame in H.264, and whether none got lost before it.
    Frame {
        frame: Arc<[u8]>,
        whole: bool,
    },
    /// The control channel is open.
    Open,
    Message(Vec<u8>),
}

enum Command {
    Answer(String, oneshot::Sender<Result<()>>),
    Sound(Vec<u8>),
    Message(String),
    Keyframe,
    Close,
}

/// What is sent to the other side, from any thread.
#[derive(Clone)]
pub struct Line {
    commands: mpsc::Sender<Command>,
    poller: Arc<Poller>,
    unsent: Arc<AtomicUsize>,
}

impl Line {
    fn tell(&self, command: Command) {
        let _ = self.commands.send(command);
        let _ = self.poller.notify();
    }

    /// Sends 20 ms of sound.
    pub fn sound(&self, packet: Vec<u8>) {
        self.tell(Command::Sound(packet));
    }

    /// Says something on the control channel, once it is open.
    pub fn say(&self, message: String) {
        self.unsent.fetch_add(message.len(), Ordering::Relaxed);
        self.tell(Command::Message(message));
    }

    /// How many bytes of what was said haven't arrived.
    pub fn unsent(&self) -> usize {
        self.unsent.load(Ordering::Relaxed)
    }

    /// Asks for a frame that stands on its own, to go on from.
    pub fn keyframe(&self) {
        self.tell(Command::Keyframe);
    }
}

/// The connection, until dropped.
pub struct Peer {
    line: Line,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.line.tell(Command::Close);
    }
}

impl Peer {
    /// Makes an offer. `hear` hears what happens, on the connection's thread.
    pub fn offer(
        carries: Carries,
        hear: impl FnMut(Event) + Send + 'static,
    ) -> Result<(Self, String)> {
        let mut rtc = RtcConfig::new()
            .clear_codecs()
            .enable_opus(true, false)
            .enable_h264(carries == Carries::Screen)
            // A voice waits no longer for a packet than it is held to play.
            .set_reordering_size_audio(3)
            .set_reordering_timeout_audio(Some(Duration::from_millis(60)))
            .set_sctp_max_buffered_amount(LONGEST)
            .build(Instant::now());
        let sockets = sockets(&mut rtc)?;

        let mut change = rtc.sdp_api();
        let (audio, screen) = match carries {
            Carries::Voice => (
                change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None),
                None,
            ),
            Carries::Screen => {
                let video =
                    change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
                let audio =
                    change.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
                (audio, Some((video, change.add_channel("control".into()))))
            }
        };
        let (offer, pending) = change.apply().context("there is something to offer")?;

        let poller = Arc::new(Poller::new()?);
        for (key, (socket, _)) in sockets.iter().enumerate() {
            // SAFETY: the connection takes the sockets out again when it goes.
            unsafe {
                poller.add_with_mode(socket, polling::Event::readable(key), PollMode::Level)?;
            }
        }
        let (commands, told) = mpsc::channel();
        let line = Line {
            commands,
            poller: poller.clone(),
            unsent: Arc::default(),
        };
        let connection = Connection {
            rtc,
            sockets,
            poller,
            told,
            unsent: line.unsent.clone(),
            hear,
            audio,
            video: screen.map(|(video, _)| video),
            channel: screen.map(|(_, channel)| channel),
            pending: Some(pending),
            open: false,
            waiting: VecDeque::new(),
            played: 0,
            deadline: None,
        };
        thread::Builder::new()
            .name("multibot webrtc".into())
            .spawn(|| connection.run())?;
        Ok((Self { line }, offer.to_sdp_string()))
    }

    pub fn line(&self) -> &Line {
        &self.line
    }

    /// Connects to whoever answered.
    pub fn answer(&self, sdp: String) -> impl Future<Output = Result<()>> + use<> {
        let (taken, answered) = oneshot::channel();
        self.line.tell(Command::Answer(sdp, taken));
        async { answered.await.context("the connection closed")? }
    }
}

/// A socket on each of the computer's addresses, which the other side may
/// reach it at.
fn sockets(rtc: &mut Rtc) -> Result<Vec<(UdpSocket, SocketAddr)>> {
    let addresses = if_addrs::get_if_addrs()?;
    let mut sockets = Vec::new();
    // Its own alone, when it is on no network.
    for loopback in [false, true] {
        for address in &addresses {
            if address.is_loopback() != loopback || address.is_link_local() {
                continue;
            }
            let Ok(socket) = UdpSocket::bind((address.ip(), 0)) else {
                continue;
            };
            let at = socket.local_addr()?;
            let Ok(candidate) = Candidate::host(at, "udp") else {
                continue;
            };
            socket.set_nonblocking(true)?;
            let _ = SockRef::from(&socket).set_recv_buffer_size(HELD);
            rtc.add_local_candidate(candidate);
            sockets.push((socket, at));
        }
        if !sockets.is_empty() {
            return Ok(sockets);
        }
    }
    bail!("This computer has no network.")
}

struct Connection<F> {
    rtc: Rtc,
    sockets: Vec<(UdpSocket, SocketAddr)>,
    poller: Arc<Poller>,
    told: mpsc::Receiver<Command>,
    unsent: Arc<AtomicUsize>,
    hear: F,
    audio: Mid,
    video: Option<Mid>,
    channel: Option<ChannelId>,
    pending: Option<SdpPendingOffer>,
    /// The control channel is open.
    open: bool,
    /// What the control channel hasn't taken yet.
    waiting: VecDeque<String>,
    /// How much sound was sent, in samples.
    played: u64,
    /// When it is over, unless it connects.
    deadline: Option<Instant>,
}

impl<F: FnMut(Event)> Connection<F> {
    fn run(mut self) {
        if self.go().is_err() {
            (self.hear)(Event::Failed);
        }
        for (socket, _) in &self.sockets {
            let _ = self.poller.delete(socket);
        }
    }

    /// Runs until it is closed, or fails.
    fn go(&mut self) -> Result<()> {
        let mut events = polling::Events::new();
        let mut packet = vec![0; 1 << 16];
        loop {
            let mut next = self.send()?;
            let now = Instant::now();
            if let Some(deadline) = self.deadline {
                if deadline <= now {
                    bail!("the connection is gone");
                }
                next = next.min(deadline);
            }
            events.clear();
            self.poller
                .wait(&mut events, Some(next.saturating_duration_since(now)))?;

            while let Ok(command) = self.told.try_recv() {
                if matches!(command, Command::Close) {
                    return Ok(());
                }
                self.take(command)?;
                self.send()?;
            }
            for socket in 0..self.sockets.len() {
                self.receive(socket, &mut packet)?;
            }
            self.rtc.handle_input(Input::Timeout(Instant::now()))?;
        }
    }

    fn take(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Answer(sdp, taken) => {
                let answered = self.answer(&sdp);
                self.deadline = Some(Instant::now() + CONNECT);
                let _ = taken.send(answered);
            }
            Command::Sound(packet) => {
                let at = MediaTime::new(self.played, Frequency::FORTY_EIGHT_KHZ);
                self.played += opus::FRAME as u64;
                if let Some(writer) = self.rtc.writer(self.audio) {
                    let opus = writer.payload_params().next().map(|params| params.pt());
                    if let Some(opus) = opus {
                        writer.write(opus, Instant::now(), at, packet)?;
                    }
                }
            }
            Command::Message(message) => self.waiting.push_back(message),
            Command::Keyframe => self.keyframe(),
            Command::Close => {}
        }
        Ok(())
    }

    fn answer(&mut self, sdp: &str) -> Result<()> {
        let pending = self.pending.take().context("it was answered already")?;
        let answer = SdpAnswer::from_sdp_string(sdp)?;
        self.rtc.sdp_api().accept_answer(pending, answer)?;
        Ok(())
    }

    fn keyframe(&mut self) {
        if let Some(video) = self.video
            && let Some(mut writer) = self.rtc.writer(video)
        {
            let _ = writer.request_keyframe(None, KeyframeRequestKind::Pli);
        }
    }

    fn receive(&mut self, socket: usize, packet: &mut [u8]) -> Result<()> {
        loop {
            let (socket, destination) = &self.sockets[socket];
            let (length, source) = match socket.recv_from(packet) {
                Ok(received) => received,
                // On Windows, a packet sent earlier found nobody.
                Err(error) if error.kind() == ErrorKind::ConnectionReset => continue,
                Err(_) => return Ok(()),
            };
            let Ok(received) = Receive::new(Protocol::Udp, source, *destination, &packet[..length])
            else {
                continue;
            };
            self.rtc
                .handle_input(Input::Receive(Instant::now(), received))?;
            self.send()?;
        }
    }

    /// Sends and hands on what there is, and says when there is more.
    fn send(&mut self) -> Result<Instant> {
        self.say()?;
        loop {
            match self.rtc.poll_output()? {
                Output::Timeout(next) => {
                    if !self.rtc.is_alive() {
                        bail!("the other side closed the connection");
                    }
                    return Ok(next);
                }
                Output::Transmit(packet) => {
                    let from = self.sockets.iter().find(|(_, at)| *at == packet.source);
                    if let Some((socket, _)) = from {
                        // One that can't be sent is one that got lost.
                        let _ = socket.send_to(&packet.contents, packet.destination);
                    }
                }
                Output::Event(event) => self.happened(event)?,
            }
        }
    }

    /// Says what waits on the control channel, as it takes it.
    fn say(&mut self) -> Result<()> {
        let Some(id) = self.channel.filter(|_| self.open) else {
            return Ok(());
        };
        let Some(mut channel) = self.rtc.channel(id) else {
            return Ok(());
        };
        while let Some(message) = self.waiting.front() {
            if message.len() <= LONGEST && !channel.write(false, message.as_bytes())? {
                break;
            }
            self.waiting.pop_front();
        }
        let waiting: usize = self.waiting.iter().map(String::len).sum();
        self.unsent
            .store(channel.buffered_amount() + waiting, Ordering::Relaxed);
        Ok(())
    }

    fn happened(&mut self, event: Happened) -> Result<()> {
        match event {
            Happened::Connected => {
                self.deadline = None;
                (self.hear)(Event::Connected);
            }
            Happened::IceConnectionStateChange(state) => {
                if state.is_disconnected() {
                    let gone = Instant::now() + GONE;
                    self.deadline = Some(self.deadline.unwrap_or(gone).min(gone));
                } else if self.rtc.is_connected() {
                    self.deadline = None;
                }
            }
            Happened::MediaData(media) if media.mid == self.audio => {
                let at = media.time.rebase(Frequency::FORTY_EIGHT_KHZ).numer();
                (self.hear)(Event::Sound {
                    at,
                    packet: media.data,
                });
            }
            Happened::MediaData(media) => {
                (self.hear)(Event::Frame {
                    frame: media.data,
                    whole: media.contiguous,
                });
            }
            Happened::ChannelOpen(..) => {
                self.open = true;
                (self.hear)(Event::Open);
                self.say()?;
            }
            Happened::ChannelData(said) => (self.hear)(Event::Message(said.data)),
            Happened::ChannelClose(_) => bail!("the other side closed the channel"),
            _ => {}
        }
        Ok(())
    }
}
