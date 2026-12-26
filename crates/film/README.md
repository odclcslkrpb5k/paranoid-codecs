# paranoid-film

Where the pictures and sounds of a film lie in its file, for files that nobody vouches for, held to the Paranoid
standard: no dependencies, no `unsafe` code, no panics. It reads IVF; MP4 and MOV come next.

```rust
let mut reader = Reader::new(length_of_the_file, Limits::default());
while let Some(wanted) = reader.wants() {      // a range of bytes
    reader.give(&read_at(wanted))?;
}
let film = reader.film();                      // tracks, samples, and which is shown when
```

## Decisions

- **It reads nothing itself.** It says which bytes it wants and is given them. *Why:* a player reads as its sandbox
  allows, stops when it likes, and plays a film from a slow disk or a network; nothing here has to know (Eliminate).
- **The film can be asked before it is whole.** `Shown::NotYet` is not `Shown::Nothing`. *Why:* IVF has no index, so its
  frames are found one after the other, and the first picture need not wait for the last.
- **What is given may be more than was wanted,** and what lies in it is not asked for again. *Why:* one read of a
  megabyte holds many small frames.
- **A film that is cut off keeps what is whole,** and says `Error::Truncated`. After any error the film can be asked as
  before; it is only no longer than it is.
- **Where time goes back in IVF, a new piece begins,** right after the frame before it. *Why:* films are joined from
  pieces encoded apart, each from 0 on. Two public test films of 4,000 frames consist of some 35 pieces of up to 120
  (Netflix's Chimera, 2026-12-26); as they are written, one time would mean 35 frames. It also keeps times in order, so
  that the frame shown at a time is found by halving.
- **IVF's count of frames is not looked at.** *Why:* in those films it is the first piece's.
- **Whether decoding can begin with a sample is `None` in IVF,** which does not say. The codec does
  (`paranoid_av1::Run::push`).
- **Memory is bounded by `Limits::index`,** 16 bytes a frame, reserved fallibly as it fills. There is no meter: the work
  is linear in the bytes given and the frames found.
