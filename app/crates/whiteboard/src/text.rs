//! Text in the board's faces: how wide it is, where it breaks, and its
//! outlines.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Command, Family, FontSystem, Metrics, PlatformFallback,
    Shaping, SwashCache, SwashContent, Weight, Wrap, fontdb,
};
use unicode_normalization::UnicodeNormalization as _;
use unicode_properties::UnicodeEmoji as _;
use unicode_script::{Script, UnicodeScript as _};
use unicode_segmentation::UnicodeSegmentation as _;

pub const VIRGIL: i64 = 1;
pub const HELVETICA: i64 = 2;
pub const CASCADIA: i64 = 3;
pub const EXCALIFONT: i64 = 5;
pub const NUNITO: i64 = 6;
pub const LILITA: i64 = 7;
pub const COMIC_SHANNS: i64 = 8;
pub const LIBERATION: i64 = 9;

struct Face {
    family: i64,
    data: &'static [u8],
    weight: u16,
    units_per_em: f64,
    ascender: f64,
    descender: f64,
    line_height: f64,
}

/// The faces a board is written in, with the measures Excalidraw places their
/// lines by.
const FACES: [Face; 7] = [
    Face {
        family: EXCALIFONT,
        data: include_bytes!("../fonts/Excalifont-Regular.ttf"),
        weight: 400,
        units_per_em: 1000.,
        ascender: 886.,
        descender: -374.,
        line_height: 1.25,
    },
    Face {
        family: NUNITO,
        data: include_bytes!("../fonts/Nunito-Medium.ttf"),
        weight: 500,
        units_per_em: 1000.,
        ascender: 1011.,
        descender: -353.,
        line_height: 1.35,
    },
    Face {
        family: LILITA,
        data: include_bytes!("../fonts/LilitaOne-Regular.ttf"),
        weight: 400,
        units_per_em: 1000.,
        ascender: 923.,
        descender: -220.,
        line_height: 1.15,
    },
    Face {
        family: COMIC_SHANNS,
        data: include_bytes!("../fonts/ComicShanns-Regular.ttf"),
        weight: 400,
        units_per_em: 1000.,
        ascender: 750.,
        descender: -250.,
        line_height: 1.25,
    },
    Face {
        family: VIRGIL,
        data: include_bytes!("../fonts/Virgil-Regular.ttf"),
        weight: 400,
        units_per_em: 1000.,
        ascender: 886.,
        descender: -374.,
        line_height: 1.25,
    },
    Face {
        family: CASCADIA,
        data: include_bytes!("../fonts/CascadiaCode-Regular.ttf"),
        weight: 400,
        units_per_em: 2048.,
        ascender: 1900.,
        descender: -480.,
        line_height: 1.2,
    },
    // Helvetica too, whose measures it shares.
    Face {
        family: LIBERATION,
        data: include_bytes!("../fonts/LiberationSans-Regular.ttf"),
        weight: 400,
        units_per_em: 2048.,
        ascender: 1577.,
        descender: -471.,
        line_height: 1.15,
    },
];

fn face(family: i64) -> &'static Face {
    let family = if family == HELVETICA {
        LIBERATION
    } else {
        family
    };
    FACES
        .iter()
        .find(|face| face.family == family)
        .unwrap_or(&FACES[0])
}

/// How far apart a face's lines are, in ems.
pub fn line_height(family: i64) -> f64 {
    face(family).line_height
}

/// How far a line's baseline is below its top.
pub fn baseline(family: i64, size: f64, line_height: f64) -> f64 {
    let face = face(family);
    // Liberation Sans itself is measured a little taller than Helvetica.
    let (ascender, descender) = if family == LIBERATION {
        (1854., -434.)
    } else {
        (face.ascender, face.descender)
    };
    let em = size / face.units_per_em;
    let gap = size * line_height - em * ascender + em * descender;
    em * ascender + gap / 2.
}

/// The size lines are shaped at, to be scaled to any other.
const SHAPED_AT: f32 = 100.;

/// A character's picture, as emoji have.
#[derive(Clone)]
pub struct Picture {
    pub rgba: Arc<image::RgbaImage>,
    /// Its top left from the line's start on the baseline, in ems.
    pub at: [f64; 2],
    pub width: f64,
    pub height: f64,
}

