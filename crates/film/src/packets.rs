//! Films in packets, as they are sent or put on discs (ITU-T H.222.0, ISO/IEC 11172-1): the bytes of each stream are cut into
//! pieces, which lie among those of the others. Or a stream alone, in one piece.

use crate::distance;

/// A packet that is sent, without what some add to each.
const PACKET: usize = 188;
/// How far one is from the next: as they are, with a time of 4 bytes before each (discs), or with 16 more after it.
const STEPS: [usize; 3] = [PACKET, TIMED, 204];
/// With a time before each.
const TIMED: usize = 192;
/// How many packets have to begin as they should for a file to be taken for a film of them.
const SEEN: usize = 5;
/// What begins each.
const SYNC: u8 = 0x47;
/// The most bytes that the head of a piece of a stream takes: 9, and as many as a byte can say.
const HEAD: usize = 9 + 255;
/// How many bytes are wanted where such a head may be: with 6 more, for what is before it on a disc.
pub(crate) const AHEAD: usize = HEAD + 6;
/// The most streams that are told apart: a broadcast has some tens of them.
const STREAMS: usize = 256;
/// On discs of high definition the sound of a Dolby `TrueHD` track lies with the same as AC-3 in one stream. The head of each piece says which
/// it is by a number: this is that of the first, which any other but AC-3's is taken for, as `FFmpeg` does.
const EXACT: u8 = 0x72;
/// And this is that of AC-3.
const PLAIN: u8 = 0x76;
/// Before each piece of a file of subtitles that are pictures: `PG`, when it is shown and when it is read, its kind, and its length.
const PICTURE_HEAD: usize = 13;
/// The kind of piece that says how subtitles are put together, which is the first of them.
pub(crate) const PUT_TOGETHER: u8 = 0x16;
/// The most bytes that the list of a programme's streams has (H.222.0, 2.4.4.9: 1021), with 3 before them.
const LIST: usize = 1024;

/// How the packets lie in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Form {
    /// One stream, and no packets.
    #[default]
    Alone,
    /// The same, of HEVC.
    Hevc,
    /// A "program stream", as on discs: packets of any length, each with a start code.
    Disc,
    /// Subtitles of a disc of high definition alone, as programs that copy them write them: each piece after `PG` and two times.
    Pictures,
    /// A "transport stream", as it is sent: packets of 188 bytes, so far from each other.
    Sent(usize),
}

impl Form {
    /// There is one stream, and no packets.
    pub(crate) fn is_alone(self) -> bool {
        matches!(self, Self::Alone | Self::Hevc)
    }
}

/// Which stream a piece is of: the number the packets have, and that of a part of it, on DVDs and where two kinds of sound share a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Stream {
    pub(crate) id: u16,
    pub(crate) part: u8,
}

/// Whether a file of subtitles that are pictures begins here: with what says how some are put together, and after it another piece.
fn is_pictures(bytes: &[u8]) -> bool {
    let Some(&[b'P', b'G', _, _, _, _, _, _, _, _, PUT_TOGETHER, high, low]) = bytes.first_chunk()
    else {
        return false;
    };
    let next = usize::from(u16::from_be_bytes([high, low])).saturating_add(PICTURE_HEAD);
    bytes.get(next..).is_some_and(|own| own.starts_with(b"PG"))
}

