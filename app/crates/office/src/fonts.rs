//! Which font stands for the one a document names, and how tall its lines
//! are.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, OnceLock},
};

use fontdb::{Database, Family, Query, Stretch, Weight};
use gpui::{Font, FontFeatures, FontId, FontStyle, FontWeight, TextSystem, font};

use crate::{
    page::{Affine, Glyphs, Outline, Spot, Step},
    text::Style,
};

pub struct Fonts {
    system: Arc<TextSystem>,
    /// Families there are, by their names in lower case.
    families: HashMap<String, String>,
    faces: RefCell<HashMap<FaceKey, Rc<Face>>>,
    /// The files behind the fonts used, for their outlines.
    files: RefCell<HashMap<FontId, Option<fontdb::ID>>>,
    /// What the document says of some fonts, by their names in lower case:
    /// another name, and the kind it is of.
    described: RefCell<HashMap<String, (Option<String>, Kind)>>,
}

/// A family, and whether it is bold, italic and kerned.
type FaceKey = (Arc<str>, [bool; 3]);

type Kind = &'static [&'static str];

pub struct Face {
    /// What letters are measured in.
    pub font: Font,
    /// A bold the family hasn't got is made of its usual letters, which keep
    /// their widths. These are the ones to draw.
    bolder: Option<FontId>,
    /// Heights of a line, as parts of the font's size.
    pub ascent: f32,
    pub descent: f32,
    /// Space kept between lines.
    pub gap: f32,
}

/// The families that stand for one that isn't there, first to last. Office's
/// own are replaced with ones as wide where there are any.
const STAND_INS: &[(&[&str], &[&str])] = &[
    (
        &["aptos", "aptos display", "aptos narrow", "calibri"],
        &["Calibri", "Carlito", "Helvetica Neue", "Segoe UI", "Arial"],
    ),
    (&["cambria"], &["Caladea", "Georgia", "Times New Roman"]),
    (
        &["cambria math"],
        &["Cambria", "STIX Two Math", "Times New Roman"],
    ),
    (
        &["arial", "helvetica", "helvetica neue"],
        &["Arial", "Helvetica", "Liberation Sans", "Nimbus Sans"],
    ),
    (
        &["times new roman", "times", "cg times"],
        &[
            "Times New Roman",
            "Times",
            "Liberation Serif",
            "Nimbus Roman",
        ],
    ),
    (
        &["courier new", "courier", "consolas", "lucida console"],
        TYPED,
    ),
];

const SERIF: Kind = &["Times New Roman", "Times", "Liberation Serif", "Noto Serif"];
const SANS: Kind = &[
    "Arial",
    "Helvetica",
    "Liberation Sans",
    "Noto Sans",
    "DejaVu Sans",
];
const TYPED: Kind = &[
    "Courier New",
    "Menlo",
    "Liberation Mono",
    "DejaVu Sans Mono",
];

// Parts of a family's name that say which of its weights is meant.
const WEIGHTS: &[(&str, f32)] = &[
    (" thin", 100.),
    (" hairline", 100.),
    (" extralight", 200.),
    (" ultralight", 200.),
    (" semilight", 350.),
    (" light", 300.),
    (" medium", 500.),
    (" semibold", 600.),
    (" demi", 600.),
    (" extrabold", 800.),
    (" black", 900.),
    (" heavy", 900.),
];

fn files() -> &'static Database {
    static FILES: OnceLock<Database> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut files = Database::new();
        files.load_system_fonts();
        files
    })
}

impl Fonts {
    pub fn new(system: Arc<TextSystem>) -> Self {
        let families = system
            .all_font_names()
            .into_iter()
            .map(|name| (name.to_lowercase(), name))
            .collect();
        Self {
            system,
            families,
            faces: RefCell::default(),
            files: RefCell::default(),
            described: RefCell::default(),
        }
    }

    /// Keeps what a document says of a font, for where that isn't there.
    pub fn describe(&self, name: &str, other: Option<&str>, kind: Option<&str>) {
        let kind = match kind {
            Some("swiss") => SANS,
            Some("modern") => TYPED,
            _ => SERIF,
        };
        self.described
            .borrow_mut()
            .insert(name.to_lowercase(), (other.map(str::to_owned), kind));
    }

