//! What a slice says of itself before its macroblocks (§7.3.3).

use crate::Error;
use crate::bits::Bits;
use crate::sets::{Groups, Order, Parameters, Sequence};

/// The most pictures that a slice chooses from: 32 fields (§7.4.3, `num_ref_idx_l0_active_minus1`).
pub(crate) const CHOICES: usize = 32;
/// The most orders about which pictures to keep that are read: two for each field that can be held, and some for all.
const ORDERS: usize = 66;

/// What macroblocks of a slice are made of (Table 7-6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Of their own picture, or of one other each (P).
    One,
    /// Or of two (B).
    Two,
    /// Of their own only (I).
    Own,
    /// As `One` and `Own`, but the same whatever others it is made of (SP, SI).
    SwitchOne,
    SwitchOwn,
}

impl Kind {
    /// How many lists of others there are.
    #[must_use]
    pub fn lists(self) -> usize {
        match self {
            Self::Own | Self::SwitchOwn => 0,
            Self::One | Self::SwitchOne => 1,
            Self::Two => 2,
        }
    }
}

/// Which lines of a frame a picture has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lines {
    All,
    Upper,
    Lower,
}

impl Lines {
    /// Bit 0 for the upper field, bit 1 for the lower.
    pub(crate) fn mask(self) -> u8 {
        match self {
            Self::All => 3,
            Self::Upper => 1,
            Self::Lower => 2,
        }
    }

    pub(crate) fn other(self) -> Self {
        match self {
            Self::All => Self::All,
            Self::Upper => Self::Lower,
            Self::Lower => Self::Upper,
        }
    }
}

/// How a list of pictures is to be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Next comes the one so far before the last one that was named, or after it.
    Before(u32),
    After(u32),
    /// Next comes the one that is held for long under this number.
    Long(u32),
}

/// The changes of a list: one for each place, at the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Changes {
    all: [Change; CHOICES],
    count: usize,
}

impl Changes {
    pub(crate) fn iter(&self) -> impl Iterator<Item = Change> {
        self.all.iter().take(self.count).copied()
    }

    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut own = Self { all: [Change::Long(0); CHOICES], count: 0 };
        if !bits.flag() {
            return Ok(own);
        }
        loop {
            let change = match bits.small(3, "a change of a list of pictures")? {
                0 => Change::Before(bits.long().saturating_add(1)),
                1 => Change::After(bits.long().saturating_add(1)),
                2 => Change::Long(bits.long()),
                _ => return Ok(own),
            };
            let Some(to) = own.all.get_mut(own.count) else {
                return Err(Error::Corrupt("too many changes of a list of pictures"));
            };
            *to = change;
            own.count = own.count.saturating_add(1);
        }
    }
}

/// What a picture says about which are held (`memory_management_control_operation`, 1 to 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keep {
    /// The one so far before this is not needed any more; the same of one that is held for long.
    Drop(u32),
    DropLong(u32),
    /// The one so far before this is held for long, under this number.
    Hold(u32, u32),
    /// There are only so many numbers of such.
    Most(u32),
    /// None is needed any more.
    DropAll,
    /// This one is held for long, under this number.
    HoldThis(u32),
}

/// Which pictures are held after this one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::large_enum_variant, reason = "a `Box` ends the program where there is no memory")]
pub(crate) enum Keeping {
    /// The last ones.
    Last,
    /// None but this, and that for long or not.
    Only {
        is_long: bool,
    },
    Orders {
        all: [Keep; ORDERS],
        count: usize,
    },
}

impl Keeping {
    fn read(bits: &mut Bits<'_>, is_first: bool) -> Result<Self, Error> {
        if is_first {
            bits.skip(1);
            return Ok(Self::Only { is_long: bits.flag() });
        }
        if !bits.flag() {
            return Ok(Self::Last);
        }
        let mut all = [Keep::DropAll; ORDERS];
        for count in 0..ORDERS {
            let own = match bits.small(6, "an order about which pictures to hold")? {
                0 => return Ok(Self::Orders { all, count }),
                1 => Keep::Drop(bits.long().saturating_add(1)),
                2 => Keep::DropLong(bits.long()),
                3 => Keep::Hold(bits.long().saturating_add(1), bits.long()),
                4 => Keep::Most(bits.long()),
                5 => Keep::DropAll,
                _ => Keep::HoldThis(bits.long()),
            };
            if let Some(to) = all.get_mut(count) {
                *to = own;
            }
        }
        Err(Error::Corrupt("too many orders about which pictures to hold"))
    }