/// What a file is that begins with these bytes, and where its first packet lies.
pub(crate) fn form(bytes: &[u8]) -> Option<(Form, u64)> {
    if is_pictures(bytes) {
        return Some((Form::Pictures, 0));
    }
    let zeros = bytes.iter().take_while(|own| **own == 0).count();
    let first = bytes.get(zeros..).unwrap_or_default();
    if zeros >= 2 && first.first() == Some(&1) {
        let at = distance(bytes, first).saturating_sub(2);
        match first.get(1) {
            // (Of MPEG a sequence; and of H.264 one, or what comes before a picture. Both are looked for.)
            Some(0xB3 | 0x06 | 0x09 | 0x27 | 0x47 | 0x67) => return Some((Form::Alone, at)),
            // (Of HEVC what is said of all, or of the next picture, §7.3.1.2.)
            Some(0x40 | 0x42 | 0x46 | 0x4E) if first.get(2) == Some(&1) => {
                return Some((Form::Hevc, at));
            }
            Some(0xBA..) => return Some((Form::Disc, at)),
            _ => {}
        }
    }
    for step in STEPS {
        let begins = |from: &usize| {
            let places = std::iter::successors(Some(*from), |at| at.checked_add(step));
            let mut all = places.map_while(|at| bytes.get(at..)?.first_chunk::<PACKET>());
            let has_all = all.clone().nth(SEEN - 1).is_some();
            has_all && all.all(|own| own.first() == Some(&SYNC))
        };
        // (On discs a time comes first, which can look like the first byte of a packet for as long as this.)
        let usual = if step == TIMED { TIMED.saturating_sub(PACKET) } else { 0 };
        if let Some(from) = std::iter::once(usual).chain(0..step).find(begins) {
            return Some((Form::Sent(step), u64::try_from(from).unwrap_or(0)));
        }
    }
    // (A video CD's file has sectors with heads of their own, between the packets.)
    let is_disc = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"CDXA");
    let has_pack = bytes.windows(4).any(|own| own == [0, 0, 1, 0xBA]);
    (is_disc || has_pack).then_some((Form::Disc, 0))
}

/// What the pieces are given to.
pub(crate) trait Taker {
    type Error;

    /// Whether a stream is wanted: `kind` is what the programme's list says that it is, and `program` which one's.
    fn wants(&mut self, stream: Stream, kind: Option<Named>) -> bool;

    /// Bytes of a stream begin at `at` in the file, all of them that a packet has: `size`. With them begins one of the
    /// stream's own pieces, if `begins`, which may say when it is shown.
    fn piece(&mut self, stream: Stream, own: Piece) -> Result<(), Self::Error>;

    /// The bytes of the last piece, or some of them. Returns whether to go on.
    fn bytes(&mut self, stream: Stream, own: &[u8]) -> Result<bool, Self::Error>;
}

/// What a programme's list says of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Named {
    pub(crate) program: u16,
    /// Its kind (H.222.0, Table 2-34).
    pub(crate) kind: u8,
    /// The programme is on a disc of high definition.
    pub(crate) is_disc: bool,
    /// What kind of sound it is, where a description says it; or that it is subtitles.
    pub(crate) sound: Option<[u8; 4]>,
    /// Of subtitles: the numbers of the pages that are of this language.
    pub(crate) pages: Option<[u8; 4]>,
    pub(crate) language: Option<[u8; 3]>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Piece {
    pub(crate) at: u64,
    pub(crate) size: u64,
    pub(crate) begins: bool,
    /// Of 90,000 a second, and 33 bits.
    pub(crate) time: Option<u64>,
    /// How many bytes the stream's own piece has, if it begins and says it.
    pub(crate) whole: Option<u64>,
}

/// A stream that is sent, while its packets are read.
#[derive(Debug)]
struct Sent {
    id: u16,
    /// The head of its piece, as far as it was read; `None` after it, and before the first.
    head: Option<Vec<u8>>,
    /// Whether a piece has begun.
    is_open: bool,
    /// Which part of the stream the last piece is of, if it has parts, or 0.
    part: u8,
}

/// Goes from packet to packet.
#[derive(Debug, Default)]
pub(crate) struct Walk {
    form: Form,
    /// Where it is in the file, and whose bytes are next: so many of them.
    at: u64,
    /// Where the first packet is, if it is to go back there when it knows whose they are.
    first: Option<u64>,
    whose: Stream,
    left: u64,
    sent: Vec<Sent>,
    /// The packets that have the list of a programme, with what was read of it.
    lists: Vec<(u16, u16, Vec<u8>)>,
    /// It began anywhere, and has not come to a place yet where a packet begins for certain.
    is_adrift: bool,
}

/// What to do after some bytes were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Next {
    /// Go on at this place, with so many bytes at the least.
    At(u64, usize),
    /// There are no more, or no more are wanted.
    Done,
}

impl Walk {
    /// Through a file from its first packet on.
    pub(crate) fn new((form, at): (Form, u64), length: u64) -> Self {
        let left = if form.is_alone() { length.saturating_sub(at) } else { 0 };
        Self { form, at, first: Some(at), left, ..Self::default() }
    }

