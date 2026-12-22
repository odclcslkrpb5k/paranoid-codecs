//! A font of arbitrary bytes, as TrueType and as CFF: never a panic, no more points than fuel, and the
//! same outline twice.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_font::{Error, Fuel, Outline, cff, truetype};

fn check(read: impl Fn(&mut Fuel) -> Result<Outline, Error>) {
    let mut fuel = Fuel::new(1 << 12);
    let outline = read(&mut fuel);
    assert_ne!(outline, Err(Error::OutOfMemory));
    if let Ok(outline) = &outline {
        // A unit draws 24 lines at most: an operator with all its arguments.
        let spent = (1usize << 12) - fuel.remaining() as usize;
        assert!(outline.ops.len() <= spent * 25 + 2, "{} for {spent}", outline.ops.len());
    }
    assert_eq!(read(&mut Fuel::new(1 << 12)), outline);
}

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c], data)) = data.split_first_chunk() else { return };
    let gid = u16::from_be_bytes([a & 7, b]);
    if let Ok(font) = truetype::Font::parse(data) {
        for kind in font.cmaps().collect::<Vec<_>>() {
            for code in [u32::from(c), u32::from_be_bytes([0, a, b, c])] {
                assert!(font.lookup(kind, code).is_none_or(|g| g > 0 && g < font.glyph_count()));
            }
        }
        let _ = font.advance(gid);
        check(|fuel| font.outline(gid, fuel));
        check(|fuel| font.outline(u16::from(c) % font.glyph_count().max(1), fuel));
    }
    if let Ok(font) = cff::Font::parse(data) {
        assert!(font.matrix().iter().all(|v| v.is_finite()));
        check(|fuel| font.outline(gid % font.glyph_count().max(1), fuel));
    }
});
