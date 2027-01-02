# paranoid-film

Where the pictures and sounds of a film lie in its file, for files that nobody vouches for, held to the Paranoid
standard: no dependencies but `paranoid-inflate` (and `paranoid-h264` and `-hevc`, if asked for), no `unsafe` code, no panics. It reads MP4 and MOV, whole or in fragments; Matroska and WebM; MPEG
program and transport streams (`.mpg`, `.vob`, `.ts`, `.m2ts`) of MPEG-1, MPEG-2, H.264 and HEVC, and these alone, and of MPEG-4 and VC-1 (HD DVDs' `.evo` too); AVI; ASF (`.wmv`, `.wma`); Flash (`.flv`); RealMedia (`.rm`, `.rmvb`, `.ra`); DV; MXF (`.mxf`); Ogg; and IVF. Of files of
sound alone it reads WAV (and RF64, BW64, W64), AIFF, CAF, AU, FLAC, and the frames of MP3, AAC, AC-3, E-AC-3, DTS and AMR as they are, WavPack, TTA, Monkey's Audio, Shorten, Musepack, DSDIFF and DSF, and Sony's AEA and OMA.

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
- **`Film::begin` is where to begin to have this sample whole,** not only the last place before it. *Why:* what is stored after such a place
  but shown before it is most often made of pictures from before; a player that begins there would show damage.
- **A film that is cut off keeps what is whole,** and says `Error::Truncated`. After any error the film can be asked as
  before; it is only no longer than it is. An MP4 whose index comes first is not looked at past it, so its last samples
  may lie past the file's end: compare `at` and `size` with the length.
- **Memory is bounded by `Limits::index`,** reserved fallibly as it fills. There is no meter: reading is linear in the
  bytes given, and a question looks at 16 entries of each table for a sample, and at 1,024 samples at the most.

- **Sound of an MP4 can be begun with where a frame stands alone** (the group `prol`), and not only at its keys. *Why:* xHE-AAC tells most frames from
  those before, and has keys only for frames that bring the ones before with them: some files have but one, or none. *What it costs:* the first
  such frame is not all as it is in the whole film, so a player begins one frame early (`paranoid_aac::Decoder::LEAD`). Not read: the group's packed
  form (`csgp`), and groups within fragments.
- **What a film says about itself is one list,** `Film::notes`: for each thing what it is about, a key that is the same for all kinds of films, the
  film's own name for it, its language, and a value. *Why not a field for each:* nobody knows all names that programs have made up. What is not
  known here has `Key::Other` and its name; what is no text and no number is `Value::Data`, with where it lies. Nothing is dropped unsaid.
- **Places are numbers,** as every program would else read `+48.8577+002.295/` by itself; if that makes no sense, it is text.
- **Text is given as it is,** with whatever characters it has: those that turn the direction of writing, or that nobody sees, are for the program
  that shows it to deal with. It is UTF-8 in any case, and what was not is marked. Texts in the letters of old Macintosh computers are put right.
- **There are at most 4,096 notes, 64 KiB of one text and 1 MiB of all.** What is cut off is marked, and what is left out is counted.

- **A text is shown as long as is said of it,** in Matroska: `Sample::until` is its own end, and two may be shown at once. Pictures and sounds end where the
  next begins. Texts that are stored as streams of zlib, as `mkvmerge` does by default, are unpacked by `Film::unpack`.

### Ogg

- **A page counts only if its sum is right.** What is not a whole page is left out, and the next is looked for. *Why:* a page says where the next one is
  and when its packets end; a wrong one would move all that follows. So that a file made for it cannot have the same bytes summed again and again, that
  stops after four times the file's length.
- **How long a packet is comes from its first bytes,** as pages only say when the last packet in them ends. That is known here for Vorbis, Opus, FLAC,
  Speex and Theora; other streams are counted in `Film::skipped`.
- **Vorbis' and Theora's three first packets are one `setup`, `priv`, as Matroska stores them,** Opus has its `dOps` and FLAC its `dfLa`. *Why:* a decoder
  needs to know one form only.
- **Streams that follow each other are one film,** whose times go on; where another begins that needs other first packets, `Sample::form` says so.
- **A film that begins at a second or later begins at 0 here:** it was cut out of a broadcast. The end is cut to where the last page says.
- **A time is found by halves,** as there is no index: `Reader::near` reads some pages and has it. That works once the last page was read, and only for
  films of one part, as times begin anew in each. Sound is read from a quarter of a second before, which decoders need to begin with.

### WavPack, TTA and Monkey's Audio

- **All blocks are gone through by their heads alone,** 32 bytes each, which say where the next one is. `Reader::near` finds a time without that: it guesses a
  place from how long the sound is, and has it after some tries. *Why:* a file of an hour has 7,000 blocks, and a player need not wait for them.
- **The blocks of more than two channels are one sample.** What a block of Matroska has is shorter: its setup is `priv`, and a file's has none.
- **The tag at the end is read first,** right after the first block: `APEv2`, or the first ID3. What is damaged costs that block, and the next, if the
  damage is where it says how long it is.

- **A TTA has a table of how long each frame is,** so all is known at once. Its setup is `priv`: the file's first 22 bytes. A Matroska has no such setup for it: its
  track says the same.
- **Frames of Monkey's Audio have to be put in order,** by `Film::unpack`: of each four bytes in the file the last is the first, counted from the first frame on,
  and a frame may begin within such a group. So a sample's bytes are more than its own, and those of two samples may overlap. Its setup is `priv`: the
  file's head.
- **All of a Shorten is one sample.** *Why:* nothing in it says where any sound is, and to find out is to decode it. Its decoder reads it in parts, as they come, so
  a player begins as soon as with any other. What the sound is is read out of the head of the WAV or AIFF file that lies within.

### MXF

- **What is at the end of the file says where its parts are,** and these where samples are: a list and indexes. Where there is no list, each part says where the
  one before it is; where there is no index that is of use, the whole file is gone through, element by element. *Why:* a film of an hour with eight tracks of
  sound has 800,000 elements at 25 pictures a second.
- **An index is not believed until the last sample that it tells of is found there.** *Why:* writers differ in what they count from.
- **Samples are taken with the key and the length before them,** which `Film::unpack` takes off. *Why:* an index says only where elements begin, and one read for each
  would be needed to know more.
- **What a picture is coded with is told by its first bytes,** and not by the file's labels, which differ from writer to writer, and of which some say nothing.
- **Sound that is in one piece is cut into samples of 4,096 moments,** and its times count these, as in WAV. Sound beside pictures has their times.
- **Sound of D-10 is given as plain numbers:** it is stored as AES3, eight channels of 32 bits.
- **An element may have more than one picture** in it, if its writer put a whole group there. Then `Sample::shown` is that of the first.
- **Not there:** films whose essence is in other files (each of them can be read by itself), uncompressed pictures, JPEG 2000, and headers of AVC-Intra of cameras that
  leave them out.

### AVI

- **No sample has a time there: pictures are counted.** `Sample::shown` is which picture it is, in the order in which they are stored. *Why:* the
  file says no more. Where a codec stores pictures before others that are shown earlier, only the codec knows the order: `Track::is_counted` says
  so, and `Run::place` of `paranoid-mpeg4`, `-h264` and `-hevc` tells which time each has. An empty chunk is no sample but takes its time, as programs mean it.
- **Sound is counted in samples or bytes,** by the head of its stream, or in chunks where that says so. The three ways are all there are.
- **How long so many bytes of sound are, its own description says,** where it tells how many samples a block has, or MP3 has frames of one size. *Why:* the head of the stream
  has that as a rounded number of bytes each second: in most real files with ADPCM, GSM and Intel's two it is off, by up to 5 seconds in an hour. Where the two are more than a
  hundredth apart, which is no rounding, the head of the stream counts.
- **The old index, the new one in parts, or none.** With none, or one that breaks off, or of a film larger than a gigabyte that has only the
  old one, the heads of all samples are read, a few KB at a time; the film is the same, which a test holds. *Why:* films that were cut off while they were
  made are common, and mostly whole but for their index.
- **An index counts from the list or from the file's start.** Programs do either. Which one it is, is told by whether the first entry's place fits.
- **Codecs have one name here for the many they have there** (`XVID`, `DIVX`, `DX50`, `FMP4` and others are `mp4v`). A name that is not known stays as
  it is, and so does what a codec is set up with, as `priv`. Matroska has the same names where a film was AVI before (`V_MS/VFW/FOURCC`), and they are looked up
  in the same list.
- **DV can have its sound inside** ("type 1"): then there are two tracks of the same samples, the picture's and the sound's, both `dvc `.

### ASF

- **A sample is all packets that it lies in,** and `Film::unpack` takes its pieces out of them. *Why:* its bytes lie in pieces among those of others, as in an
  MPEG stream. A sample of which a piece is missing is left out.
- **The index is made from the packets themselves,** all of them. *Why:* the index that a file may have at its end tells only which packet a second begins in.
  `Reader::near` finds a time by halves, and goes back from there until there is a picture to begin with.
- **Windows Media Video has the times of decoding,** so `Track::is_counted` is set for `WMV3` and `vc-1`: the pictures have these times all together. That
  is found by trying: a film with 157 pictures out of order has no time that goes back. Other codecs are written with the times when each is shown.
- **Sound that is strewn over several samples is put back in order,** which `Film::unpack` does as well.
- **A stream that is locked** (DRM) is counted in `Film::skipped`: nobody could decode it.
- **Names are those of Windows Media,** `WM/Year` and the like; what is said of a stream is told of its track, though the file may say it before
  that is known. Covers are files with a place, as elsewhere.

### Flash

- **The index is made from the tags themselves,** 15 bytes of each. *Why:* nothing says where they are but each for the next. What a film says of itself can have a list
  of pictures to begin at; `Reader::near` goes by that, and by halves where there is none.
- **Pictures have the times when they are shown,** as tags have those of decoding and how much later that is.
- **A film whose first time is more than a second is one that was cut out of what was sent,** and is counted from there. A time that goes back by more than a second begins
  another part, which follows the one before; so does a whole film that was put behind another, with a head of its own.
- **Sorenson's H.263 is `FLV1`, On2's VP6 is `VP6F`, or `VP6A` with transparency, screen video `FSV1` and `FSV2`;** Nellymoser's sound is `NELL`, and Flash's own differences `SWFA`.
  *Why:* these names are what other programs use, and Flash has only numbers. The first byte of VP6, which says how much of its pictures is cut off, is left in (`paranoid_vp6::flash` and `split` read what is before a frame),
  and `FFmpeg` takes it out.
- **What RTMP was given later is read as well:** codecs by four letters (HEVC, AV1, VP9, Opus, FLAC, AC-3), and several tracks of a kind, also many in one tag.
- **Where something is broken, the next tag is looked for** whose length stands after it once more.
- **What sets a codec up is taken once.** Films joined together out of several with other settings show only the first rightly.

### RealMedia

- **All packets are gone through,** as nothing says where a picture lies in them: one may be in many, and one packet may have several. `Reader::near` goes by the list at the
  end that says where decoding can begin, or by halves where there is none.
- **Which pictures stand for themselves is read from the pictures,** and so is when they are shown: a few bits of the time are in them. *Why:* what packets say of that is wrong in
  some films, both ways, and a packet has the time of its first piece only.
- **A film whose first packet has a time of more than a second was cut out of a longer one,** and is counted from there. One whose sound begins at 0 and whose pictures come
  later is not: in a public file that begins so the sound goes on evenly from 0, and counted from the first picture the two would be out of step. Pictures of a cut film that are shown before its first one have times before 0.
- **`Film::unpack` makes of a picture's pieces what Matroska stores:** how many there are, where each begins, and then all of them. *Why:* a decoder needs to know one form only.
- **Woven sound is put in order.** Its frames lie scattered over some packets, so that a lost one is heard less; all that belong together are one sample here, and frames of the codec follow
  each other in it. How is told in the head of the track, but for the 38 pairs of parts that change places in Sipro's, which were measured.
- **A track's `priv` is all that its head says,** from `VIDO` or `.ra` on, as in Matroska.
- **Of several forms of a track, made for lines of other speeds, each is a track,** and the one with most bits is the default.
- **Where something is broken, the next packet is looked for** after which another one comes.
- **Woven sound in Matroska is handed on as it is there:** not in order yet.

### Subtitles of a DVD beside a film

- **`Reader::beside` takes all of the `.idx`, and wants nothing of the `.sub`:** that text says when each subtitle is shown and where it lies. *Why:* going through a `.sub` of some
  megabytes only finds the same, and not the languages. The times are those of the text, which someone may have moved (`delay`), and not those in the stream.
- **What nobody has published is taken from what programs do.** They do not agree on `delay`: here each adds to the one before, as in `mkvmerge`, and each
  language begins with none; in `FFmpeg` the last one counts.
- **Two that begin within half a second of each other are one:** some programs cut a long subtitle in two, and give each half a time. `Film::unpack` finds the halves by how many
  bytes the subtitle says that it has.
- **A subtitle is looked for in 128 KiB at the most,** twice what the longest has, or up to the next one of its language.

### Musepack

- **Its sound begins 481 samples before 0,** or more if the file says so, as a decoder gives it that much later. What is before 0 is not to be heard, and neither is
  what is from `Track::ends` on.
- **Frames of version 7 begin anywhere in a byte,** and bytes lie in groups of four with the last first. `Film::unpack` puts them in order, after a byte that says how many bits
  are of the frame before. The index is made from what is before each frame, how many bits it has, so the whole file is read for it.
- **The setup is `priv`:** of version 7 the first 28 bytes, of version 8 what the block `SH` has after the sum of it.
- **How much louder or quieter to play it** is told in decibels by the names that tags have for it (`replaygain_track_gain`), whichever way the file tells it.
- **Chapters of version 8 are not read,** and its table for jumps is not needed.

### AEA and OMA

- **An index that is compressed is unpacked once,** within the same limit of memory, and is then read as any other: old `QuickTime` films have it so (`cmov`). Notes that are told by where they lie in the file
  are left out of such films, as they lie nowhere in it as they are.
- **An index that was made free is read if there is no other.** Programs that write a new index at the end make the old one a `free` box. Some did and wrote none, and the film is still all there (`gt4_tgs2k3.mov`). Where there is a new one, the old one is never looked at.
- **A track tells of the description that most of its samples have,** and `Track::form` says which. Some films begin with a still JPEG, as a second codec in the same track, and were unreadable while the first description was told (`alice_lo_m.mov`).
- **A reader never wants the same bytes for ever:** after 16 times in a row it ends with an error (Engineer; fuzzing fails if any file gets that far). *Why:* each kind of file has steps of its own, and more than once
  a file was found that led in a circle. A player would have waited without end.
- **ATRAC is set up as in WAV,** whatever file it was in: the `priv` of the track is a WAV's format, with ATRAC3's 14 bytes after it. *Why:* a player then has one way for all.
- **Encrypted sound is a track of the codec `enca`** without samples. *Why:* a player can say what is wrong, instead of playing noise or taking the file for a broken one.
- **MP3, AAC and plain numbers in OMA** are as they are elsewhere. What loses nothing in it (ATRAC Advanced Lossless) is a codec without a name.
- **After a tag there has to be Sony's head,** or there is nothing. (Fuzzing found that anything else was a part without bytes, for ever.)

### DSDIFF and DSF

- **Both have `DSD `, bytes of eight bits whose first is the highest, one of each channel after the other;** `Film::unpack` puts those of DSF in that order, which has them in
  blocks and mostly the other way round. Packed frames are `DST `. *Why:* a decoder then has two kinds, and not five.
- **A time is that of eight bits,** as `Sound::rate` is an eighth of what the file says. *Why:* that is how many samples come out.
- **Packed frames are found by the table that may come after them,** which says where 337,000 of them are at once in 4 MB; else by their heads, one read each. A table
  that does not begin where the first frame is, is not believed.
- **Marks of tracks within a disc are not read,** nor which loudspeakers channels are for.

### DV

- **A `.dv` has two tracks of the same samples,** as above, for each frame has its sound within. *Why:* a player then finds sound where it always does, and
  gives what is decoded no other meaning.
- **There is no index to read.** All frames have the same size, which the first blocks tell, so all is known at once however long the film is. A tape on which the
  kind of recording changes would need more; none was found that does.

### MP4 and MOV

- **Tables are looked up as they lie in the file.** Every 16th entry has a mark that says how far those before it go; no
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
  nothing here lists codecs. One name is looked into: `mp4a`, which MP4 has for AAC and MP3 and more, by the number in its `esds`. MP3 is
  `mpga`, as in MPEG streams, AC-3 `ac-3`, and so on; a number without a name is `????`. *Why:* a player that goes by the name would give
  MP3 to its decoder of AAC.
- **How pictures are coded can be asked, and is not looked for:** `Track::coding` (profile, level, bits, how colours are stored, and what they are
  by the codec's own headers, where the film may say nothing), `Track::light` (the
  screen that a film was made on, and how light it gets) and `Track::encoder` (what `x264` and `x265` write of themselves). They take the bytes of the
  first sample. *Why:* films in packets and many others say it only there, a player has that sample in hand anyway, and one that shows nothing
  of it does not pay for it. What the film's own boxes say goes first.
- **So can how sound is coded:** `Track::sound_coding` (profile, loudspeakers, bits a second), of AAC, AC-3 and E-AC-3, DTS and DTS-HD, TrueHD and MLP, MPEG's layers, Vorbis, Opus and FLAC, and whatever
  WAV, AVI, ASF or MP4 say themselves. Loudspeakers have the bits that WAV files have for them. *Why not of all:* where only decoding tells it, as with DTS-HD, nothing is said here
  rather than what may be wrong; and an MP3 says for each frame alone how many bits it has.
- **`Film::layout` says whether an MP4 has its index first, last or in parts.**
- **A track that makes no sense is left out and counted** (`Film::skipped`), and the others can be played.
- **A list of places to begin at that is out of order is not believed:** `Sample::begins` is `None`.
- **Not in it:** more than one description of a track's samples (`Sample::form` says which one it goes by), several
  parts of an edit list, and encryption, which is named (`encv`) and not undone.

- **What it says is read from all the places that are used:** `udta` as QuickTime and as telephones write it, iTunes' list, and that of Apple's and
  Android's cameras, which has names of its own.

### MPEG streams

- **On discs of high definition TrueHD and AC-3 of the same track lie in one stream,** and are two tracks here. *Why:* a player that has no
  decoder of the first can play the second, as its makers meant. Which of them a piece is of is told in its head, after fields that `FFmpeg`
  8.0.1 does not pass over; the test has heads with and without them, and `FFmpeg` agreed on those without (by hand, 2026-12-27).
- **All of the file is read once,** as nothing in it says where its pictures are. The index is made at some 2 GB a second, so
  the disk decides how long it takes; the film can be asked and shown meanwhile. *Why not less:* the player is to come to any
  picture without jitter, and a guess from the size of the file is off by seconds.
- **A time that the index has not come to is found by trying places** (`Reader::near`): guessed from the bytes a second has, then
  halved, by the times that pieces have. What comes of it is another reader that goes on from there, with the same tracks and times,
  but numbers of its own: give its samples to another `Run`, with the film's first sample as its `setup`, as headers may come only once.
  In three films of four minutes and up to 450 MB it read 0.6 to 2.7 MB for a picture on average (200 times each, 2026-12-26), and always
  came to the picture that the whole index has.
- **What cannot be decoded from there is not in it:** neither what comes before the first picture to begin with, nor those after it that are
  shown before it, as they are made of one that is missing. Where no such picture with a time comes early enough, it goes further back,
  at the worst to the beginning.
- **Where a file's times jump, a place can only be found by what they say.** The whole index puts it right. *Why not refuse:* whether
  they jump is not known before all is read.
- **A sample's bytes lie among those of others,** so `Sample::at` and `size` say over which bytes it is strewn, and
  `Film::unpack` puts them together. For other films it only copies them, so that a player need not know which it has.
- **A picture is a frame, or the two fields of one,** with the headers before it. That is what `paranoid-mpeg2` and `paranoid-h264` take.
- **H.264 and HEVC in MPEG streams are features, `h264` and `hevc`, and off.** Without them, such pictures are a track without samples: named `avc3`
  or `hev1` where the file says what they are, and else `????`, once all of it was read. The sound is there. *Why:* the patents on both are for each who
  distributes a program to think of, so a build has nothing of it unless it asks. (MP4 needs none: its tables say where samples are.)
- **H.264 is read by `paranoid-h264` itself, and HEVC by `paranoid-hevc`** (`Heads`), as far as the beginning of each slice. *Why:* where a picture begins, and
  which is shown before which, depends on most of what its headers say. Read twice, by code of two kinds, the two would differ sometime
  (Eliminate).
- **Which of the codecs a disc's stream is,** nothing in it says; nor of a stream alone. MPEG and H.264 are looked for, and the first that finds a
  picture is right. (HEVC is only read where a list says that it is there, or a stream alone begins with one of its headers.) *Why:* a guess from the first bytes is wrong where a film was cut.
- **Decoding can begin with a picture of H.264** that is made of itself alone, if a sequence comes before it or it says that all is
  sound from there on. *Why not each made of itself:* what comes after may be made of one before it. Only where none is told in 300
  pictures is each of them taken, until one is told: else there would be no way into some films but from the beginning. Films that are
  renewed bit by bit, without any such picture, have only the first.
- **Where times are told of some pictures only, and the stream's rate does not fit them,** those between are put at equal distances, and
  the next go on so. *Why:* one of nine public samples of H.264 says half the rate that it has. So a picture without a time may be
  moved once, when the next time is told.
- **What a picture is shown after is its order, and times are only looked at when they are told.** Between them pictures follow
  each other as the headers say. Times are strictly ascending, so that a time has one picture.
- **Where the times of a file jump, the film goes on** right after what came before: back, or ahead by more than a minute. *Why:*
  recordings and the parts of a DVD are joined from pieces with clocks of their own. Sound that jumps some packets sooner or later
  than the pictures is put to whichever of the two clocks is nearer.
- **The first picture is shown at 0.** Sound may begin before, at a time below 0, and nothing is moved for it.
- **A transport stream is begun anew, once, when its list of streams was found.** *Why:* a recording begins anywhere. In two of
  eight public samples a half and a whole second of pictures came before it.
- **Sound is given as it was packed:** a piece may begin within a frame of sound, and several may be in it. Its time is that of the
  first that begins in it. Sound without a time has that of the piece before; before the first time it is left out.
- **What is damaged is looked past** to the next packet, or start code. A sample may then lack bytes, and its codec has to
  see that.
- **Codecs are named as in MP4 where they are there:** `mpg1`, `mpg2`, `mpga` (layers 1 to 3), `ac-3`, `ec-3`, `dtsc`, `dvdp`
  and `blup` (plain numbers, as DVDs and as Blu-rays have them), `adts` and `latm` (AAC). Pictures of H.264 are `avc3` and those of HEVC `hev1`, which have their parameters among them, and
  start codes: there is no `avcC` or `hvcC`. Those of MPEG-4 are `mp4v` and those of VC-1 `vc-1`, with their headers among them too. The first headers of these, and of MPEG-1 and MPEG-2, are the track's `priv` as well. *Why:* a film may have them only once, and who begins further on could not read a picture. Those of other codecs are counted by `Film::skipped`.
- **Subtitles that are pictures are tracks of text:** `pgs ` of discs of high definition, `mp4s` of DVDs, and `dvbs` of broadcasts,
  whose `priv` has the numbers of their pages. Each sample is all that is shown at one time, put
  together from its pieces, as in Matroska; `begins` says whether it needs others before it. They are told of before there are any, and with those of other
  streams it is known early that nothing new came. *Why:* minutes can go by between two. For the same reason `near` does not look for them: go by the pictures.
- **Of subtitles of several languages in one stream of a broadcast, only the first are there.**
- **Not in it:** teletext, encrypted packets, and choosing between angles of a DVD.

### Matroska and WebM

- **All blocks are gone through, but only the head of each is read.** No table in the film says where samples are. Of 31 public films a quarter of the bytes or a
  third was asked for mostly, in pieces of 4 KiB; the index itself takes a millisecond or two.
- **No player has to wait for that: `Reader::near`** goes where the film's `Cues` say, reads on from there, and goes to an earlier one if that was too late.
  Films without them, or cut off, are found the way through by trying places, as each cluster says its time, and mostly where it ends. In those 31
  films, 40 places each, it came to the picture that the whole index has, every time. Cues that are wrong only take longer.
- **The `Cues`, which lie at the end, are read once the first picture is certain,** and not before it (Eliminate: nothing waits for them).
- **Which picture is shown at a time is said once it is certain:** when more pictures are known that are shown later than a codec can store before
  one that is shown earlier. That is 16 for H.264, HEVC, and codecs that are not known here; 1 for MPEG-1, 2 and 4; and none for VP8, VP9 and AV1. *Why:* blocks
  say when they are shown, and nothing says how far they are out of order. A guess would show a picture and then take it back.
- **Codecs have the names of MP4, and `Track::setup` finds `CodecPrivate` by MP4's name for it.** *Why:* a player need not know which
  kind of file it has. The decoders here take what either has under that name. The codec's whole name is there as `name`, for those that have no other.
- **Several samples in a block are samples of their own.** Their times are as the film says how long each is, and else at equal distances up to the
  next block. FFmpeg gives those no time.
- **What all samples begin with, and the film has once, is put back** by `Film::unpack`. Tracks that are compressed in another way, or encrypted, are
  left out and counted.
- **How much sound is cut off at both ends** is `Track::before` and `Track::after`, in nanoseconds as the film has it. *Why:* its times are mostly in milliseconds,
  and 48 samples too many can be heard where one piece of music goes over into the next.
- **What is damaged is passed over up to the next cluster.** An element that is not known is no damage, if it ends within what it lies in.
- **A language that is not said is `None`,** though the format says that it is English then. *Why:* most films that say nothing are not made with that in mind.
  Those that are said are in the older letters (`ger`, `fre`), where MP4 has `deu` and `fra`.
- **Attached files are told by where they lie,** and so are covers: `Value::File`. *Why:* a font of 20 MB is read when a subtitle needs it, and not before.
- **Tags at the film's end are read when the index gets there,** and not looked for before (Eliminate: nothing waits for them).
- **Not in it:** chapters, editions, more than one film in a file, and the light of HDR's mastering screen.
- **`RealAudio`'s woven sound is one sample for all blocks that belong together,** from the first on to the last, as in `RealMedia`; `Film::unpack` finds them among the pictures between, and puts them in order. *Why:* a
  block alone is of no use to a decoder.
- **Which block is the first is counted from the film's beginning, and by marks from elsewhere.** A film marks some of the first ones, the two public ones each at least every nine seconds. Where one is not found before the time
  that is looked for, or a film marks all its blocks or none, it is read from further back. After damage sound goes on at the next mark; without marks it ends there. *Why:* counted wrongly it is noise.

### Files of sound alone

- **Where a sample of WAV, AIFF, CAF or AU lies is reckoned,** as all are as long as each other: the index is there with the first read, however long the
  file is. Plain sound is given in pieces of up to 4,096 moments and 32 KiB. Only CAF has a table, for codecs whose packets differ.
- **Times count samples,** not milliseconds: `Track::second` is the rate. *Why:* music that goes over from one file into the next is only right to the sample.
- **What an MP3 says of its first and last samples is kept to:** the first frame is shown before 0, by what the encoder put there and the 529 samples that
  every decoder is late, and `Track::ends` is where the sound ended. The frame that says so is no sample. AAC as it is has nothing of the kind, so there
  the silence that its encoder put first is heard.
- **Frames as they are have no index, so all of the file is read once,** in the order of its time; the first can be played at once. *Why not guess a place
  from the bytes a second has:* the time would be wrong, and nothing in the file could put it right. FLAC's frames are numbered, so there
  `Reader::near` finds a time by halves, beginning with the file's table if it has one.
- **What a file without any name is, three frames say that follow each other,** or five where something else comes first, as in what was cut out of a broadcast.
- **AMR is told by what its file begins with,** as its frames say nothing but how long they are. In MP4 it has one channel and its own rate, whatever the file says:
  *why:* the standard says that both have no meaning there, and phones write two channels.
- **Where something else lies between frames, the next is one that another follows.** *Why:* the few bits that a frame begins with come up in anything.
  FLAC does not say how long its frames are: the next begins where a head has the number that has to come, or another that the one after it proves.
- **AC-3 with more channels, and DTS with what came later, are several frames of one time,** and one sample.
- **ID3 is read in all its versions,** the oldest only if there is no other; FLAC's comments and pictures; WAV's `LIST`, `bext` and ID3; AIFF's and CAF's texts.
  A picture that has zeros put into it, so that it does not look like sound, is `Value::Data`, as it is not a file as it lies there.
- **What was joined from pieces with rates of their own goes on,** and times count in the first one's. FLAC may change its channels and bits too.
- **Not in it:** FLAC whose first bytes are missing, as nothing then says what it is; MP3 whose frames do not say how long they are, DTS in words of 14 bits or with its bytes turned, APE's tags, and cues in WAV.

### IVF

- **Where time goes back, a new piece begins,** right after the frame before it. *Why:* films are joined from pieces
  encoded apart, each from 0 on. Two public test films of 4,000 frames consist of some 35 pieces of up to 120 (Netflix's
  Chimera, 2026-12-26); as they are written, one time would mean 35 frames. It also keeps times in order, so that the
  frame shown at a time is found by halving.
- **The count of frames is not looked at.** *Why:* in those films it is the first piece's.
- **Whether decoding can begin with a sample is `None`,** as the file does not say. The codec does
  (`paranoid_av1::Run::push`).

## How it was tested

- **MXF:** films that `FFmpeg` writes, whose samples have the bytes, times and marks of `ffmpeg` and `ffprobe`, with their index, with a wrong one, and without;
  and sound of D-10 (`tests/mxf.rs`). Against `FFmpeg` 8.0.1 (2027-01-01; not part of the tests): ten public files of Avid, Sony, Omneon and others have the same tracks
  with the same bytes, but for the last picture of one that is cut off. Of a film of 5.3 MB, 170 KB are read for it.
- **ASF:** four films that `FFmpeg` writes, whose samples have the bytes, times and marks of `ffprobe`, and any time found without the index; and one written by the
  tests with what `FFmpeg` never writes (`tests/asf.rs`). Against `ffprobe` 8.0.1 (2026-12-28; not part of the tests): of 23 public files all samples are the
  same, but for the last of four files that are cut off, which are not whole.
- **RealMedia:** 17 public files, with every order of sound and every version of pictures: all bytes and times are those of `ffprobe`, and any time is found. Films that the tests make of pieces, woven sound and several forms are
  read with and without their list, whole, cut, and with other bytes in the middle.
- **`RealAudio` in Matroska** (2026-12-29; not part of the tests): of the two public films with it, both cut off, the sound is that of `FFmpeg` 8.0.1 to 135 dB, and each of 60 times in each track is found from elsewhere,
  after half a megabyte in the mean. Films that the tests make mark some of the blocks, all, or none but the first.
- **Flash:** eight films that `FFmpeg` writes, with every codec that it has for them: samples, times and marks are those of `ffprobe`, and any time is found without
  the index; and by hand what it never writes (`tests/flv.rs`). Against `ffprobe` 8.0.1 (2026-12-29; not part of the tests): the ten files that `FFmpeg` is
  tested with have the same samples, but for the last of one that is cut off, for the first byte of VP6, and for films put together, whose times go on here.
- **Files of sound:** 15 of plain sound and 5 of blocks and packets that `FFmpeg` writes, whose samples have the bytes that it hands to its decoders; eight
  of frames, whose places and sizes are those of `ffprobe`; the same cut off at the beginning, and with 70,000 bytes of something else in the middle
  (`tests/plain.rs`).
- **Files of sound against `ffprobe` 8.0.1** (2026-12-27; not part of the tests): of the 86 that the IETF tests FLAC with, 82 have the same frames; of two
  `ffprobe` finds none, and two lack their first bytes. Of 89 streams that MP3's decoders are tested with, the differences are a frame that it leaves
  out at the beginning, one that is cut off at the end, and two streams that do not say how long their frames are. All WAV files have the same bytes.

- **What films say about themselves:** every kind of place it is in, written by the tests; four kinds of files that FFmpeg writes; and 107 public films,
  of which all 197 notes that `ffprobe` 8.0.1 has are here as well (2026-12-27; not part of the tests).
- **H.264 against its decoder:** all 292 streams that `paranoid-h264` was tested with have the same pictures here, in the same order, as
  there (2026-12-27; not part of the tests). Against `ffprobe` 8.0.1: 47 more public samples, most of them odd, and nine from television,
  cameras and discs. Pictures have the same bytes and times, but for those before the first that can be decoded, which are not given,
  and after a jump of the clock, over which the film goes on here.

- **MPEG streams from a list of pictures,** packed by the tests in five ways, with pieces down to one byte: every sample's bytes,
  place and time (`tests/packets.rs`); and six kinds of files that `FFmpeg` writes, whose pictures are the same to the last byte.
- **Against `ffprobe` 8.0.1** (2026-12-26; not part of the tests): 20 public MPEG samples, most of them kept because they are odd.
  Where a picture is found it has the same bytes and time. Those before the first sequence header are not given, as nothing
  can be decoded of them.
- **Matroska from a list of blocks,** written by the tests with every kind of lace, with and without lengths and cues, read in pieces of 64 bytes and more; damaged
  anywhere; and six kinds of files that FFmpeg writes, whose packets are those of `ffprobe` (`tests/mkv.rs`).
- **Against `ffprobe` 8.0.1** (2026-12-27; not part of the tests): 31 public films, among them the eight that Matroska's authors test with. All samples have the same
  sizes, order and marks. Times differ by the way a millisecond is rounded within laces, and where `ffprobe` says none.
- **Against a list of samples** from which the tests write films: every sample's place, size, times and beginning, and
  the sample shown at every time there is, found the slow way (`tests/mp4.rs`).
- **Against `ffprobe` 8.0.1** (2026-12-26; not part of the tests): the 71 files that FFmpeg tests its own reader with, kept
  because they are odd. In 56 all is the same. In the others the difference is in what is given of a file that is cut
  off, in edits of several parts, in how sound is cut into pieces, and in one film with a gap that its own numbers do not
  have.
