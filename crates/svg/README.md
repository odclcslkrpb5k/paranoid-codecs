# paranoid-svg

SVG to pixels, for untrusted files, held to the Paranoid standard: no `unsafe`, no panic sites of
its own, no dependencies outside this workspace (paranoid-xml, paranoid-vector,
paranoid-font, paranoid-pixels, and paranoid-png, -jpeg, -gif and -inflate for pictures it carries);
every limit is enforced and all work is metered. Nothing is fetched: no file, no address, but what the caller hands in.

```rust
let mut fonts = Library::new();                                         // or your own lookup: `Fonts`
fonts.add(&file)?;
let info = probe(data, Limits::default(), &mut work)?;                  // its own size, in CSS pixels
let image = render(data, size, &fonts, Limits::default(), &mut work)?;  // RGBA, straight alpha
```

A drawing in another document, as in a chapter of a book, is handed over by who reads that: `Elements` is told of each element that
begins and ends, and gives a `Drawing` to be sized and drawn. `render_with` and `Drawing::render` also take `Pictures`: files by the
addresses a drawing has for them.

`Limits::max_work` holds for each call by itself: taking in `Elements`, each `Drawing::probe` and each `Drawing::render`. Who draws many, or
one many times, adds up `work` and hands in what is left.

A drawing is stretched to the `Size` asked for; `preserveAspectRatio` of the outermost element says how its `viewBox` lies in its own
`width` and `height`, not in that. To have it fitted, ask for a size of the shape `probe` gives, or write the size it is laid out at on
its `svg`.

`image.complete` is false when something is missing, and `image.missing` says why. More than one may be so:

| | |
|---|---|
| `damaged` | the file is, or a picture in it |
| `limited` | a limit ended it, left something out, or made it coarser |
| `left_out` | it uses what is not drawn here or was not handed in: a picture in another file, a character no font has |

A file for which only `left_out` is so may well be sound: do not call it damaged.

**If you write your own `Fonts`:** its two questions are outside the work limit. A file of 9 kB can ask `with` for
3000 characters that no font has. Looking through 659 fonts for each took Cartouche a minute. Remember
which characters each font has, or stop after so many questions a drawing.

**If you write your own `Pictures`:** it is outside the work limit too, but for a fixed sum a question, and the same picture may be asked
for thousands of times. Have the files at hand, and let it give only what the document may show.

## What is drawn

| | |
|---|---|
| Now | paths and basic shapes, fill, stroke, dashes; gradients; patterns; markers; clip paths, masks, blending; filters; PNG, JPEG, GIF and SVG images in `data:` addresses or from the caller; transforms and their origins; groups with opacity; `use`, `symbol`, `defs`, `switch`; drawings within drawings; text in both directions and from top to bottom, along paths too, in variable and coloured fonts; style sheets, `style`, `important`; colours of CSS 3 and 4 |
| Next | Phags-pa |

The scoreboard is resvg's own test suite: 1820 small drawings, each with its picture
(`tests/suite.rs`). `tests/suite-not-yet.txt` lists those that wait for a later stage;
`tests/suite-differs.txt` those meant to be different, with why.

## Decisions

- **The picture's size is the caller's.** The drawing is stretched to it. *Why:* Cartouche draws at the size
  it shows, and scales each side by itself.
- **A drawing that takes too much is shown as far as it came.** Work spent while reading is an error, while
  drawing it ends the drawing. *Why:* the owner's rule, that parsing is not all or nothing; a `use` bomb
  (each element bringing in two of the last) otherwise shows nothing.
- **A `use` that would bring itself in brings nothing in**, straight or by way of others, as browsers do. What
  is left are honest trees, which the work meter ends.
- **Nesting is limited to 128 while drawing.** *Why:* each level takes stack, and the caller's thread may
  have little.
- **Layers are as large as what shows of them, eight at once.** A group past that is drawn without one, and
  the picture says it is not complete. *Why:* memory is then bounded by the picture asked for.
- **Entities a document declares are expanded, those that hold markup refused.** *Why:* Illustrator writes its
  namespaces so. The caps are paranoid-xml's, and `Limits::max_entities` at 0 expands none, for formats that forbid them.
- **A drawing in another document comes as elements, not as text.** *Why:* its namespaces, entities and errors are those of the document
  around it, and reading it twice could come out differently. A file goes the same way, so that there is one way in.
- **What a drawing inherits from around it is written on its `svg` by the caller.** *Why:* an attribute already says it; no second way
  to hand in a style is needed.
- **A picture that is a drawing gets no pictures by address,** as in browsers. *Why:* two that show each other would have no end.
- **Without a size or a box a drawing is 100 by 100.** *Why:* measuring what is drawn needs fonts, and
  `probe` has none.
- **A value that is wrong is as if it were not there**, but in a style it still hides the one below it. *Why:* it
  is found wrong only where it is used. (CSS would fall back; no drawing seen needs it.)
- **A gradient is 1024 colours,** mixed once, with its first and last beside them. *Why:* a pixel then costs a
  place in a table, however many stops there are. Stops nearer than that show as one step, which no
  picture up to 1000 pixels wide can tell.
- **What is inherited as text is paid for where it is read.** *Why:* dashes and names of fonts are said once and read for each line or
  letter. Found by Mainsheet: 46 ns a unit, for 4 allowed.
- **The two tables between light and what is stored are written down,** not made. *Why:* a filter of one pixel with ten thousand
  inputs made them ten thousand times (40 ns a unit).