    pub(crate) fn orders(&self) -> impl Iterator<Item = Keep> {
        let own = match self {
            Self::Orders { all, count } => all.get(..*count),
            Self::Last | Self::Only { .. } => None,
        };
        own.unwrap_or_default().iter().copied()
    }
}

/// How a picture that others are made of is weighed: for each plane by what it is multiplied, and what is added.
pub type Weight = [(i16, i16); 3];

/// The weights of a slice (§7.4.3.2): how many bits they have after the point, for brightness and colour, and for each list and each
/// place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Balance {
    pub bits: [u8; 2],
    pub all: [[Weight; CHOICES]; 2],
}

impl Balance {
    fn read(
        bits: &mut Bits<'_>,
        counts: [u8; 2],
        lists: usize,
        has_colour: bool,
    ) -> Result<Self, Error> {
        let wrong = "a weight of a picture";
        let first = bits.small(7, wrong)?;
        let after = [first, if has_colour { bits.small(7, wrong)? } else { 0 }];
        let usual = after.map(|own| (1i16.wrapping_shl(own.into()), 0));
        let mut all = [[[usual[0], usual[1], usual[1]]; CHOICES]; 2];
        for (list, count) in all.iter_mut().zip(counts).take(lists) {
            for [light, colours @ ..] in list.iter_mut().take(count.into()) {
                if bits.flag() {
                    pair(bits, light)?;
                }
                if has_colour && bits.flag() {
                    for to in colours {
                        pair(bits, to)?;
                    }
                }
            }
        }
        Ok(Self { bits: after, all })
    }
}

fn pair(bits: &mut Bits<'_>, to: &mut (i16, i16)) -> Result<(), Error> {
    let wrong = "a weight of a picture";
    let by = bits.within((-128, 127), wrong)?;
    *to = (by.into(), bits.within((-128, 127), wrong)?.into());
    Ok(())
}

/// How edges are smoothed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Smoothing {
    pub is_on: bool,
    /// Edges of the slice are left out.
    pub is_inside: bool,
    /// What is added to the quantizer to find how much: twice.
    pub offsets: [i8; 2],
}

/// The header of a slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[expect(clippy::struct_excessive_bools, reason = "as the header has them")]
pub struct Slice {
    /// Its first macroblock, or pair of them.
    pub first: u32,
    pub kind: Kind,
    /// The number of the picture's parameters.
    pub parameters: u8,
    /// Which plane it is of, if they are apart.
    pub plane: u8,
    pub number: u32,
    pub lines: Lines,
    /// The film can begin with this picture (IDR); and a number that is another for each such.
    pub begins: bool,
    pub begin_id: u32,
    /// Others are made of it.
    pub is_used: bool,
    /// What it says of the order of pictures.
    pub(crate) order: (u32, [i32; 2]),
    /// It is there for when another is lost.
    pub is_spare: bool,
    /// Vectors that are not told are those next to it, and not of another picture.
    pub is_spatial: bool,
    /// How many pictures of each list it chooses from.
    pub counts: [u8; 2],
    pub(crate) changes: [Changes; 2],
    pub balance: Option<Balance>,
    pub(crate) keeping: Keeping,
    /// Which of the tables the likelihood of numbers begins with: 0 for slices made of nothing else, or 1 to 3.
    pub table: u8,
    pub quantizer: i8,
    pub switching: i8,
    pub is_switch: bool,
    pub smoothing: Smoothing,
    /// How far groups of slices have grown.
    pub(crate) growth: u32,
    /// After so many bits its macroblocks begin.
    pub(crate) long: usize,
}

/// The kinds of units that are of use (Table 7-1).
pub(crate) const SLICE: u8 = 1;
/// The three parts of a slice whose numbers are sorted by how much they matter.
pub(crate) const PART: u8 = 2;
/// The slice of a picture that a film can begin with.
pub(crate) const FIRST_SLICE: u8 = 5;
pub(crate) const MESSAGE: u8 = 6;
pub(crate) const SEQUENCE: u8 = 7;
pub(crate) const PARAMETERS: u8 = 8;

