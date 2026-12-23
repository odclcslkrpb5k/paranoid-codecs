//! Any path, transform, pen and dashes: never a panic; rows in order and within the image; and a
//! drawing that fits its work done again within the same.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_vector::{Cap, Error, Join, Meter, Path, Point, Rule, Stroke, Transform, fill};

struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    /// Mostly a number a drawing could have; sometimes any at all.
    fn number(&mut self) -> Option<f64> {
        let (&[a, b], rest) = self.0.split_first_chunk::<2>()?;
        self.0 = rest;
        if a == 255 {
            let (bytes, rest) = self.0.split_first_chunk::<8>()?;
            self.0 = rest;
            return Some(f64::from_le_bytes(*bytes));
        }
        Some(f64::from(i16::from_le_bytes([b, a])) / 64.0)
    }

    fn point(&mut self) -> Option<Point> {
        Some(Point::new(self.number()?, self.number()?))
    }
}

/// The image's side: small, so that there are many runs.
const SIDE: usize = 64;

fn draw(input: &mut Input<'_>, meter: &mut Meter) -> Option<Result<(), Error>> {
    let how = input.byte()?;
    let numbers = [(); 6].map(|()| input.number().unwrap_or(1.0));
    let transform = if how & 1 == 0 { Transform::IDENTITY } else { Transform::new(numbers) };
    let stroke = Stroke {
        width: input.number()?,
        cap: [Cap::Butt, Cap::Round, Cap::Square][usize::from(how / 2 % 3)],
        join: [Join::Miter, Join::Round, Join::Bevel][usize::from(how / 8 % 3)],
        miter_limit: input.number()?,
    };
    let dashes = [input.number()?, input.number()?, input.number()?];
    let mut path = Path::new();
    while let Some(kind) = input.byte() {
        let made = match kind % 6 {
            0 => path.move_to(input.point()?),
            1 | 2 => path.line_to(input.point()?),
            3 => path.cubic_to(input.point()?, input.point()?, input.point()?),
            4 => {
                let radii = (input.number()?, input.number()?);
                path.arc_to(radii, input.number()?, kind > 99, kind & 1 == 0, input.point()?)
            }
            _ => path.close(),
        };
        made.unwrap();
    }
    let rule = if how & 128 == 0 { Rule::NonZero } else { Rule::EvenOdd };
    let mut work = || {
        let mut outline = path.flatten(&transform, 0.1, meter)?;
        if how & 64 != 0 {
            outline = outline.dashed(&dashes, dashes[0], None, meter)?;
        }
        if how & 32 != 0 {
            outline = outline.stroked(&stroke, 0.1, meter)?;
        }
        let mut last = None;
        fill(&outline, rule, (SIDE, SIDE), meter, |y, x, row, _| {
            assert!(last < Some(y) && y < SIDE && !row.is_empty() && x + row.len() <= SIDE);
            last = Some(y);
            Ok(())
        })
    };
    Some(work())
}

fuzz_target!(|data: &[u8]| {
    let mut meter = Meter::new(1 << 24);
    let first = draw(&mut Input(data), &mut meter);
    assert_ne!(first, Some(Err(Error::OutOfMemory)));
    if first == Some(Ok(())) {
        let mut again = Meter::new(meter.spent);
        assert_eq!(draw(&mut Input(data), &mut again), first);
        assert_eq!(again.spent, meter.spent);
    }
});
