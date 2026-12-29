//! Conversion engine shared by the desktop apps and the command line tool.
//!
//! Every document reader produces the same in-memory [`doc::Document`], and every
//! writer consumes it, so adding one format opens all its pairs at once.

pub mod archive;
pub mod compress;
pub mod convert;
pub mod data;
pub mod doc;
pub mod external;
pub mod format;
pub mod image_conv;
mod lost;
pub mod merge;
pub mod pdf;
pub mod sheet;
mod pdf_word;
mod slides;
mod word;

pub use convert::{Job, Menu, Options, Outcome, common_targets, convert, default_output, menu, targets};
pub use format::{Fidelity, Format, Kind};
pub use lost::Lost;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("cannot convert {from} to {to}")]
    Unsupported { from: &'static str, to: &'static str },
    #[error("unknown file type")]
    UnknownFormat,
    #[error("damaged or unreadable file: {0}")]
    Invalid(String),
    #[error("this PDF is protected by a password")]
    Encrypted,
    #[error("this file is signed: any change would break its signature")]
    Signed,
    #[error("no text found: the PDF is probably a scan")]
    NoText,
    #[error("no table found in this file")]
    NoTable,
    #[error("{0} is needed for this conversion and was not found")]
    MissingTool(&'static str),
    /// One of the files to merge, by its place in the list.
    #[error("{name}: {source}")]
    InFile { at: usize, name: String, source: Box<Error> },
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn invalid(e: impl std::fmt::Display) -> Error {
    Error::Invalid(e.to_string())
}

/// Upper bound for any single decompressed entry (protects against zip bombs).
pub(crate) const MAX_ENTRY: u64 = 1 << 30;
