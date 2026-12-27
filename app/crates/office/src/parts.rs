//! The XML inside a file, read once however many times it is used.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

use roxmltree::Document;
use typed_arena::Arena;

use crate::{
    bytes::{DAMAGED, TOO_BIG, Unreadable},
    package::{Package, Relations},
    xml::{self, Node},
};

/// The most text read as XML from one file, which takes several times its
/// size to hold.
const MOST_XML: usize = 128 << 20;

#[derive(Default)]
pub struct Store<'a> {
    texts: Arena<String>,
    documents: Arena<Document<'a>>,
}

pub struct Parts<'a> {
    pub package: Arc<Package>,
    store: &'a Store<'a>,
    open: RefCell<HashMap<String, Option<Node<'a>>>>,
    relations: RefCell<HashMap<String, Rc<Relations>>>,
    left: Cell<usize>,
}

impl<'a> Parts<'a> {
    pub fn new(package: Arc<Package>, store: &'a Store<'a>) -> Self {
        Self {
            package,
            store,
            open: RefCell::default(),
            relations: RefCell::default(),
            left: Cell::new(MOST_XML),
        }
    }

    /// The outermost element of a part.
    pub fn root(&self, part: &str) -> Result<Node<'a>, Unreadable> {
        if let Some(found) = self.open.borrow().get(part) {
            return found.ok_or(DAMAGED);
        }
        let read = || {
            let text = self.package.text(part)?;
            let left = self.left.get().checked_sub(text.len()).ok_or(TOO_BIG)?;
            self.left.set(left);
            let text: &'a str = self.store.texts.alloc(text);
            let document: &'a Document<'a> = self.store.documents.alloc(xml::parse(text)?);
            Ok(document.root_element())
        };
        let root = read();
        self.open
            .borrow_mut()
            .insert(part.to_owned(), root.as_ref().ok().copied());
        root
    }

    pub fn relations(&self, part: &str) -> Rc<Relations> {
        self.relations
            .borrow_mut()
            .entry(part.to_owned())
            .or_insert_with(|| Rc::new(self.package.relations(part)))
            .clone()
    }

    /// The part another one leads to by an id.
    pub fn target(&self, part: &str, id: &str) -> Option<String> {
        self.relations(part).part(id).map(str::to_owned)
    }

    /// The one it has of a kind.
    pub fn of_kind(&self, part: &str, kind: &str) -> Option<String> {
        self.relations(part).of_kind(kind).map(str::to_owned)
    }
}
