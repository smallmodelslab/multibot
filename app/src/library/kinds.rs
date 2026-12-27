//! What a file is to the viewer, by its name and else its type, and the mark
//! that stands for it in lists.

use crate::ui::IconName;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Image,
    Video,
    Audio,
    Pdf,
    Word,
    /// Cells as text, parted by a sign.
    Table,
    Sheet,
    Slides,
    Markdown,
    Text,
    Html,
    Email,
    Notebook,
}

/// By the name's ending.
const ENDINGS: [(Format, &str); 13] = [
    (
        Format::Image,
        "png jpg jpeg jfif gif webp avif apng svg bmp ico",
    ),
    (Format::Video, "mp4 m4v webm mov ogv"),
    (Format::Audio, "mp3 wav m4a aac ogg oga opus flac weba"),
    (Format::Pdf, "pdf"),
    (Format::Word, "docx docm dotx dotm"),
    (Format::Table, "csv tsv"),
    (Format::Sheet, "xlsx xlsm xlsb xltx xls ods"),
    (Format::Slides, "pptx pptm ppsx ppsm potx"),
    (Format::Markdown, "md markdown mdx"),
    (
        Format::Text,
        "txt text log json jsonc json5 jsonl ndjson geojson yaml yml toml ini cfg conf env \
         properties lock xml xsl plist js mjs cjs jsx ts mts cts tsx vue svelte astro css scss \
         sass less graphql gql proto py pyi rb php java kt kts scala groovy gradle go rs swift m \
         mm c h cc cpp cxx hpp hh cs fs dart lua pl r jl ex exs erl hs ml clj zig nim sol sh bash \
         zsh fish ps1 bat cmd sql diff patch tex bib rst adoc org srt vtt ics vcf tf hcl nix cmake \
         mk dockerfile gitignore gitattributes editorconfig npmrc",
    ),
    (Format::Html, "html htm xhtml"),
    (Format::Email, "eml"),
    (Format::Notebook, "ipynb"),
];

/// By its type, for a name that doesn't say.
const TYPES: [(Format, &str); 13] = [
    (
        Format::Image,
        "image/png image/jpeg image/gif image/webp image/avif image/svg+xml image/bmp",
    ),
    (Format::Video, "video/mp4 video/webm video/quicktime"),
    (
        Format::Audio,
        "audio/mpeg audio/wav audio/x-wav audio/mp4 audio/aac audio/ogg audio/flac",
    ),
    (Format::Pdf, "application/pdf"),
    (
        Format::Word,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (Format::Table, "text/csv text/tab-separated-values"),
    (
        Format::Sheet,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet \
         application/vnd.ms-excel application/vnd.oasis.opendocument.spreadsheet",
    ),
    (
        Format::Slides,
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    (Format::Markdown, "text/markdown"),
    (
        Format::Text,
        "application/json application/yaml application/x-yaml application/xml \
         application/javascript application/x-sh",
    ),
    (Format::Html, "text/html"),
    (Format::Email, "message/rfc822"),
    (Format::Notebook, "application/x-ipynb+json"),
];

/// Plain text under a name with no ending.
const BARE: [&str; 6] = [
    "dockerfile",
    "makefile",
    "license",
    "readme",
    "changelog",
    "procfile",
];

pub fn ending(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ending)| ending.to_lowercase())
        .unwrap_or_default()
}

/// How a file is shown; none when it can't be.
pub fn format_of(name: &str, kind: &str) -> Option<Format> {
    let in_table = |table: &[(Format, &str)], word: &str| {
        table
            .iter()
            .find(|(_, words)| words.split_whitespace().any(|each| each == word))
            .map(|(format, _)| *format)
    };
    let kind = kind.split(';').next().unwrap_or_default().trim();
    in_table(&ENDINGS, &ending(name))
        .or_else(|| in_table(&TYPES, kind))
        .or_else(|| {
            let bare = BARE.contains(&&*name.to_lowercase());
            (bare || kind.starts_with("text/")).then_some(Format::Text)
        })
}

/// A picture or video, shown among the thread's others.
pub fn is_media(name: &str, kind: &str) -> bool {
    matches!(format_of(name, kind), Some(Format::Image | Format::Video))
}

pub fn icon_of(name: &str, kind: &str) -> IconName {
    match format_of(name, kind) {
        Some(Format::Image) => IconName::Image,
        Some(Format::Video) => IconName::Video,
        Some(Format::Audio) => IconName::Music,
        Some(Format::Pdf | Format::Word | Format::Markdown | Format::Text) => IconName::FileText,
        Some(Format::Table | Format::Sheet) => IconName::Sheet,
        Some(Format::Slides) => IconName::Presentation,
        Some(Format::Html) => IconName::CodeXml,
        Some(Format::Email) => IconName::Mail,
        Some(Format::Notebook) => IconName::BookOpen,
        None if ["zip", "gz", "tgz", "tar", "7z", "rar"].contains(&&*ending(name)) => {
            IconName::FileArchive
        }
        None => IconName::File,
    }
}

/// The type of a file in a thread's folder, which goes by its name alone.
pub fn type_of(name: &str) -> String {
    mime_guess::from_path(name)
        .first_or_octet_stream()
        .essence_str()
        .to_owned()
}
