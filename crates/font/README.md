# paranoid-font

Font files, for untrusted drawings, held to the Paranoid standard: no dependencies, no `unsafe`, no
panic sites of its own; bounded and metered. TrueType and CFF outlines, character maps, widths. It
came from Mainsheet on 2026-12-22 (docs/provenance.md), which reads the fonts in PDFs with it.

```rust
let font = truetype::Font::parse(data)?;
let glyph = font.lookup(CmapKind::WindowsUnicode, u32::from('A')).unwrap_or(0);
let (width, outline) = (font.advance(glyph), font.outline(glyph, &mut Fuel::new(100_000))?);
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
- **Not read yet:** collections, variations, vertical metrics, kerning and ligatures: with SVG's text.
- **Tests:** written fonts read back by encoders of the tests' own, made from the specifications: every
  form of point, composite transform, character map and charstring operator; damaged and arbitrary bytes;
  and a real font.
