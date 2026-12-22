# paranoid-font

Font files, for untrusted drawings, held to the Paranoid standard: no dependencies, no `unsafe`, no
panic sites of its own; bounded and metered. TrueType and CFF outlines, character maps, widths. It
came from Mainsheet on 2026-12-22 (docs/provenance.md), which reads the fonts in PDFs with it.

```rust
let face = Face::parse(data, 0)?;                       // TrueType or CFF, alone or in a collection
let glyph = face.glyph('A').unwrap_or(0);
let (width, outline) = (face.advance(glyph), face.outline(glyph, &mut Fuel::new(100_000))?);
face.shape(&mut glyphs, true, true, &mut fuel)?;        // ligatures and kerning
```

## Decisions

- **Glyphs are read when asked for,** not when the font is parsed. *Why:* a font has thousands and a
  drawing uses a few; and one damaged glyph then costs itself, not the font.
- **Every glyph is paid for from the caller's `Fuel`,** a unit a point or operator. *Why:* a composite glyph
  or a subroutine may name others, eight and ten deep, and so multiply. Depth alone does not bound that.
- **No hinting.** A font's programs are never run. *Why:* they are a virtual machine for hostile input to
  drive, and matter only at sizes smaller than screens now show.
- **A CFF argument stack is an array of 48,** the format's limit, not a list. *Why:* nothing then to
  allocate, and a 49th argument has nowhere to go.
- **Glyph names, encodings and Type 1 stayed in Mainsheet.** *Why:* they are for PDFs. Text in a drawing
  finds its glyphs by character. An accented CFF glyph names its parts by the Standard encoding, which
  is 14 runs of numbers here.
- **Layout is what simple scripts need:** one glyph for another, ligatures (`GSUB` 1 and 4), pairs (`GPOS` 2,
  or `kern`). A table that is wrong changes nothing. *Why:* a letter a little out of place is better than none.
- **At most 64 lookups are done, each once,** and every asking is paid for. *Why:* a font may name
  65 535 features of 65 535 lookups each, all in the same bytes.
- **Not read yet:** variations, marks put on letters, contextual forms, vertical metrics, coloured glyphs.
- **Tests:** written fonts read back by encoders of the tests' own, made from the specifications: every
  form of point, composite transform, character map and charstring operator; damaged and arbitrary bytes;
  and a real font. Shaping is compared with HarfBuzz's (`hb-shape`, in the build image) for every pair of
  about 110 letters in nine fonts.