impl Slice {
    /// The number of the parameters that a slice goes by, which are needed to read more.
    pub(crate) fn whose(data: &[u8]) -> Result<u8, Error> {
        let bits = &mut Bits::new(data);
        bits.long();
        bits.long();
        bits.small(255, "the number of a picture's parameters")
    }

    /// Reads it: of a unit whose first byte is `unit`, and what comes after that. (Only what comes before its macroblocks has to be
    /// there: `is_cut` if the rest is not.)
    pub(crate) fn read(
        (unit, data, is_cut): (u8, &[u8], bool),
        sequence: &Sequence,
        parameters: &Parameters,
    ) -> Result<Self, Error> {
        let bits = &mut Bits::new(data);
        let begins = unit & 31 == FIRST_SLICE;
        let is_used = unit & 0x60 != 0;
        let first = bits.long();
        let kind = match bits.small(9, "a kind of slices")?.checked_rem(5) {
            Some(0) => Kind::One,
            Some(1) => Kind::Two,
            Some(3) => Kind::SwitchOne,
            Some(4) => Kind::SwitchOwn,
            _ => Kind::Own,
        };
        let id = bits.small(255, "the number of a picture's parameters")?;
        let plane = if sequence.is_apart { bits.number(2) } else { 0 };
        let number = bits.number(sequence.number_bits);
        let lines = match (sequence.is_whole, !sequence.is_whole && bits.flag()) {
            (false, true) if bits.flag() => Lines::Lower,
            (false, true) => Lines::Upper,
            _ => Lines::All,
        };
        let begin_id = if begins { bits.long() } else { 0 };
        let has_more = parameters.has_order && lines == Lines::All;
        let mut order = (0, [0; 2]);
        match &sequence.order {
            Order::Told { bits: long } => {
                order.0 = bits.number(*long);
                if has_more {
                    order.1[1] = bits.signed();
                }
            }
            Order::Counted { is_silent: false, .. } => {
                order.1[0] = bits.signed();
                if has_more {
                    order.1[1] = bits.signed();
                }
            }
            Order::Counted { .. } | Order::Same => {}
        }
        let is_spare = parameters.has_spares && bits.long() > 0;
        let is_spatial = kind == Kind::Two && bits.flag();
        let lists = kind.lists();
        let mut counts = parameters.counts;
        if lists > 0 && bits.flag() {
            for to in counts.iter_mut().take(lists) {
                *to = bits.small(31, "how many pictures to choose from")?.saturating_add(1);
            }
        }
        let most = if lines == Lines::All { 16 } else { 32 };
        for (at, own) in counts.iter_mut().enumerate() {
            *own = if at < lists { *own } else { 0 };
            if *own > most {
                return Err(Error::Corrupt("how many pictures to choose from"));
            }
        }
        let mut changes = [Changes { all: [Change::Long(0); CHOICES], count: 0 }; 2];
        for to in changes.iter_mut().take(lists) {
            *to = Changes::read(bits)?;
        }
        let is_weighed = match kind {
            Kind::One | Kind::SwitchOne => parameters.is_weighted,
            Kind::Two => parameters.weighting == 1,
            Kind::Own | Kind::SwitchOwn => false,
        };
        let has_colour = sequence.colours() > 0;
        let balance =
            if is_weighed { Some(Balance::read(bits, counts, lists, has_colour)?) } else { None };
        let keeping = if is_used { Keeping::read(bits, begins)? } else { Keeping::Last };
        let mut own = Self {
            first,
            kind,
            parameters: id,
            plane: u8::try_from(plane).unwrap_or(0),
            number,
            lines,
            begins,
            begin_id,
            is_used,
            order,
            is_spare,
            is_spatial,
            counts,
            changes,
            balance,
            keeping,
            table: 0,
            quantizer: 0,
            switching: 0,
            is_switch: false,
            smoothing: Smoothing { is_on: true, is_inside: false, offsets: [0; 2] },
            growth: 0,
            long: 0,
        };
        own.finish(bits, (sequence, parameters))?;
        if own.plane > 2 {
            return Err(Error::Corrupt("the number of a plane"));
        }
        let is_over =
            bits.is_over() || is_cut && bits.at().saturating_add(64) > data.len().saturating_mul(8);
        if is_over { Err(Error::Truncated) } else { Ok(own) }
    }