    pub fn face(&self, family: &Arc<str>, style: &Style) -> Rc<Face> {
        let (bold, italic) = (style.bold, style.italic);
        let key = (family.clone(), [bold, italic, style.kerning]);
        if let Some(face) = self.faces.borrow().get(&key) {
            return face.clone();
        }
        let (name, weight) = self.choose(family);
        let mut chosen = font(name.clone());
        // Office joins no letters unless it is asked to.
        chosen.features = FontFeatures(Arc::new(vec![
            ("liga".into(), 0),
            ("clig".into(), 0),
            ("kern".into(), u32::from(style.kerning)),
        ]));
        chosen.weight = match (weight, bold) {
            (Some(weight), false) => FontWeight(weight),
            (_, true) => FontWeight::BOLD,
            _ => FontWeight::NORMAL,
        };
        if italic {
            chosen.style = FontStyle::Italic;
        }
        let id = self.system.resolve_font(&chosen);
        let file = files().query(&Query {
            families: &[Family::Name(&name)],
            weight: Weight(chosen.weight.0 as u16),
            stretch: Stretch::Normal,
            style: if italic {
                fontdb::Style::Italic
            } else {
                fontdb::Style::Normal
            },
        });
        // The font for equations keeps room around its lines that text in it
        // doesn't get.
        let plain = files().query(&Query {
            families: &[Family::Name("Cambria")],
            ..Query::default()
        });
        let (ascent, descent, gap) = plain
            .filter(|_| name == "Cambria Math")
            .or(file)
            .and_then(|file| files().with_face_data(file, heights))
            .flatten()
            .unwrap_or_else(|| {
                let size = gpui::px(1.);
                (
                    f32::from(self.system.ascent(id, size)),
                    f32::from(self.system.descent(id, size)).abs(),
                    0.,
                )
            });
        self.files.borrow_mut().insert(id, file);
        let is_made_up = bold
            && file
                .and_then(|file| files().face(file))
                .is_some_and(|face| face.weight.0 < 600);
        let mut bolder = None;
        if is_made_up {
            chosen.weight = FontWeight::NORMAL;
            bolder = Some(id);
        }
        let face = Rc::new(Face {
            font: chosen,
            bolder,
            ascent,
            descent,
            gap,
        });
        self.faces.borrow_mut().insert(key, face.clone());
        face
    }

    /// The font to draw letters in that were measured in `measured`, which is
    /// the face's own unless it hasn't got them.
    pub fn shown(&self, face: &Face, measured: FontId) -> FontId {
        // One file may go by several numbers.
        let is_own = || {
            self.system
                .get_font_for_id(measured)
                .is_some_and(|font| font.family == face.font.family)
        };
        face.bolder.filter(|_| is_own()).unwrap_or(measured)
    }

    /// The family to use for one a document names, and its weight where the
    /// name gives it.
    fn choose(&self, family: &str) -> (String, Option<f32>) {
        let wanted = family.trim().to_lowercase();
        let find = |name: &str| self.families.get(&name.to_lowercase()).cloned();
        if let Some(name) = find(&wanted) {
            return (name, None);
        }
        for (part, weight) in WEIGHTS {
            if let Some(rest) = wanted.strip_suffix(part) {
                return (self.choose(rest).0, Some(*weight));
            }
        }
        let stand_ins = STAND_INS
            .iter()
            .find(|(names, _)| names.contains(&wanted.as_str()))
            .map(|(_, stand_ins)| *stand_ins)
            .unwrap_or(&[]);
        let has_serifs = [
            "serif",
            "roman",
            "garamond",
            "book",
            "palatino",
            "georgia",
            "century",
            "bodoni",
            "minion",
            "didot",
            "baskerville",
            "caslon",
            "mincho",
            "song",
            "simsun",
            "ming",
        ]
        .iter()
        .any(|part| wanted.contains(part))
            && !wanted.contains("sans");
        let described = self.described.borrow();
        let (other, usual) = match described.get(&wanted) {
            Some((other, kind)) => (other.as_deref(), *kind),
            None => (None, if has_serifs { SERIF } else { SANS }),
        };
        let name = other
            .into_iter()
            .chain(stand_ins.iter().copied())
            .chain(usual.iter().copied())
            .find_map(find)
            .unwrap_or_else(|| ".SystemUIFont".to_owned());
        (name, None)
    }

