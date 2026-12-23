//! Coverage against the plainest way there is to work it out: many points a pixel, each inside or
//! not. For strokes with round joins and caps, inside is within half a width of a line.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a test: drawings and a comparison, where a failure is a test failure"
)]

use paranoid_vector::{
    Cap, Error, Join, Meter, Outline, Path, Point, Rule, Segment, Stroke, Transform, fill,
};

/// The image's side in these tests.
const SIDE: usize = 32;
/// Points a pixel's side.
const POINTS: usize = 12;

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn meter() -> Meter {
    Meter::new(1 << 40)
}

fn polygon(points: &[Point], closed: bool) -> Outline {
    let mut path = Path::new();
    path.move_to(points[0]).unwrap();
    for &point in &points[1..] {
        path.line_to(point).unwrap();
    }
    if closed {
        path.close().unwrap();
    }
    path.flatten(&Transform::IDENTITY, 0.01, &mut meter()).unwrap()
}

/// The coverage of every pixel, from 0 to 1.
fn covered(outline: &Outline, rule: Rule, (width, height): (usize, usize)) -> Vec<f64> {
    let mut image = vec![0.0; width * height];
    let mut last = None;
    fill(outline, rule, (width, height), &mut meter(), |y, x, row, _| {
        assert!(last < Some(y) && y < height && x + row.len() <= width && !row.is_empty());
        last = Some(y);
        for (to, &share) in image[y * width + x..].iter_mut().zip(row) {
            *to = f64::from(share) / 255.0;
        }
        Ok(())
    })
    .unwrap();
    image
}

fn sampled(inside: impl Fn(Point) -> bool) -> Vec<f64> {
    let each = |i: usize| (i as f64 + 0.5) / POINTS as f64;
    let pixel = |x: usize, y: usize| {
        let all = (0..POINTS * POINTS)
            .filter(|i| inside(p(x as f64 + each(i % POINTS), y as f64 + each(i / POINTS))));
        all.count() as f64 / (POINTS * POINTS) as f64
    };
    (0..SIDE * SIDE).map(|i| pixel(i % SIDE, i / SIDE)).collect()
}

/// How often a contour goes around a point.
fn winding(points: &[Point], at: Point) -> i32 {
    let edges = points.iter().zip(points.iter().cycle().skip(1));
    edges
        .map(|(a, b)| {
            let side = (b.x - a.x) * (at.y - a.y) - (b.y - a.y) * (at.x - a.x);
            match (a.y <= at.y, b.y <= at.y) {
                (true, false) if side > 0.0 => 1,
                (false, true) if side < 0.0 => -1,
                _ => 0,
            }
        })
        .sum()
}

fn distance(a: Point, b: Point, at: Point) -> f64 {
    let (way, from) = (p(b.x - a.x, b.y - a.y), p(at.x - a.x, at.y - a.y));
    let along = (from.x * way.x + from.y * way.y) / (way.x * way.x + way.y * way.y).max(1e-12);
    let along = along.clamp(0.0, 1.0);
    (from.x - way.x * along).hypot(from.y - way.y * along)
}

struct Random(u64);

impl Random {
    /// From `low` to `high`.
    fn between(&mut self, low: f64, high: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        low + (self.0 >> 11) as f64 / (1u64 << 53) as f64 * (high - low)
    }

    fn points(&mut self, count: usize, low: f64, high: f64) -> Vec<Point> {
        (0..count).map(|_| p(self.between(low, high), self.between(low, high))).collect()
    }
}

/// The greatest difference, and how many pixels differ by more than `near`.
fn differences(ours: &[f64], theirs: &[f64], near: f64) -> (f64, usize) {
    let each = || ours.iter().zip(theirs).map(|(a, b)| (a - b).abs());
    (each().fold(0.0, f64::max), each().filter(|&d| d > near).count())
}

#[test]
fn a_rectangle_covers_its_exact_share_of_each_pixel() {
    let image = covered(
        &polygon(&[p(1.25, 1.5), p(3.5, 1.5), p(3.5, 3.0), p(1.25, 3.0)], true),
        Rule::NonZero,
        (5, 4),
    );
    let row = |share: f64| [0.0, 0.75 * share, share, 0.5 * share, 0.0];
    let expected = [row(0.0), row(0.5), row(1.0), row(0.0)].concat();
    assert!(differences(&image, &expected, 0.0).0 < 0.003, "{image:?}");
}

