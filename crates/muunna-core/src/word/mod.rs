//! Word to PDF, page for page.
//!
//! The other writers share a simple document model. This path keeps every measure of the Word file
//! (spacing, tabs, columns, tables, headers, floating pictures) and lays the text out with the rules
//! of Word, so that lines and pages break at the same places.

pub(crate) mod draw;
pub(crate) mod fonts;
pub(crate) mod geometry;
pub(crate) mod layout;
pub(crate) mod model;
pub(crate) mod number;
pub(crate) mod read;
mod table;

use crate::{Lost, Result};

pub fn to_pdf(data: Vec<u8>) -> Result<(Vec<u8>, Lost)> {
    let work = move || {
        let doc = read::read(data)?;
        let (pages, fonts) = layout::run(&doc)?;
        Ok((draw::pdf(&doc, pages, &fonts)?, doc.lost))
    };
    // A file that breaks the engine takes the common path instead.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(crate::invalid("unusual Word document")))
}
