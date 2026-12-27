//! One stream of a packet: speech, music or both, and what is heard where one becomes the other (RFC 6716, 4.5).

use crate::music::{Music, Tools};
use crate::numbers::WINDOW;
use crate::packet::{Kind, Mode, SHORT};
use crate::range::Range;
use crate::shares::Form;
use crate::speech::{MADE, Speech};
use crate::{OutOfMemory, grow};

/// The first band of music above speech.
const ABOVE: usize = 17;
/// Samples of a frame of speech at the most: 60 ms.
const SPOKEN: usize = 3 * MADE;
/// Samples in which one becomes the other: 5 ms, of which it is blended in the second half.
const CHANGE: usize = 2 * SHORT;

/// Sound of 5 ms, of two channels.
type Short = [[f32; CHANGE]; 2];

#[derive(Clone, Debug)]
pub(crate) struct Stream {
    speech: Speech,
    music: Music,
    /// What the last frame was.
    last: Option<Mode>,
    /// The last frame of speech ended with music of its own.
    has_led: bool,
    /// How many bands of music the last frame could have.
    bands: usize,
    /// Samples of each frame of the last packet: missing sound is made in pieces as long.
    piece: usize,
    spoken: Vec<i32>,
}

/// Music that a frame of speech has besides, where the one becomes the other.
struct Extra<'a> {
    bytes: &'a [u8],
    /// It is what was before the speech, and not what comes after.
    is_first: bool,
}

/// Two channels' lists, or one's.
fn slices(own: &mut Short, count: usize) -> [&mut [f32]; 2] {
    let [one, two] = own;
    [one, if count > 1 { two } else { &mut [] }]
}