#[test]
fn shapes_cover_what_their_points_say_wherever_the_image_ends() {
    let mut random = Random(0x1234_5678_9ABC_DEF1);
    for i in 0..150 {
        // Three points, which never cross themselves; some far outside.
        let reach = [0.0, 20.0, 500.0][i % 3];
        let points = random.points(3, -reach, SIDE as f64 + reach);
        let ours = covered(&polygon(&points, i % 2 == 0), Rule::NonZero, (SIDE, SIDE));
        let theirs = sampled(|at| winding(&points, at) != 0);
        let (worst, _) = differences(&ours, &theirs, 0.0);
        assert!(worst < 0.09, "{points:?}: {worst}");
    }
}

#[test]
fn lines_that_cross_follow_the_rule() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for _ in 0..40 {
        let points = random.points(7, -5.0, SIDE as f64 + 5.0);
        for rule in [Rule::NonZero, Rule::EvenOdd] {
            let ours = covered(&polygon(&points, true), rule, (SIDE, SIDE));
            let theirs = sampled(|at| match rule {
                Rule::NonZero => winding(&points, at) != 0,
                Rule::EvenOdd => winding(&points, at) % 2 != 0,
            });
            // Where lines cross within a pixel the mean winding is not the share: few pixels.
            let (_, apart) = differences(&ours, &theirs, 0.1);
            assert!(apart < 40, "{points:?} {rule:?}: {apart} pixels");
            // And none that no line goes through.
            for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
                let middle = p((i % SIDE) as f64 + 0.5, (i / SIDE) as f64 + 0.5);
                let edges = points.iter().zip(points.iter().cycle().skip(1));
                let near = edges.map(|(&c, &d)| distance(c, d, middle)).fold(9.0, f64::min);
                assert!((a - b).abs() < 0.01 || near < 0.75, "{points:?} {rule:?} at {middle:?}");
            }
        }
    }
}

#[test]
fn round_strokes_cover_all_within_half_a_width() {
    let mut random = Random(0x0BAD_CAFE_1234_5677);
    for i in 0..72 {
        let points = random.points(2 + i % 4, 2.0, SIDE as f64 - 2.0);
        let closed = i % 3 == 0;
        let width = [0.7, 3.0, 9.0][i / 3 % 3];
        let stroke = Stroke { width, cap: Cap::Round, join: Join::Round, ..Stroke::default() };
        let outline = polygon(&points, closed).stroked(&stroke, 0.01, &mut meter()).unwrap();
        let ours = covered(&outline, Rule::NonZero, (SIDE, SIDE));
        let mut all = points.clone();
        if closed {
            all.push(points[0]);
        }
        let near = |at| all.windows(2).map(|l| distance(l[0], l[1], at)).fold(99.0, f64::min);
        let theirs = sampled(|at| near(at) <= width / 2.0);
        let (_, apart) = differences(&ours, &theirs, 0.12);
        assert!(apart < 25, "{points:?} {width} {closed}: {apart} pixels");
        for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            // Well inside or well outside there is no doubt.
            let middle = near(p((i % SIDE) as f64 + 0.5, (i / SIDE) as f64 + 0.5)) - width / 2.0;
            assert!((a - b).abs() < 0.02 || middle.abs() < 0.8, "{points:?} {width}: {a} {b}");
        }
    }
}

fn area(outline: &Outline) -> f64 {
    covered(outline, Rule::NonZero, (SIDE, SIDE)).iter().sum()
}

