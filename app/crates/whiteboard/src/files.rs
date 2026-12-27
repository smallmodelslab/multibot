//! The images on a board, read from their files and made into them.

use std::io::Cursor;
use std::sync::{Arc, LazyLock};

use anyhow::{Context as _, bail};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use image::{DynamicImage, ImageDecoder as _, ImageFormat, ImageReader, RgbaImage};
use resvg::usvg;

use crate::scene::BoardFile;

/// The longest side a picture put on the board keeps.
const MAX_SIDE: u32 = 1440;
/// The largest file a picture may be.
const MAX_BYTES: usize = 4 * 1024 * 1024;
/// The side drawings are made pixels at, to stay sharp when zoomed into.
const DRAWING_SIDE: f32 = 2048.;

/// An image ready to draw.
pub struct Picture {
    /// Its own size, which crops are in.
    pub width: f64,
    pub height: f64,
    /// Its pixels, which can be more than its size.
    pub pixels: Arc<RgbaImage>,
}

fn data_url(url: &str) -> anyhow::Result<(&str, Vec<u8>)> {
    let (head, data) = url
        .strip_prefix("data:")
        .and_then(|url| url.split_once(','))
        .context("an image's file is not a data URL")?;
    let bytes = match head.strip_suffix(";base64") {
        Some(_) => BASE64_STANDARD.decode(data.trim())?,
        None => percent_decode(data),
    };
    Ok((head.split(';').next().unwrap_or_default(), bytes))
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| {
                text.get(at + 1..at + 3)
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            })
            .flatten();
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    out
}

/// Fonts for the text in drawings, loaded only once one has some.
static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_system_fonts();
    Arc::new(fonts)
});

fn drawing(svg: &[u8]) -> anyhow::Result<Picture> {
    let mut options = usvg::Options::default();
    if svg.windows(5).any(|part| part == b"<text") {
        options.fontdb = FONTS.clone();
    }
    let tree = usvg::Tree::from_data(svg, &options)?;
    let size = tree.size();
    let scale = DRAWING_SIDE / size.width().max(size.height());
    let (width, height) = (size.width() * scale, size.height() * scale);
    let mut pixels = tiny_skia::Pixmap::new(width.ceil() as u32, height.ceil() as u32)
        .context("a drawing has no size")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    Ok(Picture {
        width: f64::from(size.width()),
        height: f64::from(size.height()),
        pixels: Arc::new(plain(pixels)),
    })
}

/// A pixmap's pixels with their colour not multiplied by their alpha.
pub fn plain(pixmap: tiny_skia::Pixmap) -> RgbaImage {
    let (width, height) = (pixmap.width(), pixmap.height());
    let bytes = pixmap.pixels().iter().flat_map(|pixel| {
        let color = pixel.demultiply();
        [color.red(), color.green(), color.blue(), color.alpha()]
    });
    RgbaImage::from_raw(width, height, bytes.collect()).unwrap_or_default()
}

/// Pixels with their colour multiplied by their alpha, as they are drawn.
pub fn premultiplied(image: &RgbaImage) -> Option<tiny_skia::Pixmap> {
    let mut pixmap = tiny_skia::Pixmap::new(image.width(), image.height())?;
    for (to, from) in pixmap.pixels_mut().iter_mut().zip(image.pixels()) {
        let [r, g, b, a] = from.0;
        *to = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    Some(pixmap)
}

/// An image's pixels, the way up its camera says.
fn pixels(bytes: &[u8]) -> anyhow::Result<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn is_svg(mime_type: &str, bytes: &[u8]) -> bool {
    mime_type == "image/svg+xml"
        || image::guess_format(bytes).is_err()
            && std::str::from_utf8(&bytes[..bytes.len().min(1024)])
                .map_or_else(|error| error.valid_up_to() > 0, |_| true)
            && bytes.windows(4).take(1024).any(|part| part == b"<svg")
}

pub fn read(file: &BoardFile) -> anyhow::Result<Picture> {
    let (mime_type, bytes) = data_url(&file.data_url)?;
    if is_svg(mime_type, &bytes) {
        return drawing(&bytes);
    }
    let image = pixels(&bytes)?.into_rgba8();
    Ok(Picture {
        width: f64::from(image.width()),
        height: f64::from(image.height()),
        pixels: Arc::new(image),
    })
}

/// A picture someone puts on the board, as its file: made no larger than the
/// board needs.
pub fn make(bytes: &[u8]) -> anyhow::Result<BoardFile> {
    let svg = is_svg("", bytes);
    let (mime_type, content) = if svg {
        ("image/svg+xml", bytes.to_vec())
    } else {
        let format = image::guess_format(bytes)?;
        let image = pixels(bytes)?;
        if image.width().max(image.height()) > MAX_SIDE {
            let image = image.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Lanczos3);
            let format = if format == ImageFormat::Jpeg {
                format
            } else {
                ImageFormat::Png
            };
            let mut out = Cursor::new(Vec::new());
            image.write_to(&mut out, format)?;
            (format.to_mime_type(), out.into_inner())
        } else {
            (format.to_mime_type(), bytes.to_vec())
        }
    };
    if content.len() > MAX_BYTES {
        bail!("That image is larger than 4 MB.");
    }
    // A picture's id is its content, so the same one is kept once.
    let id = sha1_smol::Sha1::from(bytes).digest().to_string();
    let data_url = format!(
        "data:{mime_type};base64,{}",
        BASE64_STANDARD.encode(&content)
    );
    Ok(BoardFile {
        id,
        mime_type: mime_type.into(),
        data_url,
    })
}
