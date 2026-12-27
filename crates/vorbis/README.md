# paranoid-vorbis

Vorbis sound, as of Ogg files, of WebM and of many games, for packets that nobody vouches for, held to the Paranoid standard: no dependencies,
no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new(head)?;         // the head as Matroska and MP4 have it; Decoder::of(first, third) for Ogg's packets
let frame = decoder.frame(packet);
play(frame.places, frame.samples);             // decoder.rate() a second
```

It has all that Vorbis I has: both kinds of curves (the older one is only in files of before 2002), all three ways to store what is under them,
blocks of 64 to 8,192, and up to 255 channels.

## Decisions

- **The first packet brings no sound,** nor does the first after `reset`: each needs the one before. To begin anywhere, give one packet more
  (`LEAD`). *Why:* the format is made so; what comes out then is the same to the last bit as when all was decoded.
- **`length` says how long a packet is without decoding it.** *Why:* an Ogg page says only where its last packet ends.
- **What is no packet of sound is as if it were silent, and as long as the one before.** `Frame::is_damaged` says so. *Why:* what is after it stays
  in its place. One that only ends early is heard as far as it goes, as the specification has it, and is not called damaged.
- **All books together have four million values at the most** (`Error::TooLarge`). *Why:* a head of a few bytes can ask for as much memory
  as it likes, by codes that no bits pay for. Real ones have some ten thousand.
- **The channels come in the order of players** (left, right, middle, low, …), not in that of the stream, and `places` says which is which. Of
  more than eight, nothing says where they are.
- **What is louder than a million times the loudest, or no number, is silent.** *Why:* a head can have values of any size, and a player should
  never be handed what is no number. Samples a little beyond 1 are not cut: only the player knows how loud it plays.
- **The older curves are rounded as `libvorbis` rounds them.** *Why:* where such a curve is highest, little is left of 32 bits, and with 64 it was
  further from what every player hears.
- **There is no meter.** A packet makes a block of each channel, 8,192 at the most, and reads each value eight times at the most.

## How it was tested

- **On the 21 files that `FFmpeg` tests with** (by hand, 2026-12-27; not part of the tests), from the first betas on, seven of them with the older
  curves: within a millionth of `FFmpeg`'s own decoder.
- **Against that decoder,** as the tests run: sound that `libvorbis` writes with 1 to 8 channels, nine rates and all qualities, within an eighth of the
  last of 16 bits.
- **Against `libvorbis` itself, on streams by lot** that say anything a stream can, with books, curves, pairs and groups of channels that no encoder
  makes. They found two differences that no real file had shown: what is heard of a part that the packet ends in, and points of a curve that are
  higher or lower than there is. The specification leaves both open, and they are as `libvorbis` has them.
- **What `FFmpeg`'s own encoder writes** is compared with `libvorbis`'s decoder: `FFmpeg`'s hears it otherwise, by up to a twentieth of the loudest.