#[test]
fn caps_joins_and_miters_have_their_areas() {
    let line = polygon(&[p(8.0, 10.0), p(18.0, 10.0)], false);
    let with = |outline: &Outline, cap, join, miter_limit| {
        let stroke = Stroke { width: 4.0, cap, join, miter_limit };
        area(&outline.stroked(&stroke, 0.005, &mut meter()).unwrap())
    };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.12, "{a}, not {b}");
    let circle = std::f64::consts::PI * 4.0;
    near(with(&line, Cap::Butt, Join::Miter, 4.0), 40.0);
    near(with(&line, Cap::Square, Join::Miter, 4.0), 56.0);
    near(with(&line, Cap::Round, Join::Miter, 4.0), 40.0 + circle);
    // A right angle, whose miter reaches 1.414 widths.
    let corner = polygon(&[p(8.0, 8.0), p(18.0, 8.0), p(18.0, 18.0)], false);
    let bevel = 80.0 - 4.0 + 2.0;
    near(with(&corner, Cap::Butt, Join::Bevel, 4.0), bevel);
    near(with(&corner, Cap::Butt, Join::Miter, 1.42), bevel + 2.0);
    near(with(&corner, Cap::Butt, Join::Miter, 1.41), bevel);
    near(with(&corner, Cap::Butt, Join::Round, 4.0), 76.0 + circle / 4.0);
    // A corner of 60 degrees, whose miter reaches 2 widths.
    let sharp = polygon(&[p(6.0, 8.0), p(16.0, 8.0), p(11.0, 8.0 + 75.0f64.sqrt())], false);
    let cut = with(&sharp, Cap::Butt, Join::Bevel, 4.0);
    near(with(&sharp, Cap::Butt, Join::Miter, 1.99), cut);
    // (The miter adds a triangle: as wide as the bevel, 4 sin 60, and 4 - 2 cos 60 less high.)
    near(with(&sharp, Cap::Butt, Join::Miter, 2.01), cut + 3.0 * 12.0f64.sqrt() / 2.0);
    // The other way round it is the same.
    let other = polygon(&[p(18.0, 18.0), p(18.0, 8.0), p(8.0, 8.0)], false);
    near(with(&other, Cap::Butt, Join::Miter, 4.0), bevel + 2.0);
    let square = [p(8.0, 8.0), p(18.0, 8.0), p(18.0, 18.0), p(8.0, 18.0)];
    near(with(&polygon(&square, true), Cap::Round, Join::Miter, 4.0), 14.0 * 14.0 - 36.0);
    // The first point said again at the end is no other corner.
    let again = [square[0], square[1], square[2], square[3], square[0]];
    near(with(&polygon(&again, true), Cap::Round, Join::Miter, 4.0), 14.0 * 14.0 - 36.0);
    // A round end has as many lines as its size asks for: here 12, and never more than 256.
    let points = |width, tolerance| {
        let stroke = Stroke { width, cap: Cap::Round, join: Join::Round, miter_limit: 4.0 };
        let outline = line.stroked(&stroke, tolerance, &mut meter()).unwrap();
        outline.contours().map(|(points, _)| points.len()).sum::<usize>()
    };
    assert_eq!(points(20.0, 0.1), 4 + 2 * 11);
    assert_eq!(points(20.0, 1e-9), 4 + 2 * 255);
    assert_eq!(points(0.1, 0.1), 4);
    // There and back is one line, with joins for caps.
    let twice = polygon(&[p(8.0, 10.3), p(18.0, 10.3)], true);
    near(with(&twice, Cap::Square, Join::Round, 4.0), 40.0 + circle);
    near(with(&twice, Cap::Square, Join::Miter, 4.0), 40.0);
    // No length: only what the caps are.
    for path in [polygon(&[p(9.0, 9.0)], false), polygon(&[p(9.0, 9.0), p(9.0, 9.0)], true)] {
        near(with(&path, Cap::Butt, Join::Round, 4.0), 0.0);
        near(with(&path, Cap::Round, Join::Miter, 4.0), circle);
        near(with(&path, Cap::Square, Join::Miter, 4.0), 16.0);
    }
    for width in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let stroke = Stroke { width, ..Stroke::default() };
        assert!(line.stroked(&stroke, 0.1, &mut meter()).unwrap().is_empty());
    }
}

