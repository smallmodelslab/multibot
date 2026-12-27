//! What plays in a voice chat: the voice as it comes in over WebRTC.

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    audio::BLOCK,
    hearing::{SPEAKING, loudness},
    opus,
};

/// How much is held before it plays, for packets that take longer than others:
/// 60 ms.
const HELD: u64 = 3 * opus::FRAME as u64;
/// Silence is cut from what is held beyond this, and anything beyond twice as
/// much: a computer that plays more slowly than the voice comes in would fall
/// ever further behind.
const MOST: u64 = 4 * HELD;
/// How much of what never came is made up, before it is silent.
const MADE_UP: u64 = 3 * opus::FRAME as u64;

/// A voice's packets put in order and played, 10 ms at a time.
pub struct Voice {
    decoder: opus::Decoder,
    /// The packets that wait, by when they play.
    packets: BTreeMap<u64, Arc<[u8]>>,
    /// When the next one plays, while the voice goes on.
    next: Option<u64>,
    made_up: u64,
    /// What is decoded and hasn't played.
    decoded: Vec<f32>,
}

impl Voice {
    pub fn new() -> Self {
        Self {
            decoder: opus::Decoder::new(),
            packets: BTreeMap::new(),
            next: None,
            made_up: 0,
            decoded: Vec::new(),
        }
    }

    pub fn came(&mut self, at: u64, packet: Arc<[u8]>) {
        // One that comes after what it was made up with is of no use.
        if self.next.is_none_or(|next| at >= next) && opus::length(&packet) > 0 {
            self.packets.insert(at, packet);
        }
    }

    pub fn play(&mut self, block: &mut [f32; BLOCK]) {
        while self.decoded.len() < BLOCK && self.decode() {}
        let ready = self.decoded.len().min(BLOCK);
        block[..ready].copy_from_slice(&self.decoded[..ready]);
        block[ready..].fill(0.);
        self.decoded.drain(..ready);
    }

    /// How much waits to play.
    fn held(&self) -> u64 {
        let Some((first, _)) = self.packets.first_key_value() else {
            return 0;
        };
        let Some((last, packet)) = self.packets.last_key_value() else {
            return 0;
        };
        last - first + opus::length(packet) as u64
    }

    /// Decodes the next packet, or makes up for it.
    fn decode(&mut self) -> bool {
        let Some(next) = self.next else {
            if self.held() < HELD {
                return false;
            }
            self.next = self.packets.first_key_value().map(|(at, _)| *at);
            return true;
        };
        if self.held() > 2 * MOST {
            while self.held() > HELD {
                self.packets.pop_first();
            }
            self.next = self.packets.first_key_value().map(|(at, _)| *at);
            return true;
        }
        let first = self.packets.first_key_value().map(|(at, _)| *at);
        match first {
            Some(at) if at <= next => {
                let packet = self.packets.pop_first().expect("it was just seen").1;
                self.next = Some(at + opus::length(&packet) as u64);
                self.made_up = 0;
                let samples = self.decoder.decode(&packet);
                if self.held() <= MOST || loudness(&samples) > SPEAKING / 4. {
                    self.decoded.extend(samples);
                }
            }
            // It never came, or not in time.
            _ if self.made_up < MADE_UP => {
                let after = next + opus::FRAME as u64;
                let packet = self.packets.get(&after).map(|packet| &**packet);
                self.decoded.extend(self.decoder.conceal(packet));
                self.next = Some(after);
                self.made_up += opus::FRAME as u64;
            }
            // Nothing was said for a while.
            _ => {
                self.next = None;
                self.made_up = 0;
            }
        }
        true
    }
}

/// Tells when a voice starts and stops speaking, a tenth of a second at a
/// time.
pub struct Meter<F> {
    samples: Vec<f32>,
    speaking: bool,
    tell: F,
}

impl<F: FnMut(bool)> Meter<F> {
    pub fn new(tell: F) -> Self {
        Self {
            samples: Vec::new(),
            speaking: false,
            tell,
        }
    }

    /// Hears 10 ms.
    pub fn hear(&mut self, block: &[f32]) {
        self.samples.extend(block);
        if self.samples.len() < 10 * block.len() {
            return;
        }
        let speaking = loudness(&self.samples) > SPEAKING;
        self.samples.clear();
        if speaking != self.speaking {
            self.speaking = speaking;
            (self.tell)(speaking);
        }
    }
}
