//! Sound files: voice memos, and what the bot says on the user's own models.

use std::{
    io::Cursor,
    sync::{Arc, Mutex},
};

use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use futures::channel::oneshot;
use serde::Deserialize;
use sonora_common_audio::push_sinc_resampler::PushSincResampler;
use symphonia::{
    core::{
        codecs::audio::AudioDecoderOptions,
        errors::Error,
        formats::{FormatOptions, TrackType, probe::Hint},
        io::MediaSourceStream,
        meta::MetadataOptions,
    },
    default,
};

use crate::audio::{BLOCK, RATE};

/// Audio in base64, as the runtime answers with it.
#[derive(Debug, Deserialize)]
pub struct Clip {
    audio: String,
    /// Its MIME type.
    #[serde(rename = "type")]
    kind: String,
}

impl Clip {
    /// Its samples, in mono at the rate sound plays at.
    pub fn decode(self) -> Result<Vec<f32>> {
        let bytes = BASE64_STANDARD.decode(self.audio)?;
        let mut hint = Hint::new();
        hint.mime_type(self.kind.split(';').next().unwrap_or_default().trim());
        let mut format = default::get_probe()
            .probe(
                &hint,
                MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default()),
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .context("This audio can't be played.")?;
        let track = format
            .default_track(TrackType::Audio)
            .context("There is no audio in it.")?;
        let id = track.id;
        let codec = track.codec_params.as_ref().and_then(|codec| codec.audio());
        let mut decoder = default::get_codecs()
            .make_audio_decoder(
                codec.context("This audio can't be played.")?,
                &AudioDecoderOptions::default(),
            )
            .context("This audio can't be played.")?;

        let mut rate = RATE;
        let mut mono = Vec::new();
        let mut samples = Vec::new();
        loop {
            let packet = match format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => break,
                // Cut off, it plays as far as it goes.
                Err(Error::IoError(_)) if !mono.is_empty() => break,
                Err(error) => return Err(error.into()),
            };
            if packet.track_id != id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(Error::DecodeError(_)) => continue,
                Err(error) => return Err(error.into()),
            };
            rate = decoded.spec().rate() as usize;
            let channels = decoded.spec().channels().count();
            samples.resize(decoded.samples_interleaved(), 0.);
            decoded.copy_to_slice_interleaved(&mut samples);
            mono.extend(
                samples
                    .chunks_exact(channels)
                    .map(|frame: &[f32]| frame.iter().sum::<f32>() / channels as f32),
            );
        }
        ensure!(!mono.is_empty(), "There is no audio in it.");
        Ok(resample(mono, rate))
    }
}

fn resample(samples: Vec<f32>, rate: usize) -> Vec<f32> {
    if rate == RATE {
        return samples;
    }
    // A hundredth of a second at a time, which is whole at the rates sound
    // comes in but a few: those play within a hundredth of their pitch.
    let block = rate / 100;
    let mut resampler = PushSincResampler::new(block, BLOCK);
    let mut out = Vec::with_capacity(samples.len() / block * BLOCK + BLOCK);
    let mut made = [0.; BLOCK];
    for chunk in samples.chunks(block) {
        let mut whole = chunk.to_vec();
        whole.resize(block, 0.);
        resampler.resample(&whole, &mut made);
        out.extend(made);
    }
    out
}

/// A sound that plays, shared by the speaker and whoever plays it.
#[derive(Clone, Default)]
pub struct Tape(Arc<Mutex<Reel>>);

#[derive(Default)]
struct Reel {
    samples: Vec<f32>,
    at: usize,
    done: Option<oneshot::Sender<()>>,
}

impl Tape {
    pub fn load(&self, samples: Vec<f32>) {
        *self.0.lock().unwrap() = Reel {
            samples,
            at: 0,
            done: None,
        };
    }

    /// Settles once all of it has played.
    pub fn done(&self) -> impl Future<Output = ()> + use<> {
        let (done, played) = oneshot::channel();
        self.0.lock().unwrap().done = Some(done);
        async {
            let _ = played.await;
        }
    }

    /// How much of it has played, from 0 to 1.
    pub fn played(&self) -> f32 {
        let reel = self.0.lock().unwrap();
        reel.at as f32 / reel.samples.len().max(1) as f32
    }

    /// Fills in what plays next: silence when there is nothing.
    pub fn fill(&self, block: &mut [f32; BLOCK]) {
        let mut reel = self.0.lock().unwrap();
        let ready = (reel.samples.len() - reel.at).min(BLOCK);
        block[..ready].copy_from_slice(&reel.samples[reel.at..reel.at + ready]);
        block[ready..].fill(0.);
        reel.at += ready;
        if reel.at == reel.samples.len()
            && let Some(done) = reel.done.take()
        {
            let _ = done.send(());
        }
    }
}