#[test]
fn dashes_are_the_pattern_along_the_line() {
    let line = polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0)], false);
    let cut = |outline: &Outline, pattern: &[f64], offset| {
        let dashed = outline.clone().dashed(pattern, offset, None, &mut meter()).unwrap();
        let ends: Vec<Vec<(f64, f64)>> = dashed
            .contours()
            .map(|(points, closed)| {
                assert!(!closed);
                points.iter().map(|q| ((q.x * 1e6).round() / 1e6, (q.y * 1e6).round() / 1e6))
            })
            .map(Iterator::collect)
            .collect();
        ends
    };
    let x = |v: f64| (v, 0.0);
    let y = |v: f64| (10.0, v);
    let first =
        [vec![x(0.0), x(4.0)], vec![x(6.0), x(10.0)], vec![y(2.0), y(6.0)], vec![y(8.0), y(10.0)]];
    // (The second ends just at the corner, which it has, and no more.)
    let got = cut(&line, &[4.0, 2.0], 0.0);
    assert_eq!(got.len(), 4);
    for (got, first) in got.iter().zip(&first) {
        assert_eq!((got.first(), got.last()), (first.first(), first.last()));
    }
    // Around the corner, and from within the pattern; before its beginning is within it too.
    let bent = vec![vec![x(0.0), x(3.0)], vec![x(8.0), x(10.0), y(3.0)], vec![y(8.0), y(10.0)]];
    assert_eq!(cut(&line, &[5.0], 2.0), bent);
    assert_eq!(cut(&line, &[5.0, 5.0], -8.0), bent);
    // A gap first.
    assert_eq!(cut(&line, &[5.0, 5.0], 7.0)[0][0], x(3.0));
    // An odd pattern takes two turns to come round: 2 on, 3 off, 4 on, 2 off, 3 on, 4 off.
    let odd = cut(&line, &[2.0, 3.0, 4.0], 0.0);
    let (ends, ons): (Vec<_>, Vec<_>) = odd.iter().map(|d| (d[d.len() - 1], d[0])).unzip();
    assert_eq!(ons, [x(0.0), x(5.0), y(1.0), y(8.0)]);
    assert_eq!(ends, [x(2.0), x(9.0), y(4.0), y(10.0)]);
    assert_eq!(cut(&line, &[2.0, 3.0, 4.0], 18.0 + 9.0)[0], [x(2.0), x(5.0)]);
    assert_eq!(cut(&line, &[2.0, 3.0, 4.0, 1.0], 10.0 + 6.0)[0], [x(0.0), x(3.0)]);
    // Just past a dash is in the gap after it, not at a dash without length.
    assert_eq!(cut(&line, &[5.0], 5.0)[0][0], x(5.0));
    assert_eq!(cut(&line, &[0.0, 5.0], 3.0)[0][0], x(2.0));
    // Dashes without length are dots, for caps; gaps without length cut and leave nothing out.
    let dots = cut(&line, &[0.0, 5.0], 0.0);
    assert_eq!((dots.len(), dots[1].as_slice()), (4, &[x(5.0), x(5.0)][..]));
    let cuts = cut(&line, &[4.0, 0.0], 0.0);
    assert_eq!((cuts.len(), cuts[1].as_slice()), (5, &[x(4.0), x(8.0)][..]));
    for pattern in [&[][..], &[0.0, 0.0], &[-1.0, 5.0], &[f64::NAN]] {
        assert_eq!(line.clone().dashed(pattern, 0.0, None, &mut meter()).unwrap(), line);
    }
    let square = polygon(&[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 4.0), p(0.0, 4.0)], true);
    assert!((square.length() - 16.0).abs() < 1e-9 && (line.length() - 20.0).abs() < 1e-9);
    assert!(Outline::default().length().abs() < 1e-9);
    let around: usize = cut(&square, &[2.0, 2.0], 0.0).len();
    assert_eq!(around, 4);
}

