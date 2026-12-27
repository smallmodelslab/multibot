//! Microphones and speakers on Windows and macOS, through cpal.

use cpal::{
    ErrorKind, FromSample, Sample, SampleFormat, SizedSample, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

use super::{Device, Failure, Kind};

pub type Stream = cpal::Stream;

impl From<cpal::Error> for Failure {
    fn from(error: cpal::Error) -> Self {
        match error.kind() {
            ErrorKind::PermissionDenied => Self::Denied,
            _ => Self::Other(error.to_string()),
        }
    }
}

pub fn devices(kind: Kind) -> Vec<Device> {
    let host = cpal::default_host();
    let found: Vec<cpal::Device> = match kind {
        Kind::Microphone => host.input_devices().map(Iterator::collect),
        Kind::Speaker => host.output_devices().map(Iterator::collect),
    }
    .unwrap_or_default();
    found
        .into_iter()
        .filter_map(|device| {
            Some(Device {
                id: device.id().ok()?.to_string(),
                name: device.description().ok()?.name().to_string(),
            })
        })
        .collect()
}

fn system(kind: Kind) -> Option<cpal::Device> {
    let host = cpal::default_host();
    match kind {
        Kind::Microphone => host.default_input_device(),
        Kind::Speaker => host.default_output_device(),
    }
}

/// The system's choice, by its id.
pub fn default(kind: Kind) -> Option<String> {
    Some(system(kind)?.id().ok()?.to_string())
}

fn device(kind: Kind, id: Option<&str>) -> Result<cpal::Device, Failure> {
    id.and_then(|id| cpal::default_host().device_by_id(&id.parse().ok()?))
        .or_else(|| system(kind))
        .ok_or(Failure::Missing(kind))
}

/// Whether what a stream says ended it.
fn over(error: &cpal::Error) -> bool {
    !matches!(
        error.kind(),
        ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged
    )
}

/// Runs `$run` with the sample type a device takes.
macro_rules! with_format {
    ($format:expr, $run:ident($($arg:expr),*)) => {
        match $format {
            SampleFormat::F32 => $run::<f32>($($arg),*),
            SampleFormat::I16 => $run::<i16>($($arg),*),
            SampleFormat::I32 => $run::<i32>($($arg),*),
            SampleFormat::U16 => $run::<u16>($($arg),*),
            SampleFormat::U8 => $run::<u8>($($arg),*),
            other => Err(Failure::Other(format!("The sound device takes only {other}."))),
        }
    };
}

/// Opens the microphone: `heard` gets its sound in mono, at the rate it says.
pub fn microphone(
    id: Option<&str>,
    heard: impl FnMut(usize, &[f32]) + Send + 'static,
    lost: Box<dyn Fn() + Send + Sync>,
) -> Result<Stream, Failure> {
    #[cfg(target_os = "macos")]
    allowed()?;
    let device = device(Kind::Microphone, id)?;
    let config = device.default_input_config()?;
    with_format!(
        config.sample_format(),
        listen(&device, config.into(), heard, lost)
    )
}

fn listen<T: SizedSample>(
    device: &cpal::Device,
    config: StreamConfig,
    mut heard: impl FnMut(usize, &[f32]) + Send + 'static,
    lost: Box<dyn Fn() + Send + Sync>,
) -> Result<Stream, Failure>
where
    f32: FromSample<T>,
{
    let rate = config.sample_rate as usize;
    let channels = config.channels as usize;
    let mut mono = Vec::new();
    let stream = device.build_input_stream(
        config,
        move |data: &[T], _: &_| {
            // Beyond a pair, channels are often other inputs or silence.
            let used = channels.clamp(1, 2);
            mono.clear();
            mono.extend(data.chunks_exact(channels).map(|frame| {
                frame[..used]
                    .iter()
                    .map(|&sample| f32::from_sample(sample))
                    .sum::<f32>()
                    / used as f32
            }));
            heard(rate, &mono);
        },
        move |error| {
            if over(&error) {
                lost();
            }
        },
        None,
    )?;
    stream.play()?;
    Ok(stream)
}

/// Opens the speaker: `play` fills in what it plays, in mono, at the rate it
/// is given.
pub fn speaker(
    id: Option<&str>,
    play: impl FnMut(usize, &mut [f32]) + Send + 'static,
    lost: Box<dyn Fn() + Send + Sync>,
) -> Result<Stream, Failure> {
    let device = device(Kind::Speaker, id)?;
    let config = device.default_output_config()?;
    with_format!(
        config.sample_format(),
        sound(&device, config.into(), play, lost)
    )
}

fn sound<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut play: impl FnMut(usize, &mut [f32]) + Send + 'static,
    lost: Box<dyn Fn() + Send + Sync>,
) -> Result<Stream, Failure> {
    let rate = config.sample_rate as usize;
    let channels = config.channels as usize;
    let mut mono = Vec::new();
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _: &_| {
            mono.resize(data.len() / channels, 0.);
            play(rate, &mut mono);
            for (frame, &sample) in data.chunks_exact_mut(channels).zip(&mono) {
                // Beyond a pair, channels are for the sides, back and bass.
                for (channel, out) in frame.iter_mut().enumerate() {
                    *out = T::from_sample(if channel < 2 { sample } else { 0. });
                }
            }
        },
        move |error| {
            if over(&error) {
                lost();
            }
        },
        None,
    )?;
    stream.play()?;
    Ok(stream)
}

/// Asks the user for the microphone the first time. macOS gives silence, not
/// an error, to an app they turned down.
#[cfg(target_os = "macos")]
fn allowed() -> Result<(), Failure> {
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

    let audio = unsafe { AVMediaTypeAudio }.ok_or(Failure::Missing(Kind::Microphone))?;
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) };
    let allowed = match status {
        AVAuthorizationStatus::Authorized => true,
        AVAuthorizationStatus::NotDetermined => {
            let (answer, answered) = std::sync::mpsc::channel();
            let ask = block2::RcBlock::new(move |allowed: objc2::runtime::Bool| {
                let _ = answer.send(allowed.as_bool());
            });
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &ask);
            }
            answered.recv().unwrap_or(false)
        }
        _ => false,
    };
    if allowed {
        Ok(())
    } else {
        Err(Failure::Denied)
    }
}