    /// From the middle of a packet on, for one stream only, of whose bytes so many are left there.
    /// `None` if there is no memory for that.
    pub(crate) fn within(form: Form, at: u64, whose: Stream, left: u64) -> Option<Self> {
        let mut sent = Vec::new();
        sent.try_reserve(1).ok()?;
        sent.push(Sent { id: whose.id, head: None, is_open: true, part: whose.part });
        Some(Self { form, at, first: None, whose, left, sent, lists: Vec::new(), is_adrift: false })
    }

    /// From another place on, or from the first packet, with what is known of the streams: of all, or of one only.
    pub(crate) fn again(
        &self,
        (form, at): (Form, u64),
        one: Option<Stream>,
        is_first: bool,
    ) -> Option<Self> {
        let is_one = |id: u16| one.is_none_or(|own| own.id == id);
        let mut sent = Vec::new();
        sent.try_reserve(self.sent.len()).ok()?;
        for own in self.sent.iter().filter(|own| is_one(own.id)) {
            sent.push(Sent { id: own.id, head: None, is_open: false, part: own.part });
        }
        let mut lists = Vec::new();
        lists.try_reserve(self.lists.len()).ok()?;
        for (program, id, _) in self.lists.iter().filter(|_| one.is_none()) {
            lists.push((*program, *id, Vec::new()));
        }
        Some(Self { form, at, sent, lists, is_adrift: !is_first, ..Self::default() })
    }

    /// Reads the packets in `bytes`, which are those from its place on: as far as the file's `length`.
    pub(crate) fn read<T: Taker>(
        &mut self,
        bytes: &[u8],
        length: u64,
        to: &mut T,
    ) -> Result<Next, T::Error> {
        let mut rest = bytes;
        loop {
            if self.left > 0 {
                let long = usize::try_from(self.left).unwrap_or(usize::MAX).min(rest.len());
                let (own, after) = rest.split_at_checked(long).unwrap_or((rest, &[]));
                if own.is_empty() {
                    return Ok(self.after(length, 1));
                }
                let size = distance(own, &[]);
                self.left = self.left.saturating_sub(size);
                self.at = self.at.saturating_add(size);
                rest = after;
                if !to.bytes(self.whose, own)? {
                    return Ok(Next::Done);
                }
                if let (0, Form::Sent(step)) = (self.left, self.form) {
                    // (On to the next packet, over what is between them.)
                    let gap = step.saturating_sub(PACKET);
                    self.at = self.at.saturating_add(u64::try_from(gap).unwrap_or(0));
                    rest = rest.get(gap..).unwrap_or_default();
                }
                continue;
            }
            // How many bytes there have to be, unless the file ends before.
            let least = match self.form {
                Form::Alone | Form::Hevc => return Ok(Next::Done),
                Form::Disc => AHEAD,
                Form::Pictures => PICTURE_HEAD,
                Form::Sent(step) => step.saturating_add(PACKET),
            };
            let is_last = self.at.saturating_add(distance(rest, &[])) >= length;
            if rest.len() < least && !is_last || rest.is_empty() {
                return Ok(self.after(length, least));
            }
            let skip = match self.form {
                Form::Alone | Form::Hevc => 0,
                Form::Disc => self.on_disc(rest, to)?,
                Form::Pictures => self.picture(rest, to)?,
                Form::Sent(step) => match self.sent(rest, step, to)? {
                    Some(skip) => skip,
                    None => return Ok(Next::Done),
                },
            };
            if let Some(first) = self.first.take_if(|_| !self.sent.is_empty()) {
                // (What came before the list of streams was of no use without it: a part cut out of a broadcast may have half
                // a second of that.)
                self.at = first;
                return Ok(self.after(length, least));
            }
            self.at = self.at.saturating_add(u64::try_from(skip).unwrap_or(0));
            rest = rest.get(skip..).unwrap_or_default();
        }
    }

    fn after(&self, length: u64, least: usize) -> Next {
        if self.at >= length { Next::Done } else { Next::At(self.at, least) }
    }

