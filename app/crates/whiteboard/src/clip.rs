//! Elements on the clipboard, as Excalidraw puts them there.

use serde_json::{Map, Value, json};

use crate::scene::{BoardFile, Element};

pub fn write(elements: &[Element], files: &[&BoardFile]) -> String {
    let files: Map<String, Value> = files
        .iter()
        .filter_map(|file| Some((file.id.clone(), serde_json::to_value(file).ok()?)))
        .collect();
    let elements: Vec<Value> = elements.iter().map(Element::to_json).collect();
    json!({ "type": "excalidraw/clipboard", "elements": elements, "files": files }).to_string()
}

/// The elements and images in copied text, if that is what it is.
pub fn read(text: &str) -> Option<(Vec<Element>, Vec<BoardFile>)> {
    if !text.trim_start().starts_with('{') {
        return None;
    }
    let mut copied: Value = serde_json::from_str(text).ok()?;
    let kind = copied["type"].as_str()?;
    if !matches!(
        kind,
        "excalidraw/clipboard" | "excalidraw-api/clipboard" | "excalidraw"
    ) {
        return None;
    }
    let Value::Array(elements) = copied["elements"].take() else {
        return None;
    };
    let elements = elements
        .into_iter()
        .filter_map(Element::from_json)
        .collect();
    let files = match copied["files"].take() {
        Value::Object(files) => files
            .into_iter()
            .filter_map(|(_, file)| serde_json::from_value(file).ok())
            .collect(),
        _ => Vec::new(),
    };
    Some((elements, files))
}
