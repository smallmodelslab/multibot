//! The other side of a WebRTC connection, on this computer: one that says
//! back what it hears, as if it were ChatGPT's voice, and one with a moving
//! picture for a screen, as if it were another computer's Multidesktop.

use std::{
    collections::VecDeque,
    net::{IpAddr, Ipv4Addr, UdpSocket},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use image::{ExtendedColorType, ImageEncoder as _, codecs::png::PngEncoder};
use openh264::{
    OpenH264API,
    encoder::{BitRate, Encoder, EncoderConfig, FrameRate},
    formats::YUVSlices,
};
use serde_json::{Value, json};
use str0m::{
    Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig,
    change::SdpOffer,
    channel::ChannelId,
    format::Codec,
    media::{Frequency, MediaData, MediaKind, MediaTime, Mid, Pt},
    net::{Protocol, Receive},
};

/// The screen's size.
pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;

/// What one side does with its connection.
trait Side: Send + 'static {
    fn happened(&mut self, event: Event, rtc: &mut Rtc) -> Result<()>;
    /// Runs every few milliseconds, once all that came was heard.
    fn go_on(&mut self, rtc: &mut Rtc) -> Result<()>;
}

/// Answers an offer with a voice that says back what it hears, `later`.
pub fn parrot(offer: &str, later: Duration) -> Result<String> {
    answer(
        offer,
        Parrot {
            later,
            heard: VecDeque::new(),
        },
    )
}

/// Answers an offer with a screen. `told` hears what is asked of it.
pub fn screen(offer: &str, told: mpsc::Sender<Value>) -> Result<String> {
    answer(offer, Screen::new(told))
}

fn answer(offer: &str, mut side: impl Side) -> Result<String> {
    let mut rtc = RtcConfig::new()
        .clear_codecs()
        .enable_opus(true, false)
        .enable_h264(true)
        .build(Instant::now());
    let address = if_addrs::get_if_addrs()?
        .into_iter()
        .map(|address| address.ip())
        .find(|ip| ip.is_ipv4() && !ip.is_loopback())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let socket = UdpSocket::bind((address, 0))?;
    let at = socket.local_addr()?;
    rtc.add_local_candidate(Candidate::host(at, "udp")?);
    let answer = rtc
        .sdp_api()
        .accept_offer(SdpOffer::from_sdp_string(offer)?)?;
    thread::spawn(move || {
        let mut packet = vec![0; 1 << 16];
        let mut run = || -> Result<()> {
            loop {
                let next = loop {
                    match rtc.poll_output()? {
                        Output::Timeout(next) => break next,
                        Output::Transmit(packet) => {
                            let _ = socket.send_to(&packet.contents, packet.destination);
                        }
                        Output::Event(Event::IceConnectionStateChange(
                            IceConnectionState::Disconnected,
                        )) => bail!("the other side is gone"),
                        Output::Event(event) => side.happened(event, &mut rtc)?,
                    }
                };
                let wait = next.saturating_duration_since(Instant::now());
                let wait = wait.clamp(Duration::from_millis(1), Duration::from_millis(5));
                socket.set_read_timeout(Some(wait))?;
                let Ok((length, source)) = socket.recv_from(&mut packet) else {
                    rtc.handle_input(Input::Timeout(Instant::now()))?;
                    side.go_on(&mut rtc)?;
                    continue;
                };
                if let Ok(received) = Receive::new(Protocol::Udp, source, at, &packet[..length]) {
                    rtc.handle_input(Input::Receive(Instant::now(), received))?;
                }
            }
        };
        let _ = run();
    });
    Ok(answer.to_sdp_string())
}

struct Parrot {
    later: Duration,
    /// What it heard, and when to say it back.
    heard: VecDeque<(Instant, MediaData)>,
}