    /// Looks at a piece of subtitles in a file of their own: how many bytes to go on, to those that a disc has too, from its kind on.
    fn picture<T: Taker>(&mut self, bytes: &[u8], to: &mut T) -> Result<usize, T::Error> {
        let Some(&[b'P', b'G', a, b, c, d, _, _, _, _, _, high, low]) = bytes.first_chunk() else {
            // (On to where another may begin; and at the file's end past all.)
            let next = bytes.windows(2).skip(1).position(|own| own == b"PG");
            let few = if bytes.len() < PICTURE_HEAD {
                bytes.len()
            } else {
                bytes.len().saturating_sub(1)
            };
            return Ok(next.map_or(few, |own| own.saturating_add(1)));
        };
        let stream = Stream::default();
        let size = u64::from(u16::from_be_bytes([high, low])).saturating_add(3);
        let at = self.at.saturating_add(10);
        let time = Some(u32::from_be_bytes([a, b, c, d]).into());
        if to.wants(stream, None) {
            to.piece(stream, Piece { at, size, begins: true, time, whole: None })?;
            (self.whose, self.left) = (stream, size);
            return Ok(10);
        }
        Ok(usize::from(u16::from_be_bytes([high, low])).saturating_add(PICTURE_HEAD))
    }

    /// Looks at what lies here on a disc: how many bytes to go on, to the bytes of a stream or to what may be the next packet.
    fn on_disc<T: Taker>(&mut self, bytes: &[u8], to: &mut T) -> Result<usize, T::Error> {
        // (What sound has in it can look like a packet, but hardly like the head of a pack.)
        let is_adrift = self.is_adrift;
        let code = |own: &[u8]| code(own).filter(|_| !is_adrift || is_pack(own));
        let Some(code) = code(bytes) else {
            // Not where one begins: on to the next that does. (At the end, what is left can be none.)
            let next = bytes.windows(5).position(|own| code(own).is_some());
            let few = if bytes.len() < AHEAD { bytes.len() } else { bytes.len().saturating_sub(4) };
            return Ok(next.unwrap_or(few));
        };
        self.is_adrift = false;
        let long = bytes.get(4..6).and_then(|own| own.first_chunk());
        let long = usize::from(long.map_or(0, |own| u16::from_be_bytes(*own)));
        let all = long.saturating_add(6);
        match code {
            0xB9 => return Ok(4),
            // The head of a pack: of MPEG-2 with some filling at its end, or of MPEG-1.
            0xBA => {
                let is_two = bytes.get(4).is_some_and(|own| own.wrapping_shr(6) == 1);
                let more = usize::from(bytes.get(13).copied().unwrap_or(0) & 7);
                return Ok(if is_two { more.saturating_add(14) } else { 12 });
            }
            0xBD | 0xC0..=0xEF | EXTENDED => {}

            _ => return Ok(all),
        }
        let body = bytes.get(6..).unwrap_or_default();
        let Some((mut skip, time)) = head(body) else { return Ok(all) };
        let mut stream = Stream { id: code.into(), part: 0 };
        if code == 0xBD {
            // Parts of a DVD: which, and what is known before their bytes begin.
            stream.part = body.get(skip).copied().unwrap_or(0);
            skip = skip.saturating_add(match stream.part {
                // (From 0x90 on they are of HD DVDs.)
                0x80..=0x9F | 0xA0..=0xA7 | 0xC0..=0xCF => 4,
                0xB0..=0xBF => 5,

                0x20..=0x3F => 1,
                _ => return Ok(all),
            });
        }
        if code == EXTENDED {
            // (On HD DVDs: which of these it is, another number says.)
            let Some(part) = extension(body).filter(|own| VC1.contains(own)) else {
                return Ok(all);
            };
            stream.part = part;
        }
        let size = long.saturating_sub(skip);
        if size == 0 || !to.wants(stream, None) {
            return Ok(all);
        }
        let size = u64::try_from(size).unwrap_or(0);
        let skip = skip.saturating_add(6);
        let at = self.at.saturating_add(u64::try_from(skip).unwrap_or(0));
        to.piece(stream, Piece { at, size, begins: true, time, whole: None })?;
        (self.whose, self.left) = (stream, size);
        Ok(skip)
    }

