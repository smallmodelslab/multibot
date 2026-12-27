//! Closing the app can interrupt an upload or its acknowledgement. Bring
//! unfinished sends back as drafts, never send them again automatically.

use super::*;
use gpui::ImageFormat;
use multibot_client::{connect::data_folder, protocol::Named};
use serde::{Deserialize, Serialize};
use std::io::{BufReader, BufWriter, Write as _};

// The page's selection key belongs to the window and never goes to the
// runtime. Keep it locally so the restored comment can still be edited.
#[derive(Serialize, Deserialize)]
struct Note {
    #[serde(flatten)]
    comment: Comment,
    #[serde(default)]
    key: String,
}

#[derive(Serialize, Deserialize)]
struct Draft {
    #[serde(default)]
    in_field: bool,
    board: bool,
    board_at: Option<[f64; 2]>,
    text: String,
    comments: Vec<Note>,
    quote: Option<Quote>,
    files: Vec<Source>,
}

#[derive(Serialize, Deserialize)]
enum Source {
    Path { path: PathBuf, size: u64 },
    Pasted { kind: String, bytes: String },
}

impl Draft {
    fn save(out: &Outgoing) -> Self {
        Self {
            in_field: false,
            board: out.board,
            board_at: out.board_at,
            text: out.text.clone(),
            comments: out
                .comments
                .iter()
                .map(|comment| Note {
                    comment: comment.clone(),
                    key: comment.key.clone(),
                })
                .collect(),
            quote: out.quote(),
            files: out
                .files
                .iter()
                .map(|file| match &file.from {
                    From::Path(path) => Source::Path {
                        path: path.clone(),
                        size: file.size,
                    },
                    From::Memory(image) => Source::Pasted {
                        kind: image.format.mime_type().into(),
                        bytes: BASE64_STANDARD.encode(&image.bytes),
                    },
                })
                .collect(),
        }
    }

    fn restore(self) -> Result<Outgoing> {
        let mut files = Vec::new();
        for source in self.files {
            files.push(match source {
                Source::Path { path, size } => Picked::at(&path, size),
                Source::Pasted { kind, bytes } => Picked::image(Image::from_bytes(
                    ImageFormat::from_mime_type(&kind).context("Unknown pasted image format.")?,
                    BASE64_STANDARD.decode(bytes)?,
                )),
            });
        }
        Ok(Outgoing {
            recovered: true,
            board: self.board,
            board_at: self.board_at,
            text: self.text,
            files,
            comments: self
                .comments
                .into_iter()
                .map(|note| Comment {
                    key: note.key,
                    ..note.comment
                })
                .collect(),
            replied: self.quote.map(|quote| {
                Arc::new(Message {
                    id: quote.message_id,
                    role: quote.role,
                    text: quote.text,
                    from: quote.from.map(|name| Named { name }),
                    ..Message::default()
                })
            }),
        })
    }
}

fn path() -> PathBuf {
    data_folder().join("unfinished-messages.json")
}

pub(super) fn load(cx: &mut App) -> HashMap<SharedString, Vec<Outgoing>> {
    let mut all = HashMap::new();
    let file = path();
    if file.exists() {
        let read = || -> Result<HashMap<String, Vec<Draft>>> {
            Ok(serde_json::from_reader(BufReader::new(File::open(&file)?))?)
        };
        match read() {
            Err(error) => {
                // Leave a damaged copy available instead of replacing it
                // with this session's drafts at quit.
                let backup = file.with_extension(format!("{}.json", uuid::Uuid::new_v4()));
                if let Err(failure) = fs::rename(&file, backup) {
                    client_log::error(
                        "sending",
                        "Couldn't set aside unfinished messages.",
                        json!({"error":failure.to_string()}),
                    );
                }
                toast::error(&error, cx);
            }
            Ok(saved) => {
                for (thread, drafts) in saved {
                    let id: SharedString = thread.into();
                    let messages = all.entry(id.clone()).or_insert_with(Vec::new);
                    for draft in drafts {
                        let in_field = draft.in_field;
                        match draft.restore() {
                            Ok(out) if in_field => crate::composer::reopen(id.clone(), out, cx),
                            Ok(out) => messages.push(out),
                            Err(error) => toast::error(&error, cx),
                        }
                    }
                }
            }
        }
    }
    all
}

// Capture image references here. Encoding a large paste belongs on
// the background writer, after the composer is free to take input.
pub(crate) struct Drafts {
    restored: Vec<(SharedString, Outgoing)>,
    unsent: HashMap<SharedString, Vec<Outgoing>>,
}

pub(super) fn snapshot(sending: &Sending, closing: bool, cx: &App) -> Drafts {
    let mut unsent = sending.unsent.clone();
    for (thread, queue) in &sending.waiting {
        // During a recovery, don't add unrelated in-flight sends to
        // disk. They only belong here if quitting interrupts them.
        for item in queue {
            if closing || item.outgoing.recovered {
                unsent
                    .entry(thread.clone())
                    .or_default()
                    .push(item.outgoing.clone());
            }
        }
    }
    Drafts {
        restored: crate::composer::restored(cx),
        unsent,
    }
}

impl Drafts {
    pub(crate) fn save(self) -> Result<()> {
        let mut drafts = HashMap::<&str, Vec<Draft>>::new();
        for (thread, out) in &self.restored {
            drafts.entry(thread).or_default().push(Draft {
                in_field: true,
                ..Draft::save(out)
            });
        }
        for (thread, items) in &self.unsent {
            if !items.is_empty() {
                drafts
                    .entry(thread)
                    .or_default()
                    .extend(items.iter().map(Draft::save));
            }
        }
        let file = path();
        if drafts.is_empty() {
            if file.exists() {
                fs::remove_file(file)?;
            }
        } else {
            fs::create_dir_all(data_folder())?;
            let part = file.with_extension("json.part");
            let mut writer = BufWriter::new(File::create(&part)?);
            serde_json::to_writer(&mut writer, &drafts)?;
            writer.flush()?;
            drop(writer);
            fs::rename(part, file)?;
        }
        Ok(())
    }
}