/// A piece of a line the caret does not go into.
#[derive(Clone, Debug)]
pub struct Cluster {
    pub start: usize,
    pub end: usize,
    /// In ems from the line's start.
    pub left: f64,
    pub width: f64,
    pub rtl: bool,
}

/// One line of text, in ems, from its start on the baseline.
pub struct Line {
    pub width: f64,
    pub outline: Option<tiny_skia::Path>,
    pub pictures: Vec<Picture>,
    pub clusters: Vec<Cluster>,
}

impl Line {
    /// How far along the caret before a byte is, in ems.
    pub fn caret(&self, index: usize) -> f64 {
        for cluster in &self.clusters {
            if index < cluster.end && index >= cluster.start {
                let along = (index - cluster.start) as f64 / (cluster.end - cluster.start) as f64;
                return if cluster.rtl {
                    cluster.left + cluster.width * (1. - along)
                } else {
                    cluster.left + cluster.width * along
                };
            }
        }
        match self.clusters.iter().max_by_key(|cluster| cluster.end) {
            Some(last) if last.rtl => last.left,
            Some(last) => last.left + last.width,
            None => 0.,
        }
    }

    /// The byte the caret goes before for a place along the line, in ems.
    pub fn index_at(&self, x: f64, text: &str) -> usize {
        text.grapheme_indices(true)
            .map(|(at, _)| at)
            .chain([text.len()])
            .min_by(|a, b| {
                (self.caret(*a) - x)
                    .abs()
                    .total_cmp(&(self.caret(*b) - x).abs())
            })
            .unwrap_or(0)
    }
}

struct Shaper {
    fonts: FontSystem,
    swash: SwashCache,
    /// The name each face goes by in the font system.
    names: Vec<(i64, String)>,
    /// Whether the computer's own fonts are loaded, which takes a while and
    /// is needed only for characters the board's faces lack.
    system: bool,
    lines: HashMap<(i64, String), Arc<Line>>,
}

static SHAPER: LazyLock<Mutex<Shaper>> = LazyLock::new(|| {
    let mut db = fontdb::Database::new();
    let names = FACES
        .iter()
        .map(|face| {
            let ids = db.load_font_source(fontdb::Source::Binary(Arc::new(face.data)));
            let name = db
                .face(ids[0])
                .map(|info| info.families[0].0.clone())
                .unwrap_or_default();
            (face.family, name)
        })
        .collect();
    let locale = std::env::var("LANG")
        .ok()
        .and_then(|lang| Some(lang.split('.').next()?.replace('_', "-")));
    Mutex::new(Shaper {
        fonts: FontSystem::new_with_locale_and_db_and_fallback(
            locale.unwrap_or_else(|| "en-US".into()),
            db,
            PlatformFallback,
        ),
        swash: SwashCache::new(),
        names,
        system: false,
        lines: HashMap::new(),
    })
});

/// Lines kept shaped, to be forgotten together when there are too many.
const KEEP_LINES: usize = 8192;