- **What is painted on beside the picture is bounded by the picture,** not by what it is within: a pattern in a pattern in a pattern would
  be twice as large at each.
- **A text has at most a million characters,** then it is `limited`. *Why:* `tref` brings in the same ones any number of times.
- **A gradient takes its parts from at most 32 others,** one linking to the next, and from none twice.
- **A clipped group is drawn on a layer,** a shape that is painted once is not. *Why:* shapes over each other
  at the clip's edge would each let some of the ground through, and show it too little.
- **A clip path or mask that leads back to itself is passed over there,** so each is worked out once at most
  within itself. The box a clip path may be measured by is found by the drawing's own walk, with nothing
  painted.
- **Exact edges.** resvg samples each pixel; ours have the area covered (crates/vector/README.md), so an edge
  may differ by a few levels. `tests/suite.rs` allows 48 of 255 on one pixel in a thousand.
- **Fonts come from the caller,** as bytes, by a trait of two questions: the nearest to what is asked, and one
  that has a character. *Why:* a drawing then cannot open a file, and each app keeps the lookup it has.
  `Library` answers both for fonts already in memory, as CSS matches them.
- **Each question about fonts is asked once a drawing, and paid for.** *Why:* a drawing may ask for a
  thousand families, or for thousands of characters no font has, and each time the caller looks through
  everything it holds.
- **An element's values are paid for each time they are read,** by their length, in the one place that hands
  them out (`Given::of`). *Why:* a `use` may bring one element in thousands of times. Found by the clock:
  a gradient of long values took 60 ns a unit, for 4 allowed.
- **Text that needs more than is done here is drawn as well as it can be,** and the picture says it is not
  whole: Phags-pa.
- **Letters are shaped by runs of one font and size.** *Why:* as browsers do; resvg also kerns across them.
- **A place along a path is exact.** resvg finds it to within half a unit, so its letters stand a little
  otherwise there; `tests/suite-differs.txt` says by how much at most.
- **A filter works on a frame,** the part of its region that can change what shows: at most four times the
  picture. *Why:* a file may ask for any region and any radius. What is further from the picture than
  half its size does not count, so a blur wider than that is a little too faint near the edge.
- **No effect costs more for a larger radius.** Blurs are three running sums, the least and greatest are found
  by blocks. A matrix is charged by its cells, noise by its octaves (12 at most).
- **At most 24 pictures are kept between a filter's steps,** each let go after its last use. *Why:* a step may
  name any step before it.
- **At a slant a filter works in the element's own directions,** in pixels as large as the picture's, and the
  result is laid on slanted.
- **What a blur spreads past the edge of its frame is gone,** also for the next of its three passes. *Why:* as
  browsers do; keeping it would take three times the work, for 2 levels of 255 at that edge.
- **`BackgroundImage`, `FillPaint` and `StrokePaint` are names of nothing,** so what was made last is taken, as
  browsers do.
- **What is wrong with a font is `left_out`, not damage.** *Why:* it is not the file's fault.
- **A picture is only ever taken from the file itself,** from a `data:` address. *Why:* anything else is a way to
  read a file or call a server from inside a drawing. What it is, its first bytes say, not its address.
- **A JPEG in four inks is drawn as browsers draw it without a profile:** each ink by black. With one, the picture says
  that something was left out, as profiles are not read here.
- **A picture is decoded once,** at the size it is seen, and kept (2^25 pixels in all, the oldest going
  first). Made smaller it is averaged, whole boxes of pixels at a time.
- **A drawing within a drawing has 16 levels fewer than its place leaves,** and the layers and work that are
  left. *Why:* each takes stack, and a file can hold a dozen within each other.
- **A pattern's tile is drawn once for each shape,** at most twice the picture each way; larger, it is drawn
  coarser and the picture says it is not whole. Straight and of whole pixels, its edges stay sharp.
- **`context-fill` in what a `use` brings in is measured by a box found once,** and only when the file has such a
  paint: finding it for each `use` within another would double the work at every level.
- **Text is set in stretches of some 500 characters,** parted at spaces. *Why:* each letter joined moves all
  after it, which for a book in one element would be the square of its length.
- **`dx` and `dy` add up in the order text is written,** and letters are then put in the order they are seen (SVG 2,
  11.5). Text from right to left starts at the right.
- **Going down, letters lie on their side and Chinese and Japanese ones stand** (UAX 50), with the forms and places
  the font has for that. The line goes through their middle.
- **A line under text is one line,** where the font asked for has it, whatever fonts single letters come from.
- **An emoji is a picture carried by a font,** drawn at the size it is seen and kept, like any other.
- **A value that is wrong is passed over in a style,** and one said before it stands, as CSS has it. Values may have
  names: `var(--name, or this)`, when it is the whole value.
- **A layer remembers what part of it was painted,** and only that is put on the picture.
- **Memory does not grow with the work allowed.** A shape of too many points is left out, and what elements are given by
  styles is counted (`tests/memory.rs` draws the worst files known and looks at what the process took).
  What the picture's own size takes is the caller's to bound: `Limits::max_pixels`, for each of up to `max_layers`.
- **Dashes finer than a sixteenth of a pixel are drawn that fine:** the same shade, for less.
- **A wide blur is done on a smaller copy,** on which it still reaches five pixels, and drawn large again. *Why:* it
  costs a quarter or less, and is nowhere two levels of 255 from the whole (3.4 at an edge between the copy's pixels).