impl Stream {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let mut spoken = Vec::new();
        grow(&mut spoken, 2 * SPOKEN, 0)?;
        Ok(Self {
            speech: Speech::new(),
            music: Music::new(),
            last: None,
            has_led: false,
            bands: 21,
            piece: MADE,
            spoken,
        })
    }

    /// Forgets all sound.
    pub(crate) fn reset(&mut self) {
        self.speech = Speech::new();
        self.music = Music::new();
        (self.last, self.has_led) = (None, false);
    }

    /// Makes the sound of a frame, and returns where the range decoder ended: two decoders that agree on it have read the same.
    pub(crate) fn frame(
        &mut self,
        tools: &Tools,
        kind: &Kind,
        bytes: &[u8],
        to: &mut [&mut [f32]],
    ) -> u32 {
        self.piece = kind.samples.min(MADE);
        if bytes.len() <= 1 {
            // (There is nothing to say: the frame is to be made as if it was missing.)
            self.lose(tools, kind.samples, to);
            return 0;
        }
        let count = to.len();
        let is_music = kind.mode == Mode::Music;
        let mut range = Range::new(bytes);
        let mut over: Short = [[0.0; CHANGE]; 2];
        let mut is_over = match self.last {
            None => false,
            Some(Mode::Music) => !is_music,
            Some(_) => is_music && !self.has_led,
        };
        let length = CHANGE.min(kind.samples);
        if is_over && is_music {
            self.lose(tools, length, slices(&mut over, count).get_mut(..count).unwrap_or_default());
        }
        let mut extra = None;
        let mut size = bytes.len();
        if !is_music {
            if self.last == Some(Mode::Music) {
                self.speech.reset();
            }
            self.speech.set(kind);
            self.speak(Some(&mut range), kind.samples, count);
            (extra, size) = read_extra(&mut range, bytes, kind.mode);
            if extra.is_some() {
                is_over = false;
            } else if is_over {
                self.lose(
                    tools,
                    length,
                    slices(&mut over, count).get_mut(..count).unwrap_or_default(),
                );
            }
        }
        self.bands = kind.bands;
        let mut led: Short = [[0.0; CHANGE]; 2];
        let mut led_range = 0;
        if let Some(own) = extra.as_ref().filter(|own| own.is_first) {
            self.lead(
                tools,
                kind,
                own.bytes,
                slices(&mut led, count).get_mut(..count).unwrap_or_default(),
            );
            led_range = self.music_range();
        }
        self.play(tools, kind, extra.as_ref(), (size > 1).then_some(&mut range), to);
        if let Some(own) = &extra {
            if own.is_first {
                if self.last != Some(Mode::Speech) || self.has_led {
                    begin(&led, to);
                }
            } else {
                self.music = Music::new();
                self.lead(
                    tools,
                    kind,
                    own.bytes,
                    slices(&mut led, count).get_mut(..count).unwrap_or_default(),
                );
                led_range = self.music_range();
                let from = kind.samples.saturating_sub(SHORT);
                for (to, led) in to.iter_mut().zip(&led) {
                    let led = led.get(SHORT..).unwrap_or_default();
                    for ((to, led), window) in to.iter_mut().skip(from).zip(led).zip(&WINDOW) {
                        *to = blend(*to, *led, *window);
                    }
                }
            }
        }
        if is_over && kind.samples >= CHANGE {
            begin(&over, to);
        } else if is_over {
            for (to, over) in to.iter_mut().zip(&over) {
                for ((to, over), window) in to.iter_mut().zip(over).zip(&WINDOW) {
                    *to = blend(*over, *to, *window);
                }
            }
        }
        self.last = Some(kind.mode);
        self.has_led = extra.is_some_and(|own| !own.is_first);
        if size > 1 { range.span ^ led_range } else { 0 }
    }

    /// Where the range decoder ended with the last music.
    fn music_range(&self) -> u32 {
        self.music.seed()
    }

    /// Makes the speech of a frame.
    fn speak(&mut self, range: Option<&mut Range<'_>>, samples: usize, count: usize) {
        let (one, two) = self.spoken.split_at_mut_checked(SPOKEN).unwrap_or_default();
        let mut own = [one, two];
        self.speech.frame(range, own.get_mut(..count).unwrap_or_default(), samples);
    }

    /// Adds the speech to what there is.
    fn add_speech(&self, samples: usize, to: &mut [&mut [f32]]) {
        for (to, own) in to.iter_mut().zip(self.spoken.as_chunks::<SPOKEN>().0) {
            for (to, own) in to.iter_mut().zip(own).take(samples) {
                *to += f32::from(i16::try_from(*own).unwrap_or(0)) / 32_768.0;
            }
        }
    }

    /// Makes music that a frame of speech has besides: 5 ms.
    fn lead(&mut self, tools: &Tools, kind: &Kind, bytes: &[u8], to: &mut [&mut [f32]]) {
        let form = Form { from: 0, to: kind.bands, length: 1, is_pair: kind.is_pair };
        if bytes.len() <= 1 {
            self.conceal(tools, form, to);
        } else {
            self.music.frame(tools, &mut Range::new(bytes), &form, to);
        }
    }

    fn conceal(&mut self, tools: &Tools, mut form: Form, to: &mut [&mut [f32]]) {
        // (It is of the channels that are heard, not of those that were told.)
        form.is_pair = to.len() > 1;
        self.music.conceal(tools, &form, to);
    }

    /// Makes the music of a frame, and puts the speech to it.
    fn play(
        &mut self,
        tools: &Tools,
        kind: &Kind,
        extra: Option<&Extra<'_>>,
        range: Option<&mut Range<'_>>,
        to: &mut [&mut [f32]],
    ) {
        let samples = kind.samples;
        if kind.mode == Mode::Speech {
            for to in to.iter_mut() {
                to.get_mut(..samples).unwrap_or_default().fill(0.0);
            }
            let is_led = self.has_led && extra.is_some_and(|own| own.is_first);
            if self.last == Some(Mode::Both) && !is_led {
                // (What is above speech dies away: a frame of music that says it is silent.)
                let form = Form { from: 0, to: kind.bands, length: 0, is_pair: kind.is_pair };
                self.music.frame(tools, &mut Range::new(&[255, 255]), &form, to);
            }
        } else {
            if self.last.is_some_and(|own| own != kind.mode) && !self.has_led {
                self.music = Music::new();
            }
            let from = if kind.mode == Mode::Both { ABOVE } else { 0 };
            let form =
                Form { from, to: kind.bands, length: length(samples), is_pair: kind.is_pair };
            if let Some(range) = range {
                self.music.frame(tools, range, &form, to);
            } else {
                self.conceal(tools, form, to);
            }
        }
        if kind.mode != Mode::Music {
            self.add_speech(samples, to);
        }
    }

    /// Makes the sound of a frame that is missing.
    pub(crate) fn lose(&mut self, tools: &Tools, samples: usize, to: &mut [&mut [f32]]) {
        let mode = if self.has_led { Some(Mode::Music) } else { self.last };
        let count = to.len();
        let mut from = 0usize;
        while from < samples {
            let length = samples.saturating_sub(from).min(self.piece);
            let mut own: [&mut [f32]; 2] = [&mut [], &mut []];
            for (own, to) in own.iter_mut().zip(to.iter_mut()) {
                *own = to.get_mut(from..from.saturating_add(length)).unwrap_or_default();
                own.fill(0.0);
            }
            let own = own.get_mut(..count).unwrap_or_default();
            if let Some(mode) = mode {
                self.lose_part(tools, mode, length, own);
            }
            from = from.saturating_add(length);
        }
        (self.last, self.has_led) = (mode, false);
    }

    fn lose_part(&mut self, tools: &Tools, mode: Mode, samples: usize, to: &mut [&mut [f32]]) {
        if mode != Mode::Speech {
            let from = if mode == Mode::Both { ABOVE } else { 0 };
            let form = Form { from, to: self.bands, length: length(samples), is_pair: false };
            self.conceal(tools, form, to);
        }
        if mode != Mode::Music {
            self.speak(None, samples, to.len());
            self.add_speech(samples, to);
        }
    }
}