impl Shaper {
    fn shape(&mut self, text: &str, family: i64) -> Line {
        let face = face(family);
        let name = self
            .names
            .iter()
            .find(|(family, _)| *family == face.family)
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        let attrs = Attrs::new()
            .family(Family::Name(&name))
            .weight(Weight(face.weight));
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(SHAPED_AT, SHAPED_AT));
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.fonts, false);
        let glyphs: Vec<_> = buffer
            .layout_runs()
            .next()
            .map(|run| run.glyphs.to_vec())
            .unwrap_or_default();
        if !self.system && glyphs.iter().any(|glyph| glyph.glyph_id == 0) {
            self.system = true;
            self.fonts.db_mut().load_system_fonts();
            return self.shape(text, family);
        }
        let left = glyphs
            .iter()
            .map(|glyph| glyph.x)
            .fold(f32::INFINITY, f32::min);
        let right = glyphs
            .iter()
            .map(|glyph| glyph.x + glyph.w)
            .fold(0., f32::max);
        let em = f64::from(SHAPED_AT);
        let mut outline = tiny_skia::PathBuilder::new();
        let mut pictures = Vec::new();
        let mut clusters: Vec<Cluster> = Vec::new();
        for glyph in &glyphs {
            let x = f64::from(glyph.x - left) / em;
            let width = f64::from(glyph.w) / em;
            match clusters.last_mut() {
                Some(last) if last.start == glyph.start => {
                    let right = (last.left + last.width).max(x + width);
                    last.left = last.left.min(x);
                    last.width = right - last.left;
                }
                _ => clusters.push(Cluster {
                    start: glyph.start,
                    end: glyph.end,
                    left: x,
                    width,
                    rtl: glyph.level.is_rtl(),
                }),
            }
            let (key, ..) = CacheKey::new(
                glyph.font_id,
                glyph.glyph_id,
                SHAPED_AT,
                (0., 0.),
                glyph.font_weight,
                CacheKeyFlags::DISABLE_HINTING,
            );
            let dx = (glyph.x - left) / SHAPED_AT + glyph.x_offset;
            let dy = -glyph.y / SHAPED_AT - glyph.y_offset;
            let emoji = text[glyph.start..glyph.end]
                .chars()
                .next()
                .is_some_and(is_picture);
            if emoji
                && let Some(image) = self.swash.get_image(&mut self.fonts, key)
                && image.content == SwashContent::Color
                && let Some(rgba) = image::RgbaImage::from_raw(
                    image.placement.width,
                    image.placement.height,
                    image.data.clone(),
                )
            {
                pictures.push(Picture {
                    rgba: Arc::new(rgba),
                    at: [
                        f64::from(dx) + f64::from(image.placement.left) / em,
                        f64::from(dy) - f64::from(image.placement.top) / em,
                    ],
                    width: f64::from(image.placement.width) / em,
                    height: f64::from(image.placement.height) / em,
                });
                continue;
            }
            for command in self
                .swash
                .get_outline_commands(&mut self.fonts, key)
                .unwrap_or_default()
            {
                let x = |x: f32| dx + x / SHAPED_AT;
                let y = |y: f32| dy - y / SHAPED_AT;
                match command {
                    Command::MoveTo(p) => outline.move_to(x(p.x), y(p.y)),
                    Command::LineTo(p) => outline.line_to(x(p.x), y(p.y)),
                    Command::QuadTo(a, p) => outline.quad_to(x(a.x), y(a.y), x(p.x), y(p.y)),
                    Command::CurveTo(a, b, p) => {
                        outline.cubic_to(x(a.x), y(a.y), x(b.x), y(b.y), x(p.x), y(p.y));
                    }
                    Command::Close => outline.close(),
                }
            }
        }
        Line {
            width: if glyphs.is_empty() {
                0.
            } else {
                f64::from(right - left) / em
            },
            outline: outline.finish(),
            pictures,
            clusters,
        }
    }
}

/// A line of text, shaped.
pub fn line(text: &str, family: i64) -> Arc<Line> {
    let mut shaper = SHAPER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (family, text.to_owned());
    if let Some(line) = shaper.lines.get(&key) {
        return line.clone();
    }
    let line = Arc::new(shaper.shape(text, family));
    if shaper.lines.len() >= KEEP_LINES {
        shaper.lines.clear();
    }
    shaper.lines.insert(key, line.clone());
    line
}

pub fn line_width(text: &str, family: i64, size: f64) -> f64 {
    line(text, family).width * size
}

/// A text's width and height.
pub fn measure(text: &str, family: i64, size: f64, line_height: f64) -> (f64, f64) {
    let lines = text.split('\n');
    let height = lines.clone().count() as f64 * size * line_height;
    let width = lines
        .map(|line| line_width(if line.is_empty() { " " } else { line }, family, size))
        .fold(0., f64::max);
    (width, height)
}

/// The narrowest text can be made to wrap to.
pub fn least_wrap(family: i64, size: f64) -> f64 {
    line_width(" ", family, size) + 10.
}

/// Text as the board keeps it: line ends alike and tabs as spaces.
pub fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "        ")
        .nfc()
        .collect()
}

fn is_picture(c: char) -> bool {
    // Digits and signs can take part in emoji without being one.
    !c.is_ascii() && c.is_emoji_char()
}

fn is_cjk(c: char) -> bool {
    matches!(
        c.script(),
        Script::Han | Script::Hiragana | Script::Katakana | Script::Hangul
    ) || "｀＇＾〃〰〆＃＆＊＋－ー／＼＝｜￤〒￢￣".contains(c)
}

