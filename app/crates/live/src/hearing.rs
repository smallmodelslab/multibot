//! What the microphone hears, cut into what the user says between pauses,
//! each sent as 16-bit mono WAV at the rate transcription models take.

use base64::{Engine as _, prelude::BASE64_STANDARD};

pub const RATE: usize = 16_000;

/// How loud a voice must be, as the root mean square of its samples, to count
/// as speaking.
pub const SPEAKING: f32 = 0.02;

/// Speech starts once the microphone has been this loud for this long, and
/// ends after this long quieter; a little of what came before it is kept, so
/// its first sound is not cut off.
const SPEECH: usize = RATE * 150 / 1000;
const PAUSE: usize = RATE * 800 / 1000;
const BEFORE: usize = RATE * 300 / 1000;
const LONGEST: usize = RATE * 30;

pub fn loudness(samples: &[f32]) -> f32 {
    let sum: f32 = samples.iter().map(|sample| sample * sample).sum();
    (sum / samples.len().max(1) as f32).sqrt()
}

/// Cuts the microphone's samples as they come into what the user says.
#[derive(Default)]
pub struct Hearing {
    samples: Vec<f32>,
    speaking: bool,
    loud: usize,
    quiet: usize,
}

impl Hearing {
    /// Hears a little more, and gives what the user said once they pause.
    pub fn hear(&mut self, samples: &[f32]) -> Option<Vec<f32>> {
        let loud = loudness(samples) > SPEAKING;
        self.samples.extend(samples);
        if !self.speaking {
            let extra = self.samples.len().saturating_sub(BEFORE);
            self.samples.drain(..extra);
            self.loud = if loud { self.loud + samples.len() } else { 0 };
            self.speaking = self.loud >= SPEECH;
            self.quiet = 0;
            return None;
        }
        self.quiet = if loud { 0 } else { self.quiet + samples.len() };
        if self.quiet < PAUSE && self.samples.len() < LONGEST {
            return None;
        }
        self.speaking = false;
        self.loud = 0;
        Some(std::mem::take(&mut self.samples))
    }

    /// Ends what the user was saying, as a pause of theirs does.
    pub fn pause(&mut self) -> Option<Vec<f32>> {
        self.hear(&[0.; PAUSE])
    }
}

/// What was heard, as WAV in base64, as a server takes it.
pub fn wav(samples: &[f32]) -> String {
    let length = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + samples.len() * 2);
    wav.extend(b"RIFF");
    wav.extend((36 + length).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    // PCM, in one channel.
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(length.to_le_bytes());
    for sample in samples {
        let sample = (sample.clamp(-1., 1.) * f32::from(i16::MAX)) as i16;
        wav.extend(sample.to_le_bytes());
    }
    BASE64_STANDARD.encode(wav)
}