    /// Reads a packet that is sent: how many bytes to go on; `None` if no more are wanted.
    fn sent<T: Taker>(
        &mut self,
        bytes: &[u8],
        step: usize,
        to: &mut T,
    ) -> Result<Option<usize>, T::Error> {
        let is_sync = |at: usize| bytes.get(at).is_none_or(|own| *own == SYNC);
        if !is_sync(0) || !is_sync(step) && !is_sync(PACKET) {
            // Something is lost: on to where two packets follow each other. (One byte is looked at, at the least.)
            let end = bytes.len().saturating_sub(step).max(1);
            let next = (1..end).find(|at| is_sync(*at) && is_sync(at.saturating_add(step)));
            return Ok(Some(next.unwrap_or(end)));
        }
        // (The last one may be cut off.)
        let packet = bytes.get(..PACKET).unwrap_or(bytes);
        let &[_, high, low, flags, more, ..] = packet else { return Ok(Some(step)) };
        let id = u16::from_be_bytes([high & 0x1F, low]);
        let begins = high & 0x40 != 0;
        // (Bytes of the packet's own may come first. What is damaged, or secret, is left out.)
        let from = if flags & 0x20 == 0 { 4 } else { usize::from(more).saturating_add(5) };
        let body = packet.get(from..).unwrap_or_default();
        if high & 0x80 != 0 || flags & 0xC0 != 0 || flags & 0x10 == 0 || body.is_empty() {
            return Ok(Some(step));
        }
        let at = self.at.saturating_add(u64::try_from(from).unwrap_or(0));
        if let Some(own) = self.sent.iter_mut().find(|own| own.id == id) {
            let Some((skip, begins, time, whole)) = own.body(body, begins) else {
                return Ok(Some(step));
            };
            let rest = body.get(skip..).unwrap_or_default();
            let stream = Stream { id, part: own.part };
            // (Where there are two in one, one of them may be wanted alone.)
            if !rest.is_empty() && (own.part == 0 || to.wants(stream, None)) {
                let at = at.saturating_add(u64::try_from(skip).unwrap_or(0));
                let size = distance(rest, &[]);
                to.piece(stream, Piece { at, size, begins, time, whole })?;
                if !to.bytes(stream, rest)? {
                    return Ok(None);
                }
            }
        } else if id == 0 {
            self.programs(body, begins);
        } else if let Some(place) = self.lists.iter().position(|own| own.1 == id) {
            self.list(place, body, begins, to);
        }
        Ok(Some(step))
    }

    /// The table that says in which packets the lists of programmes are (H.222.0, 2.4.4.3).
    fn programs(&mut self, body: &[u8], begins: bool) {
        let Some(table) = section(body).filter(|own| begins && own.first() == Some(&0)) else {
            return;
        };
        for own in table.get(8..).unwrap_or_default().as_chunks::<4>().0 {
            let [a, b, c, d] = *own;
            let (program, id) = (u16::from_be_bytes([a, b]), u16::from_be_bytes([c & 0x1F, d]));
            let is_new = self.lists.iter().all(|own| own.1 != id);
            if program > 0
                && is_new
                && self.lists.len() < STREAMS
                && self.lists.try_reserve(1).is_ok()
            {
                self.lists.push((program, id, Vec::new()));
            }
        }
    }

    /// The list of a programme's streams (H.222.0, 2.4.4.9), which may be cut into packets.
    fn list(&mut self, place: usize, body: &[u8], begins: bool, to: &mut impl Taker) {
        let Some((program, _, all)) = self.lists.get_mut(place) else { return };
        let program = *program;
        if begins {
            all.clear();
        } else if all.is_empty() {
            return;
        }
        let few = body.get(..LIST.saturating_sub(all.len()).min(body.len())).unwrap_or_default();
        if all.try_reserve(few.len()).is_err() {
            return;
        }
        all.extend_from_slice(few);
        let Some(table) = section(all).filter(|own| own.first() == Some(&2)) else { return };
        let length = |at: usize| {
            let own = table.get(at..)?.first_chunk()?;
            Some(usize::from(u16::from_be_bytes(*own) & 0xFFF))
        };
        let mut at = length(10).unwrap_or(0).saturating_add(12);
        // (On discs of high definition, some kinds are other ones.)
        let is_disc = table.get(12..at).is_some_and(|own| own.starts_with(b"\x05\x04HDMV"));
        while let Some(&[kind, high, low, ..]) = table.get(at..) {
            let Some(more) = length(at.saturating_add(3)) else { break };
            let from = at.saturating_add(5);
            at = from.saturating_add(more);
            let mut named = Named { program, kind, is_disc, ..Named::default() };
            named.describe(table.get(from..at).unwrap_or_default());
            let id = u16::from_be_bytes([high & 0x1F, low]);
            let is_new = self.sent.iter().all(|own| own.id != id);
            if !is_new || self.sent.len() >= STREAMS {
                continue;
            }
            let part = if is_disc && kind == 0x83 { EXACT } else { 0 };
            let mut is_wanted = to.wants(Stream { id, part }, Some(named));
            if part != 0 {
                let plain = Named { kind: 0x81, ..named };
                is_wanted |= to.wants(Stream { id, part: PLAIN }, Some(plain));
            }
            if is_wanted {
                if self.sent.try_reserve(1).is_err() {
                    break;
                }
                self.sent.push(Sent { id, head: None, is_open: false, part });
            }
        }
        all.clear();
    }
}

