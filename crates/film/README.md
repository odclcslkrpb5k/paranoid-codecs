# paranoid-film

Where the pictures and sounds of a film lie in its file, for files that nobody vouches for, held to the Paranoid
standard: no dependencies, no `unsafe` code, no panics. It reads MP4 and MOV, whole or in fragments, and IVF.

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
- **The film can be asked before it is whole.** `Shown::NotYet` is not `Shown::Nothing`. *Why:* IVF and films in
  fragments have no index for all, so what they hold is found bit by bit, and the first picture need not wait for the last.
- **What is given may be more than was wanted,** and what lies in it is not asked for again. *Why:* one read of a
  megabyte holds many small frames.
- **A film that is cut off keeps what is whole,** and says `Error::Truncated`. After any error the film can be asked as
  before; it is only no longer than it is. An MP4 whose index comes first is not looked at past it, so its last samples
  may lie past the file's end: compare `at` and `size` with the length.
- **Memory is bounded by `Limits::index`,** reserved fallibly as it fills. There is no meter: reading is linear in the
  bytes given, and a question looks at 64 entries of each table for a sample, and at 1,024 samples at the most.

### MP4 and MOV

- **Tables are looked up as they lie in the file.** Every 64th entry has a mark that says how far those before it go; no
  record is made for a sample. *Why:* a film of three hours has hundreds of thousands, and a table can say that there are
  four thousand million without a byte for each. Films in fragments are the exception, whose samples are kept one by one.
- **Which sample is shown at a time is looked for among those near it,** as pictures are decoded out of order. The
  table's least and greatest distance between decoding and showing say how far to look.
- **Edits: one pause and one part are applied.** That is what makes sound and picture begin together, and all that most
  films have. A film cut into more parts keeps to where the first begins, and says `Track::is_edited`.
- **A fragment keeps the time it says,** also if it is before the end of the one before. *Why:* moved after it, all that
  follow would be late, and the sound would leave the picture.
- **Sound whose table counts each moment as a sample is given in chunks.** *Why:* 48,000 samples of four bytes a second
  are no use to anyone. How large they are comes from the description of the sound, as `QuickTime`'s tables say 1 for
  them; of seven old codecs, whose descriptions do not say it, the size is known here.
- **A codec is named, known or not,** and `Track::setup` finds what the file holds for it by its box's name, so that
  nothing here lists codecs.
- **A track that makes no sense is left out and counted** (`Film::skipped`), and the others can be played.
- **A list of places to begin at that is out of order is not believed:** `Sample::begins` is `None`.
- **Not in it:** more than one description of a track's samples (`Sample::form` says which one it goes by), several
  parts of an edit list, and encryption, which is named (`encv`) and not undone.

### IVF

- **Where time goes back, a new piece begins,** right after the frame before it. *Why:* films are joined from pieces
  encoded apart, each from 0 on. Two public test films of 4,000 frames consist of some 35 pieces of up to 120 (Netflix's
  Chimera, 2026-12-26); as they are written, one time would mean 35 frames. It also keeps times in order, so that the
  frame shown at a time is found by halving.
- **The count of frames is not looked at.** *Why:* in those films it is the first piece's.
- **Whether decoding can begin with a sample is `None`,** as the file does not say. The codec does
  (`paranoid_av1::Run::push`).

## How it was tested

- **Against a list of samples** from which the tests write films: every sample's place, size, times and beginning, and
  the sample shown at every time there is, found the slow way (`tests/mp4.rs`).
- **Against `ffprobe` 8.0.1** (2026-12-26; not part of the tests): the 71 files that FFmpeg tests its own reader with, kept
  because they are odd. In 56 all is the same. In the others the difference is in what is given of a file that is cut
  off, in edits of several parts, in how sound is cut into pieces, and in one film with a gap that its own numbers do not
  have.
