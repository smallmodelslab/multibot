use roxmltree::{Document, ParsingOptions};

use crate::bytes::{DAMAGED, Unreadable};

pub type Node<'a> = roxmltree::Node<'a, 'a>;

/// The most elements within one another, which the stack has room to read.
const DEEPEST: usize = 1_000;

pub fn parse(text: &str) -> Result<Document<'_>, Unreadable> {
    let options = ParsingOptions {
        nodes_limit: 6_000_000,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(text, options).map_err(|_| DAMAGED)?;
    // How deep each is, from its parent's, which comes before it.
    let mut depths: Vec<usize> = Vec::new();
    for node in document.descendants() {
        let depth = node
            .parent()
            .map_or(0, |parent| depths[parent.id().get_usize()] + 1);
        if depth > DEEPEST {
            return Err(DAMAGED);
        }
        depths.push(depth);
    }
    Ok(document)
}

/// Newer drawings, which come with an older stand-in: what is read here.
const KNOWN: &[&str] = &[
    "wps", "wpg", "wp14", "w14", "w15", "a14", "p14", "p15", "a16", "v", "x14", "c14", "xr",
];

/// Reading by local names, as the two dialects of the format differ only in
/// their namespaces.
pub trait Look<'a>: Sized {
    fn kids(self) -> impl Iterator<Item = Node<'a>>;
    fn all(self, name: &str) -> impl Iterator<Item = Node<'a>>;
    fn child(self, name: &str) -> Option<Node<'a>>;
    fn at(self, path: &[&str]) -> Option<Node<'a>>;
    fn deep(self, name: &str) -> Option<Node<'a>>;
    fn name(self) -> &'a str;
    fn attr(self, name: &str) -> Option<&'a str>;
    /// The relationship an attribute names.
    fn relation(self, name: &str) -> Option<&'a str>;
    fn number(self, name: &str) -> Option<f32>;
    fn val(self) -> Option<&'a str>;
    /// Whether a switch is on: being there is enough.
    fn on(self) -> bool;
    fn switch(self, name: &str) -> Option<bool>;
    fn words(self) -> String;
}

impl<'a> Look<'a> for Node<'a> {
    fn kids(self) -> impl Iterator<Item = Node<'a>> {
        self.children().filter(Node::is_element).flat_map(|node| {
            let chosen = if node.tag_name().name() == "AlternateContent" {
                alternative(node)
            } else {
                Some(node)
            };
            let nested = chosen.is_some_and(|chosen| chosen != node);
            chosen.filter(|_| !nested).into_iter().chain(
                nested
                    .then_some(chosen)
                    .flatten()
                    .into_iter()
                    .flat_map(|it| {
                        it.children()
                            .filter(Node::is_element)
                            .filter(|it| it.tag_name().name() != "AlternateContent")
                    }),
            )
        })
    }

    fn all(self, name: &str) -> impl Iterator<Item = Node<'a>> {
        self.kids().filter(move |node| node.name() == name)
    }

    fn child(self, name: &str) -> Option<Node<'a>> {
        self.kids().find(|node| node.name() == name)
    }

    fn at(self, path: &[&str]) -> Option<Node<'a>> {
        path.iter().try_fold(self, |node, name| node.child(name))
    }

    fn deep(self, name: &str) -> Option<Node<'a>> {
        self.descendants()
            .find(|node| node.tag_name().name() == name)
    }

    fn name(self) -> &'a str {
        self.tag_name().name()
    }

    fn attr(self, name: &str) -> Option<&'a str> {
        self.attributes()
            .find(|attribute| attribute.name() == name)
            .map(|attribute| attribute.value())
    }

    fn relation(self, name: &str) -> Option<&'a str> {
        self.attributes()
            .find(|attribute| {
                attribute.name() == name
                    && attribute
                        .namespace()
                        .is_some_and(|space| space.contains("officeDocument"))
            })
            .map(|attribute| attribute.value())
    }

    fn number(self, name: &str) -> Option<f32> {
        number(self.attr(name)?)
    }

    fn val(self) -> Option<&'a str> {
        self.attr("val")
    }

    fn on(self) -> bool {
        self.val().is_none_or(is_true)
    }

    fn switch(self, name: &str) -> Option<bool> {
        self.child(name).map(Look::on)
    }

    fn words(self) -> String {
        self.descendants()
            .filter(|node| node.is_text())
            .filter_map(|node| node.text())
            .collect()
    }
}

pub fn is_true(text: &str) -> bool {
    matches!(text, "1" | "true" | "on" | "t")
}

/// Never infinite, which would spread to everything measured with it.
pub fn number(text: &str) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|number| number.is_finite())
}

fn alternative<'a>(node: Node<'a>) -> Option<Node<'a>> {
    let mut choices = node.children().filter(Node::is_element);
    choices
        .clone()
        .find(|choice| {
            choice.tag_name().name() == "Choice"
            && choice.attribute("Requires").is_some_and(|names| {
                names
                    .split_whitespace()
                    .all(|name| KNOWN.contains(&name))
            })
            // Ink, whose stand-in is a picture of it.
            && choice.deep("contentPart").is_none()
        })
        .or_else(|| choices.find(|choice| choice.tag_name().name() == "Fallback"))
}
