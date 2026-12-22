# paranoid-svg

SVG to pixels, for untrusted files, held to the Paranoid standard: no `unsafe`, no panic sites of
its own, no dependencies outside this workspace (paranoid-xml, paranoid-vector, paranoid-pixels);
every limit is enforced and all work is metered. Nothing is fetched: no file, no address.

```rust
let info = probe(data, Limits::default(), &mut work)?;            // its own size, in CSS pixels
let image = render(data, size, Limits::default(), &mut work)?;    // RGBA, straight alpha
```

`image.complete` is false when the file is damaged, when a limit left something out, and when it uses
what is not drawn yet.

## What is drawn

| | |
|---|---|
| Now | paths and basic shapes, fill, stroke, dashes; gradients; clip paths, masks, blending; transforms and their origins; groups with opacity; `use`, `symbol`, `defs`, `switch`; drawings within drawings; style sheets, `style`, `important`; colours of CSS 3 and 4 |
| Next | text; filters, patterns, markers, images |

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
  namespaces so. The caps are paranoid-xml's.
- **Without a size or a box a drawing is 100 by 100.** *Why:* measuring what is drawn needs fonts, and
  `probe` has none.
- **A value that is wrong is as if it were not there**, but in a style it still hides the one below it. *Why:* it
  is found wrong only where it is used. (CSS would fall back; no drawing seen needs it.)
- **A gradient is 1024 colours,** mixed once, with its first and last beside them. *Why:* a pixel then costs a
  place in a table, however many stops there are. Stops nearer than that show as one step, which no
  picture up to 1000 pixels wide can tell.
- **A gradient takes its parts from at most 32 others,** one linking to the next, and from none twice.
- **A clipped group is drawn on a layer,** a shape that is painted once is not. *Why:* shapes over each other
  at the clip's edge would each let some of the ground through, and show it too little.
- **A clip path or mask that leads back to itself is passed over there,** so each is worked out once at most
  within itself. The box a clip path may be measured by is found by the drawing's own walk, with nothing
  painted.
- **Exact edges.** resvg samples each pixel; ours have the area covered (crates/vector/README.md), so an edge
  may differ by a few levels. `tests/suite.rs` allows 48 of 255 on one pixel in a thousand.
