# paranoid-dsd

Sound of one bit a sample and very many of them (DSD), as of SACDs, in DSDIFF files (`.dff`) and Sony's DSF (`.dsf`): made into samples such as others have
them, and unpacked first where it is packed without loss (DST). For files that nobody vouches for. Held to the Paranoid standard: no dependencies, no
`unsafe` code, no panics.

```rust
let form = if track.codec == *b"DST " { Form::Packed } else { Form::Plain };
let mut decoder = Decoder::new(form, sound.channels, sound.rate)?;   // as paranoid-film tells them: 352,800 a second for SACDs
let frame = decoder.frame(packet)?;                                  // one of those that Film::unpack gives
play(sound.rate, frame.samples);                                     // 24 bits; or frame.bits, for what can play these
```

## Decisions

- **Samples of 24 bits, eight times as slow as the bits:** 352,800 a second for SACDs. *Why:* what plays them needs that anyway. The filter is ours, as nobody says what it has to
  be: 0.1 dB is lost at 20 kHz, and what would be heard by mistake is less by 104 dB. `paranoid-wavpack` has the same one from here.
- **The bits are given as well.** *Why:* some converters take them, and then nothing is to be made of them.
- **What is packed is unpacked as MPEG's own program does it,** also with several filters and tables in a frame. *Why:* `FFmpeg` refuses those, and reads one bit
  too many of a table that has one number alone.
- **A packed frame that makes no sense is silent, all of it.** *Why:* what follows a wrong bit is noise as loud as can be, and where that begins is not known. It is noticed because the
  frame has to end where its bytes do. Each frame begins anew, so the next one is right.
- **Up to six channels,** as SACDs have. *Why:* that is what the packed kind allows, and nobody has files with more.
- **There is no meter.** A packed frame has one length, whatever its bytes say, and all bits take as long as each other.

## After a jump

Begin with `reset`, `LEAD` packets before what is to be heard: a sample is made of its own byte and the seven before it.

## How it was tested

With MPEG's own program (as sacd-ripper has it): 60 frames of one to six channels made by lot, with all that a frame can have, come out of it as of this one,
which is what went in. With `FFmpeg` 8.0.1: a file of its test suite, and frames without parts. The tests make such frames, cut them off and
let them go on; a fuzz target reads any bytes.
