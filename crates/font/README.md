# paranoid-font

Font files, for untrusted drawings, held to the Paranoid standard: no dependencies, no `unsafe`, no
panic sites of its own; bounded and metered. TrueType and CFF outlines, character maps, widths. It
came from Mainsheet on 2026-12-22 (docs/provenance.md), which reads the fonts in PDFs with it.

```rust
let face = Face::parse(data, 0)?;                       // TrueType or CFF, alone or in a collection
let glyph = face.glyph('A').unwrap_or(0);
let (width, outline) = (face.advance(glyph), face.outline(glyph, &mut Fuel::new(100_000))?);
let glyphs = face.shape(&text, how, &mut fuel)?;        // each in its place, as they are seen
```

## Decisions

- **Glyphs are read when asked for,** not when the font is parsed. *Why:* a font has thousands and a
  drawing uses a few; and one damaged glyph then costs itself, not the font.
- **Every glyph is paid for from the caller's `Fuel`,** a unit a point or operator. *Why:* a composite glyph
  or a subroutine may name others, eight and ten deep, and so multiply. Depth alone does not bound that.
- **What tables can ask for again and again is paid each time:** a row of a store of variations (`HVAR`, `GDEF`), by its length and the axes of its regions, and the points a glyph says it has. *Why:* a file of
  194 KB took 5.6 seconds to set one letter, as each of a few lookups asked for the same long row. Found by a review for Mainsheet.
- **`Face::advance` has no fuel but a limit of its own:** a glyph that asks for more than 4,096 units has the width it has without axes. *Why:* whoever lays out text asks for it often, and it then has an
  answer always, the same as `Face::shape`'s.
- **What up to 256 font DICTs may share has a limit for all together:** a mebibyte of Private DICTs, 262,144 subroutines. *Why:* each keeps its own, so 68 KB of a font came to 134 MB.
- **No glyph goes farther than 2,097,152 units,** and no point of a CFF glyph is infinite or no number. *Why:* the caller adds them up.
- **No hinting.** A font's programs are never run. *Why:* they are a virtual machine for hostile input to
  drive, and matter only at sizes smaller than screens now show.
- **A CFF argument stack is an array of 48,** the format's limit, not a list. *Why:* nothing then to
  allocate, and a 49th argument has nowhere to go.
- **Glyph names, encodings and Type 1 stayed in Mainsheet.** *Why:* they are for PDFs. Text in a drawing
  finds its glyphs by character. An accented CFF glyph names its parts by the Standard encoding, which
  is 14 runs of numbers here.
- **All of `GSUB` and `GPOS`,** with `GDEF`; Arabic's joining; marks in Unicode's order, composed where the font
  has the whole letter. A table that is
  wrong changes nothing. *Why:* a letter a little out of place is better than none.
- **The nine scripts of India that have rules of their own are set by them** (`src/indic.rs`): Devanagari, Bengali,
  Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam, in fonts of the rules of 2005 and of those before. Equal to
  HarfBuzz's for every pair of letters and any strings by chance, in 21 fonts (`COUNT=12 SEED=1` for more). *Why
  its ways, where the specification has others:* fonts are tried in what browsers do. Which characters a glyph
  that changed places stands for is the first of those it passed.
- **Khmer and Burmese have rules of their own too** (`src/khmer.rs`, `src/myanmar.rs`); some 50 other scripts of South and
  South-East Asia have one set for all, OpenType's Universal Shaping Engine (`src/universal.rs`): Sinhala, Tibetan,
  Javanese, Balinese and so on. Thai's and Lao's `am` is parted. Equal to HarfBuzz's in 38 fonts of 31 scripts, for pairs and strings by
  chance; in seven million of those one differed, two joiners around vowels without a letter. What a character is comes
  from Unicode; where HarfBuzz has it otherwise was found by asking it which signs may follow which. Not done:
  Phags-pa, and fonts of India's scripts made for the universal rules (tags in `3`), which are set by their older tag.
- **So are fonts made up for these scripts,** with rules by chance for every feature they are asked for. Of 24 000 such fonts
  and 80 strings in each, one string in 19 000 differs: where a rule takes a glyph out in the midst of what another rule
  has matched, across syllables. Left so: no real font does it.
- **A syllable is found by its grammar in one pass** (`src/syllable.rs`): rules as places and what may follow
  each. All that is looked at is paid for, also what leads nowhere.
- **Every asking for a lookup is paid for, and each is done once.** *Why:* a font may name 65 535 features of
  65 535 lookups each, all in the same bytes. Lookups call others six deep at most, and a run grows to
  no more than 16 glyphs a character, and 256.
- **HarfBuzz is the reference, to the unit:** thousands of words by chance, of letters, marks and joiners, in
  Amiri and five Latin fonts. *Why:* browsers use it, and the specification leaves much unsaid.
- **A font of many forms is taken at one place on its axes** (`Face::set`): outlines, widths, kerning and marks, all
  equal to HarfBuzz's there. Its heights are those it has by itself. `CFF2` is not read.
- **A letter in colours is given as a file,** not drawn: the PNG or SVG the font has, or an SVG document written
  from its layers and paints (`COLR`), at most a megabyte. *Why:* gradients, masks and blending are then
  drawn by what draws them already, within the limits it has. A gradient round a point, which SVG lacks, is
  written as an element of our own, `sweepGradient`, that paranoid-svg paints.
- **Fonts made up at random are shaped as HarfBuzz shapes them,** every kind of rule in both directions
  (`tests/shaping.rs`; `FONTS=8000 FIRST=1` for more). *Why:* real fonts use few of the rules there are; eight mistakes
  were in the others.
- **Tests:** written fonts read back by encoders of the tests' own, made from the specifications: every
  form of point, composite transform, character map and charstring operator; damaged and arbitrary bytes;
  and a real font. Shaping is compared with HarfBuzz's (`hb-shape`, in the build image) for every pair of
  about 110 letters in nine fonts.
