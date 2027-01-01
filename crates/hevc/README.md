# paranoid-hevc

HEVC (H.265) video, as of films from phones, discs and broadcasts, and the pictures of HEIC, for untrusted files, held to the Paranoid
standard. The crate has no `unsafe` code and no panic sites of its own. It charges all work before doing it. Its only dependency is
`paranoid-reel` from this workspace.

A film, any picture of it in any order:

```rust
use paranoid_hevc::{Limits, Run};

let mut run = Run::new(Limits::default());
run.setup(&hvcc)?;                                       // what the container has apart from all samples: `hvcC`, or units with start codes
let said = run.push(&sample)?;                           // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them (`still`: without a copy); `stop` may be set by another thread
```

A sample is one picture with the headers before it; `cut` makes them of a film without a container. One picture that is made of no
other:

```rust
use paranoid_hevc::{Limits, decode, decode_metered, probe, units};

let units: Vec<&[u8]> = units(&stream).collect();      // of a stream; HEIC and MP4 have them with their lengths
let info = probe(&units, Limits::default())?;          // size, depths, how colours are laid out and what they mean
let picture = decode(&units, Limits::default())?;      // picture.planes: light, and two colours; picture.complete
let picture = decode_metered(&units, Limits::default(), &mut work)?;
```

It has 8 to 12 bits a sample; colours at all places, half or a quarter of them, or none; and every tool of the first edition and the range
extensions: pictures made of up to 16 others, also long before, with weights; tiles, rows that are apart, slices, lists of steps, samples as
they are, blocks without loss, colours that follow light, and all filters. Planes are given as they are stored, a byte a sample or two:
what colours they are is for who reads the container.

HEVC is covered by patents in many countries, and this crate's licence gives no right to any of them. It is a crate of its own so
that whoever does not want it does not have it: no other crate here
depends on it but the one for HEIC, and `paranoid-film` where it is asked to (its feature `hevc`).

## Decisions

- **Refused as unsupported:** more than 12 bits a sample and the tools for 16, colours coded apart, layers over the first (passed over), and the
  tools of the edition for pictures of screens. `decode` also refuses a picture that is made of others: that is what `Run` is for.
- **`Run::place`, for films in AVI, says when a picture is shown** as soon as that is certain: a film says how many pictures may be late. `Run::end` says that
  nothing more comes.
- **A picture in any order.** Headers alone say what each picture is made of: every slice lists the pictures that are held (§8.3.2), so `push`
  needs no pixel. `paranoid-reel` says from that what is to be decoded and what is kept.
- **`Said`** tells where a run can begin, and which pictures are not sound because something they may be made of was lost or never read. Where a
  film is entered in the middle, those that come after the first picture and are shown before it (`RASL`) are such.
- **Reading and making are two stages.** The numbers of a picture are read first, whole, into a list of what is to be done; then its samples are
  made, row by row, each row some blocks behind the one above, on as many threads as there are. *Why:* reading can't be shared among threads
  (CABAC is one chain for each slice, but for the next point), making can; and it is faster on one thread too, as each stage has its own memory at hand. *Cost:* up to
  some MB for a picture, by how much is in it.
- **Threads work at several pictures at once** (`crew` in `paranoid-reel`): one is read while another is made, and one is made of another that is not done yet,
  row by row behind it. *Why:* one thread at a time can read a picture, a quarter to a third of all work, so that alone four threads were little
  more than twice as fast as one. Rows are begun in their order, and both reading and making can be left after a row: so what a row waits for is
  always being done by some thread, all stop soon when that is wanted, and what was begun is gone on with later.
- **Rows that can be read at the same time are** (`entropy_coding_sync_enabled_flag`, which `x265` sets unless told otherwise), each two squares behind the
  one above (`src/wave.rs`). Only in slices made of no other picture, with one tile. *Why:* these are the pictures that a player lands on, where nothing else
  can be done meanwhile; the others are read beside each other already. What the slice's header says of where rows begin is not trusted: a row counts only if
  the one before it was whole and ended there, and from the first on for which that is not so all is read one after the other. So a damaged picture is the same on any number
  of threads. *Cost:* a second map, a row at a time.
  Measured on an i7-6700T (2026-12-31, median of 20 landings on key pictures): at 1080p with 10 bits, 227 KB each, 45.3 → 34.3 ms on two threads and
  40.7 → 22.6 ms on four; at 4K, 319 KB each, 88.2 → 67.5 ms and 72.2 → 49.3 ms. Films without such rows gain nothing.
  A row that ends or is left always says so to the one below, which would wait for ever otherwise; the test that reads rows in turns drawn by lot, on
  one thread, is there because threads that happen to run evenly showed neither that nor a mistake in what rows hand on.
