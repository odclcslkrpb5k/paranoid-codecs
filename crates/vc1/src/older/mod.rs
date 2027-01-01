//! The films that came before VC-1: MS-MPEG4, of which there are three versions (`MPG4`, `MP42`, and `MP43`, which is known as `DivX` 3 too), and Windows
//! Media Video 7 and 8 (`WMV1` and `WMV2`). Nobody has published them in full. What is here was written after a description that is public
//! (Michael Niedermayer's `msmpeg4.txt`), after the two standards they share most with, and after measurements: see `tables`.

mod blocks;
mod cut;
mod fine;
mod frame;
mod head;
#[cfg(test)]
mod made;

mod run;
mod tables;

pub use run::Run;

/// Which of them a film is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Version {
    /// MS-MPEG4 version 1: `MPG4`.
    First,
    /// Version 2: `MP42`.
    Second,
    /// Version 3: `MP43`, `DIV3` and many other names.
    Third,
    /// Windows Media Video 7: `WMV1`.
    Seven,
    /// Windows Media Video 8: `WMV2`.
    Eight,
}

impl Version {
    /// By the name that films have for it, in capitals or not.
    #[must_use]
    pub fn of(mut name: [u8; 4]) -> Option<Self> {
        name.make_ascii_uppercase();
        match &name {
            b"MPG4" | b"MP41" | b"DIV1" => Some(Self::First),
            b"MP42" | b"DIV2" => Some(Self::Second),
            b"MP43" | b"DIV3" | b"DIV4" | b"DIV5" | b"DIV6" | b"AP41" | b"COL0" | b"COL1"
            | b"MPG3" | b"DVX3" => Some(Self::Third),
            b"WMV1" => Some(Self::Seven),
            b"WMV2" => Some(Self::Eight),
            _ => None,
        }
    }
}
