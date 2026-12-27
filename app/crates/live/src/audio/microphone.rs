use std::{
    sync::mpsc::{self, Receiver},
    thread,
};

use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{
        AdaptiveDigital, EchoCanceller, GainController2, HighPassFilter, NoiseSuppression,
        NoiseSuppressionLevel,
    },
};

use super::{BLOCK, Device, Echo, Failure, Held, Kind, RATE, hold, system};

/// The microphone, open until dropped.
pub struct Microphone {
    _held: Held,
}

impl Microphone {
    /// Opens the one the user picked and hands `heard` its sound in mono at
    /// `rate`, 10 ms at a time, without the noise and echo in it and as loud
    /// as a voice should be. `ended` hears that it went away and no other
    /// takes its place.
    pub async fn open(
        picked: Option<Device>,
        rate: usize,
        echo: Echo,
        heard: impl FnMut(&[f32]) + Send + 'static,
        ended: impl FnOnce(String) + Send + 'static,
    ) -> Result<Self, String> {
        let (raw, sounds) = mpsc::channel::<(usize, Vec<f32>)>();
        thread::Builder::new()
            .name("multibot hearing".into())
            .spawn(move || clean(sounds, rate, echo, heard))
            .map_err(|error| error.to_string())?;
        let held = hold(
            Kind::Microphone,
            picked,
            move |id, lost| {
                let raw = raw.clone();
                system::microphone(
                    id,
                    move |rate, samples| {
                        let _ = raw.send((rate, samples.to_vec()));
                    },
                    lost,
                )
            },
            move |failure| ended(failure.to_string()),
        )
        .await
        .map_err(|failure: Failure| failure.to_string())?;
        Ok(Self { _held: held })
    }
}

/// Takes the noise and echo out of what the microphone hears, as Chromium
/// does, until it closes.
fn clean(
    sounds: Receiver<(usize, Vec<f32>)>,
    rate: usize,
    echo: Echo,
    mut heard: impl FnMut(&[f32]),
) {
    let mut cleaner = Cleaner::new(rate, echo);
    let mut waiting = Vec::new();
    let mut from = 0;
    while let Ok((now, samples)) = sounds.recv() {
        // Another microphone took its place.
        if from != now {
            from = now;
            waiting.clear();
        }
        waiting.extend(samples);
        let block = from / 100;
        let whole = waiting.len() / block * block;
        for block in waiting[..whole].chunks_exact(block) {
            heard(cleaner.clean(from, block));
        }
        waiting.drain(..whole);
    }
}

pub(crate) struct Cleaner {
    processing: AudioProcessing,
    echo: Echo,
    out: StreamConfig,
    cleaned: Vec<f32>,
}

impl Cleaner {
    pub fn new(rate: usize, echo: Echo) -> Self {
        let config = Config {
            echo_canceller: Some(EchoCanceller::default()),
            gain_controller2: Some(GainController2 {
                adaptive_digital: Some(AdaptiveDigital::default()),
                ..GainController2::default()
            }),
            high_pass_filter: Some(HighPassFilter::default()),
            noise_suppression: Some(NoiseSuppression {
                level: NoiseSuppressionLevel::High,
                ..NoiseSuppression::default()
            }),
            ..Config::default()
        };
        let out = StreamConfig::new(rate as u32, 1);
        Self {
            processing: AudioProcessing::builder()
                .config(config)
                .capture_config(out)
                .render_config(StreamConfig::new(RATE as u32, 1))
                .build(),
            echo,
            out,
            cleaned: vec![0.; rate / 100],
        }
    }

    /// Cleans 10 ms heard at `from`, after what was played by then.
    pub fn clean(&mut self, from: usize, block: &[f32]) -> &[f32] {
        let mut played = [0.; BLOCK];
        let mut ignored = [0.; BLOCK];
        while self.echo.next(&mut played) {
            let _ = self
                .processing
                .process_render_f32(&[&played], &mut [&mut ignored]);
        }
        let cleaned = self.processing.process_capture_f32_with_config(
            &[block],
            &StreamConfig::new(from as u32, 1),
            &self.out,
            &mut [&mut self.cleaned],
        );
        if cleaned.is_err() {
            self.cleaned.fill(0.);
        }
        &self.cleaned
    }
}
