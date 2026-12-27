//! Windows' own drawings, of which only the photos inside are shown.

use std::io::Cursor;

use image::{DynamicImage, ImageFormat, RgbaImage, codecs::bmp::BmpDecoder};

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn is_enhanced(bytes: &[u8]) -> bool {
    number(bytes, 0) == Some(1) && bytes.get(40..44) == Some(b" EMF")
}

/// How large it says it is, in pixels.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    if is_enhanced(bytes) {
        let side = |from, to| {
            let (from, to) = (number(bytes, from)? as i32, number(bytes, to)? as i32);
            // In hundredths of a millimetre.
            u32::try_from(i64::from(to) - i64::from(from))
                .ok()
                .map(|length| (length as f32 / 2540. * 96.).round().max(1.) as u32)
        };
        return Some((side(24, 32)?, side(28, 36)?));
    }
    // An older one, with the header programs put before it.
    if number(bytes, 0) == Some(0x9ac6_cdd7) {
        let short = |at: usize| Some(i16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        let inch = f32::from(short(14)?).max(1.);
        let side =
            |from, to| Some((f32::from(short(to)?) - f32::from(short(from)?)).abs() / inch * 96.);
        return Some((side(6, 10)?.max(1.) as u32, side(8, 12)?.max(1.) as u32));
    }
    None
}

/// How a picture is laid over what is there already.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Plain,
    /// Clears the way for the next: what is white in it stays as it was.
    Mask,
    /// Goes where the one before cleared the way.
    Masked,
}

impl Way {
    fn of(code: u32) -> Self {
        match code {
            0x0088_00c6 => Self::Mask,
            0x00ee_0086 | 0x0066_0046 => Self::Masked,
            _ => Self::Plain,
        }
    }
}

pub fn render(bytes: &[u8], _shown: (u32, u32)) -> Option<RgbaImage> {
    if is_enhanced(bytes) {
        largest(enhanced(bytes))
    } else if number(bytes, 0) == Some(0x9ac6_cdd7) {
        largest(older(bytes.get(22..)?))
    } else {
        None
    }
    .or_else(|| packed(bytes))
}

fn largest(images: Vec<(Way, RgbaImage)>) -> Option<RgbaImage> {
    let mut mask: Option<RgbaImage> = None;
    let mut whole = Vec::new();
    for (way, mut image) in images {
        match way {
            Way::Mask => {
                mask = Some(image);
                continue;
            }
            Way::Masked => {
                if let Some(mask) = mask
                    .take()
                    .filter(|mask| mask.dimensions() == image.dimensions())
                {
                    for (pixel, clear) in image.pixels_mut().zip(mask.pixels()) {
                        pixel[3] = 255 - clear[0];
                    }
                }
            }
            Way::Plain => {}
        }
        whole.push(image);
    }
    whole
        .into_iter()
        .max_by_key(|image| u64::from(image.width()) * u64::from(image.height()))
        // Anything smaller is a brush.
        .filter(|image| image.width() > 16 && image.height() > 16)
}

fn bitmap(header: &[u8], pixels: &[u8]) -> Option<RgbaImage> {
    let whole = [header, pixels].concat();
    let decoder = BmpDecoder::new_without_file_header(Cursor::new(whole)).ok()?;
    let image = DynamicImage::from_decoder(decoder).ok()?;
    Some(image.into_rgba8())
}

fn enhanced(bytes: &[u8]) -> Vec<(Way, RgbaImage)> {
    let mut images = Vec::new();
    let mut at = 0usize;
    while let (Some(kind), Some(length)) = (number(bytes, at), number(bytes, at + 4)) {
        let length = length as usize;
        let Some(record) = (length >= 8).then(|| bytes.get(at..at + length)).flatten() else {
            break;
        };
        // Where each kind of record says its picture is, and how that is laid.
        let place = match kind {
            81 => Some((48, 68)),
            76 | 77 => Some((84, 40)),
            114 => Some((84, 0)),
            14 => break,
            _ => None,
        };
        let found = place.and_then(|(offset, way)| {
            let part = |at| {
                let from = number(record, at)? as usize;
                let length = number(record, at + 4)? as usize;
                record.get(from..from.checked_add(length)?)
            };
            let way = Way::of(number(record, way)?);
            Some((way, bitmap(part(offset)?, part(offset + 8)?)?))
        });
        images.extend(found);
        at += length;
    }
    images
}

fn older(bytes: &[u8]) -> Vec<(Way, RgbaImage)> {
    let mut images = Vec::new();
    let mut at = 18usize;
    while let (Some(words), Some(kind)) = (number(bytes, at), bytes.get(at + 4..at + 6)) {
        let length = words as usize * 2;
        let Some(record) = (length >= 6).then(|| bytes.get(at..at + length)).flatten() else {
            break;
        };
        let offset = match u16::from_le_bytes([kind[0], kind[1]]) {
            0x0f43 => Some(28),
            0x0b41 => Some(26),
            0 => break,
            _ => None,
        };
        images.extend(offset.and_then(|offset| {
            let way = Way::of(number(record, 6)?);
            Some((way, bitmap(record.get(offset..)?, &[])?))
        }));
        at += length;
    }
    images
}

/// A picture of another kind, carried whole.
fn packed(bytes: &[u8]) -> Option<RgbaImage> {
    let starts: [(&[u8], ImageFormat); 2] = [
        (b"\x89PNG\r\n\x1a\n", ImageFormat::Png),
        (b"\xff\xd8\xff", ImageFormat::Jpeg),
    ];
    starts.iter().find_map(|(start, format)| {
        let at = bytes.windows(start.len()).position(|part| part == *start)?;
        image::load_from_memory_with_format(&bytes[at..], *format)
            .ok()
            .map(DynamicImage::into_rgba8)
    })
}
