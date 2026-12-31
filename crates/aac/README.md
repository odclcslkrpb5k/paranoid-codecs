# paranoid-aac

AAC sound (ISO/IEC 14496-3), as of nearly every film in MP4, of broadcasts and of music files, for streams that nobody vouches for, held to
the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut stream = Stream::new();                // frames with heads of their own: `.aac` files and broadcasts
stream.push(bytes)?;                           // cut anywhere
while let Some(frame) = stream.frame()? {      // its samples, rate, speakers' places, and where in the bytes it began
    play(frame.places, frame.samples);
}

let mut decoder = Decoder::new(esds)?;         // frames that a film's file has cut
let frame = decoder.frame(bytes);
```

It has LC, Main and LTP, with high sounds made from low ones (HE-AAC, "SBR") and two sides made from one (HE-AAC v2, "PS"); frames of 1,024
and of 960 samples; up to 7.1 channels and any that a stream lays out itself, with channels that are added to others; ADTS, and LOAS (LATM).

Of USAC (ISO/IEC 23003-3, the sound of xHE-AAC) it has all that is stored as such: waves, with noise in their gaps and one channel foretold from
the other, and speech, with frames of 1,024 and of 768 samples, and frames that bring those before them. And it has high sounds ("eSBR") from low ones
of a half, three eighths and a quarter of the rate: copied, or stretched to two to four times their pitch; with their levels told, or foretold from the low
sounds ("PVC"). And it makes two sides of one channel, or of one and a second that tells more of low parts ("MPS212"), before the high sounds or after.

## Decisions

- **A film's frames and a stream's have an entry each,** `Decoder` and `Stream`. *Why:* a film's file says once what the sound is and where
  each frame lies, and then nothing has to be searched for or kept.
- **A frame always gives its sound.** What is damaged is silent, or lacks its high sounds if only those are, and `Frame::is_damaged` says so.
  *Why:* the sound after it stays in its place, and so does the picture beside it.
- **The rate and the places come with each frame** and can change from one to the next. *Why:* that there are high sounds is often
  told only by the first frame that has them, and broadcasts change from two channels to six and back.
- **After `reset`, or a beginning in the midst, give one frame more than is wanted (`Decoder::LEAD`) and leave its sound out.** Each frame's sound is half made of the one
  before. High sounds come back with the first frame that tells of them anew, which encoders see to about twice a second.
- **`Decoder::begins` says which frames can be begun with.** All can but those of USAC, whose first bit tells it. *Why:* not every file marks them, and a free encoder (libxaac)
  makes only the first one so, if nothing else is asked for: then a jump has to begin at the beginning.
- **Noise is the same wherever decoding began.** Numbers that are not stored are noise, by the standard. It is by lot, but each frame's
  lot comes from its own first bytes. *Why:* after a seek a player's sound is that of the film played through; and tests can compare.
- **The first two frames that look like it make a stream,** and after a loss it is searched for again. *Why:* sound can look like a head.
- **Two sides are made as simple decoders make them:** 20 parts, and no phases. The standard allows it, and its reference for phones does it.
  *Why:* encoders hardly use more, and the difference is hard to hear.
- **Channels are not mixed.** `Frame::places` says where each is. *Why:* only the player knows its speakers.
- **There is no meter and there are no limits.** A frame has no more than 8 KB in a stream and 48 channels, however it is made, and what is
  not stored costs nothing to read. A frame of nothing costs as much as one of sound, and no more than sound of that length takes.
- **Echoes end where the high sounds do,** as soon as a frame has fewer of them. *Why:* `FFmpeg` and the 3GPP's own decoder (TS 26.410) both do it.
- **A frame of USAC that does not stand alone is damaged until one has come that does.** Then it is as in the whole stream but for what speech
  still has from before, which fades. A frame that brings others with it (`AudioPreRoll`) has them played first, if those before it are not known.
  *Why:* its numbers are stored by those of the frame before; and that is how the format wants a film begun in its midst.
- **The noise of USAC begins anew with each frame that stands alone.** *Why:* the standard has one lot for the whole stream, and a player's sound after a
  seek would be another each time.
- **Speech is only there for sound stored at 6,000 to 24,000 samples a second.** *Why:* the format's times after which a voice repeats are for these.
- **Filters that shape noise in time count in 64 bits.** *Why:* what is stored can ask for filters that make a wave 20,000 times as loud, and in 32 bits
  as good as nothing of the sound is then right (17 dB; 186 in 64 bits). It costs too little to be measured.
- **Sound of USAC that may be stretched comes a frame later,** also where frames have copies instead. *Why:* stretching needs the low sounds that follow, and
  the format's reference has that delay too, so that a film's times are right with it.
- **Where high sounds begin at another band, the last two frames are stretched again for it** (at a quarter of the rate one of twice the length). *Why:* the
  reference does it, and else a gap would be heard.
- **After levels that were foretold and end late, those go on until the next frame's begin.** *Why:* the reference is silent there, which is a gap of some
  milliseconds in the high sounds.
- **A frame of USAC that is louder than 1,000,000 times full loudness is damaged,** and all before it is forgotten. *Why:* a voice that
  repeats itself grows without end in a damaged stream, until it is no number. Fuzzing found one.
- **What is left of a sound is nothing once it is 300 dB down** (`split::kept`). *Why:* echoes and averages become ever less, down to numbers that
  processors need many times as long for, and stay there, as they are rounded up: a pause took up to ten times as long as sound. *Not taken:* to have
  the processor itself drop such numbers, which needs `unsafe`.
- **How loud a stream says it is, is told (`Decoder::loudness`) and nothing done about it;** and what it says of how to make loud and quiet more even (DRC) is
  passed over. *Why:* only the player knows how loud it plays other things, and one number for each stream keeps the sound as it was made. *Not
  taken yet:* the levels that change with time, for quiet rooms: a player that offers that would need it for every other codec as well.
- **Not in it:** SSR, scalable and error-resilient sound, low-delay AAC; and of USAC sound whose time runs faster and slower (no stream is known
  that has it). `Decoder::new` says `Unknown` for them.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), on streams that the tests make by lot with every tool: 20 of each of ten forms. Without high
  sounds no sample is further off than 1 of 50,000 of the frame's loudest, with them 1 of 1,000 (they make last digits louder).
  Noise is compared by how loud it is: the same to 0.2 dB. Where `FFmpeg` goes wrong the streams avoid it: `src/made.rs` says where.
- **On the ISO's own streams** (ISO/IEC 14496-26; by hand, 2026-12-27; not part of the tests, as they come without a licence to pass them on):
  of 374 sounds with a reference that can be compared, 367 are the same but for the rounding to 16 bits: 0.3 of a step on average (as the root of
  squares) and 1 at the most. The other 7 are of Main, whose predictions depend on how each step is rounded: `FFmpeg` is as far off there. Streams of nothing but noise
  (48) cannot be compared.
- **High sounds with frames of 960 samples** (DAB+) are only read by its own rules: `FFmpeg` leaves them out, and there is no other judge here.
- **USAC against its reference decoder**, Ittiam's libxaac. In the tests are four short streams of low sounds, three of them made by lot: with waves in every kind of
  block, speech with every sort of pulses, changes between the two, and pairs of which one is foretold from the other; no sample is further off
  than the rounding to 16 bits and a quarter of a step. By hand (2026-12-30), on 27 streams by lot with 257 changes between waves and
  speech: 251 of these are the same to 1 of 5,000 of full loudness, and the other 6 come after a tenth of a 16-bit step of sound or less, which
  the reference has rounded and which decides there what a voice repeats. In 16 streams of speech that its own encoder made: 94 dB and better, but for the few samples beyond full loudness, which it cuts.
  High sounds: in the tests five short streams by lot, as close as the others. By hand (2026-12-30), on streams that its encoder made of a voice, tones
  and noise, 90 to 114 dB in all but a few frames, and on some 40 by lot, in which bands, levels, tones and pitches change at any time, 70 dB below the sound and
  better, but where the reference cuts what is beyond full loudness, takes the first channel's pitch for the second one after a change of bands, or decides
  between two pitches by the last digits of 32 bits. (Its table for the products of two and two bands has half the angle at a quarter of the rate, but not
  at a half; ours has half in both: only then the product of tones is a tone, which a test checks.)
  Two sides made of one: in the tests seven short streams by lot, no sample further off than the rounding and three quarters of a step. By hand
  (2026-12-30), on some 110 streams by lot of all three kinds, for the median frame of each: at half the rate 92 to 114 dB before the last
  filter bank for the first two kinds, and 109 dB for the third, which is 77 to 102 dB once high sounds are made of its sides; at the other rates down
  to 61 dB, where high sounds are made of bands that are all but silent,
  which the reference has in whole numbers. For this the reference had to be mended in a dozen places, most of them where a header changes the bands; what Fraunhofer's
  decoder does was the third opinion.
  For all this the reference's filters were made in 64 bits instead of 32, which costs it more accuracy than any of these differences.
  Waves are also as `FFmpeg` has them, 103 dB and better, on the five streams of its own tests.
- **Seeking and loudness on real films** (by hand, 2026-12-30), seven of `FFmpeg`'s tests: sound begun one frame early at a place that `paranoid-film` names is that of
  the whole film to the last bit, wherever it was begun. One that says it is -12.75 LUFS is -12.9 by `FFmpeg`'s measure.
- **Where the two differ on purpose or by a fault of the reference** the streams avoid it: noise that begins anew (the reference was made to do so for the
  tests), a sign in one of its tables, and streams that break the format's rules, which each decoder takes in its own way.
