//! The work meter against the clock (docs/plan.md §3), as for the codecs: every class of drawing,
//! ordinary and hostile, timed in a release build (the gate runs this file with `--release`). None
//! may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the drawing: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
use clock::Clock;
use paranoid_vector::{Cap, Join, Meter, Path, Point, Rule, Stroke, Transform, fill};

struct Drawing {
    path: Path,
    dashes: Vec<f64>,
    stroke: Option<Stroke>,
}

/// The best of five drawings on an image of 2000 by 2000: nanoseconds a unit, and the units.
fn per_unit(drawing: &Drawing) -> (f64, u64) {
    let (mut best, mut units) = (f64::MAX, 0);
    for _ in 0..5 {
        let mut meter = Meter::new(u64::MAX);
        let start = Clock::now();
        let mut outline = drawing.path.flatten(&Transform::IDENTITY, 0.1, &mut meter).unwrap();
        outline = outline.dashed(&drawing.dashes, 0.0, None, &mut meter).unwrap();
        if let Some(stroke) = &drawing.stroke {
            outline = outline.stroked(stroke, 0.1, &mut meter).unwrap();
        }
        let mut sum = 0usize;
        fill(&outline, Rule::NonZero, (2000, 2000), &mut meter, |_, x, row, _| {
            sum = sum.wrapping_add(x).wrapping_add(row.len());
            Ok(())
        })
        .unwrap();
        assert!(sum > 0);
        best = best.min(start.elapsed().as_nanos() as f64);
        units = meter.spent;
    }
    (best / units as f64, units)
}

fn lines(points: impl Iterator<Item = (f64, f64)>) -> Path {
    let mut path = Path::new();
    path.move_to(Point::new(1.0, 1.0)).unwrap();
    for (x, y) in points {
        path.line_to(Point::new(x, y)).unwrap();
    }
    path
}

#[test]
fn no_class_of_drawing_costs_more_than_it_is_charged() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let zigzag = |count: u32, x: f64, y: f64| {
        let side = move |i: u32| if i.is_multiple_of(2) { 0.0 } else { 1.0 };
        lines(
            (0..count)
                .map(move |i| (1.0 + side(i) * x + f64::from(i % 97) * 0.01, 1.0 + side(i) * y)),
        )
    };
    let mut curves = Path::new();
    curves.move_to(Point::new(5.0, 5.0)).unwrap();
    for i in 0..2000u32 {
        let v = f64::from(i % 50) * 30.0;
        curves.cubic_to(Point::new(1900.0, v), Point::new(v, 1900.0), Point::new(v, 5.0)).unwrap();
    }
    let mut dots = Path::new();
    for i in 0..40_000u32 {
        dots.move_to(Point::new(f64::from(i % 200) * 10.0, f64::from(i / 200) * 10.0)).unwrap();
        dots.close().unwrap();
        dots.line_to(Point::new(f64::from(i % 200) * 10.0, f64::from(i / 200) * 10.0)).unwrap();
    }
    let round = Stroke { width: 6.0, cap: Cap::Round, join: Join::Round, miter_limit: 4.0 };
    let wide = Stroke { width: 3000.0, ..round };
    let plain = |path: Path| Drawing { path, dashes: vec![], stroke: None };
    let drawn = |path: Path, dashes: &[f64], stroke| Drawing {
        path,
        dashes: dashes.to_vec(),
        stroke: Some(stroke),
    };
    let classes = [
        (
            "a full rectangle",
            plain(lines([(1999.0, 1.0), (1999.0, 1999.0), (1.0, 1999.0)].into_iter())),
        ),
        ("steep lines", plain(zigzag(4000, 3.0, 1900.0))),
        ("slanting lines", plain(zigzag(2000, 1900.0, 1900.0))),
        ("all but level lines", plain(zigzag(4000, 1900.0, 0.9))),
        ("short lines", plain(zigzag(200_000, 2.0, 2.0))),
        ("lines past the edges", plain(zigzag(4000, 1e8, 1e8))),
        ("a line across, thin", drawn(zigzag(2, 1900.0, 1900.0), &[], Stroke::default())),
        ("curves", plain(curves.clone())),
        ("curves, drawn round", drawn(curves, &[], round)),
        ("short dashes", drawn(zigzag(100, 1900.0, 1900.0), &[1.0, 1.0], Stroke::default())),
        ("round dots", drawn(dots, &[], round)),
        ("a pen wider than the image", drawn(zigzag(200, 900.0, 900.0), &[], wide)),
        (
            "a pattern of 10 000 dashes",
            drawn(zigzag(50, 1900.0, 1900.0), &vec![0.5; 10_000], Stroke::default()),
        ),
    ];
    let mut dearest = (0.0, "");
    for (name, drawing) in &classes {
        let (ns, units) = per_unit(drawing);
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        if ns > dearest.0 {
            dearest = (ns, name);
        }
    }
    assert!(dearest.0 <= 4.0, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