#[test]
fn arcs_are_on_their_ellipses() {
    let circle = |large, sweep| {
        let mut path = Path::new();
        path.move_to(p(11.0, 21.0)).unwrap();
        path.arc_to((10.0, 10.0), 0.0, large, sweep, p(21.0, 11.0)).unwrap();
        path.close().unwrap();
        area(&path.flatten(&Transform::IDENTITY, 0.001, &mut meter()).unwrap())
    };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.15, "{a}, not {b}");
    // A quarter of the circle, less its triangle; and the other three with it.
    let part = std::f64::consts::PI * 25.0 - 50.0;
    near(circle(false, true), part);
    near(circle(false, false), part);
    near(circle(true, true), std::f64::consts::PI * 100.0 - part);
    // Turned, and too small to reach: made to, half the ellipse on either side.
    let mut path = Path::new();
    path.move_to(p(6.0, 16.0)).unwrap();
    path.arc_to((2.0, 1.0), 0.0, false, true, p(26.0, 16.0)).unwrap();
    near(
        area(&path.flatten(&Transform::IDENTITY, 0.001, &mut meter()).unwrap()),
        std::f64::consts::PI * 25.0,
    );
    // Turned by 90 degrees the radii change places.
    let half = |rx, ry, turned| {
        let mut path = Path::new();
        path.move_to(p(10.0, 6.0)).unwrap();
        path.arc_to((rx, ry), turned, false, false, p(10.0, 26.0)).unwrap();
        path.flatten(&Transform::IDENTITY, 0.001, &mut meter()).unwrap()
    };
    near(area(&half(10.0, 5.0, 90.0)), std::f64::consts::PI * 25.0);
    let bounds = half(10.0, 5.0, 90.0).bounds().unwrap();
    assert!((bounds.0.x - 5.0).abs() < 0.01 && (bounds.1.x - 10.0).abs() < 1e-9, "{bounds:?}");
    // Every point of an arc is on its ellipse, whatever its radii, and it has a curve a quarter.
    let on = |angle: f64| p(16.0 + 12.0 * angle.cos(), 14.0 + 5.0 * angle.sin());
    for (quarters, curves) in [(0.3, 1), (1.0, 1), (1.2, 2), (2.0, 2), (2.9, 3), (3.7, 4)] {
        let angle = quarters * std::f64::consts::FRAC_PI_2;
        for (from, to, sweep) in [(0.7, 0.7 + angle, true), (0.7 + angle, 0.7, false)] {
            let mut path = Path::new();
            path.move_to(on(from)).unwrap();
            path.arc_to((12.0, 5.0), 0.0, quarters > 2.0, sweep, on(to)).unwrap();
            // (Half a turn is on the edge of more than two.)
            let made = path.segments().len() - 1;
            assert!(
                made == curves || (curves == 2 && quarters > 1.9 && made == 3),
                "{quarters}: {made}"
            );
            let flat = path.flatten(&Transform::IDENTITY, 0.001, &mut meter()).unwrap();
            for q in flat.contours().next().unwrap().0 {
                let off = ((q.x - 16.0) / 12.0).hypot((q.y - 14.0) / 5.0) - 1.0;
                assert!(off.abs() < 1e-3, "{quarters} {sweep}: {q:?} is off by {off}");
            }
        }
    }
    // Without a radius, a line; to where it is, nothing.
    let mut path = Path::new();
    path.move_to(p(1.0, 1.0)).unwrap();
    path.arc_to((0.0, 5.0), 0.0, true, true, p(1.0, 1.0)).unwrap();
    path.arc_to((0.0, 5.0), 0.0, true, true, p(4.0, 1.0)).unwrap();
    path.arc_to((f64::NAN, 5.0), 0.0, true, true, p(5.0, 1.0)).unwrap();
    let lines =
        [Segment::Move(p(1.0, 1.0)), Segment::Line(p(4.0, 1.0)), Segment::Line(p(5.0, 1.0))];
    assert_eq!(path.segments(), lines);
}

#[test]
fn transforms_combine_undo_and_stretch() {
    let near = |a: Point, b: Point| (a.x - b.x).hypot(a.y - b.y) < 1e-9;
    let (move_, grow, turn) =
        (Transform::translate(3.0, 4.0), Transform::scale(2.0, 5.0), Transform::rotate(90.0));
    let q = p(1.0, 2.0);
    assert!(near(move_.apply(q), p(4.0, 6.0)) && near(grow.apply(q), p(2.0, 10.0)));
    assert!(near(turn.apply(q), p(-2.0, 1.0)));
    // Any two, with nothing in them that is 0 or 1.
    let mut random = Random(0x5151_7272_9393_B4B5);
    for _ in 0..50 {
        let mut any = || Transform::new([(); 6].map(|()| random.between(-3.0, 3.0)));
        let (outer, inner) = (any(), any());
        let both = outer.after(&inner);
        assert!(near(both.apply(q), outer.apply(inner.apply(q))));
        if let Some(back) = both.inverse() {
            let there = back.apply(both.apply(q));
            assert!((there.x - q.x).hypot(there.y - q.y) < 1e-6, "{both:?}");
        }
        // No direction grows by more than the stretch, and one by nearly as much.
        let grown = |i: i32| {
            let (sin, cos) = (f64::from(i) * 0.01).sin_cos();
            (both.a * cos + both.c * sin).hypot(both.b * cos + both.d * sin)
        };
        let most = (0..315).map(grown).fold(0.0, f64::max);
        assert!((most - both.stretch()).abs() < 1e-3 * most, "{both:?}");
    }
    let mut outline = polygon(&[q, p(5.0, 6.0)], false);
    assert!(!outline.is_empty() && Outline::default().is_empty());
    assert_eq!(Outline::default().bounds(), None);
    outline.transform(&grow);
    assert_eq!(outline.bounds(), Some((p(2.0, 10.0), p(10.0, 30.0))));
    let all = move_.after(&turn).after(&grow);
    assert!(near(all.apply(q), move_.apply(turn.apply(grow.apply(q)))));
    assert!(near(all.inverse().unwrap().apply(all.apply(q)), q));
    assert_eq!(Transform::scale(0.0, 1.0).inverse(), None);
    assert_eq!(Transform::scale(f64::NAN, 1.0).inverse(), None);
    assert!((all.stretch() - 5.0).abs() < 1e-9);
    assert!((Transform::new([1.0, 0.0, 1.0, 1.0, 9.0, 9.0]).stretch() - 1.618).abs() < 1e-3);
}

