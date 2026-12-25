#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! An XML reader for untrusted documents (docs/plan.md §4.1g): SVG, and any other XML a paranoid
//! project reads.
//!
//! [`text`] turns a document's bytes into text; [`Reader`] gives its events one after another. It
//! checks that the document is well formed (XML 1.0, fifth edition, and Namespaces in XML 1.0),
//! resolves namespaces, and stops at the first error, saying where; every event before it stands.
//!
//! - Nothing outside the document is ever read, and no entity it declares is expanded unless the
//!   caller asks ([`Options::internal_entities`]).
//! - Values are borrowed from the text where nothing in them had to change.
//! - Every limit is enforced before the memory it bounds is taken, memory is reserved fallibly, and
//!   all work is charged. There is no recursion but the entities', which is bounded.
//!
//! ```
//! use paranoid_xml::{Kind, Options, Reader};
//!
//! let mut reader = Reader::new("<a:doc xmlns:a='urn:x' n='1'>hi</a:doc>", Options::default());
//! while let Some(event) = reader.next_event()? {
//!     if let Kind::Start(start) = event.kind {
//!         assert!(start.name().is("urn:x", "doc"));
//!         assert_eq!(start.attribute(None, "n"), Some("1"));
//!     }
//! }
//! # Ok::<(), paranoid_xml::Error>(())
//! ```

mod chars;
mod doctype;
mod encoding;
mod reader;

pub use doctype::Doctype;
pub use encoding::{Text, text};
pub use reader::{Attribute, Event, Kind, Name, Namespace, Reader, Start};

use std::fmt;

/// The namespace the prefix `xml` always stands for.
pub const XML: &str = "http://www.w3.org/XML/1998/namespace";
/// The namespace of `xmlns` itself, which nothing may be bound to.
const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

/// Why reading stopped. Every `at` is a byte offset into the text given to [`Reader::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The document is not well formed.
    Syntax { at: usize, what: &'static str },
    /// The text ends before the document does.
    Unfinished,
    /// A reference to an entity that is neither XML's own, nor the caller's, nor (if asked for) the
    /// document's.
    UnknownEntity { at: usize },
    /// Well formed perhaps, but not something this crate reads.
    Unsupported(&'static str),
    /// More of something than [`Limits`] allows.
    Limit { at: usize, what: &'static str },
    /// More work than [`Limits::max_work`].
    WorkLimit,
    /// Memory could not be reserved.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { at, what } => write!(f, "not well-formed XML at byte {at}: {what}"),
            Self::Unfinished => f.write_str("the document is not finished"),
            Self::UnknownEntity { at } => write!(f, "an unknown entity at byte {at}"),
            Self::Unsupported(what) => write!(f, "not supported: {what}"),
            Self::Limit { at, what } => write!(f, "over the limit at byte {at}: {what}"),
            Self::WorkLimit => f.write_str("the document takes too much work"),
            Self::OutOfMemory => f.write_str("out of memory"),
        }
    }
}

impl std::error::Error for Error {}

/// What a document may ask for. Texts and values have no limit of their own: they are borrowed, or
/// no longer than the document and what [`Limits::max_expansion`] adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Elements open at once.
    pub max_depth: usize,
    /// Attributes of one element, namespace declarations included. (Each is compared with every
    /// other.)
    pub max_attributes: usize,
    /// Namespace declarations in scope at once.
    pub max_namespaces: usize,
    /// Entities the document may declare, when [`Options::internal_entities`] is set.
    pub max_entities: usize,
    /// Bytes all the document's own entities may expand to, each use counting 16 more.
    pub max_expansion: usize,
    /// Units of work: about one a byte read or copied, and some for each event, attribute, reference
    /// and comparison of names. Long text takes one a byte, a document of nothing but empty
    /// elements 33.
    pub max_work: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_depth: 1024,
            max_attributes: 512,
            max_namespaces: 256,
            max_entities: 256,
            max_expansion: 1 << 20,
            max_work: 1 << 32,
        }
    }
}

/// How to read a document.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options<'a> {
    pub limits: Limits,
    /// Entities known beyond XML's five, by name, and the text each stands for, taken as it is:
    /// `("nbsp", "\u{a0}")`. Looked up in order.
    pub entities: &'a [(&'a str, &'a str)],
    /// Whether to expand the entities the document itself declares in its `DOCTYPE`, as some drawing
    /// programs write them. Those outside the document are never read, and one that holds markup
    /// is refused.
    pub internal_entities: bool,
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Syntax { at: 3, what: "x" }, "not well-formed XML at byte 3: x"),
            (Error::Unfinished, "the document is not finished"),
            (Error::UnknownEntity { at: 3 }, "an unknown entity at byte 3"),
            (Error::Unsupported("x"), "not supported: x"),
            (Error::Limit { at: 3, what: "x" }, "over the limit at byte 3: x"),
            (Error::WorkLimit, "the document takes too much work"),
            (Error::OutOfMemory, "out of memory"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
