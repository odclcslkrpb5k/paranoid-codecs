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
//! Subtitles: as text, and as pictures in [`pictures`]. Of text those of a film's track, sample by sample, and those in files of their own. What comes out is plain lines, with what is italic,
//! bold or of a colour, and whether they are shown above or below. Held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics.

mod ass;
mod boxes;
mod cut;
mod file;
mod letters;
mod pen;
pub mod pictures;
mod tables;
mod tags;

use std::fmt;

pub use file::File;
pub use letters::Letters;

/// Why there are no subtitles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for them.
    OutOfMemory,
    /// The file is larger than allowed.
    TooLarge,
    /// They are of a kind that is not known.
    Unknown,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the subtitles",
            Self::TooLarge => "too large for subtitles",
            Self::Unknown => "no subtitles of a kind that is known",
        })
    }
}

impl std::error::Error for Error {}

/// What a file may have at the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "made by whoever reads a file")]
pub struct Limits {
    /// Bytes of the file.
    pub bytes: usize,
    pub cues: usize,
    /// Bytes of all cues, once they are read.
    pub memory: usize,
}

impl Default for Limits {
    /// 32 MiB of file (the largest of ASS, full of drawings, have some ten), 200,000 cues, and 64 MiB.
    fn default() -> Self {
        Self { bytes: 1 << 25, cues: 200_000, memory: 1 << 26 }
    }
}

/// What kind of file it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Form {
    Srt,
    WebVtt,
    /// And the older SSA.
    Ass,
}

/// How letters look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Style {
    pub is_bold: bool,
    pub is_italic: bool,
    /// Red, green and blue; `None` if none is said, or white in kinds that always say one.
    pub colour: Option<[u8; 3]>,
}

/// Letters that look otherwise than others: from this byte of the text up to that one, which are always between letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mark {
    pub from: usize,
    pub until: usize,
    pub style: Style,
}

/// Which part of the picture it is shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Place {
    Top,
    Middle,
    #[default]
    Bottom,
}

impl Place {
    /// By the keys of a keyboard's block of numbers, as ASS has it: 7 to 9 are above.
    const fn keys(own: u64) -> Self {
        match own {
            7..=9 => Self::Top,
            4..=6 => Self::Middle,
            _ => Self::Bottom,
        }
    }

    /// As SSA had it: 4 more is above, and 8 more in the middle.
    const fn old(own: u64) -> Self {
        match own {
            5..=7 => Self::Top,
            9..=11 => Self::Middle,
            _ => Self::Bottom,
        }
    }
}

/// What is shown at once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Text {
    /// Lines with `\n` between them; never empty.
    pub text: String,
    /// In order, and none within another.
    pub marks: Vec<Mark>,
    pub place: Place,
    /// It was longer than any screen shows, and its end is missing.
    pub is_cut: bool,
}

/// A text and when it is shown, in milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Cue {
    pub from: u64,
    pub until: u64,
    pub text: Text,
}

/// What the samples of a track are.
#[derive(Debug)]
enum Way {
    Tags,
    Vtt,
    /// With two lines before it: a name and the settings.
    Web,
    Timed(Style, Place),
    Script(ass::Script),
}

/// Reads a track's samples, in any order. When each is shown is known by the film.
#[derive(Debug)]
pub struct Decoder(Way);

impl Decoder {
    /// By the codec's name as `paranoid-film` has it (`utf8`, `ass `, `ssa `, `wvtt`, `webv`, `tx3g`, `text`), and what the film holds for it: `priv` for ASS, and
    /// `tx3g` for that; empty for others.
    ///
    /// # Errors
    ///
    /// If the codec is not known, or if there is no memory.
    pub fn new(codec: [u8; 4], setup: &[u8]) -> Result<Self, Error> {
        Ok(Self(match &codec {
            b"utf8" => Way::Tags,
            b"wvtt" => Way::Vtt,
            b"webv" => Way::Web,
            b"text" => Way::Timed(Style::default(), Place::Bottom),
            b"tx3g" => {
                let (style, place) = boxes::described(setup);
                Way::Timed(style, place)
            }
            b"ass " | b"ssa " => {
                if setup.len() > Limits::default().bytes {
                    return Err(Error::TooLarge);
                }
                let mut script = ass::Script::new();
                script.styles(&letters::read(setup, None)?.0)?;
                Way::Script(script)
            }
            _ => return Err(Error::Unknown),
        }))
    }

    /// Adds the texts of a sample: mostly one, and none if nothing is shown.
    ///
    /// # Errors
    ///
    /// If it is larger than any text is, or if there is no memory. What makes no sense is no text.
    pub fn sample(&self, own: &[u8], to: &mut Vec<Text>) -> Result<(), Error> {
        /// Bytes of a sample at the most: a text of 16 KiB with much between.
        const MOST: usize = 1 << 20;
        if own.len() > MOST {
            return Err(Error::TooLarge);
        }
        let text = match &self.0 {
            Way::Timed(style, place) => boxes::timed(own, (*style, *place))?,
            Way::Vtt if boxes::is_boxed(own) => return boxes::boxed(own, to),
            Way::Tags | Way::Vtt => {
                tags::read(cut::lines(&letters::read(own, None)?.0), Place::Bottom)?
            }
            Way::Web => {
                let own = letters::read(own, None)?.0;
                let (settings, text) = cut::cut(cut::cut(&own, b'\n').1.unwrap_or(""), b'\n');
                tags::read(cut::lines(text.unwrap_or("")), file::settings(settings))?
            }
            Way::Script(script) => script.sample(&letters::read(own, None)?.0)?,
        };
        if let Some(text) = text {
            reserve(to)?;
            to.push(text);
        }
        Ok(())
    }
}

/// Room for one more.
fn reserve<T>(all: &mut Vec<T>) -> Result<(), Error> {
    all.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)
}
