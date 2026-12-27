//! Previews of Office files, drawn natively: documents, slides and
//! spreadsheets.

mod bytes;
mod drawing;
mod fonts;
mod metafile;
mod numbers;
mod numerals;
mod package;
mod page;
mod pages;
mod paint;
mod parts;
mod pictures;
mod reading;
mod sheet;
mod slides;
mod text;
mod word;
mod xml;
mod zoom;

pub use pages::Pages;
pub use sheet::Sheet;
