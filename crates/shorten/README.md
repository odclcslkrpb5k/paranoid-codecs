# paranoid-shorten

Shorten sound (`.shn`), as concerts were shared around the year 2000, for bytes that nobody vouches for, held to the Paranoid standard: no dependencies, no
`unsafe` code, no panics, and every sample as it was.

```rust
let mut decoder = Decoder::new(first_bytes)?;      // Error::Short: give it more of them
loop {
    let bytes = file.read_at(decoder.at(), 65_536); // from there on, as many as there are
    loop {
        match decoder.step(&bytes[used..], is_all) {
            Step::Sound(frame) => play(frame.time, frame.places, frame.samples),
            Step::More => break,                    // read on, from `decoder.at()`
            Step::End { is_whole } => return is_whole,
        }
        used = (decoder.at() - from) as usize;
    }
}
```

It has 8 or 16 bits a sample, and 1 to 8 channels.

## Decisions

- **The file is one stream of bits, so the decoder is given bytes as they come,** and says itself where it goes on. *Why:* there are no packets: nothing in the
  file says where a block begins but the block before it.
- **A copy of the decoder is a place to go back to.** It is a few thousand bytes. *Why:* a file has no table of its places, or one that few programs wrote. Who
  decodes ahead and keeps a copy each second or so can go to any of them at once.
- **Where the file is damaged, the sound ends** (`Step::End { is_whole: false }`). *Why:* there is no sum and no mark, so nobody can know where it is right again.
  What came before is handed out.
- **What was stored is what the first file had,** also where the program that made it took its bytes the wrong way round: the head within says how they lie.
- **Files that were made of neither WAV nor AIFF are refused** (`Error::Unknown`). *Why:* they don't say how many samples a second they have. So are those of
  A-law and µ-law, and of 16 bits without a sign, for which nobody has a file or another program to compare with.
- **A block of a channel may have 8 bytes a sample and 256 KB more.** *Why:* its numbers can be as long as they like, and somebody has to say when it is too much.
- **How far the format reaches is as in `FFmpeg`,** but for the samples from which the next is told: 64, as in the program that all files were made with.

## How it was tested

- **On files by lot, against `FFmpeg`,** as the tests run: all versions, ways to tell a sample, sizes of blocks and numbers of channels, each sample the same.
- **Bytes given one by one, or all at once,** give the same.
- **On a real concert,** whose licence is not known, and that is not here: each sample as in `FFmpeg`.
