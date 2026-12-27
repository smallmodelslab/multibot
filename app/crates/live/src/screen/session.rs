//! A session with another computer's screen: its Multidesktop's, offered from
//! here and answered through Multibots on that computer.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use futures::channel::mpsc::UnboundedSender;
use gpui::{DevicePixels, RenderImage, Size};
use image::{Frame, RgbaImage};
use openh264::{
    decoder::{DecodedYUV, Decoder},
    formats::YUVSource,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use yuv::{YuvPlanarImage, YuvRange, YuvStandardMatrix, yuv420_to_bgra};

use crate::{
    Begun,
    rtc::{Carries, Event, Line, Peer},
};

/// What a session tells from its threads.
pub enum Told {
    /// The control channel is open.
    Open,
    /// There is another frame to take.
    Frame,
    Said(Said),
    /// It can't be reached.
    Failed,
}

/// What the screen's computer says.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Said {
    Status(Status),
    Reply {
        id: u64,
        ok: bool,
        error: Option<String>,
    },
    /// The pointer there, none while the video draws it.
    Cursor {
        cursor: Option<Cursor>,
    },
    /// Something was copied there.
    Clipboard,
    #[serde(other)]
    Other,
}

/// What the video is of.
#[derive(Clone, Copy, Deserialize)]
pub struct Status {
    width: f32,
    height: f32,
    #[serde(default)]
    quality: Quality,
    /// The screen's size in the pixels input goes by.
    pub screen: Option<Extent>,
}

#[derive(Clone, Copy, Default, Deserialize)]
struct Quality {
    #[serde(default)]
    scale: f32,
}

#[derive(Clone, Copy, Deserialize)]
pub struct Extent {
    pub width: f32,
    pub height: f32,
}

#[derive(Deserialize)]
pub struct Cursor {
    /// Its shape in base64, when that changed.
    pub png: Option<String>,
    pub width: f32,
    pub height: f32,
    pub hotspot_x: f32,
    pub hotspot_y: f32,
}

