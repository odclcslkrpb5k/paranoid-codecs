# paranoid-realaudio

The sound of `RealMedia` files, `.rm`, `.rmvb` and `.ra`, for files that nobody vouches for. Held to the Paranoid standard: no `unsafe` code, no panics, and
no dependencies outside this family. It decodes Cook, which `RealNetworks` called `RealAudio` G2, 8 and 10, and which most of these files have, of one channel up to
eight; 14.4 and 28.8, which are `RealAudio` 1 and 2; and Sipro's four kinds for speech, which later ones have as well.

```rust
let format = Format::read(setup).ok_or(Error::Unknown)?;    // what `paranoid-film` has as the `priv` of a track
let mut decoder = Decoder::new(&format)?;
let frame = decoder.frame(packet)?;              // samples of all channels in turn
```

## Decisions

- **Its numbers are those of ITU-T G.722.1.** Cook came out of the same work: the lengths of all codes, the sizes of lines and what a band is expected to
  take are in that Recommendation, and a program took them from there. The codes themselves are others, and are made of the lengths: the shorter first, and then the lower number.
- **How two channels share their higher bands was measured,** as G.722.1 has no pairs: `FFmpeg` played frames that were written for it, and left against
  right told what each code stands for and how long it is, and which bands have one share. How loud a share is follows a formula, which holds to seven digits.
- **Lines that are too small to be told are noise,** of the loudness that G.722.1 has for them. The noise is ours, so no two decoders give the same samples.
- **What is said of loudness within a frame counts for its second half,** where it lies over the next frame. So a decoder begins one frame earlier, `Decoder::lead`.
- **A frame whose bits end early is no damage:** encoders leave away what has no room, and there is noise instead. A band that is louder than any can be is, and such a
  frame is silent.
- **Channels are handed on in the order of their speakers,** if the file tells where they are; `Decoder::speakers` says which. *Why:* files have them in pairs, in any order.
- **28.8 is ITU-T G.728,** with frames of 160 samples, shorter filters, and these made anew half as often. All its numbers are in that Recommendation, and a program took them from there:
  shapes, gains and windows are the same, and the parts of the windows that are not printed there follow from the formula.
- **After a jump 28.8 begins 150 frames earlier.** Nothing in it says how the filters are: they are found from the sound before. On the 49 seconds of a public file, 100 frames
  earlier leave a difference of 29 dB at worst and 92 on average, and 150 one of 51 and 126. They are three seconds, 6 kB, and a thousandth of a second to decode.
- **A frame of 28.8 whose sound grows beyond all measure** is told as damaged, and the filters begin anew. *Why:* it would never end else, as they go by what was heard.
- **Sipro's sound was measured,** as nobody describes it. How a packet goes was read in `FFmpeg`; its numbers were not. `FFmpeg` was given packets made to ask for one entry of a table each,
  and a model of the decoder with the table unknown was fitted to what came out. Where pulses are far away the filter can be read off as it is, to seven digits. What had to be measured are the
  lines of filters, their means, gains, and what the kind with 16,000 samples a second has between two samples; the other kinds have ITU-T G.729's there.
- **Which of Sipro's kinds it is, the bytes of a packet say:** 37, 29, 19, or 20 for the one with 16,000 samples. *Why:* a file has a number for it, from which `Format::read` takes the size; other
  containers have only the size.
- **After a jump Sipro's begins 30 packets earlier, and 60 for 16,000 samples.** On four public files the worst place after so many has a difference of 69 dB, and 136. That is less than a two hundredth of
  a second to decode.
- **A packet of Sipro's whose sound grows beyond all measure** is told as damaged, as one of 28.8 is, and one of another length is silent and changes nothing.
- **14.4 was measured too, and is the same to the last bit.** Its filters are whole numbers: where a loud frame is followed by a silent one, what is heard is the filter alone, and 196 numbers
  were found that give all of 3,974 such endings just so. With them, what went into a filter can be reckoned back from what is heard, and so the shapes, their sizes, how loud frames are, and the gains.
- **Overflows in 14.4 are as `FFmpeg` has them.** Products of 32 bits wrap round, and filters are cut to 16 bits. *Why:* a loud part after a very quiet one can come there, and then the scale in which a gain is
  written is heard. Where no product can wrap, several scales give the same, and the smallest is here.
- **A part of 14.4 whose filter overflows is silent, and the packet is told as damaged.** No encoder makes one.
- **After a jump 14.4 begins 100 frames earlier,** two seconds, which take less than a thousandth of one to decode. In a public file of 109 seconds 80 and 120 frames were tried: after both all but the worst hundredth of
  places are the same to more than 250 dB, and the worst of all, in a pause, to 29. In a loud tone that never changes, which speech
  is not, a difference of a hundredth stays, however many frames come before: each echo is of the last one.
- **There is no meter and there are no limits.** *Why:* the work and the memory are those of 1,024 samples a channel for each frame, and a frame has the length that the file says.
- **The transform and the reader of bits are those of [`paranoid-vorbis`](../vorbis/README.md) and [`paranoid-mpa`](../mpa/README.md).**

## Not there

ATRAC 3, and `RealAudio` Lossless. AAC in such files is for [`paranoid-aac`](../aac/README.md).

## How it was tested

Against `FFmpeg` 8.0.1 (in the image). Of Cook, frames by lot of all kinds, one to six channels and all lengths, are the same to 135 dB, which is what numbers of 32 bits can hold; so are three
public files, with `FFmpeg`'s noise in place of ours in a scratch copy. Of 28.8, frames by lot and three public files are the same to 76 dB and more. Of Sipro's,
frames by lot of all four kinds are the same to 80 dB and more, and four public files to 89 and more. Of 14.4, 9,000 frames by lot and a public file are the same to the last bit. A fuzz target reads any bytes.
