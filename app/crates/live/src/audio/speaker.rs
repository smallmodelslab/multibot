use std::sync::{Arc, Mutex};

use sonora_common_audio::push_sinc_resampler::PushSincResampler;

use super::{BLOCK, Device, Echo, Failure, Held, Kind, hold, system};

/// The speaker, open until dropped.
pub struct Speaker {
    _held: Held,
}

impl Speaker {
    /// Opens the one the user picked. `play` fills in what it plays next, in
    /// mono at `RATE`, 10 ms at a time.
    pub async fn open(
        picked: Option<Device>,
        echo: Echo,
        play: impl FnMut(&mut [f32; BLOCK]) + Send + 'static,
    ) -> Result<Self, String> {
        let play = Arc::new(Mutex::new(play));
        let held = hold(
            Kind::Speaker,
            picked,
            move |id, lost| {
                let play = play.clone();
                let echo = echo.clone();
                let mut played = Played::new();
                system::speaker(
                    id,
                    move |rate, out| {
                        let mut play = play.lock().unwrap();
                        played.fill(rate, out, |block| {
                            play(block);
                            echo.played(block);
                        });
                    },
                    lost,
                )
            },
            |_| {},
        )
        .await
        .map_err(|failure: Failure| failure.to_string())?;
        Ok(Self { _held: held })
    }
}

/// Blocks at `RATE` made into as many samples at the speaker's rate as it
/// asks for.
struct Played {
    resampler: Option<PushSincResampler>,
    made: Vec<f32>,
    at: usize,
}

impl Played {
    fn new() -> Self {
        Self {
            resampler: None,
            made: Vec::new(),
            at: 0,
        }
    }

    fn fill(&mut self, rate: usize, out: &mut [f32], mut next: impl FnMut(&mut [f32; BLOCK])) {
        for sample in out {
            if self.at == self.made.len() {
                let mut block = [0.; BLOCK];
                next(&mut block);
                let length = rate / 100;
                self.made.resize(length, 0.);
                if length == BLOCK {
                    self.made.copy_from_slice(&block);
                } else {
                    self.resampler
                        .get_or_insert_with(|| PushSincResampler::new(BLOCK, length))
                        .resample(&block, &mut self.made);
                }
                self.at = 0;
            }
            *sample = self.made[self.at];
            self.at += 1;
        }
    }
}
