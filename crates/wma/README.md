# paranoid-wma

Windows Media Audio, versions 1 and 2, 9 and 10 Professional, Lossless, and Voice, as `.wma` and `.wmv` files, and some AVI and WAV files, have it, for files that nobody vouches for. Held to
the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let format = Format::read(track.setup(*b"priv")?)?;    // as `paranoid-film` has it, for tracks of `ms` 0x0160 to 0x0163 and 0x000A
let mut decoder = Decoder::new(&format)?;
let frame = decoder.frame(packet)?;                    // f32, all channels for a time and then for the next
```

Voice has nothing in common with the others but the name: it is made for speech, of one channel, and tells what vocal cords and a mouth do.

## Where it comes from

**Nobody published how this sound is stored.** What is known, `FFmpeg`'s authors found out, and their decoder was read to learn how the streams are laid
out. That decoder is under the LGPL and this crate is not, so nothing was copied from it, neither text nor tables:

- **The six books of codes, the book of how loud noise is, the bands of short blocks and the angles that tell a curve were measured.** Streams made for it were
  played, and what they stand for was read from the sound. A book is complete when its codes fill all there is (their shares add up to 1), and
  that was so for all seven.
- **So were the seven books of Pro,** 1,122 codes: how much louder a band is, what of that has changed, one, two and four lines, and two of runs of zeros.
- **The bands of long blocks**, and all of Pro, come from the critical bands of hearing, as Zwicker published them; the codes of a curve's steps are AAC's (ISO/IEC 14496-3).
- **Lossless has no tables at all**: it is whole numbers and filters that learn.
- **So were all of Voice**: the fifteen books that tell the frequencies of its filters, how those of three frames come from each other, the noise and how loud it is, how loud pulses and
  what was before them are, and what a sample between two is made of. Each was read from the sound as a sum of least squares, and each is proven by how it came out: the books' numbers are
  whole steps to a thousandth of one, and how loud pulses are is in whole hundredths and thousandths. *What was not measured:* the constants of the part that makes a voice smooth, and its two curves, are as
  `FFmpeg` tells them, and the filter for low sounds is that of G.729 (ITU-T).
- **How Pro joins three to six channels when it says no more** is a cosine transform, rounded to 256ths: it is computed, not a table.
- **The numbers that noise is made of** are not in the streams, and each decoder may have its own. Here they are made as `FFmpeg` makes them, so that the two
  can be compared.

## Decisions

- **Three things look wrong and are right.** Each was decided by real files, not by what seems better:
  - One of the 136 angles has its point in the wrong place (-1.400 amid -0.031 and -0.251). It is so in Microsoft's encoder too: no real file has it, nor
    those that come after it, and too many have the one before.
  - A curve of a short block that is told by angles is only the lowest part of what the angles mean. Where two short blocks next to each other have a
    curve of their own and one of a long block, they are more alike with that in 81 cases of 88.
  - In version 1, without noise, a line is as loud as the curve says three lines lower: there the stored lines jump where the curve does.
- **Version 1 with blocks of several sizes is not proven.** `FFmpeg` mixes up the bands of the sizes there, and no file was found that has it.
- **What is damaged is silent, and as long as it was.** `Frame::is_damaged` says so. *Why:* `FFmpeg` leaves such a packet out, and what follows is too early.
  The same holds after a jump: a frame that began before it is silent, and handed on by the packet in which it ends; that is no damage. Not known is how many
  frames a packet had that is missing as a whole: there is one for it.
- **Much damage cannot be seen.** Pro's frames say how many bits they have, and one that ends elsewhere is damaged. But the codes fall back into step after a few, so
  that wrong lines are often as many bits as right ones.
- **`Frame::is_partial`: some of the sound is of a kind that nobody has published.** Version 10 at low rates stores the higher sounds, or all of them, in a part that
  `FFmpeg` skips without a word, and here it is skipped too. *Why it is told:* of one public file nothing is left but silence, and a player should say so.
- **`Frame::early` says when sound is to be heard.** *Why:* a file's time of a packet is that of the first frame that *begins* in it, but the sound that a packet
  brings is often of frames that began before, up to 45,000 samples of them. With `early`, the time of every packet of 27 files of Pro and Lossless, out of 28, falls together with
  the count of samples, but for the milliseconds that times are rounded to (and some packets of Pro that are said to be up to a frame earlier). So the times are right at once
  after a jump, and again after damage.
- **Decoding of Lossless can only begin with some packets**, one of about four: `Decoder::begins` says which. What comes before is silent, and that is no damage. *Why
  not a packet more in `LEAD`:* it is up to the encoder how far they are apart.
- **Two parts of Lossless are known to nobody:** numbers told by arithmetic coding, and a further filter of the released encoder. None of six public files has them. They are silent, and
  `is_partial` says so. *Why:* `FFmpeg` plays the second without its filter, and that is noise.
- **The first encoders of Lossless had a mistake**, and it is kept: as filters change how fast they learn, a part of what they remember is changed that is not theirs.
  *Why:* sound is only what it was if the decoder does the same.
- **Voice is made smooth as `FFmpeg` did it before version 8, not as it does now.** Its present decoder puts the highest frequency of a filter where the middle one is, and its sound is 17 to
  24 dB from the sound that its own tests are held to. Here it is 72 to 76 dB, which is one to two steps of the 16 bits of that sound.
- **What Voice has between two samples** is a wave that is cut off by 0.5 + 0.46 cos(x), and not by 0.54 + 0.46 cos(x), as a comment in `FFmpeg` has it: its table is right, and the comment is not.
- **Music in Voice is known to nobody.** A bit says that what follows is stored in some way of Pro. Of five public files one has it, in half of its packets. It is silent, with all that comes after it in the
  packet, and `is_partial` says so.
- **Voice is decoded at 8 to 22.05 kHz.** *Why:* a turn of a voice is counted in samples, and with fewer there is no room for what a sample between two is made of; above that no encoder goes.
- **`LEAD` is two packets.** *Why:* the first brings only what began in it, and the next still has some of what was not there. Noise is another after a
  jump, as nothing says where it was.
- **`Decoder::lead` says how many samples come before the first that was recorded**, and `finish` hands on the last ones. For Pro it is 0: its frames say which of
  their samples are not to be heard, and those are not handed on.
- **A file's times are not to be corrected by `lead`** (nor have they to be guessed, since there is `early`)**.** In files of Windows' encoders a packet's time is the count of samples before it less one frame (the first has 0), and
  with that a tone is where it was recorded. `FFmpeg`'s own files have the plain count, and are one frame late by it. Windows' times are up to 28 ms off that
  count here and there: go by the count, and by the time only where both are more than a frame apart. (Found by the player that uses this crate, in six files.)
- **A call makes some three minutes of sound at the most** (2^24 samples). *Why:* a file may say that its packets have one byte, and each of those can stand for 15
  silent frames: a megabyte would ask for a hundred gigabytes.
- **What is louder than a million times the loudest, or no number, is silent.**
- **There is no meter.** Voice is about five million multiplications for a second of sound, and 480 samples have 64 bits or more. In Lossless each sample of each channel is run through eight filters of 256 at the most, and has a bit or more for itself. A frame has 2,048 lines of each channel at the most, and a packet 15 frames; Pro has 8,192 lines of 8 channels, and a frame has 16 bits or more
  for its length alone.

## How it was tested

Versions 1 and 2:

- **Against `FFmpeg` 8.0.1,** as the tests run: what its encoder writes, in both versions, at seven rates and with all books; and streams by lot of all that
  a stream can say. The same to a fifty-thousandth of the loudest nearby, and to a five-thousandth where a curve is told by angles, of which `FFmpeg` takes the
  root from a table.
- **On 31 public files** (by hand, 2026-12-28; not part of the tests), three of them version 1: the same to -110 dB or better, and to -135 dB where no curve is told by
  angles. Not compared are the damaged packets of three, one that is too short, and the very end of another, where `FFmpeg` plays what was left in its memory.

Pro:

- **Against `FFmpeg` 8.0.1,** as the tests run: it has no encoder of it, so a writer in the tests draws streams by lot. They have one to eight channels, all seven rates
  and lengths of frames, blocks of one to six sizes that each channel can have for itself, all ways to join channels, and all books with what has no code in them. The
  same to a fifty-thousandth of the loudest nearby.
- **On 33 public files** (by hand, 2026-12-28): 1 to 8 channels, 16 to 96 kHz, 8 to 640 kbit/s. The same to -118 dB or better, most to -135 dB, which is what 32 bits
  round to. In one of them a frame is damaged: `FFmpeg` loses five frames there, and here one is silent.

Lossless:

- **Against the recording itself:** a song of a minute that is public both so and as FLAC. All 2,667,168 samples of both channels are the same (by hand, 2026-12-28).
- **Against `FFmpeg` 8.0.1,** as the tests run, bit for bit: a writer in the tests draws streams by lot, with one to eight channels, 16 and 24 bits, all rates and lengths of frames, all
  filters, both kinds of encoder, and blocks of samples as they are. The longest frames (16,384 samples) are only read, for `FFmpeg` has no room for such packets.
- **On six public files** the same bit for bit, but for the last frame of three that are cut off in the middle of it: that is damaged here, and noise in `FFmpeg`. No file
  with more than two channels was found: those are proven by streams by lot alone.

Voice:

- **Against `FFmpeg` 8.0.1,** as the tests run, without what makes it smooth: a writer in the tests draws streams by lot, of all seventeen kinds of frames, at four rates, with ten and sixteen
  frequencies, alone and three together, with both ways and both beginnings of them, and with all else that a stream can say. The same to a thousandth of the loudest nearby, but for some filters that are near to howling.
  With it, where there is only noise that no bits tell of: there `FFmpeg` is right.
- **Against the sound that `FFmpeg`'s tests are held to** (by hand, 2026-12-28; not part of the tests): three files of 16.5 seconds. As many samples, and 72 to 76 dB. The tests keep some samples from that day.
- **On two more public files,** one of them with music.
