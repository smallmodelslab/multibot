//! Opus, which voices travel in over WebRTC, in mono at 48 kHz.

use std::ptr::NonNull;

use unsafe_libopus::{
    OPUS_APPLICATION_VOIP, OPUS_SET_INBAND_FEC_REQUEST, OPUS_SET_PACKET_LOSS_PERC_REQUEST,
    OpusDecoder, OpusEncoder, opus_decode_float, opus_decoder_create, opus_decoder_destroy,
    opus_encode_float, opus_encoder_create, opus_encoder_ctl, opus_encoder_destroy,
    opus_packet_get_nb_samples,
};

const RATE: i32 = 48_000;
/// 20 ms, which each packet holds.
pub const FRAME: usize = 960;
/// The longest packet there is, of 120 ms.
const LONGEST: usize = 5_760;

pub struct Encoder(NonNull<OpusEncoder>);

// SAFETY: the encoder is memory of its own, which only `&mut self` reaches.
unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new() -> Self {
        // SAFETY: the rate, channels and application are ones Opus takes, and
        // so are the requests' values.
        unsafe {
            let encoder = opus_encoder_create(RATE, 1, OPUS_APPLICATION_VOIP, std::ptr::null_mut());
            let encoder = NonNull::new(encoder).expect("there is memory for an encoder");
            // Each packet also holds the one before it, more roughly, for one
            // that got lost.
            opus_encoder_ctl!(encoder.as_ptr(), OPUS_SET_INBAND_FEC_REQUEST, 1);
            opus_encoder_ctl!(encoder.as_ptr(), OPUS_SET_PACKET_LOSS_PERC_REQUEST, 5);
            Self(encoder)
        }
    }

    pub fn encode(&mut self, frame: &[f32; FRAME]) -> Vec<u8> {
        let mut packet = vec![0; 1275];
        // SAFETY: both lengths are the buffers' own.
        let length = unsafe {
            opus_encode_float(
                self.0.as_ptr(),
                frame.as_ptr(),
                FRAME as i32,
                packet.as_mut_ptr(),
                packet.len() as i32,
            )
        };
        packet.truncate(length.max(0) as usize);
        packet
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: made in `new`, and gone after this.
        unsafe { opus_encoder_destroy(self.0.as_ptr()) }
    }
}

pub struct Decoder(NonNull<OpusDecoder>);

// SAFETY: the decoder is memory of its own, which only `&mut self` reaches.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Self {
        // SAFETY: the rate and channels are ones Opus takes.
        let decoder = unsafe { opus_decoder_create(RATE, 1, std::ptr::null_mut()) };
        Self(NonNull::new(decoder).expect("there is memory for a decoder"))
    }

    pub fn decode(&mut self, packet: &[u8]) -> Vec<f32> {
        self.run(Some(packet), LONGEST, false)
    }

    /// Makes up for a frame that got lost, from the packet after it when it
    /// came, else from what was heard before.
    pub fn conceal(&mut self, next: Option<&[u8]>) -> Vec<f32> {
        self.run(next, FRAME, next.is_some())
    }

    fn run(&mut self, packet: Option<&[u8]>, longest: usize, lost: bool) -> Vec<f32> {
        let mut samples = vec![0.; longest];
        // SAFETY: both lengths are the buffers' own; no packet is a null one.
        let length = unsafe {
            opus_decode_float(
                self.0.as_ptr(),
                packet.map_or(std::ptr::null(), <[u8]>::as_ptr),
                packet.map_or(0, <[u8]>::len) as i32,
                samples.as_mut_ptr(),
                longest as i32,
                lost.into(),
            )
        };
        samples.truncate(length.max(0) as usize);
        samples
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: made in `new`, and gone after this.
        unsafe { opus_decoder_destroy(self.0.as_ptr()) }
    }
}

/// How many samples a packet holds: none in one that isn't Opus.
pub fn length(packet: &[u8]) -> usize {
    if packet.is_empty() {
        return 0;
    }
    // SAFETY: the length is the packet's own.
    let length = unsafe { opus_packet_get_nb_samples(packet.as_ptr(), packet.len() as i32, RATE) };
    length.max(0) as usize
}
