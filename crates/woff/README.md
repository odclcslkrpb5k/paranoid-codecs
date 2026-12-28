# paranoid-woff

WOFF (1.0) and WOFF2, the packed fonts of the web and of books, for untrusted data, held to the Paranoid
standard: no `unsafe`, no panic sites of its own, memory reserved fallibly, bounded output and metered work. It
depends on `paranoid-inflate` and `paranoid-brotli` alone.

```rust
let mut work = 0;
let font = unpack(&data, Limits { max_bytes: 32 << 20, max_work: 1 << 30 }, &mut work)?;   // a font as any other
```

## Decisions

- **What comes out is as suspect as what went in.** Tables lie where the directory says, and the sums are right;
  nothing else is promised. *Why:* whoever reads fonts must distrust them anyway, and a check here that is nearly
  the same as one there would hide which of them counts.
- **What a file says of its size is no size.** Memory grows with what is written, and `max_bytes` is held while
  writing. *Why:* the standard itself says that the length of taken-apart outlines is only a hint.
- **One buffer.** Each table is written where it stays; outlines are put together straight into it. While a WOFF2
  is unpacked, the unpacked stream is held beside it: twice `max_bytes` at most.
- **Metrics are put together last**, from the outlines as they were written. *Why:* they may stand before the
  outlines that they go by, and those need not have been taken apart. One way for all orders.
- **Places of outlines get four bytes when two are too few**, and `head` says so. *Why:* outlines may come out
  larger than they were, and then a font that is right would be cut.
- **Refused:** everything the standard says must be (unknown changes, a stream of another size, a composite
  without a box, outlines without places or the other way about, places of the wrong number), and more points or
  longer steps than a font can hold. A sum that is wrong in a WOFF's zlib is no reason, as for browsers.
- **Collections are refused** ([`Error::Collection`]). *Why:* `@font-face` asks for one font.
- **Notes and private data are not read.**
- **Tests:** a font made by fontTools and packed by it in four ways (tests/data/make.py), its outlines compared
  point for point; every kind of step against the table of the standard; hand-made files for each refusal. Beside
  that, 552 files that fontTools packed from 190 fonts all came back, judged by fontTools (2026-12-28).
