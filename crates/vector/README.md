# paranoid-vector

Paths to coverage, for untrusted drawings, held to the Paranoid standard: no dependencies, no
`unsafe`, no panic sites of its own, all work metered. paranoid-svg draws with it. It knows nothing of
SVG or of colour, so that other projects may use it.

```rust
let outline = path.flatten(&transform, 0.1, &mut meter)?       // lines, for curves
    .dashed(&[4.0, 2.0], 0.0, None, &mut meter)?
    .stroked(&Stroke { width: 2.0, ..Stroke::default() }, 0.1, &mut meter)?;
fill(&outline, Rule::NonZero, (width, height), &mut meter, |y, x, shares, _| {
    blend(y, x, shares)                                         // 0 to 255 for each pixel from x on
})?;
```

## Decisions

- **Exact areas, not samples.** A line adds to each pixel it crosses the area beside it, and the sums
  from the left are the winding number. *Why:* an edge at any angle has 256 true levels, for less work
  than sampling. Where edges cross within one pixel, its share is the mean winding held to 1, not the exact
  union.
- **An outline has four million points at most,** and dashes out of sight are passed over. *Why:* memory needs a bound
  of its own: a line of 10⁹ in dashes of 10⁻⁵ took 6 GB within the work it was allowed.
- **A row in which a shape lies over itself is cut up first,** where its lines end and cross, and only the outline
  of what is inside is added. *Why:* a line drawn there and back was as thick as two at its soft edges.
  Of a row with many lines the cuts are even ones, 16 of them.
- **Rows, not boxes.** Only lines that cross a row are looked at in it, and only from the first on. *Why:* a
  hostile drawing has many long thin lines, each with a box the size of the image.
- **A line is charged for the pixels it passes in a row** before it is drawn. *Why:* one all but level crosses
  the whole row, and a file can hold a million of them.
- **A stroke is one outline a side.** The inner side of a corner goes by way of the corner itself. *Why:*
  lines shorter than the pen is wide then leave no holes. Curves are flattened before they are stroked,
  finely enough for the pen.
- **Dashes are cut before the pen is used,** and one without length is a dot for the caps to draw.
- **Any numbers are safe.** What is not finite counts as 0, and nothing is farther than 10⁹ away. Lines
  that are not drawn cost their charge and no more.
- **Tests** (`tests/coverage.rs`): shapes against 144 points a pixel, each inside or not by the rule;
  round strokes against the distance to the line; areas of caps, joins and miters; dashes by their ends.