/// How often so many samples are twice 2.5 ms.
fn length(samples: usize) -> u32 {
    samples.checked_div(SHORT).and_then(usize::checked_ilog2).unwrap_or(0).min(3)
}

/// Whether there is music besides after speech, and how many bytes are left without it.
fn read_extra<'a>(
    range: &mut Range<'_>,
    bytes: &'a [u8],
    mode: Mode,
) -> (Option<Extra<'a>>, usize) {
    let is_both = mode == Mode::Both;
    let size = bytes.len();
    let bits = range.bits_of_all();
    let least = if is_both { 37 } else { 17 };
    if range.told().saturating_add(least) > bits || (is_both && !range.chance(12)) {
        return (None, size);
    }
    let is_first = range.chance(1);
    let told = |range: &Range<'_>| usize::try_from(range.told().div_ceil(8)).unwrap_or(0);
    let count = if is_both {
        usize::try_from(range.even(256)).unwrap_or(0).saturating_add(2)
    } else {
        size.saturating_sub(told(range))
    };
    match size.checked_sub(count) {
        Some(left) if left >= told(range) => {
            range.shorten(count);
            (Some(Extra { bytes: bytes.get(left..).unwrap_or_default(), is_first }), left)
        }
        _ => (None, 0),
    }
}

/// Puts 2.5 ms of other sound to the start, and blends the next.
fn begin(from: &Short, to: &mut [&mut [f32]]) {
    for (to, from) in to.iter_mut().zip(from) {
        let windows = std::iter::repeat_n(&0.0, SHORT).chain(&WINDOW);
        for ((to, from), window) in to.iter_mut().zip(from).zip(windows) {
            *to = blend(*from, *to, *window);
        }
    }
}

/// From the one to the other.
fn blend(one: f32, other: f32, window: f32) -> f32 {
    let part = window * window;
    part * other + (1.0 - part) * one
}