const OPENING: &str = "<([{";
const CLOSING: &str = ">)]}.,:;!?…/";
const CJK_OPENING: &str = "（［｛〈《｟｢「『【〖〔〘〚＜〝";
const CJK_CLOSING: &str = "）］｝〉》｠｣」』】〗〕〙〛＞。．，、〟‥？！：；・〜〞";
const CJK_CURRENCY: &str = "￥￦￡￠＄";

/// Whether a line may break between two characters.
fn breaks(a: char, b: char) -> bool {
    let cjk_b = is_cjk(b) || CJK_CURRENCY.contains(b);
    a.is_whitespace()
        || b.is_whitespace()
        || a == '-'
        || (cjk_b && !OPENING.contains(a) && !CJK_OPENING.contains(a))
        || (is_cjk(a) && b != '-' && !CLOSING.contains(b) && !CJK_CLOSING.contains(b))
        || (CJK_OPENING.contains(b) && !CJK_OPENING.contains(a) && !OPENING.contains(a))
        || (CJK_CLOSING.contains(a) && !CJK_CLOSING.contains(b) && !CLOSING.contains(b))
        || (CLOSING.contains(a) && OPENING.contains(b))
}

/// The pieces a line may be broken into.
fn tokens(line: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut open = false;
    for grapheme in line.nfc().collect::<String>().graphemes(true) {
        if grapheme.chars().next().is_some_and(is_picture) {
            tokens.push(grapheme.to_owned());
            open = false;
            continue;
        }
        for c in grapheme.chars() {
            match tokens.last_mut() {
                Some(last) if open && !last.chars().last().is_some_and(|a| breaks(a, c)) => {
                    last.push(c);
                }
                _ => tokens.push(c.to_string()),
            }
            open = true;
        }
    }
    tokens
}

/// Breaks text into lines no wider than asked.
pub fn wrap(text: &str, family: i64, size: f64, max_width: f64) -> String {
    if !max_width.is_finite() || max_width < 0. {
        return text.to_owned();
    }
    let mut lines = Vec::new();
    for line in text.split('\n') {
        if line_width(line, family, size) <= max_width {
            lines.push(line.to_owned());
        } else {
            wrap_line(line, family, size, max_width, &mut lines);
        }
    }
    lines.join("\n")
}

fn wrap_line(line: &str, family: i64, size: f64, max_width: f64, lines: &mut Vec<String>) {
    let width = |text: &str| line_width(text, family, size);
    let mut current = String::new();
    let mut current_width = 0.;
    for token in tokens(line) {
        loop {
            let mut test_width = current_width;
            let mut chars = token.chars();
            let single = chars.next().is_some() && chars.next().is_none();
            if single {
                test_width += width(&token);
            } else {
                test_width = width(&format!("{current}{token}"));
            }
            if token.contains(char::is_whitespace) || test_width <= max_width {
                current.push_str(&token);
                current_width = test_width;
                break;
            }
            if current.is_empty() {
                let mut pieces = wrap_word(&token, max_width, &width);
                current = pieces.pop().unwrap_or_default();
                current_width = width(&current);
                lines.append(&mut pieces);
                break;
            }
            lines.push(current.trim_end().to_owned());
            current.clear();
            current_width = 0.;
        }
    }
    if !current.is_empty() {
        lines.push(trim_line(&current, max_width, &width));
    }
}

fn wrap_word(word: &str, max_width: f64, width: &impl Fn(&str) -> f64) -> Vec<String> {
    if word.chars().next().is_some_and(is_picture) {
        return vec![word.to_owned()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_width = 0.;
    for c in word.chars() {
        let char_width = width(c.encode_utf8(&mut [0; 4]));
        if current_width + char_width <= max_width {
            current_width += char_width;
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current_width = char_width;
        }
        current.push(c);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Drops only the spaces at a line's end that do not fit.
fn trim_line(line: &str, max_width: f64, width: &impl Fn(&str) -> f64) -> String {
    if width(line) <= max_width {
        return line.to_owned();
    }
    let mut trimmed = line.trim_end().to_owned();
    let mut trimmed_width = width(&trimmed);
    for c in line[trimmed.len()..].chars() {
        trimmed_width += width(c.encode_utf8(&mut [0; 4]));
        if trimmed_width > max_width {
            break;
        }
        trimmed.push(c);
    }
    trimmed
}