impl Side for Parrot {
    fn happened(&mut self, event: Event, _: &mut Rtc) -> Result<()> {
        if let Event::MediaData(media) = event {
            self.heard.push_back((Instant::now() + self.later, media));
        }
        Ok(())
    }

    fn go_on(&mut self, rtc: &mut Rtc) -> Result<()> {
        while let Some((_, media)) = self.heard.pop_front_if(|(when, _)| *when <= Instant::now()) {
            let writer = rtc.writer(media.mid).context("a voice goes both ways")?;
            writer.write(media.pt, Instant::now(), media.time, media.data.to_vec())?;
        }
        Ok(())
    }
}

struct Screen {
    told: mpsc::Sender<Value>,
    began: Instant,
    video: Option<(Mid, Pt)>,
    channel: Option<ChannelId>,
    encoder: Option<Encoder>,
    streams: bool,
    scale: f64,
    drawn: u32,
    pointer: (usize, usize),
    held: bool,
}

impl Screen {
    fn new(told: mpsc::Sender<Value>) -> Self {
        Self {
            told,
            began: Instant::now(),
            video: None,
            channel: None,
            encoder: None,
            streams: false,
            scale: 1.,
            drawn: 0,
            pointer: (WIDTH / 2, HEIGHT / 2),
            held: false,
        }
    }

    fn size(&self) -> (usize, usize) {
        let scaled = |length: usize| (length as f64 * self.scale / 2.).round() as usize * 2;
        (scaled(WIDTH), scaled(HEIGHT))
    }

    fn say(&self, said: &Value, rtc: &mut Rtc) -> Result<()> {
        if let Some(mut channel) = self.channel.and_then(|id| rtc.channel(id)) {
            channel.write(false, said.to_string().as_bytes())?;
        }
        Ok(())
    }

    fn status(&self, rtc: &mut Rtc) -> Result<()> {
        let (width, height) = self.size();
        let status = json!({
            "type": "status",
            "width": width,
            "height": height,
            "quality": { "scale": self.scale },
            "screen": { "width": WIDTH, "height": HEIGHT },
        });
        self.say(&status, rtc)
    }

