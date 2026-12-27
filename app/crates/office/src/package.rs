use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Cursor, Read},
    sync::{Arc, Mutex},
};

use zip::ZipArchive;

use crate::{
    bytes::{DAMAGED, TOO_BIG, Unreadable, decode},
    xml::{self, Look as _},
};

// A small file can unpack to any size, so what comes out is counted.
const MOST_PARTS: usize = 4_000;
const MOST_UNPACKED: u64 = 256 << 20;
/// The most a part that is read whole may hold.
const MOST_IN_PART: u64 = 32 << 20;

/// The parts of a file, unpacked as they are asked for.
pub struct Package {
    archive: Mutex<ZipArchive<Cursor<Arc<[u8]>>>>,
    names: HashMap<String, usize>,
}

/// What a part points to, by the ids it uses.
#[derive(Default)]
pub struct Relations(HashMap<String, Relation>);

pub struct Relation {
    pub kind: String,
    pub target: String,
    pub is_outside: bool,
}

impl Relations {
    pub fn get(&self, id: &str) -> Option<&Relation> {
        self.0.get(id)
    }

    /// The part an id leads to, inside the file.
    pub fn part(&self, id: &str) -> Option<&str> {
        self.get(id)
            .filter(|relation| !relation.is_outside)
            .map(|relation| relation.target.as_str())
    }

    pub fn of_kind(&self, kind: &str) -> Option<&str> {
        self.0
            .values()
            .find(|relation| !relation.is_outside && relation.kind == kind)
            .map(|relation| relation.target.as_str())
    }
}

impl Package {
    pub fn open(bytes: Arc<[u8]>) -> Result<Self, Unreadable> {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| DAMAGED)?;
        if archive.len() > MOST_PARTS {
            return Err(TOO_BIG);
        }
        let mut names = HashMap::new();
        let mut total = 0u64;
        for index in 0..archive.len() {
            let part = archive.by_index_raw(index).map_err(|_| DAMAGED)?;
            total = total.saturating_add(part.size());
            names.insert(clean(&part.name().map_err(|_| DAMAGED)?), index);
        }
        if total > MOST_UNPACKED {
            return Err(TOO_BIG);
        }
        Ok(Self {
            archive: Mutex::new(archive),
            names,
        })
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains_key(&clean(name))
    }

    pub fn bytes(&self, name: &str) -> Result<Vec<u8>, Unreadable> {
        self.read(name, MOST_IN_PART)
    }

    /// A part however large, within what the whole file may hold.
    pub fn all_bytes(&self, name: &str) -> Result<Vec<u8>, Unreadable> {
        self.read(name, MOST_UNPACKED)
    }

    fn read(&self, name: &str, most: u64) -> Result<Vec<u8>, Unreadable> {
        self.unpack(name, |size, part| {
            if size > most {
                return Err(TOO_BIG);
            }
            let mut bytes = Vec::new();
            // It may hold more than it says.
            part.take(size + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| DAMAGED)?;
            if bytes.len() as u64 > size {
                return Err(DAMAGED);
            }
            Ok(bytes)
        })
    }

    /// Reads a part while it unpacks, for one too large to keep.
    pub fn stream<T>(
        &self,
        name: &str,
        read: impl FnOnce(&mut dyn BufRead) -> Result<T, Unreadable>,
    ) -> Result<T, Unreadable> {
        self.unpack(name, |size, part| {
            read(&mut BufReader::new(part.take(size)))
        })
    }

    fn unpack<T>(
        &self,
        name: &str,
        read: impl FnOnce(u64, &mut dyn Read) -> Result<T, Unreadable>,
    ) -> Result<T, Unreadable> {
        let index = *self.names.get(&clean(name)).ok_or(DAMAGED)?;
        let mut archive = self.archive.lock().map_err(|_| DAMAGED)?;
        let mut part = archive.by_index(index).map_err(|_| DAMAGED)?;
        read(part.size(), &mut part)
    }

    pub fn text(&self, name: &str) -> Result<String, Unreadable> {
        let bytes = self.bytes(name)?;
        let text = decode(&bytes)?;
        Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
    }

    pub fn relations(&self, part: &str) -> Relations {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let name = format!("{folder}/_rels/{file}.rels");
        let Ok(text) = self.text(&name) else {
            return Relations::default();
        };
        let Ok(document) = xml::parse(&text) else {
            return Relations::default();
        };
        let relations = document
            .root_element()
            .all("Relationship")
            .filter_map(|node| {
                let is_outside = node.attr("TargetMode") == Some("External");
                let target = node.attr("Target")?;
                Some((
                    node.attr("Id")?.to_owned(),
                    Relation {
                        kind: node.attr("Type")?.rsplit('/').next()?.to_owned(),
                        target: if is_outside {
                            target.to_owned()
                        } else {
                            resolve(folder, target)
                        },
                        is_outside,
                    },
                ))
            })
            .collect();
        Relations(relations)
    }

    /// The part the file is about.
    pub fn main(&self, usual: &str) -> String {
        self.relations("")
            .of_kind("officeDocument")
            .filter(|name| self.has(name))
            .unwrap_or(usual)
            .to_owned()
    }
}

/// Names differ in case and slashes between writers.
fn clean(name: &str) -> String {
    name.replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase()
}

fn resolve(folder: &str, target: &str) -> String {
    if target.starts_with('/') {
        return clean(target);
    }
    let mut path: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in target.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            part => path.push(part),
        }
    }
    clean(&path.join("/"))
}