- **`Run::read_ahead`** lets the pictures after the wanted one be begun by threads that would have nothing to do. They cost what they cost when they are
  asked for, not before; and what is wrong with them is said then.
- **`Run::still`** gives a picture where it was decoded, without a copy: at 3840 by 2160 with 10 bits a copy takes 5 ms.
- **A frame is in bands,** one for each row of the largest squares, each of which is there at once when it is written (`OnceLock`): so other threads
  read what is there of a frame while the rest is made, in safe Rust. *Cost:* a block that is taken from two bands is put together of both.
- **What a picture shows does not hang on what was there before it.** What is lost is as it is in the first picture it is made of, or else grey;
  `complete` is false then, and for all that is made of it. The same comes out in any order, with any memory, and on any number of threads
  (`tests/threads.rs`, `tests/run.rs`, and fuzzing).
- **`Heads` follows a stream by its headers alone,** for containers without an index (`paranoid-film`), and it is the same code that decodes.
- **`Run::coded`** says all that hardware has to be told: parameters, where each slice and its parts lie, how long what drivers skip is, and
  what it is made of by our numbers. Checked against what `FFmpeg` reads in the same headers (`trace_headers`), in the tests on films of
  `x265`, and by hand on 171 of the ITU's streams. (`FFmpeg` does not begin with the other five that are decoded here.) No hardware
  was tried yet.
- **Threads only when the caller asks:** the `threads` feature is off by default, and only `src/parallel.rs` can make any.
- **`decode`** takes one picture, as HEIC has them:
- **The first picture is given;** those after it are not looked at.
- **What of a picture is damaged or not there is grey,** and `complete` is false. A slice is read as far as it goes. A square that is there
  twice, a number larger than a stream may have, and a part without its end are damage.
- **What is said and cannot be read makes all that was said before of its kind uncertain,** as it may be in its place: a slice
  that needs it is refused. (With the older one of the same number a picture was wrong and called complete.)
- **Where parts of a slice begin is not taken from its header:** each begins where the one before ends.
- **`Limits` are of the picture as it is shown,** unless 64 columns or rows or more of it are not: then of all of it.
- **Checked against** libde265 1.0.16 to the last bit: on pictures of `x265` with each tool it has (`tests/conformance.rs`), and on
  made ones, 12,000 on 2026-12-24 and 2000 at each change, with the tools it does not have (`src/made.rs`, which also says where
  libde265 is wrong). On the same day against the checksums in ITU-T H.265.1's own streams, those of up to 6 MB: every picture in them that is
  made of no other, up to three of each, 210 pictures
  of 127 streams, is as they say; of 51 more without a checksum the first is as libde265 has it.
  Four things no stream shows, and they are by the standard's text alone: the fifth state for colours, sizes of numbers that go on to a
  dependent slice, more than two steps of colours to choose from, and which of two slices is first at an edge with tiles.
- **Films are checked against the sums that encoders put in them** (`decoded picture hash`, §D.3.19). `tests/sums.rs` has `x265` make films of all
  its tools as the tests run, with an MD5 of each plane of each picture. On 2026-12-27 of ITU-T H.265.1's 205 streams for which this is
  meant 176 were right in every picture that has a sum, or as a whole where they come with one; the other 29 are refused for what is
  named above. They come without a licence to pass them on.
- **Speed,** measured on 2026-12-28 on an i7-6700T (four cores) with films of `x265`, by `Run::still` in the order in which they are shown, in ms a
  picture; "ahead" is with `read_ahead(3)`. The figures before that day, with a copy and with the next ones only read ahead, are in brackets.

  | Film | One thread | Four | Four, ahead |
  |---|---|---|---|
  | 1920 by 1080, 10 bits, 15 Mbit/s at 60 a second | 31 (31) | 16 (18) | 10 (16) |
  | 3840 by 2160, 8 bits, 37 Mbit/s | 56 (60) | 23 (28) | 17 (25) |
  | 3840 by 2160, 10 bits, 37 Mbit/s | 70 (76) | 28 (37) | 21 (34) |

  Built for `x86-64-v3` it takes 5 to 10% less; and with large pages for its memory (`GLIBC_TUNABLES=glibc.malloc.hugetlb=1`, where the system
  leaves that to programs) 5 to 9% less again.