impl Named {
    /// What descriptions say: of three letters, or of sound that has no kind of its own (ETSI EN 300 468, annex D).
    fn describe(&mut self, all: &[u8]) {
        let mut rest = all;
        while let Some((&[tag, long], after)) = rest.split_first_chunk() {
            let own = after.get(..usize::from(long)).unwrap_or(after);
            rest = after.get(usize::from(long)..).unwrap_or_default();
            match tag {
                0x0A => self.language = own.first_chunk().copied(),
                0x6A => self.sound = Some(*b"ac-3"),
                0x7A => self.sound = Some(*b"ec-3"),
                0x7B => self.sound = Some(*b"dtsc"),
                // (Subtitles as pictures, EN 300 468: a language, what kind they are, and their pages. Of several in one stream the first.)
                0x59 => {
                    if let Some(&[a, b, c, _, ref pages @ ..]) = own.first_chunk::<8>() {
                        (self.language, self.sound) = (Some([a, b, c]), Some(*b"dvbs"));
                        self.pages = Some(*pages);
                    }
                }
                0x05 if own.starts_with(b"AC-3") => self.sound = Some(*b"ac-3"),
                _ => {}
            }
        }
    }
}

/// What [`Sent::body`] tells.
type Body = (usize, bool, Option<u64>, Option<u64>);

impl Sent {
    /// What a packet has of it: how many bytes are of its piece's head, whether the piece begins after them, its time, and how many bytes the piece has.
    /// `None` if there are none of its own yet.
    fn body(&mut self, body: &[u8], begins: bool) -> Option<Body> {
        if begins {
            self.is_open = false;
            self.head = Some(Vec::new());
        }
        let Some(own) = &mut self.head else {
            return self.is_open.then_some((0, false, None, None));
        };
        // (Nearly always all of it is in the first packet.)
        let before = own.len();
        let few = body.get(..HEAD.saturating_add(6).saturating_sub(before)).unwrap_or(body);
        own.try_reserve(few.len()).ok()?;
        own.extend_from_slice(few);
        let is_own = code(own).is_none_or(|code| matches!(code, 0xBD | 0xC0..=0xEF | 0xFD));
        let read = own.get(6..).and_then(head).filter(|_| is_own);
        let is_long = own.len() >= HEAD.saturating_add(6);
        let Some((long, time)) = read.filter(|read| own.len() >= read.0.saturating_add(6)) else {
            if is_long || !is_own {
                self.head = None;
            }
            return None;
        };
        if self.part != 0 {
            let is_plain = own.get(6..).and_then(extension) == Some(PLAIN);
            self.part = if is_plain { PLAIN } else { EXACT };
        }
        // (Of pictures it need not be told: then it is 0.)
        let told = own.get(4..6).and_then(|own| own.first_chunk());
        let told = told.map_or(0, |own| usize::from(u16::from_be_bytes(*own)));
        let whole = told.checked_sub(long).and_then(|own| u64::try_from(own).ok());
        (self.head, self.is_open) = (None, true);
        Some((long.saturating_add(6).saturating_sub(before), true, time, whole))
    }
}