    /// The part that is about how numbers are stored, and edges smoothed.
    fn finish(
        &mut self,
        bits: &mut Bits<'_>,
        (sequence, parameters): (&Sequence, &Parameters),
    ) -> Result<(), Error> {
        if parameters.is_arithmetic && self.kind.lists() > 0 {
            self.table = bits.small(2, "a table of likelihoods")?.saturating_add(1);
        }
        let more = sequence.depths[0].saturating_sub(8).saturating_mul(6);
        let least = 0i8.saturating_sub_unsigned(more);
        let quantizer = |own: i8, more: i32, least: i8| {
            let own = i32::from(own).saturating_add(more);
            let own = i8::try_from(own).ok().filter(|own| (least..=51).contains(own));
            own.ok_or(Error::Corrupt("a quantizer"))
        };
        self.quantizer = quantizer(parameters.quantizer, bits.signed(), least)?;
        if matches!(self.kind, Kind::SwitchOne | Kind::SwitchOwn) {
            self.is_switch = self.kind == Kind::SwitchOne && bits.flag();
            self.switching = quantizer(parameters.switching, bits.signed(), 0)?;
        }
        if parameters.has_smoothing {
            let how = bits.small(2, "how edges are smoothed")?;
            self.smoothing.is_on = how != 1;
            self.smoothing.is_inside = how == 2;
            if self.smoothing.is_on {
                for to in &mut self.smoothing.offsets {
                    *to = bits.within((-6, 6), "how edges are smoothed")?.saturating_mul(2);
                }
            }
        }
        if let Groups::Growing { by, .. } = &parameters.groups {
            // (As many bits as the most steps need: §7.4.3.)
            let units =
                if sequence.is_whole { sequence.down } else { sequence.down.wrapping_shr(1) };
            let units = units.saturating_mul(sequence.across);
            let steps = units.div_ceil((*by).max(1));
            let long = u32::BITS.saturating_sub(steps.leading_zeros());
            self.growth = bits.number(long).saturating_mul(*by).min(units);
        }
        self.long = bits.at();
        Ok(())
    }

    /// What says whether two fields are of one frame. If this one lets go of all that is held, numbers begin at 0 with it.
    pub(crate) fn field(&self, is_end: bool) -> Field {
        let Self { number, lines, is_used, begins, .. } = *self;
        let number = if is_end { 0 } else { number };
        Field { number, lines, is_used, begins }
    }

    /// Whether this one is of another picture than the one before it (§7.4.1.2.4).
    pub(crate) fn is_other(&self, last: &Self) -> bool {
        self.number != last.number
            || self.parameters != last.parameters
            || self.lines != last.lines
            || self.is_used != last.is_used
            || self.order != last.order
            || self.begins != last.begins
            || self.begin_id != last.begin_id
    }
}

/// A field, as far as it matters for the other one of its frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Field {
    number: u32,
    lines: Lines,
    is_used: bool,
    begins: bool,
}

impl Field {
    /// Whether this is the second field of the frame whose first one came just before it (§7.4.1.2.4, §3.30).
    pub(crate) fn completes(self, first: Self) -> bool {
        first.number == self.number
            && first.lines == self.lines.other()
            && self.lines != Lines::All
            && (first.is_used || !self.is_used)
            && (first.begins || !self.begins)
    }
}

impl Slice {
    /// One of a frame that was left out: as if it had said nothing (§8.2.5.2).
    pub(crate) fn left_out(number: u32) -> Self {
        let changes = Changes { all: [Change::Long(0); CHOICES], count: 0 };
        Self {
            first: 0,
            kind: Kind::Own,
            parameters: 0,
            plane: 0,
            number,
            lines: Lines::All,
            begins: false,
            begin_id: 0,
            is_used: true,
            order: (0, [0; 2]),
            is_spare: false,
            is_spatial: false,
            counts: [0; 2],
            changes: [changes; 2],
            balance: None,
            keeping: Keeping::Last,
            table: 0,
            quantizer: 0,
            switching: 0,
            is_switch: false,
            smoothing: Smoothing { is_on: false, is_inside: false, offsets: [0; 2] },
            growth: 0,
            long: 0,
        }
    }
}
