# paranoid-bmp

Windows' and OS/2's bitmaps for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no
panic sites. It charges every unit of work before doing it. Its only dependency is `paranoid-pixels` from this workspace.

```rust
use paranoid_bmp::{Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;    // size, alpha, bits, colour profile
let image = decode(&bytes, Limits::default())?;  // image.raster (RGB or RGBA), image.complete
```

`probe_icon` and `decode_icon` do the bitmaps inside icons and cursors (`paranoid-ico` calls them).

It reads every header there has been, from OS/2's first to Windows' fifth; 1, 2, 4 and 8 bits with a palette; 16, 24 and
32 with fields of any width; runs of 4, 8 and 24 bits; either way up. **Not read:** a JPEG or a PNG inside (which printers
get), OS/2's fax packing, and 64 bits a pixel. Each is refused by name.

## Decisions

- **BMP Suite's pictures** (`tests/conformance.rs`): 65 of its files, a level apart at most where rounding may go either
  way. Pixels that are not square, and a profile, are left to the caller. Its broken files are shown as far as there is anything to show.
- **A fourth byte that no header speaks of is nothing** in a file, and alpha in an icon. Alpha that a header does speak
  of, and that is 0 all over, is taken for none.
- **What runs pass over is the palette's first colour.** *Why:* the picture is then opaque, as its header says.
- **A file cut short is shown as far as it goes.** What is missing is 0, and `Image::complete` is false; so it is when
  a pixel has a number its palette does not have.
