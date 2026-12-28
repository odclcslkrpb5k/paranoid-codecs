# paranoid-subtitles

Subtitles as text, held to the Paranoid standard: no dependencies, no `unsafe` code, no panics. It reads files of their own (SRT, `WebVTT`, ASS and SSA), and
the samples of films' tracks (those, and 3GPP's timed text of MP4 and MOV).

```rust
let file = File::read(&bytes, None, Limits::default())?;       // cues in the order in which they begin, times in milliseconds
let decoder = Decoder::new(track.codec, setup)?;               // or, of a film that paranoid-film reads: `priv` for ASS, `tx3g` for that
decoder.sample(&sample, &mut texts)?;                          // when it is shown is known by the film
```

## Decisions

- **What comes out is plain:** lines, which letters are bold, italic or of a colour, and whether they are shown above, in the middle or below. *Why:* that
  is what a player can show in its own way and what helps to read. Fonts, sizes, places to the point, karaoke and drawings are left out.
- **What is not known is dropped, never shown.** A tag that nobody knows, a comment in braces and a drawing's numbers are no text. But `1 < 2` and
  `<3` are.
- **SRT is read as careless as it is written:** with points for commas, without numbers, with empty lines within a text or none between two. A line of digits
  is a cue's number only if it stands before its times and after an empty line.
- **Letters: what the file begins with, then what the caller names, then UTF-8, then Windows-1252,** and `File::is_guess` says if nobody knew. *Why:*
  old files do not say it, and only someone who reads the language sees that it is wrong; a program can offer `Letters` then. A file with a few broken letters
  that is otherwise UTF-8 stays UTF-8.
- **White is no colour** where a kind always says one (ASS, 3GPP), as players show white anyway, or what someone chose.
- **Cues that end before they begin, or are too many, are left out and counted.** A text is cut at 16 KiB, which is more than any screen shows.
- **There is no meter.** Each byte is read a few times at the most, whatever is in it. Memory is bounded by `Limits`, and reserved fallibly.

## How it was tested

- **Against `FFmpeg`,** as the tests run: a file that it turns into ASS, `WebVTT` and SRT, and puts into Matroska (as SRT, ASS and `WebVTT`), MP4 and MOV, says
  the same as before, at the same times.
- By hand: files as people write them, wrong ones, all kinds of letters, and texts made to be looked through again and again.
- **Fuzzed:** marks lie in order between letters, cues are in order, and no limit is passed.
