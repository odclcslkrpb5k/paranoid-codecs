//! A font of arbitrary bytes, as TrueType, as CFF and as whatever a file holds, with its layout: never a panic, no more points than fuel, and the
//! same outline twice.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_font::{
    Char, Error, Face, Fuel, Glyph, Op, Outline, Picture, Point, Shaping, cff, truetype,
};

fn check(read: impl Fn(&mut Fuel) -> Result<Outline, Error>) {
    let mut fuel = Fuel::new(1 << 12);
    let outline = read(&mut fuel);
    assert_ne!(outline, Err(Error::OutOfMemory));
    if let Ok(outline) = &outline {
        // A unit draws 24 lines at most: an operator with all its arguments.
        let spent = (1usize << 12) - fuel.remaining() as usize;
        assert!(outline.ops.len() <= spent * 25 + 2, "{} for {spent}", outline.ops.len());
        let near = |p: &Point| p.x.abs() <= 4_294_967_296.0 && p.y.abs() <= 4_294_967_296.0;
        assert!(outline.ops.iter().all(|op| match op {
            Op::MoveTo(p) | Op::LineTo(p) => near(p),
            Op::QuadTo(q, p) => near(q) && near(p),
            Op::CurveTo(q, r, p) => near(q) && near(r) && near(p),
            Op::Close => true,
        }));
    }
    assert_eq!(read(&mut Fuel::new(1 << 12)), outline);
}

/// No glyph moves the next, or stands from its place, farther than the crate says.
fn are_near(all: &[Glyph]) -> bool {
    let near = |v: i32| v.unsigned_abs() <= 1 << 21;
    all.iter().all(|own| near(own.advance) && near(own.offset.0) && near(own.offset.1))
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
    if let Ok(face) = Face::parse(data, u32::from(a >> 6)) {
        let (_, _) = (face.metrics(), face.style());
        let mut names = 0;
        face.families(|name| names += name.count());
        assert!(names <= 1024 * 65_535);
        // Letters, marks and joiners, and whatever else the bytes come to.
        let some = [
            'A', 'B', 'x', 'f', 'i', '\u{301}', '\u{323}', 'ا', 'ب', 'ل', '\u{64E}', '\u{200D}',
            '\u{200C}', '(', // Of Devanagari: what syllables are made of.
            'क', 'र', 'ष', '\u{93F}', '\u{93E}', '\u{94D}', '\u{94D}', '\u{93C}', '\u{902}',
            '\u{951}', 'अ', '\u{25CC}', // Of Khmer, Burmese, Sinhala, Tibetan and Thai.
            'ក', 'រ', '\u{17D2}', '\u{17C1}', '\u{17BE}', 'င', 'က', '\u{103A}', '\u{1039}',
            '\u{1031}', '\u{103C}', 'ක', '\u{DCA}', '\u{DD9}', '\u{DDC}', 'ཀ', '\u{F90}',
            '\u{F71}', '\u{F72}', 'น', '\u{E49}', '\u{E33}',
        ];
        let chars = data.iter().take(24).zip(0..).map(|(&byte, cluster)| Char {
            c: some.get(usize::from(byte)).copied().unwrap_or(char::from(byte)),
            cluster,
            apart: byte & 0x60 == 0x60,
        });
        let text: Vec<Char> = chars.collect();
        let how = Shaping {
            script: [
                *b"arab", *b"latn", *b"deva", *b"mlym", *b"khmr", *b"mymr", *b"sinh", *b"thai",
            ][usize::from(c & 7)],
            backward: a & 4 == 0,
            ligatures: a & 8 == 0,
            kerning: a & 16 == 0,
            small_capitals: a & 2 == 0,
            vertical: a & 1 == 0,
        };
        let glyphs = |face: &Face<'_>, fuel: &mut Fuel| face.shape(&text, how, fuel);
        let shaped = glyphs(&face, &mut Fuel::new(1 << 13));
        assert_ne!(shaped, Err(Error::OutOfMemory));
        if let Ok(shaped) = &shaped {
            assert!(
                shaped.len() <= text.len() * 16 + 256
                    && shaped.iter().all(|g| g.cluster < text.len())
                    && are_near(shaped)
            );
        }
        assert_eq!(glyphs(&face, &mut Fuel::new(1 << 13)), shaped);
        check(|fuel| face.outline(gid, fuel));
        let mut face = face;
        let picture = |fuel: &mut Fuel| face.picture(gid, [1, 2, 3, 255], fuel);
        let made = picture(&mut Fuel::new(1 << 13));
        assert_ne!(made, Err(Error::OutOfMemory));
        if let Ok(Some(Picture::Drawing { text, frame, .. })) = &made {
            assert!(text.len() < (1 << 20) + 2048 && frame.iter().all(|v| v.is_finite()));
        }
        assert_eq!(picture(&mut Fuel::new(1 << 13)), made);
        face.set(&[(*b"wght", f64::from(a) * 5.0), (*b"wdth", f64::from(b))]).unwrap();
        let _ = (face.advance(gid), face.down(gid));
        check(|fuel| face.outline(gid, fuel));
        let shaped = glyphs(&face, &mut Fuel::new(1 << 13));
        assert!(shaped.is_err() || shaped.is_ok_and(|own| are_near(&own)));
    }
    if let Ok(font) = cff::Font::parse(data) {
        assert!(font.matrix().iter().all(|v| v.is_finite()));
        check(|fuel| font.outline(gid % font.glyph_count().max(1), fuel));
    }
});
