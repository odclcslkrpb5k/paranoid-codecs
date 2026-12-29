# paranoid-speex

Speex, speech of calls, games and recordings, as Ogg files (`.spx`), Flash films and Matroska have it: 8000, 16,000 or 32,000 samples a second, for one
ear or two. For files that nobody vouches for. Held to the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new(track.setup(*b"priv")?)?;    // the first packet of an Ogg; or Decoder::plain(Band::Wide, false)
let frame = decoder.frame(packet)?;                         // 20 ms for each frame of the packet; an empty packet is a missing one
play(decoder.rate(), decoder.channels(), frame.samples);
```

All of it is there: the eight kinds of frames of the lower part, the four of the upper and the one above that; the noise for when nobody speaks; where a
voice comes from, for two ears; what is made up for packets that are missing; and the requests that senders put between frames, which are passed over.

## Decisions

- **As libspeex does it, step by step and with its rounding.** *Why:* nobody wrote down all of the format; its manual says that the program is what counts.
  Encoders also make up for what they hear a decoder do. *An example:* libspeex has a cosine of its own that is right to five digits. With an exact one all
  is as good, and another sound, 60 dB below.
- **Where versions of libspeex differ, as the newest does.** Versions up to 1.2.1 read memory that they never wrote where an upper part is above a lower one
  that has nothing. No encoder makes that.
- **`FFmpeg`'s own decoder is no judge.** *Why:* it refuses requests that it does not know, where the format says how long they are. The tests ask libspeex,
  which `FFmpeg` can use too.
- **A packet has as many frames as the stream's head says,** also where it is damaged or missing: the rest is made from what came before, and
  `is_damaged` says so. *Why:* all that follows would be too early otherwise. A packet that says that it ends has fewer.
- **Numbers with a point, and no limit at 1.** *Why:* the format has none, and a player that makes it softer loses nothing.
- **A filter that grows without end begins anew,** and the frame is made up. *Why:* lines that no voice has can do that. No stream that libspeex writes does.

## After a jump

Begin anywhere (`reset`), `LEAD` frames before what is to be heard. That is a second, for tones that
never pause: half of all places are then 28 to 61 dB right, and after 200 ms 10 dB or less. (A player found that, and it was 200 ms before: voices that pause
are right after that.) Noise where nobody
speaks is another noise then, as loud as it was.

## How it was tested

With libspeex at 09b569d1 (2026), built without SSE: 60 streams of all that its encoder can do, and 69 by lot of all that a stream can say, 21 of them
with packets that are missing. For one ear all but one of those are the same to the last bit; that one, and some for two ears, differ in the last bits of
numbers with a point, 116 dB below the sound or less. The tests have libspeex 1.2.1
through `FFmpeg` write and read streams of all kinds, and streams by lot, and have the sums of the sound of three with missing packets, that libspeex made
too (`written`). A fuzz target reads any bytes.