#[test]
fn a_path_goes_on_where_the_last_part_ended() {
    let mut path = Path::new();
    assert!(path.is_empty());
    // Without a move, from the origin; after a close, from where the closed part began.
    path.line_to(p(4.0, 0.0)).unwrap();
    path.line_to(p(4.0, 4.0)).unwrap();
    path.close().unwrap();
    assert_eq!(path.last(), p(0.0, 0.0));
    path.line_to(p(0.0, 9.0)).unwrap();
    assert!(!path.is_empty());
    assert_eq!(path.last(), p(0.0, 9.0));
    path.quad_to(p(3.0, 9.0), p(3.0, 12.0)).unwrap();
    let flat = path.flatten(&Transform::IDENTITY, 100.0, &mut meter()).unwrap();
    let contours: Vec<_> = flat.contours().collect();
    assert_eq!(contours[0], (&[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 4.0)][..], true));
    assert_eq!(contours[1], (&[p(0.0, 0.0), p(0.0, 9.0), p(3.0, 12.0)][..], false));
    // A finer one stays near the curve, whose middle is there.
    let fine = path.flatten(&Transform::IDENTITY, 0.01, &mut meter()).unwrap();
    let (points, _) = fine.contours().nth(1).unwrap();
    // Its bend is the root of 2: the root of 0.75 of that over a hundredth is 10.3.
    assert_eq!(points.len(), 2 + 11);
    let lines = points.windows(2).map(|l| distance(l[0], l[1], p(2.25, 9.75)));
    assert!(lines.fold(9.0, f64::min) < 0.01);
}

#[test]
fn numbers_of_any_kind_do_no_harm() {
    let odd = [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e300, -1e300, 1e-300, 0.0, 7.5];
    for (i, &a) in odd.iter().enumerate() {
        for &b in &odd {
            let mut path = Path::new();
            path.move_to(p(a, b)).unwrap();
            path.line_to(p(b, 3.0)).unwrap();
            path.arc_to((a, b), b, i % 2 == 0, true, p(5.0, a)).unwrap();
            path.cubic_to(p(1.0, a), p(b, b), p(a, 9.0)).unwrap();
            let transform = Transform::new([a, 0.0, 1.0, b, 2.0, 0.0]);
            for transform in [Transform::IDENTITY, transform] {
                let flat = path.flatten(&transform, 0.1, &mut meter()).unwrap();
                covered(&flat, Rule::EvenOdd, (SIDE, SIDE));
                let stroke =
                    Stroke { width: 3.0, cap: Cap::Round, join: Join::Round, miter_limit: a };
                let stroked = flat.stroked(&stroke, 0.1, &mut meter()).unwrap();
                covered(&stroked, Rule::NonZero, (SIDE, SIDE));
            }
        }
    }
    let nothing = polygon(&[p(1.0, 1.0), p(5.0, 1.0)], true);
    assert_eq!(area(&nothing), 0.0);
    assert_eq!(covered(&nothing, Rule::NonZero, (0, 0)), [0.0; 0]);
}