/// What the user does with their mouse and keyboard, as Multidesktop takes it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Input {
    Move { x: i32, y: i32 },
    Button { button: Button, down: bool },
    Scroll { dx: i32, dy: i32 },
    Key { key: &'static str, down: bool },
    Text { text: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// The newest frame, until it is taken.
type Slot = Arc<Mutex<Option<Arc<RenderImage>>>>;

pub struct Session {
    peer: Peer,
    frame: Slot,
    /// The session at its computer, once it answered.
    pub begun: Option<Begun>,
    /// The user has the screen in it.
    pub had: bool,
    /// How many frames a second to send, 0 for all it can. One of another
    /// rate makes Multidesktop look at the screen anew, where a second of the
    /// same gets no picture of a still one until it changes.
    fps: u32,
    open: bool,
    asked: u64,
    /// What was asked and not answered.
    pending: HashMap<u64, &'static str>,
    /// The video is set up anew for each of these, the last in place of those
    /// before it.
    set_up: u64,
    scale: f32,
    /// The pointer is left out of the video, for the app to draw.
    own_cursor: bool,
    pub status: Option<Status>,
}

impl Session {
    /// Offers a session, to be answered.
    pub fn offer(fps: u32, tell: UnboundedSender<Told>) -> Result<(Self, String)> {
        let frame = Slot::default();
        let (frames, coming) = mpsc::sync_channel(BEHIND);
        let dropped = Arc::new(AtomicBool::new(false));
        let last_dropped = dropped.clone();
        let telling = tell.clone();
        let (peer, offer) = Peer::offer(Carries::Screen, move |event| {
            let told = match event {
                Event::Open => Told::Open,
                Event::Failed => Told::Failed,
                Event::Message(said) => match serde_json::from_slice(&said) {
                    Ok(said) => Told::Said(said),
                    Err(_) => return,
                },
                Event::Frame { frame, whole } => {
                    let whole = whole && !dropped.load(Ordering::Relaxed);
                    let full = frames.try_send((frame, whole)).is_err();
                    dropped.store(full, Ordering::Relaxed);
                    return;
                }
                Event::Connected | Event::Sound { .. } => return,
            };
            let _ = telling.unbounded_send(told);
        })?;
        let line = peer.line().clone();
        let slot = frame.clone();
        thread::Builder::new()
            .name("multibot video".into())
            .spawn(move || decode(&coming, &last_dropped, &line, &slot, &tell))?;
        let session = Self {
            peer,
            frame,
            begun: None,
            had: false,
            fps,
            open: false,
            asked: 0,
            pending: HashMap::new(),
            set_up: 0,
            scale: 1.,
            own_cursor: false,
            status: None,
        };
        Ok((session, offer))
    }

    pub fn answer(&self, sdp: String) -> impl Future<Output = Result<()>> + use<> {
        self.peer.answer(sdp)
    }

    pub fn frame(&self) -> Option<Arc<RenderImage>> {
        self.frame.lock().unwrap().take()
    }

    fn request(&mut self, op: &'static str, fields: Value) {
        if !self.open {
            return;
        }
        self.asked += 1;
        self.pending.insert(self.asked, op);
        if matches!(op, "quality" | "stream") {
            self.set_up = self.asked;
        }
        let mut request = fields;
        request["id"] = self.asked.into();
        request["type"] = "request".into();
        request["op"] = op.into();
        self.peer.line().say(request.to_string());
    }

    /// The control channel opened: has the video sent.
    pub fn opened(&mut self) {
        self.open = true;
        self.set_quality();
        self.request("stream", json!({ "video": true, "audio": false }));
    }

    pub fn set_quality(&mut self) {
        let quality =
            json!({ "fps": self.fps, "local_cursor": self.own_cursor, "scale": self.scale });
        self.request("quality", quality);
    }

    /// Has the video only as sharp as it is shown.
    pub fn fit(&mut self, shown: Size<DevicePixels>) {
        let Some(Status {
            width,
            height,
            quality,
            ..
        }) = self.status
        else {
            return;
        };
        if shown.width.0 == 0 || shown.height.0 == 0 {
            return;
        }
        let native = if quality.scale > 0. {
            quality.scale
        } else {
            1.
        };
        let wanted = (shown.width.0 as f32 / (width / native))
            .min(shown.height.0 as f32 / (height / native))
            .clamp(0.1, 1.);
        if (wanted - self.scale).abs() > 0.05 {
            self.scale = wanted;
            self.set_quality();
        }
    }

    /// Leaves the pointer out of the video, for the app to draw its own. Not on
    /// Linux, where the one of this computer can't be hidden.
    pub fn own_cursor(&mut self) {
        self.own_cursor = cfg!(not(target_os = "linux"));
        self.set_quality();
    }

    /// Takes the answer to something asked: why the video couldn't be set up,
    /// when it wasn't for what was asked last.
    pub fn replied(&mut self, id: u64, error: Option<String>) -> Option<String> {
        self.pending.remove(&id);
        error.filter(|_| id == self.set_up)
    }

    pub fn input(&mut self, events: &[Input]) {
        if !events.is_empty() {
            self.request("input", json!({ "events": events }));
        }
    }

    /// Puts text on the clipboard there.
    pub fn copy(&mut self, text: &str) {
        self.request("clipboard", json!({ "content": { "text": text } }));
    }

    /// Whether what was sent has yet to be done there.
    pub fn behind(&self) -> bool {
        self.peer.line().unsent() > 4096 || self.pending.len() >= 16
    }
}

/// How many frames wait to be decoded before those that come are dropped.
const BEHIND: usize = 30;

/// How often a frame to go on from is asked for, while there is none.
const AGAIN: Duration = Duration::from_millis(500);

/// Decodes the video, as long as it comes. Behind, it shows only the newest
/// frame; after one that got lost, it shows none until one that stands on its
/// own.
fn decode(
    coming: &mpsc::Receiver<(Arc<[u8]>, bool)>,
    last_dropped: &AtomicBool,
    line: &Line,
    slot: &Slot,
    tell: &UnboundedSender<Told>,
) {
    let Ok(mut decoder) = Decoder::new() else {
        return;
    };
    let mut broken = true;
    let mut asked: Option<Instant> = None;
    let mut ready = None;
    loop {
        let next = ready.take().map_or_else(|| coming.recv_timeout(AGAIN), Ok);
        let frame = match next {
            Ok((frame, whole)) => {
                broken |= !whole;
                Some(frame)
            }
            // A still screen sends none after one that was dropped.
            Err(RecvTimeoutError::Timeout) => {
                broken |= last_dropped.load(Ordering::Relaxed);
                None
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let Some(frame) = frame.filter(|frame| !broken || stands_alone(frame)) else {
            if broken && asked.is_none_or(|asked| asked.elapsed() >= AGAIN) {
                line.keyframe();
                asked = Some(Instant::now());
            }
            continue;
        };
        let decoded = decoder.decode(&frame);
        broken = decoded.is_err();
        ready = coming.try_recv().ok();
        if ready.is_some() {
            continue;
        }
        if let Ok(Some(decoded)) = decoded
            && let Some(image) = to_image(&decoded)
            && slot.lock().unwrap().replace(image).is_none()
            && tell.unbounded_send(Told::Frame).is_err()
        {
            return;
        }
    }
}

/// Whether an H.264 frame, its parts after start codes, needs none before it.
fn stands_alone(frame: &[u8]) -> bool {
    frame
        .windows(4)
        .any(|part| part[..3] == [0, 0, 1] && part[3] & 0x1f == 5)
}

fn to_image(decoded: &DecodedYUV) -> Option<Arc<RenderImage>> {
    let (width, height) = decoded.dimensions();
    let (y_stride, u_stride, v_stride) = decoded.strides();
    let planes = YuvPlanarImage {
        y_plane: decoded.y(),
        y_stride: y_stride as u32,
        u_plane: decoded.u(),
        u_stride: u_stride as u32,
        v_plane: decoded.v(),
        v_stride: v_stride as u32,
        width: width as u32,
        height: height as u32,
    };
    // GPUI takes blue first, though it is held as an RGBA image.
    let mut pixels = vec![0; width * height * 4];
    yuv420_to_bgra(
        &planes,
        &mut pixels,
        width as u32 * 4,
        YuvRange::Limited,
        YuvStandardMatrix::Bt709,
    )
    .ok()?;
    let pixels = RgbaImage::from_raw(width as u32, height as u32, pixels)?;
    Some(Arc::new(RenderImage::new([Frame::new(pixels)])))
}