    /// The shapes of a run of letters.
    pub fn outline(&self, run: &Glyphs) -> Outline {
        let known = self.files.borrow().get(&run.font).copied().flatten();
        let mut outline = Outline::default();
        let mut stand_ins: HashSet<fontdb::ID> = HashSet::new();
        for glyph in &run.glyphs {
            if glyph.character.is_whitespace() {
                continue;
            }
            let at = (run.x + glyph.x, run.y + glyph.y);
            let mut draw = |file: fontdb::ID, by_character: bool| {
                files()
                    .with_face_data(file, |data, index| {
                        let face = ttf_parser::Face::parse(data, index).ok()?;
                        let id = if by_character {
                            face.glyph_index(glyph.character)?
                        } else {
                            ttf_parser::GlyphId(u16::try_from(glyph.id.0).ok()?)
                        };
                        let scale = run.size / f32::from(face.units_per_em());
                        let mut tracer = Tracer::new(
                            Affine::scale(scale, -scale).then(Affine::shift(at.0, at.1)),
                        );
                        face.outline_glyph(id, &mut tracer)?;
                        outline.0.append(&mut tracer.outline.0);
                        Some(())
                    })
                    .flatten()
                    .is_some()
            };
            if known.is_some_and(|file| draw(file, false)) {
                continue;
            }
            // From a font the system fell back on, which isn't said.
            if stand_ins.iter().any(|file| draw(*file, true)) {
                continue;
            }
            let found = files()
                .faces()
                .filter(|face| face.style == fontdb::Style::Normal && face.weight.0 == 400)
                .map(|face| face.id)
                .find(|file| draw(*file, true));
            stand_ins.extend(found);
        }
        outline
    }
}

/// How far a font's lines reach above and below, as Word counts it: by what
/// Windows is told, unless the font says to go by its own design.
fn heights(data: &[u8], index: u32) -> Option<(f32, f32, f32)> {
    let face = ttf_parser::Face::parse(data, index).ok()?;
    let em = f32::from(face.units_per_em());
    let own = &face.tables().hhea;
    let (ascent, descent, gap) = (
        f32::from(own.ascender),
        f32::from(own.descender).abs(),
        f32::from(own.line_gap),
    );
    let (ascent, descent, gap) = match face.tables().os2 {
        Some(table) if table.use_typographic_metrics() => (
            f32::from(table.typographic_ascender()),
            f32::from(table.typographic_descender()).abs(),
            f32::from(table.typographic_line_gap()),
        ),
        Some(table) => {
            let above = f32::from(table.windows_ascender()).abs();
            let below = f32::from(table.windows_descender()).abs();
            if above + below > 0. {
                let gap = (gap - (above + below - ascent - descent)).max(0.);
                (above, below, gap)
            } else {
                (ascent, descent, gap)
            }
        }
        None => (ascent, descent, gap),
    };
    Some((ascent / em, descent / em, gap.max(0.) / em))
}

struct Tracer {
    outline: Outline,
    by: Affine,
    here: Spot,
}

impl Tracer {
    fn new(by: Affine) -> Self {
        Self {
            outline: Outline::default(),
            by,
            here: (0., 0.),
        }
    }
}