#[test]
fn work_ends_a_drawing_at_its_limit() {
    let points = Random(77).points(200, 0.0, SIDE as f64);
    let line = polygon(&points, false);
    let draw = |meter: &mut Meter| -> Result<(), Error> {
        let stroked = line.clone().dashed(&[1.0], 0.0, None, meter)?.stroked(
            &Stroke::default(),
            0.1,
            meter,
        )?;
        fill(&stroked, Rule::NonZero, (SIDE, SIDE), meter, |_, _, _, _| Ok(()))
    };
    let mut all = meter();
    draw(&mut all).unwrap();
    assert_eq!(draw(&mut Meter::new(all.spent)), Ok(()));
    for part in [all.spent - 1, all.spent / 2, all.spent / 10, 1] {
        assert_eq!(draw(&mut Meter::new(part)), Err(Error::WorkLimit));
    }
    // A line all but level is charged for each pixel it passes; a steep one is not.
    let across = |tall: f64| {
        let line = polygon(&[p(0.0, 1.1), p(1000.0, 1.1 + tall), p(1000.0, 1.0)], true);
        let mut meter = meter();
        fill(&line, Rule::NonZero, (1000, 1000), &mut meter, |_, _, _, _| Ok(())).unwrap();
        meter.spent
    };
    // Two such lines, at 4 a pixel, 1000 pixels at 2 to look at, a buffer of 1000, 256 for any
    // outline, and little more.
    assert!((11_150..11_550).contains(&across(0.5)), "{}", across(0.5));
    // At a limit just short of the last of it, an error: no row is left out in silence.
    let mut random = Random(0x4242);
    for _ in 0..200 {
        let line = polygon(&random.points(9, -20.0, 60.0), true);
        let count = |meter: &mut Meter| {
            let mut rows = 0;
            fill(&line, Rule::NonZero, (SIDE, SIDE), meter, |_, _, _, _| {
                rows += 1;
                Ok(())
            })
            .map(|()| rows)
        };
        let mut all = meter();
        let rows = count(&mut all).unwrap();
        assert_eq!(count(&mut Meter::new(all.spent)), Ok(rows));
        assert_eq!(count(&mut Meter::new(all.spent - 1)), Err(Error::WorkLimit));
    }
    // Dashes no line has room for: the work ends them.
    let long = polygon(&[p(0.0, 0.0), p(1e9, 0.0)], false);
    let mut few = Meter::new(1 << 20);
    assert_eq!(long.dashed(&[1e-6], 0.0, None, &mut few), Err(Error::WorkLimit));
    assert_ne!(Error::WorkLimit.to_string(), Error::OutOfMemory.to_string());
}

#[test]
fn dashes_out_of_sight_cost_nothing_and_the_others_are_where_they_were() {
    let within = Some((p(-1.0, -1.0), p(31.0, 31.0)));
    let mut random = Random(0x7E57_DA5E_1234_5679);
    for i in 0..60 {
        let points = random.points(4, -4000.0, 4000.0);
        let mut points: Vec<Point> = points;
        points.insert(2, p(random.between(0.0, 30.0), random.between(0.0, 30.0)));
        let line = polygon(&points, i % 2 == 0);
        let pattern = random.points(1, 0.5, 6.0)[0];
        let pattern = [pattern.x, pattern.y, 1.5];
        let cut =
            |within, meter: &mut Meter| line.clone().dashed(&pattern, 2.0, within, meter).unwrap();
        let (mut all, mut few) = (meter(), meter());
        let (whole, part) = (cut(None, &mut all), cut(within, &mut few));
        assert!(few.spent * 10 < all.spent, "{} of {}", few.spent, all.spent);
        let shares = |outline: &Outline| {
            let stroked = outline.stroked(&Stroke::default(), 0.01, &mut meter()).unwrap();
            covered(&stroked, Rule::NonZero, (30, 30))
        };
        // (Rows crowded with dashes out of sight are filled a little less exactly.)
        let (a, b) = (shares(&whole), shares(&part));
        assert!(differences(&a, &b, 0.0).0 < 0.03, "{points:?}");
    }
}

#[test]
fn no_outline_has_more_points_than_it_may() {
    let long = polygon(&[p(0.0, 0.0), p(1e9, 0.0)], false);
    let mut all = Meter::new(1 << 40);
    assert_eq!(long.clone().dashed(&[1e-3], 0.0, None, &mut all), Err(Error::TooLarge));
    assert!(all.spent < 1 << 28);
    // Nor when it is stroked, or a curve made lines.
    let dashed = long.dashed(&[400.0], 0.0, None, &mut all).unwrap();
    let round = Stroke { width: 1e6, cap: Cap::Round, ..Stroke::default() };
    assert_eq!(dashed.stroked(&round, 0.1, &mut all), Err(Error::TooLarge));
    let mut path = Path::new();
    for _ in 0..5000 {
        path.cubic_to(p(1e9, 0.0), p(0.0, 1e9), p(1.0, 1.0)).unwrap();
    }
    assert_eq!(path.flatten(&Transform::IDENTITY, 0.01, &mut all), Err(Error::TooLarge));
}
