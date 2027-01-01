# paranoid-subtitles

Subtitles, held to the Paranoid standard: no dependencies, no `unsafe` code, no panics. As text: files of their own (SRT, `WebVTT`, ASS and SSA), and the
samples of films' tracks (those, and 3GPP's timed text of MP4 and MOV). And as pictures: those of high definition discs (PGS), of DVDs (`VobSub`) and of broadcasts (DVB).

```rust
let file = File::read(&bytes, None, Limits::default())?;       // cues in the order in which they begin, times in milliseconds
let decoder = Decoder::new(track.codec, setup)?;               // or, of a film that paranoid-film reads: `priv` for ASS, `tx3g` for that
decoder.sample(&sample, &mut texts)?;                          // when it is shown is known by the film
```

Those that are pictures, of any film that `paranoid-film` reads, or of a `.sup` or `.sub` file:

```rust
let mut decoder = pictures::Decoder::new(track.codec, setup, pictures::Limits::default())?;    // `priv`; or the text of an `.idx`
// To begin anywhere: back from the last packet until then to one that `begins`, and on from there.
let event = decoder.packet(&packet)?;                          // instead of all that was shown before
for object in event.objects() { /* object.x, .y, .row(y) of numbers, whose colours are in object.palette */ }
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

### Of pictures

- **Numbers and their colours come out, not colours for each pixel.** *Why:* that is a quarter of the memory, and a fade needs nothing but other colours:
  `is_same` says so. Colours are red, green and blue already, and not multiplied by how much they hide.
- **PGS does not say how its colours were made,** so that the size of its picture tells: up to 576 lines BT.601, and BT.709 above. `matrix` says which.
- **All that is shown lies within the whole picture.** What reaches past its edge is cut there, so that nobody has to look at that again.
- **Each thing that is shown has its own colours.** *Why:* the regions of a broadcast's page each have a list of their own, and with one for all of them somebody would sooner
  or later use the wrong one.
- **DVB's regions stay, and are drawn into, until a page begins anew** (ETSI EN 300 743). All of a region is shown, also where nothing is drawn. A page that is told
  again counts as one that begins, as the standard allows. How often pixels may be written in one packet is limited.
- **Of DVB is left out** what is told as letters of a list that no standard has, pixels packed as in PNG (since 2018, and in no film that is known), colours for screens that show
  more, and how far away things are in three dimensions. The first two are said to be damage.
- **What is damaged is left out, not half shown,** and `is_damaged` says so. That is also so where one begins in the midst.
- **Colours that no packet told since a set began anew are transparent.** `FFmpeg` keeps older ones there; a decoder that began at that set could not know them.
- **A DVD's subtitle that comes or goes little by little is shown as it is when it can be seen best,** from its first moment to its last.
- **Without an `.idx`, a DVD's colours are guessed:** a black border, and white letters. They are in the disc's `.IFO` files, which are not read; nor are
  those of some lines, which only menus have. Colours that someone chose for all subtitles in `VobSub` (`custom colors: ON`) are used instead of each one's own.
- **Pixels are made only of what is shown,** two at the most, however many a packet has, and their size is looked at before there is memory for them.

## How it was tested

- **Against `FFmpeg`,** as the tests run: a file that it turns into ASS, `WebVTT` and SRT, and puts into Matroska (as SRT, ASS and `WebVTT`), MP4 and MOV, says
  the same as before, at the same times.
- **Pictures against `FFmpeg`:** sets of PGS made by lot, in a `.sup` file, and subtitles of DVDs made by lot, in `.idx` and `.sub`, are the same but for 1 of 255 in
  PGS's colours, by rounding. Of the files that `FFmpeg` is tested with, all 46 pictures of a DVD's are the same.
- **DVB against `FFmpeg`:** pages made by lot, in a transport stream, are the same but for 1 of 255 in their colours, and so are all 46 of the broadcast that it is tested with. Where
  it does otherwise than the standard says, tests are by hand: it moves pixels to the left that come after one that leaves what is there; and it forgets the last colour of a list.
- By hand: files as people write them, wrong ones, all kinds of letters, and texts made to be looked through again and again.
- **Fuzzed:** pictures lie within the whole, and a decoder that is reset is as new; marks lie in order between letters, cues are in order, and no limit is passed.
