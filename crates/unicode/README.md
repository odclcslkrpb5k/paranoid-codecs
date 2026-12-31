# paranoid-unicode

What Unicode says of characters, as far as setting text needs it, held to the Paranoid standard: no
dependencies, no `unsafe`, no panic sites of its own, memory reserved fallibly.

```rust
let levels = Levels::new(&text, None)?;      // the bidirectional algorithm: how deep each character is
let seen = levels.order()?;                  // the order they are shown in
let ends = line_breaks(&text)?;               // whether a line may end before each character
let one = compose('e', '\u{301}');           // Some('é'); and decompose, joining, script, mirrored …
```

## Decisions

- **The tables are made, not written,** by `tools/unicode-tables` from what Perl carries in the build image
  (Unicode 15.0). A test runs it again and compares.
- **Every rule goes along the text once.** *Why:* the plain reading of the standard goes back over all of it for
  brackets and isolates, which a hostile text makes minutes of.
- **No text costs more than another of its length** but for a small factor: `LEVELS_WORK` and `ORDER_WORK` say how much a
  character is, and a meter holds them to the clock. *Why:* the standard turns what is shown once for each level, up to 125
  times; here runs of a level are put beside each other as they come. What a pair of brackets holds is noted as it is passed.
- **The whole algorithm, one paragraph at a time,** with explicit marks, isolates and brackets. *Why:* half of it
  puts text in an order no browser does.
- **Lines end by the standard's rules alone** (UAX 14 of 15.0), numbers kept whole by its expression (8.2,
  example 7), as its own test has them. *Why:* what a language or a page wants beyond that is the caller's.
  Words of Thai and its like are not told apart: that takes a dictionary.
- **`fold` is the full one,** `ß` as `ss`. *Why:* names of files are compared by it, and the simple one lets two
  through that a file system takes for one.
- **`sort` is here,** a heap in place. *Why:* the standard library's sorts reserve memory they cannot be refused,
  or panic when an order contradicts itself.
- **Tests:** Unicode's own 91 000 cases (`BidiCharacterTest.txt`, pinned in the build image) and 7 650 of line
  breaking (`LineBreakTest.txt`); Perl's
  normalization of every character; texts of 200 000 characters of each kind that could be slow.