/// The number of a piece's stream that is in the last of what its head can have (H.222.0, 2.4.3.6), from after its length on.
fn extension(bytes: &[u8]) -> Option<u8> {
    let &[_, has, long, ..] = bytes else { return None };
    let mut rest = bytes.get(3..)?.get(..usize::from(long))?;
    // Times, one or two; the clock, the rate, how to go fast, who may copy it, and a sum.
    let times = match has.wrapping_shr(6) {
        2 => 5,
        3 => 10,
        _ => 0,
    };
    let sizes = [(0x20, 6), (0x10, 3), (0x08, 1), (0x04, 1), (0x02, 2)];
    let size = |all: usize, own: &(u8, usize)| {
        all.saturating_add(if has & own.0 != 0 { own.1 } else { 0 })
    };
    rest = rest.get(sizes.iter().fold(times, size)..)?;
    let (own, after) = rest.split_first().filter(|_| has & 1 != 0)?;
    // The file's own, the head of a pack, which says how long it is, a counter, and the size of a buffer.
    let mut skip = if own & 0x80 != 0 { 16usize } else { 0 };
    if own & 0x40 != 0 {
        skip = skip.saturating_add(usize::from(*after.get(skip)?)).saturating_add(1);
    }
    for bit in [0x20, 0x10] {
        skip = skip.saturating_add(if own & bit != 0 { 2 } else { 0 });
    }
    // (Its first bit says that it is something else.)
    after.get(skip.saturating_add(1)..)?.first().copied().filter(|to| own & 1 != 0 && *to < 0x80)
}

/// The code of packets of streams that have a number of their own in their heads (H.222.0, table 2-22); and the numbers of those of VC-1 (SMPTE RP 227).
const EXTENDED: u8 = 0xFD;
const VC1: std::ops::RangeInclusive<u8> = 0x55..=0x5F;

/// The last byte of a start code of packets.
fn code(bytes: &[u8]) -> Option<u8> {
    let &[0, 0, 1, code, ..] = bytes else { return None };
    (code >= 0xB9).then_some(code)
}

/// Whether this is the head of a pack, of MPEG-2 or MPEG-1: after its code come two bits, or four, that are always the same.
fn is_pack(bytes: &[u8]) -> bool {
    matches!(bytes, [0, 0, 1, 0xBA, 0x40..=0x7F | 0x20..=0x2F, ..])
}

/// A table, in the first of a list's packets: a byte says how far it is to its beginning, and it says how long it is itself,
/// with four bytes at its end that are a sum of it. `None` if it goes on in the next.
fn section(bytes: &[u8]) -> Option<&[u8]> {
    let (skip, rest) = bytes.split_first()?;
    let own = rest.get(usize::from(*skip)..)?;
    let long = usize::from(u16::from_be_bytes(*own.get(1..)?.first_chunk()?) & 0xFFF);
    own.get(..long.checked_sub(1)?)
}

/// How long the head of a piece is, from after its length on, and when it is shown if it says (H.222.0, 2.4.3.6; ISO/IEC
/// 11172-1, 2.4.3.3). `None` if this is none, or it is cut off.
fn head(bytes: &[u8]) -> Option<(usize, Option<u64>)> {
    let time = |own: &[u8]| {
        let &[first, ref rest @ ..] = own else { return None };
        let [middle, last] = *rest.first_chunk::<4>()?.as_chunks::<2>().0.first_chunk()?;
        let part = |own: [u8; 2]| u64::from(u16::from_be_bytes(own).wrapping_shr(1));
        let high = u64::from(first.wrapping_shr(1) & 7).wrapping_shl(30);
        Some(high | part(middle).wrapping_shl(15) | part(last))
    };
    if let &[0x80..=0xBF, times, long, ..] = bytes {
        let shown = bytes.get(3..).filter(|_| times & 0x80 != 0 && long >= 5).and_then(time);
        return Some((usize::from(long).saturating_add(3), shown));
    }
    // MPEG-1: up to 16 bytes of filling, the size of a buffer, and times.
    let filling = bytes.iter().take(16).take_while(|own| **own == 0xFF).count();
    let mut at = filling;
    if bytes.get(at)?.wrapping_shr(6) == 1 {
        at = at.saturating_add(2);
    }
    let rest = bytes.get(at..)?;
    let more = match rest.first()?.wrapping_shr(4) {
        2 => 5,
        3 => 10,
        0 if rest.first() == Some(&0x0F) => return Some((at.saturating_add(1), None)),
        _ => return None,
    };
    Some((at.saturating_add(more), time(rest)))
}
