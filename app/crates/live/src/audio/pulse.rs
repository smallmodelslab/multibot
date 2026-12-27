//! Microphones and speakers on Linux, in PulseAudio's protocol, which
//! PipeWire speaks too. The server resamples, mixes, and moves what plays or
//! listens to another device when its own goes away.

use std::{ffi::CString, fs, os::unix::net::UnixStream, sync::Mutex};

use futures::executor::block_on;
use pulseaudio::{
    AsPlaybackSource, Client, ClientError, PlaybackStream, RecordStream, cookie_path_from_env,
    protocol::{
        ChannelMap, PlaybackStreamParams, PulseError, RecordStreamParams, SampleFormat, SampleSpec,
        stream::{BufferAttr, StreamFlags},
    },
    socket_path_from_env,
};

use super::{BLOCK, Device, Failure, Kind, RATE};

/// 10 ms of sound, in bytes.
const BYTES: u32 = (BLOCK * size_of::<f32>()) as u32;

/// Closes when dropped.
#[expect(dead_code, reason = "held, not read")]
pub enum Stream {
    Microphone(RecordStream),
    Speaker(PlaybackStream),
}

/// The one connection that asks what there is: a connection's thread
/// outlives it when nothing plays or listens over it.
static ASKING: Mutex<Option<Client>> = Mutex::new(None);

fn connect() -> Result<Client, ClientError> {
    let socket = socket_path_from_env().ok_or(ClientError::ServerUnavailable)?;
    // The server only takes one of this length, even where it lets everyone
    // in and there is none.
    let cookie = cookie_path_from_env()
        .and_then(|path| fs::read(path).ok())
        .unwrap_or_else(|| vec![0; 256]);
    Client::new_unix(c"Multibot", UnixStream::connect(socket)?, Some(cookie))
}

/// Asks the sound server, connecting again if it restarted.
fn ask<T>(question: impl AsyncFn(&Client) -> Result<T, ClientError>) -> Result<T, ClientError> {
    let mut asking = ASKING.lock().unwrap();
    if let Some(client) = asking.as_ref()
        && let Ok(answer) = block_on(question(client))
    {
        return Ok(answer);
    }
    let client = asking.insert(connect()?);
    block_on(question(client))
}

pub fn devices(kind: Kind) -> Vec<Device> {
    let device = |name: CString, description: Option<CString>| {
        let id = name.to_string_lossy().into_owned();
        let name =
            description.map_or_else(|| id.clone(), |name| name.to_string_lossy().into_owned());
        Device { id, name }
    };
    ask(async |client| {
        Ok(match kind {
            Kind::Microphone => client
                .list_sources()
                .await?
                .into_iter()
                // What a speaker plays can be recorded too.
                .filter(|source| source.monitor_of_sink_index.is_none())
                .map(|source| device(source.name, source.description))
                .collect(),
            Kind::Speaker => client
                .list_sinks()
                .await?
                .into_iter()
                .map(|sink| device(sink.name, sink.description))
                .collect(),
        })
    })
    .unwrap_or_default()
}

/// The system's choice, by its id.
pub fn default(kind: Kind) -> Option<String> {
    let server = ask(async |client| client.server_info().await).ok()?;
    let name = match kind {
        Kind::Microphone => server.default_source_name,
        Kind::Speaker => server.default_sink_name,
    };
    Some(name?.to_string_lossy().into_owned())
}

/// The device to open: none for the system's.
fn device(kind: Kind, id: Option<&str>) -> Result<Option<CString>, Failure> {
    let devices = devices(kind);
    if devices.is_empty() {
        return Err(Failure::Missing(kind));
    }
    Ok(id
        .filter(|id| devices.iter().any(|device| device.id == *id))
        .and_then(|id| CString::new(id).ok()))
}

fn failure(kind: Kind, error: ClientError) -> Failure {
    match error {
        ClientError::ServerError(PulseError::NoEntity) => Failure::Missing(kind),
        ClientError::ServerError(PulseError::AccessDenied) => Failure::Denied,
        error => Failure::Other(error.to_string()),
    }
}

const SOUND: SampleSpec = SampleSpec {
    format: if cfg!(target_endian = "little") {
        SampleFormat::Float32Le
    } else {
        SampleFormat::Float32Be
    },
    channels: 1,
    sample_rate: RATE as u32,
};

/// Only as much is held for the stream as it asks for.
fn flags() -> StreamFlags {
    StreamFlags {
        adjust_latency: true,
        ..StreamFlags::default()
    }
}

/// Tells that a stream went away once the client lets go of its callback.
struct Lost(Box<dyn Fn() + Send + Sync>);

impl Drop for Lost {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// Opens the microphone: `heard` gets its sound in mono, at the rate it says.
pub fn microphone(
    id: Option<&str>,
    mut heard: impl FnMut(usize, &[f32]) + Send + 'static,
    lost: Box<dyn Fn() + Send + Sync>,
) -> Result<Stream, Failure> {
    let params = RecordStreamParams {
        sample_spec: SOUND,
        channel_map: ChannelMap::mono(),
        source_name: device(Kind::Microphone, id)?,
        buffer_attr: BufferAttr {
            fragment_size: BYTES,
            ..BufferAttr::default()
        },
        flags: flags(),
        ..RecordStreamParams::default()
    };
    let lost = Lost(lost);
    let mut mono = Vec::new();
    let listen = move |data: &[u8]| {
        let _ = &lost;
        mono.clear();
        mono.extend(
            data.as_chunks()
                .0
                .iter()
                .map(|&sample| f32::from_ne_bytes(sample)),
        );
        heard(RATE, &mono);
    };
    connect()
        .and_then(|client| block_on(client.create_record_stream(params, listen)))
        .map(Stream::Microphone)
        .map_err(|error| failure(Kind::Microphone, error))
}

/// Opens the speaker: `play` fills in what it plays, in mono, at the rate it
/// is given.
pub fn speaker(
    id: Option<&str>,
    mut play: impl FnMut(usize, &mut [f32]) + Send + 'static,
    lost: Box<dyn Fn() + Send + Sync>,
) -> Result<Stream, Failure> {
    let params = PlaybackStreamParams {
        sample_spec: SOUND,
        channel_map: ChannelMap::mono(),
        sink_name: device(Kind::Speaker, id)?,
        buffer_attr: BufferAttr {
            target_length: 4 * BYTES,
            minimum_request_length: BYTES,
            ..BufferAttr::default()
        },
        flags: flags(),
        ..PlaybackStreamParams::default()
    };
    let lost = Lost(lost);
    let mut mono = Vec::new();
    let sound = move |out: &mut [u8]| {
        let _ = &lost;
        let (samples, rest) = out.as_chunks_mut();
        mono.resize(samples.len(), 0.);
        play(RATE, &mut mono);
        for (out, sample) in samples.iter_mut().zip(&mono) {
            *out = sample.to_ne_bytes();
        }
        rest.fill(0);
        out.len()
    };
    connect()
        .and_then(|client| {
            block_on(client.create_playback_stream(params, sound.as_playback_source()))
        })
        .map(Stream::Speaker)
        .map_err(|error| failure(Kind::Speaker, error))
}
