# paranoid-opus

Opus sound (RFC 6716 and 8251), as of web films, calls and music files, for packets that nobody vouches for, held to the Paranoid
standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new(head)?;         // the `OpusHead` of Ogg and Matroska, or the `dOps` of MP4
let mut left = decoder.skipped();              // samples of each channel at the start that are not to be heard
let frame = decoder.frame(packet);             // as the file has cut it
play(frame.places, frame.samples);             // 48,000 a second
```

It has all that a packet can be: speech, music, and both at once; frames of 2.5 to 60 ms, up to 120 ms of them in a packet; the changes between
them; and up to 255 channels in as many streams (mapping families 0, 1, 2 and 255).

## Decisions

- **A packet always gives its sound,** and one that is missing or damaged gives what fills in for it: the sound before goes on, ever quieter.
  `Frame::is_damaged` says so. *Why:* what is after it stays in its place, and a gap that fades is heard less than one that clicks.
- **An empty packet is a missing one,** and is as long as the last. *Why:* only the caller knows that there was one.
- **Nothing is left out for the caller.** `skipped()` tells how many samples at the start are not to be heard, but `frame` gives them. *Why:* a
  film's file may say so by its times too, and only the player sees both.
- **After `reset`, give 80 ms more than is wanted (`LEAD`) and leave their sound out,** as RFC 7845 says. *Why:* music is told by how it differs
  from the music before.
- **The head's gain is in the samples.** *Why:* the format has it for every player to follow. Samples can be beyond 1, and are not cut: only the
  player knows how loud it plays.
- **The channels come in the order of players** (left, right, middle, low, …), not in that of Ogg, and `places` says which is which. Of
  family 255, whose channels have no places, and of 2, they are as they are stored.
- **The rate is always 48,000,** and packets of one channel can be heard with two and the other way, as Opus means it.
- **The way of computing is libopus's,** its rounding of speech too. *Why:* the standard says what the numbers are, not
  how gaps and changes sound; encoders are tuned to that decoder.
- **A packet's own second copy of the one before** (FEC) is not used yet: a file loses no packets.
- **There is no meter and there are no limits.** A packet is 120 ms at the most for each stream, and the head says how many there are, each
  paid for by at least a byte in every packet. A frame of nothing costs no more than one of sound. A stream that no channel has is not made.

## How it was tested

- **On the RFC's twelve streams** (RFC 8251; by hand, 2026-12-27; not part of the tests, as they are 70 MB): after every packet the range decoder
  ends where it should, and the sound, with one channel and with two, is within two steps of 16 bits.
- **Against the libopus of the image's `FFmpeg`,** as the tests run: packets by lot of every kind, and those of an encoder with ten settings, are
  within half a step of 16 bits (or of the loudest, if that is beyond 1). Speech of 16 kHz by lot is within 8 half steps where it is louder than can be.
- **Around gaps, against libopus 1.5.2** (`tests/gaps`): after a gap the image's version, 1.6.1, goes on otherwise than 1.5.2, which this follows.
  Speech is equal. Music in gaps is made of a filter for which rounding is much: there we were nearer to 1.5.2 than two builds of it to each other.
- **Where one kind becomes another** no standard says how, and the two versions differ too: fewer than one packet of twenty may be off
  by more than a thousandth.
- **`FFmpeg` is not followed in one thing:** it gives channels of family 255 the order of family 1, though they have no places.
