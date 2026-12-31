# paranoid-atrac

ATRAC, the sound of Sony's `MiniDiscs` and Walkmans, for files that nobody vouches for. Held to the Paranoid standard: no `unsafe` code, no panics, and no
dependencies outside this family. It decodes the first ATRAC (`.aea`, 292 kbit/s), ATRAC3 (WAV, `.oma`, and `RealMedia`), and `ATRAC3plus` (WAV and `.oma`), with channels
apart or in pairs, up to eight.

```rust
let format = Format { codec: THREE, channels: 2, size: 384, setup };    // what a file says of its sound
let mut decoder = Decoder::new(&format)?;
let frame = decoder.frame(packet)?;              // samples of all channels in turn
```

## Decisions

- **Its numbers were measured,** as nobody describes the formats, and no decoder has a licence that we could take them under. How a frame goes was read in `FFmpeg`; its numbers were not. `FFmpeg` was
  given frames made to ask one thing each, and the sound that came out was compared with waves: which line a word belongs to, how loud its level is, how many bits it has. The taps of the filters
  that join bands are what a single line sounds like, less its wave.
- **Most of what was measured are formulas:** levels are a third of a doubling apart, windows are sines, and gains are whole powers of two. The formula is what is here, not the measured digits.
- **Samples are not cut to between -1 and 1.** *Why:* loud music goes a little beyond, and whoever plays it knows best what to do then.
- **The numbers of `ATRAC3plus` are what was read, bit for bit:** 112 codes of lines, 28 smaller ones, shapes, weights and noise. Its frames say only by their length whether they were understood, so every
  code was tried with many things around it, and counted if all of them were heard as they were written. A set of codes is whole when their shares add up to 1, and each does. The filter's taps are the only
  numbers that are not exact: they are good to about 1 in 10 million.
- **One way of telling how loud tones are is refused,** as neither we nor `FFmpeg` know it. Its flag for noise all over is passed over, as no file at hand has it.
- **`FFmpeg` 8.0.1 is not followed where it is wrong.** It leaves out the bands above that in which the last block begins, and it fades the loudness of a pair's sides between left and right, not between
  before and now. The sounds that FFmpeg's later test suite has for the same files are as ours, to the 16 bits that they have.
- **A frame that makes no sense is silent,** and what comes before it still ends in it. The next is whole again after three frames: `Decoder::LEAD`. (ATRAC3 needs two; a tone
  of `ATRAC3plus` can end by what the frame before it said.) *Why silent, and not guessed:* a guess hides the damage from whoever asks.
- **One way of telling a pair's sides is not known,** as no file at hand has it: the third of four. It is taken for the last.
- **Which channel is for which loudspeaker is for the player to know,** as files do not say it. Of four channels of `ATRAC3plus` the last is behind the listener, in the middle, and so is the last of seven; most other
  files have two there.
- **The first ATRAC's second copy of sizes is passed over.** Players of discs mended damage with it; a file has been mended when it was copied.

## How it is tested

Against `FFmpeg` 8.0.1, on frames by lot that use all there is: every kind of word, plain and coded, tones, gains, and pairs. Ours differ by less than a part in 100,000 of the sound. (They are made so
that they do not meet its two faults.) Real files, which are not here, as their licence is not known: two of `MiniDiscs` are the same to 132 dB, one of ATRAC3 to 130, two of ATRAC3 in pairs to the 16 bits
of the sound that they come with, and two of `ATRAC3plus` to 122 and 123 dB.

Frames of `ATRAC3plus` are bits by lot, drawn again part by part until they make sense: so they have everything that a frame can say. A thousand films of five such frames each were compared once, and some of
them are in the tests.

## Not there

ATRAC9, and the forms that lose nothing.
