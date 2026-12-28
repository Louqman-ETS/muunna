//! Word to PDF, page for page.
//!
//! The other writers share a simple document model. This path keeps every measure of the Word file
//! (spacing, tabs, columns, tables, headers, floating pictures) and lays the text out with the rules
//! of Word, so that lines and pages break at the same places.

mod draw;
pub(crate) mod fonts;
mod geometry;
mod layout;
mod model;
mod number;
mod read;
mod table;

use crate::Result;

pub fn to_pdf(data: Vec<u8>) -> Result<Vec<u8>> {
    let work = move || {
        let doc = read::read(data)?;
        let (pages, fonts) = layout::run(&doc)?;
        draw::pdf(&doc, pages, &fonts)
    };
    // A file that breaks the engine takes the common path instead.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(crate::invalid("unusual Word document")))
}
