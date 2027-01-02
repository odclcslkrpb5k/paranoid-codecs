# paranoid-imc

Intel Music Coder and Indeo Audio, the sound of many AVI films of the 1990s, most of them with Indeo's pictures, for files that nobody vouches for. Held to the
Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
// For a track that `paranoid-film` calls `ms\x04\x01` (Kind::Music) or `ms\x04\x02` (Kind::Indeo).
let mut decoder = Decoder::new(Kind::Indeo, rate, channels)?;
let frame = decoder.frame(packet)?;              // numbers with a point: one of each channel, and then the next ones
```

A block is 64 bytes for 256 samples of one channel. Most blocks tell only how much louder or softer each band is than in the block before, so who goes to a place
looks for a packet of which `starts` says yes, and begins there.

## Decisions

- **Codes, tables and how bits are shared out were measured.** Nobody published them: `FFmpeg` was given blocks whose bits were chosen, and the spectrum worked out from what
  it heard. Its source was not read. *Why:* its licence is not ours, and the owner does not want it followed.
- **Nothing in a block says how many bits a line has;** it follows from how loud the bands are, and a bit more or less makes all after it nonsense. So `share.rs` does it in
  the order that was found, with numbers of 64 bits. In one block in 1500 of films some lines still come out other than in `FFmpeg`. In about half of those two bands want a bit
  as much as each other but for how a number is rounded; why the others differ is not known.
- **A first level of 16 is a level.** `FFmpeg` 8.0.1 takes it for a band with nothing in it, and then reads all lines a bit off. *Why we do not:* in well read blocks small lines are more
  frequent than large ones; in 73 such blocks of films they are as we read them, and as `FFmpeg` reads them all are as frequent, as if drawn by lot.
- **What goes by a block that was not read is silent,** and `is_damaged` says so. *Why:* guessed levels give noise, which may be loud; a block with levels of its own comes soon.
- **Two channels are a sum and a difference if the first block says so,** as it does in all films at hand. `FFmpeg` takes them for that always.
- **Blocks with levels only** (a bit of the head) are silent, as in `FFmpeg`; no film at hand has one.
- **The spectrum is added up line by line.** *Why:* it has 256 lines at most, and a machine adds many samples at once. No faster transform is worth its code here.
- **There is no meter and there are no limits.** *Why:* the work and the memory are 256 samples to 64 bytes that are given.

## How it was tested

Against `FFmpeg` 8.0.1 (in the image): blocks by lot of every kind, and 27 films and files, 34,000 packets, of which all but 23 blocks, and those that begin with a level of 16, sound
the same to more than 40 dB. The bits of films are used up to the last one as they are shared out here, which does not rest on another decoder. A tone made by a program of ours has
the height and loudness it should have. A fuzz target reads any bytes.

## Patents

The formats are from about 1995 to 1998, so patents on them would have ended after 20 years. This is no legal advice.