    fn asked(&mut self, request: Value, rtc: &mut Rtc) -> Result<()> {
        self.say(
            &json!({ "type": "reply", "id": request["id"], "ok": true }),
            rtc,
        )?;
        match request["op"].as_str() {
            Some("quality") => {
                self.scale = request["scale"].as_f64().unwrap_or(1.);
                self.encoder = None;
                self.status(rtc)?;
                if request["local_cursor"] == true {
                    self.say(&json!({ "type": "cursor", "cursor": cursor()? }), rtc)?;
                }
            }
            Some("stream") => self.streams = true,
            Some("input") => {
                for event in request["events"].as_array().into_iter().flatten() {
                    match event["type"].as_str() {
                        Some("move") => {
                            let at = |axis: &str| event[axis].as_u64().unwrap_or(0) as usize;
                            self.pointer = (at("x"), at("y"));
                        }
                        Some("button") => self.held = event["down"] == true,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        let _ = self.told.send(request);
        Ok(())
    }

    /// Colour bars, a white block that goes across them, and a block where the
    /// pointer was sent to, black while a button is down.
    fn draw(&self) -> Vec<u8> {
        /// White, yellow, cyan, green, magenta, red and blue, in BT.709.
        const BARS: [[u8; 3]; 7] = [
            [180, 128, 128],
            [168, 44, 136],
            [145, 147, 44],
            [133, 63, 52],
            [63, 193, 204],
            [51, 109, 212],
            [28, 212, 120],
        ];
        let (width, height) = self.size();
        let scale = self.scale;
        let block = (200. * scale) as usize;
        let across = (self.began.elapsed().as_secs_f64() * 300. * scale) as usize % width;
        let near = |at: usize, middle: usize| {
            at.abs_diff((middle as f64 * scale) as usize) < (12. * scale) as usize + 1
        };
        let color = |x: usize, y: usize| {
            if near(x, self.pointer.0) && near(y, self.pointer.1) {
                [if self.held { 16 } else { 235 }, 128, 128]
            } else if y.abs_diff(height / 2) < block / 2 && x.abs_diff(across) < block / 2 {
                [235, 128, 128]
            } else {
                BARS[x * BARS.len() / width]
            }
        };
        let mut planes = Vec::with_capacity(width * height * 3 / 2);
        planes.extend((0..width * height).map(|at| color(at % width, at / width)[0]));
        for plane in [1, 2] {
            let halves = (0..width * height / 4).map(|at| (at % (width / 2), at / (width / 2)));
            planes.extend(halves.map(|(x, y)| color(x * 2, y * 2)[plane]));
        }
        planes
    }
}

impl Side for Screen {
    fn happened(&mut self, event: Event, rtc: &mut Rtc) -> Result<()> {
        match event {
            Event::MediaAdded(media) if media.kind == MediaKind::Video => {
                let writer = rtc.writer(media.mid).context("the video is sent")?;
                let h264 = writer
                    .payload_params()
                    .find(|params| params.spec().codec == Codec::H264)
                    .context("the video is in H.264")?;
                self.video = Some((media.mid, h264.pt()));
            }
            Event::ChannelOpen(id, _) => {
                self.channel = Some(id);
                self.status(rtc)?;
            }
            Event::ChannelData(said) => self.asked(serde_json::from_slice(&said.data)?, rtc)?,
            Event::KeyframeRequest(_) => {
                if let Some(encoder) = &mut self.encoder {
                    encoder.force_intra_frame();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn go_on(&mut self, rtc: &mut Rtc) -> Result<()> {
        let passed = self.began.elapsed();
        let Some((mid, h264)) = self.video.filter(|_| self.streams) else {
            return Ok(());
        };
        if passed < Duration::from_secs(1) / 30 * self.drawn {
            return Ok(());
        }
        self.drawn = (passed.as_secs_f64() * 30.) as u32 + 1;
        let (width, height) = self.size();
        let planes = self.draw();
        let (y, colors) = planes.split_at(width * height);
        let (u, v) = colors.split_at(width * height / 4);
        let frame = YUVSlices::new((y, u, v), (width, height), (width, width / 2, width / 2));
        if self.encoder.is_none() {
            let config = EncoderConfig::new()
                .bitrate(BitRate::from_bps(6_000_000))
                .max_frame_rate(FrameRate::from_hz(30.));
            self.encoder = Some(Encoder::with_api_config(
                OpenH264API::from_source(),
                config,
            )?);
        }
        let encoded = self
            .encoder
            .as_mut()
            .context("it was just made")?
            .encode(&frame)?
            .to_vec();
        if !encoded.is_empty() {
            let at = MediaTime::new(
                (passed.as_secs_f64() * 90_000.) as u64,
                Frequency::NINETY_KHZ,
            );
            let writer = rtc.writer(mid).context("the video is sent")?;
            writer.write(h264, Instant::now(), at, encoded)?;
        }
        Ok(())
    }
}

/// A pointer like no computer has: a red disc, pointing with its middle.
fn cursor() -> Result<Value> {
    const SIZE: u32 = 24;
    let mut pixels = Vec::new();
    for at in 0..SIZE * SIZE {
        let from = |at: u32| (at as f32 + 0.5 - SIZE as f32 / 2.).powi(2);
        let inside = from(at % SIZE) + from(at / SIZE) < 100.;
        pixels.extend([255, 0, 0, if inside { 255 } else { 0 }]);
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&pixels, SIZE, SIZE, ExtendedColorType::Rgba8)?;
    Ok(json!({
        "png": BASE64_STANDARD.encode(png),
        "width": SIZE,
        "height": SIZE,
        "hotspot_x": SIZE / 2,
        "hotspot_y": SIZE / 2,
    }))
}
