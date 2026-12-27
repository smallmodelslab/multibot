use std::{borrow::Cow, fmt};

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

/// A file that can't be previewed. Its message is a sentence for the reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreadable(pub &'static str);

pub const DAMAGED: Unreadable = Unreadable("This file can’t be read. It may be damaged.");
pub const LOCKED: Unreadable = Unreadable("This file is locked with a password.");
pub const TOO_BIG: Unreadable = Unreadable("This file is too large to preview.");

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Unreadable {}

/// Fails for an Office file with a password: those are an older kind of
/// container holding the encrypted file.
pub fn refuse_locked(bytes: &[u8]) -> Result<(), Unreadable> {
    const NAME: &str = "EncryptedPackage";
    let name: Vec<u8> = NAME.encode_utf16().flat_map(u16::to_le_bytes).collect();
    if is_compound(bytes) && bytes.windows(name.len()).any(|window| window == name) {
        return Err(LOCKED);
    }
    Ok(())
}

pub fn is_compound(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0])
}

pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK")
}

/// Text in whichever encoding it is in.
pub fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, Unreadable> {
    if let Some((encoding, mark)) = Encoding::for_bom(bytes)
        && (encoding == UTF_16LE || encoding == UTF_16BE || encoding == UTF_8)
    {
        return Ok(encoding.decode_without_bom_handling(&bytes[mark..]).0);
    }
    if bytes.contains(&0) {
        return Err(DAMAGED);
    }
    Ok(match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => named(bytes).unwrap_or(WINDOWS_1252).decode(bytes).0,
    })
}

/// The encoding a page or XML names at its start.
fn named(bytes: &[u8]) -> Option<&'static Encoding> {
    let start = &bytes[..bytes.len().min(1_024)];
    let at = |name: &[u8]| {
        let at = start
            .windows(name.len())
            .position(|window| window.eq_ignore_ascii_case(name))?;
        Some(&start[at + name.len()..])
    };
    let label = at(b"encoding=").or_else(|| at(b"charset="))?;
    let label = label.strip_prefix(b"\"").unwrap_or(label);
    let label = label.strip_prefix(b"'").unwrap_or(label);
    let end = label
        .iter()
        .position(|byte| !byte.is_ascii_alphanumeric() && !b"-_".contains(byte))?;
    Encoding::for_label(&label[..end])
}
