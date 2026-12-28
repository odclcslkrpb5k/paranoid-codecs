# paranoid-wma

Windows Media Audio, versions 1 and 2, as `.wma` and `.wmv` files, and some AVI and WAV files, have it, for files that nobody vouches for. Held to
the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let format = Format::read(track.setup(*b"priv")?)?;    // as `paranoid-film` has it, for tracks of `ms` 0x0160 and 0x0161
let mut decoder = Decoder::new(&format)?;
let frame = decoder.frame(packet)?;                    // f32, all channels for a time and then for the next
```

Not there yet: WMA Pro (0x0162), Lossless (0x0163) and Voice (0x000A). They have nothing in common with these but the name.

## Where it comes from

**Nobody published how this sound is stored.** What is known, `FFmpeg`'s authors found out, and their decoder was read to learn how the streams are laid
out. That decoder is under the LGPL and this crate is not, so nothing was copied from it, neither text nor tables:

- **The six books of codes, the book of how loud noise is, the bands of short blocks and the angles that tell a curve were measured.** Streams made for it were
  played, and what they stand for was read from the sound. A book is complete when its codes fill all there is (their shares add up to 1), and
  that was so for all seven.
- **The bands of long blocks** come from the critical bands of hearing, as Zwicker published them; the codes of a curve's steps are AAC's (ISO/IEC 14496-3).
- **The numbers that noise is made of** are not in the streams, and each decoder may have its own. Here they are made as `FFmpeg` makes them, so that the two
  can be compared.

## Decisions

- **Three things look wrong and are right.** Each was decided by real files, not by what seems better:
  - One of the 136 angles has its point in the wrong place (-1.400 amid -0.031 and -0.251). It is so in Microsoft's encoder too: no real file has it, nor
    those that come after it, and too many have the one before.
  - A curve of a short block that is told by angles is only the lowest part of what the angles mean. Where two short blocks next to each other have a
    curve of their own and one of a long block, they are more alike with that in 81 cases of 88.
  - In version 1, without noise, a line is as loud as the curve says three lines lower: there the stored lines jump where the curve does.
- **Version 1 with blocks of several sizes is not proven.** `FFmpeg` mixes up the bands of the sizes there, and no file was found that has it.
- **What is damaged is silent, and as long as it was.** `Frame::is_damaged` says so. *Why:* `FFmpeg` leaves such a packet out, and what follows is too early.
- **`LEAD` is two packets.** *Why:* the first brings only what began in it, and the next still has some of what was not there. Noise is another after a
  jump, as nothing says where it was.
- **`Decoder::lead` says how many samples come before the first that was recorded**, and `finish` hands on the last ones.
- **A call makes some three minutes of sound at the most** (2^24 samples). *Why:* a file may say that its packets have one byte, and each of those can stand for 15
  silent frames: a megabyte would ask for a hundred gigabytes.
- **What is louder than a million times the loudest, or no number, is silent.**
- **There is no meter.** A frame has 2,048 lines of each channel at the most, and a packet 15 frames.

## How it was tested

- **Against `FFmpeg` 8.0.1,** as the tests run: what its encoder writes, in both versions, at seven rates and with all books; and streams by lot of all that
  a stream can say. The same to a fifty-thousandth of the loudest nearby, and to a five-thousandth where a curve is told by angles, of which `FFmpeg` takes the
  root from a table.
- **On 31 public files** (by hand, 2026-12-28; not part of the tests), three of them version 1: the same to -110 dB or better, and to -135 dB where no curve is told by
  angles. Not compared are the damaged packets of three, one that is too short, and the very end of another, where `FFmpeg` plays what was left in its memory.