impl ttf_parser::OutlineBuilder for Tracer {
    fn move_to(&mut self, x: f32, y: f32) {
        self.here = (x, y);
        self.outline.0.push(Step::Move(self.by.apply((x, y))));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.here = (x, y);
        self.outline.0.push(Step::Line(self.by.apply((x, y))));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let toward = |from: Spot| {
            (
                from.0 + (x1 - from.0) * 2. / 3.,
                from.1 + (y1 - from.1) * 2. / 3.,
            )
        };
        let (one, two) = (toward(self.here), toward((x, y)));
        self.curve_to(one.0, one.1, two.0, two.1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.here = (x, y);
        self.outline.0.push(Step::Cubic(
            self.by.apply((x1, y1)),
            self.by.apply((x2, y2)),
            self.by.apply((x, y)),
        ));
    }

    fn close(&mut self) {
        self.outline.0.push(Step::Close);
    }
}

impl Fonts {
    /// A character as the font it is set in has it. Symbol fonts have codes
    /// of their own; where the font isn't there, the character every other
    /// font means by it stands for it.
    pub fn symbol(&self, family: &str, character: char) -> char {
        let family = family.trim().to_lowercase();
        let is_symbol = family.contains("wingdings") || family == "webdings" || family == "symbol";
        let is_private = ('\u{f000}'..='\u{f0ff}').contains(&character);
        if !is_symbol && !is_private || character.is_whitespace() {
            return character;
        }
        let code = match character as u32 {
            code @ ..0x100 => code,
            code if is_private => code - 0xf000,
            code => {
                let text = character.to_string();
                let (bytes, _, is_unknown) = encoding_rs::WINDOWS_1252.encode(&text);
                if is_unknown {
                    code & 0xff
                } else {
                    u32::from(bytes[0])
                }
            }
        };
        if is_symbol && self.families.contains_key(&family) {
            return char::from_u32(0xf000 + code).unwrap_or(character);
        }
        meaning(&family, code).unwrap_or(if is_private { '•' } else { character })
    }
}

/// What a code of a symbol font shows.
fn meaning(family: &str, code: u32) -> Option<char> {
    let list: &[(u32, char)] = if family.contains("wingdings 2") {
        &[
            (0x4f, '✗'),
            (0x50, '✓'),
            (0x51, '☒'),
            (0x52, '☑'),
            (0x53, '☒'),
            (0x54, '☒'),
            (0x97, '●'),
            (0xa3, '□'),
        ]
    } else if family.contains("wingdings 3") {
        &[
            (0x67, '←'),
            (0x66, '→'),
            (0x68, '↑'),
            (0x69, '↓'),
            (0x7d, '▶'),
            (0x75, '▶'),
            (0x74, '◀'),
            (0x70, '▲'),
            (0x71, '▼'),
        ]
    } else if family.contains("wingdings") {
        WINGDINGS
    } else if family == "symbol" {
        SYMBOL
    } else if family == "webdings" {
        &[
            (0x61, '✔'),
            (0x72, '✖'),
            (0x3c, '■'),
            (0x34, '▶'),
            (0x33, '◀'),
        ]
    } else {
        WINGDINGS
    };
    list.iter()
        .find(|(from, _)| *from == code)
        .map(|(_, to)| *to)
}

const WINGDINGS: &[(u32, char)] = &[
    (0x21, '✏'),
    (0x22, '✂'),
    (0x23, '✁'),
    (0x28, '☎'),
    (0x29, '✆'),
    (0x2a, '✉'),
    (0x34, '⌛'),
    (0x36, '⌛'),
    (0x3a, '🖥'),
    (0x3f, '✍'),
    (0x41, '✌'),
    (0x43, '👍'),
    (0x44, '👎'),
    (0x45, '☜'),
    (0x46, '☞'),
    (0x47, '☝'),
    (0x48, '☟'),
    (0x4a, '☺'),
    (0x4b, '😐'),
    (0x4c, '☹'),
    (0x4e, '☠'),
    (0x51, '✈'),
    (0x52, '☼'),
    (0x53, '💧'),
    (0x54, '❄'),
    (0x58, '✠'),
    (0x59, '✡'),
    (0x5a, '☪'),
    (0x5b, '☯'),
    (0x5d, '☸'),
    (0x6c, '●'),
    (0x6d, '❍'),
    (0x6e, '■'),
    (0x6f, '□'),
    (0x70, '◻'),
    (0x71, '❑'),
    (0x72, '❒'),
    (0x73, '⬧'),
    (0x74, '⧫'),
    (0x75, '◆'),
    (0x76, '❖'),
    (0x77, '⬥'),
    (0x78, '⌧'),
    (0x7a, '⌘'),
    (0x7b, '❀'),
    (0x7c, '✿'),
    (0x80, '⓪'),
    (0x81, '①'),
    (0x82, '②'),
    (0x83, '③'),
    (0x84, '④'),
    (0x85, '⑤'),
    (0x86, '⑥'),
    (0x87, '⑦'),
    (0x88, '⑧'),
    (0x89, '⑨'),
    (0x8a, '⑩'),
    (0x8c, '❶'),
    (0x8d, '❷'),
    (0x8e, '❸'),
    (0x8f, '❹'),
    (0x90, '❺'),
    (0x91, '❻'),
    (0x92, '❼'),
    (0x93, '❽'),
    (0x94, '❾'),
    (0x95, '❿'),
    (0x9e, '·'),
    (0x9f, '•'),
    (0xa0, '▪'),
    (0xa1, '○'),
    (0xa4, '◉'),
    (0xa7, '▪'),
    (0xa8, '◻'),
    (0xaa, '✦'),
    (0xab, '★'),
    (0xac, '✶'),
    (0xad, '✴'),
    (0xae, '✹'),
    (0xb2, '⟡'),
    (0xb7, '•'),
    (0xc4, '↙'),
    (0xc5, '↘'),
    (0xd5, '⌫'),
    (0xd8, '➢'),
    (0xdc, '➲'),
    (0xdf, '←'),
    (0xe0, '→'),
    (0xe1, '↑'),
    (0xe2, '↓'),
    (0xe7, '🡐'),
    (0xe8, '➔'),
    (0xef, '⇦'),
    (0xf0, '⇨'),
    (0xf1, '⇧'),
    (0xf2, '⇩'),
    (0xf3, '⇔'),
    (0xf4, '⇕'),
    (0xfb, '✗'),
    (0xfc, '✓'),
    (0xfd, '☒'),
    (0xfe, '☑'),
];

const SYMBOL: &[(u32, char)] = &[
    (0x22, '∀'),
    (0x24, '∃'),
    (0x27, '∋'),
    (0x2a, '∗'),
    (0x2d, '−'),
    (0x40, '≅'),
    (0x41, 'Α'),
    (0x42, 'Β'),
    (0x43, 'Χ'),
    (0x44, 'Δ'),
    (0x45, 'Ε'),
    (0x46, 'Φ'),
    (0x47, 'Γ'),
    (0x48, 'Η'),
    (0x49, 'Ι'),
    (0x4a, 'ϑ'),
    (0x4b, 'Κ'),
    (0x4c, 'Λ'),
    (0x4d, 'Μ'),
    (0x4e, 'Ν'),
    (0x4f, 'Ο'),
    (0x50, 'Π'),
    (0x51, 'Θ'),
    (0x52, 'Ρ'),
    (0x53, 'Σ'),
    (0x54, 'Τ'),
    (0x55, 'Υ'),
    (0x56, 'ς'),
    (0x57, 'Ω'),
    (0x58, 'Ξ'),
    (0x59, 'Ψ'),
    (0x5a, 'Ζ'),
    (0x5c, '∴'),
    (0x5e, '⊥'),
    (0x61, 'α'),
    (0x62, 'β'),
    (0x63, 'χ'),
    (0x64, 'δ'),
    (0x65, 'ε'),
    (0x66, 'φ'),
    (0x67, 'γ'),
    (0x68, 'η'),
    (0x69, 'ι'),
    (0x6a, 'ϕ'),
    (0x6b, 'κ'),
    (0x6c, 'λ'),
    (0x6d, 'μ'),
    (0x6e, 'ν'),
    (0x6f, 'ο'),
    (0x70, 'π'),
    (0x71, 'θ'),
    (0x72, 'ρ'),
    (0x73, 'σ'),
    (0x74, 'τ'),
    (0x75, 'υ'),
    (0x76, 'ϖ'),
    (0x77, 'ω'),
    (0x78, 'ξ'),
    (0x79, 'ψ'),
    (0x7a, 'ζ'),
    (0xa2, '′'),
    (0xa3, '≤'),
    (0xa4, '⁄'),
    (0xa5, '∞'),
    (0xa6, 'ƒ'),
    (0xa7, '♣'),
    (0xa8, '♦'),
    (0xa9, '♥'),
    (0xaa, '♠'),
    (0xab, '↔'),
    (0xac, '←'),
    (0xad, '↑'),
    (0xae, '→'),
    (0xaf, '↓'),
    (0xb0, '°'),
    (0xb1, '±'),
    (0xb2, '″'),
    (0xb3, '≥'),
    (0xb4, '×'),
    (0xb5, '∝'),
    (0xb6, '∂'),
    (0xb7, '•'),
    (0xb8, '÷'),
    (0xb9, '≠'),
    (0xba, '≡'),
    (0xbb, '≈'),
    (0xbc, '…'),
    (0xc6, '∅'),
    (0xc7, '∩'),
    (0xc8, '∪'),
    (0xc9, '⊃'),
    (0xca, '⊇'),
    (0xcb, '⊄'),
    (0xcc, '⊂'),
    (0xcd, '⊆'),
    (0xce, '∈'),
    (0xcf, '∉'),
    (0xd0, '∠'),
    (0xd1, '∇'),
    (0xd5, '∏'),
    (0xd6, '√'),
    (0xd7, '⋅'),
    (0xd8, '¬'),
    (0xd9, '∧'),
    (0xda, '∨'),
    (0xdb, '⇔'),
    (0xdc, '⇐'),
    (0xdd, '⇑'),
    (0xde, '⇒'),
    (0xdf, '⇓'),
    (0xe5, '∑'),
    (0xf2, '∫'),
];
