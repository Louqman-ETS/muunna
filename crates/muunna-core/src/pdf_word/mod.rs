//! PDF to Word with the same look: each page is measured, then written with paragraphs, tables and
//! pictures that stand at the same places, in text that can still be edited.
//!
//! What has no equivalent in Word (drawings, shaded areas, turned text) goes in a picture behind
//! the text.

mod blocks;
mod names;
mod save;
mod scan;
mod tables;

use crate::{Error, Lost, Result, pdf};

pub fn write(data: Vec<u8>, title: &str, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<(Vec<u8>, Lost)> {
    let file = pdf::open(data)?;
    let mut book = scan::scan(&file, cancelled)?;
    let lost = Lost { scan: book.is_scan(), ..Default::default() };
    let mut layout = blocks::layout(&mut book);
    if cancelled() {
        return Err(Error::Cancelled);
    }
    scan::backgrounds(&file, &mut book, &mut layout, cancelled)?;
    Ok((save::save(&book, &layout, title)?, lost))
}
