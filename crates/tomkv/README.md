# paranoid-tomkv

Writes films in Matroska (RFC 9559, `.mkv`): pictures, sound and text of any codec. What they are read with is [`paranoid-film`](../film/README.md). No dependencies, no `unsafe`
code.

```rust
let kind = Kind::Pictures { width, height, shown: None, colour: None, fields: None };
let setup = encoder.description();                              // (of `paranoid-toffv1`; empty for Motion JPEG)
let track = Track { kind, codec: "V_FFV1", setup, each: Some(40_000_000), language: None, name: None };
let (mut writer, first) = Writer::new(&[track])?;
file.write_all(&first)?;
for (number, data) in (0..).zip(&pictures) {
    let sample = Sample { track: 0, time: number * 40_000_000, lasts: None, begins: true, data };
    file.write_all(&writer.sample(&sample)?)?;                  // mostly nothing, and then a second of the film
}
let end = writer.end()?;
file.write_all(&end.last)?;
for (at, bytes) in &end.over {                                  // how long it is, and where the list is
    file.seek(SeekFrom::Start(*at))?;
    file.write_all(bytes)?;
}
```

## Decisions

- **Matroska, and not MP4, MOV or AVI.** *Why:* its standard is free, it takes all codecs that are written here, and a film that was cut off can be played up to there.
- **It gives bytes, and writes no file.** *Why:* the caller knows where they go, and nothing here has to do with files.
- **The caller names the codec** as Matroska does, and brings what it has to know. *Why:* so a codec that comes later needs no new version of this.
- **Times are in tenths of milliseconds.** *Why:* finer ones would leave clusters less than a third of a second long; whole milliseconds, which are usual, move each picture of 23.976 a
  second by up to half of one.
- **A cluster ends at the first picture that stands for itself after a second,** after two seconds in any case, or after 5 MiB. *Why:* a player reads a cluster to begin in it; and a
  film that is never finished loses no more than the last one.
- **The list for seeking has every picture that stands for itself,** and for sound alone one place for each cluster.
- **A track without a language says `und`.** *Why:* if nothing is said, readers take it to be English.
- **Not in it:** chapters, attached files, other notes, laces (several samples in one block), and encryption.

## How it was tested

- Films with FFV1, Motion JPEG, plain sound and text are read again by `paranoid-film`, sample by sample, and by `FFmpeg` 8.0.1, which finds the same pictures, times and facts, also after
  it was told to go to a place, and has nothing to warn of.
- Films that are never finished can be played; samples with long pauses, of more than 5 MiB, and stored before others that are shown earlier, come back at their times.
- A fuzz target writes films of arbitrary samples and reads them again.
