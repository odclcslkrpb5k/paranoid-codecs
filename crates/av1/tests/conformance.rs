//! Conformance with `dav1d` (tools/reference/dav1d.c), to the last bit: frames made by `aomenc` with every tool it has.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod aom;

use aom::{Asked, Drawn, film, frame};
use paranoid_av1::{Decoder, Error, Limits, Needs, Picture, Run, decode};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/dav1d.c");
        let out =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dav1d-{}", std::process::id()));
        let built = Command::new("cc")
            .args(["-O1", "-o"])
            .arg(&out)
            .args([source, "-ldav1d"])
            .status()
            .unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

fn dav1d(data: &[u8]) -> Vec<u8> {
    let mut child = Command::new(program())
        .arg("15")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "dav1d refuses it");
    output.stdout
}

/// A picture as the program writes it.
fn written(ours: &Picture, all: &mut Vec<u8>) {
    let format = ours.format;
    let layout = match (format.grey, format.halved) {
        (true, _) => 0,
        (_, (true, true)) => 1,
        (_, (true, false)) => 2,
        _ => 3,
    };
    all.extend(format!("{} {} {} {layout}\n", ours.width, ours.height, format.depth).as_bytes());
    for plane in &ours.planes {
        for v in &plane.samples {
            all.extend(&v.to_le_bytes()[..if format.depth > 8 { 2 } else { 1 }]);
        }
    }
}

fn same(all: &[u8], theirs: &[u8], asked: Asked) {
    let first = all.iter().zip(theirs).position(|(a, b)| a != b);
    assert_eq!((first, all.len()), (None, theirs.len()), "{asked:?}");
}

fn check(asked: Asked) {
    let data = frame(asked);
    let ours = decode(&data, Limits::default()).unwrap();
    assert!(ours.complete, "{asked:?}");
    let mut all = Vec::new();
    written(&ours, &mut all);
    same(&all, &dav1d(&data), asked);
}

/// So many frames, each made of others.
fn check_film(asked: Asked) {
    const COUNT: u32 = 9;
    let film = film(asked, COUNT);
    let mut decoder = Decoder::new(Limits::default());
    let (mut all, mut count) = (Vec::new(), 0);
    let mut pictures = Vec::new();
    for data in &film {
        let ours = decoder.picture(data).unwrap();
        if let Some(ours) = &ours {
            assert!(ours.complete && ours.more.is_none(), "{asked:?}");
            written(ours, &mut all);
            count += 1;
        }
        pictures.push(ours);
    }
    assert_eq!(count, COUNT, "{asked:?}");
    same(&all, &dav1d(&film.concat()), asked);
    in_any_order(&film, &pictures, &format!("{asked:?}"));
}

/// Whether the pictures of a film are the same if they are asked for in other orders.
fn in_any_order(film: &[Vec<u8>], pictures: &[Option<Picture>], name: &str) {
    let go = AtomicBool::new(false);
    let count = film.len();
    let of = |which: usize| &film[which][..];
    let mut chance = 7usize;
    let mut any = || {
        chance = (chance * 1_103_515_245 + 12_345) % (1 << 31);
        (chance >> 8) % count
    };
    let largest = pictures.iter().flatten().map(|own| u64::from(own.width) * u64::from(own.height));
    // Room for all, and for no more than a picture may need.
    for room in [Limits::default().max_pixels, largest.max().unwrap() * 9] {
        let limits = Limits { max_pixels: room, ..Limits::default() };
        let orders: [Vec<usize>; 4] = [
            (0..count).collect(),
            (0..count).rev().collect(),
            (0..3 * count).map(|_| any()).collect(),
            (0..count).flat_map(|i| [count - 1 - i, i]).collect(),
        ];
        for order in orders {
            let mut run = Run::new(limits);
            for (data, picture) in film.iter().zip(pictures) {
                let said = run.push(data).unwrap();
                assert_eq!((said.shows, said.sound), (picture.is_some(), picture.is_some()));
            }
            assert_eq!(run.len(), count);
            for which in order {
                let own = run.picture(which, of, &go).unwrap();
                assert!(own == pictures[which], "{name}: {which}, room for {room}");
            }
        }
    }
}

/// A longer film, of which each picture needs only some of those before it.
#[test]
fn a_picture_needs_no_more_than_it_is_made_of() {
    let asked = Asked { more: "--cpu-used=4 --lag-in-frames=19 --kf-max-dist=99", ..PLAIN };
    let film = film(asked, 24);
    let go = AtomicBool::new(false);
    let mut decoder = Decoder::new(Limits::default());
    let pictures: Vec<_> = film.iter().map(|own| decoder.picture(own).unwrap()).collect();
    in_any_order(&film, &pictures, "a longer film");
    let mut run = Run::new(Limits::default());
    let said: Vec<_> = film.iter().map(|own| run.push(own).unwrap()).collect();
    assert!(said[0].begins && said[1..].iter().all(|own| !own.begins));
    let last = film.len() - 1;
    let of = |which: usize| &film[which][..];
    assert_eq!(run.picture(last, of, &go).unwrap(), pictures[last]);
    let cold = run.spent();
    // (Little is left out: `aomenc` says of nearly every frame that others may use it.)
    assert!(cold < decoder.spent(), "{cold} of {}", decoder.spent());
    // Again it is there; and the one before it needs little.
    assert_eq!(run.picture(last, of, &go).unwrap(), pictures[last]);
    assert!(run.spent() * 20 < cold, "{} of {cold}", run.spent());
    assert_eq!(run.picture(last - 1, of, &go).unwrap(), pictures[last - 1]);
    assert!(run.spent() * 4 < cold, "{} of {cold}", run.spent());
}

/// A picture that is wanted no more is left, within a frame; and asked for again it is made of what there is by then.
#[test]
fn a_picture_that_is_not_wanted_is_left() {
    let film = film(PLAIN, 9);
    let last = film.len() - 1;
    let read = || {
        let mut run = Run::new(Limits::default());
        for own in &film {
            assert!(run.push(own).is_ok());
        }
        run
    };
    let stop = AtomicBool::new(true);
    let mut run = read();
    assert_eq!(run.picture(last, |which| &film[which], &stop), Err(Error::Stopped));
    stop.store(false, Ordering::Relaxed);
    let whole = run.picture(last, |which| &film[which], &stop).unwrap();
    let all = run.spent();
    // It is told so when data is asked for the third time (how often that is for a frame is not said), and so before most frames are decoded.
    let (mut run, asked) = (read(), AtomicUsize::new(0));
    let data = |which: usize| {
        stop.store(asked.fetch_add(1, Ordering::Relaxed) >= 2, Ordering::Relaxed);
        &film[which][..]
    };
    assert_eq!(run.picture(last, data, &stop), Err(Error::Stopped));
    assert!(asked.load(Ordering::Relaxed) >= 3);
    stop.store(false, Ordering::Relaxed);
    assert_eq!(run.picture(last, |which| &film[which], &stop).unwrap(), whole);
    assert!(run.spent() < all, "{} of {all}", run.spent());
}

/// Of a film entered in its middle nothing is sound until something begins anew, and what is not sound is not shown.
#[test]
fn a_film_entered_in_its_middle_shows_nothing_unsound() {
    let film = film(PLAIN, 9);
    let go = AtomicBool::new(false);
    let mut run = Run::new(Limits::default());
    // What is said of all is in the first two units; the frame after them is left out.
    let head = 2 + 2 + usize::from(film[0][3]);
    assert_eq!(run.push(&film[0][..head]), Ok(paranoid_av1::Said::default()));
    for (i, own) in film.iter().enumerate().skip(1) {
        assert!(!run.push(own).is_ok_and(|own| own.sound), "{i}");
        let found = run.picture(i, |which| &film[which], &go);
        assert!(!matches!(found, Ok(Some(_))), "{i}");
    }
}

/// What a picture still needs is what is then decoded for it; and what is let go of is needed again.
#[test]
fn what_a_picture_needs_is_said_before() {
    let film = film(PLAIN, 12);
    let go = AtomicBool::new(false);
    let mut run = Run::new(Limits::default());
    for own in &film {
        run.push(own).unwrap();
    }
    let area = u64::from(PLAIN.size.0) * u64::from(PLAIN.size.1);
    let of = |which: usize| &film[which][..];
    let whole = |run: &mut Run, which| run.picture(which, of, &go).unwrap();
    assert_eq!(run.needs(film.len()), Ok(None));
    assert_eq!((run.held(), run.needs(0).unwrap().unwrap().frames), (0, 1));
    let mut pictures = Vec::new();
    for which in [11, 3, 7, 0, 11, 8] {
        let (needs, before) = (run.needs(which).unwrap().unwrap(), run.held());
        assert_eq!(needs.pixels, area * u64::try_from(needs.frames).unwrap());
        pictures.push((which, whole(&mut run, which)));
        assert_eq!(run.held() - before, needs.pixels, "{which}");
        assert_eq!(run.needs(which).unwrap(), Some(Needs::default()));
    }
    // What was of use last stays longest.
    let last = run.needs(8).unwrap();
    for left in (0..run.held() / area).rev() {
        run.let_go(area * left + area / 2);
        assert_eq!(run.held(), area * left);
        assert_eq!(run.needs(8).unwrap() == last, left > 0, "{left}");
    }
    for (which, picture) in pictures {
        assert_eq!(whole(&mut run, which), picture);
        run.let_go(area);
    }
}

/// Each frame is told of before it is made, with how many there are to make; and where that sets `stop`, those before it stay.
#[test]
fn each_frame_is_told_of_before_it_is_made() {
    let samples = film(PLAIN, 12);
    let last = samples.len() - 1;
    let push = || {
        let mut run = Run::new(Limits::default());
        for own in &samples {
            run.push(own).unwrap();
        }
        run
    };
    let mut run = push();
    let all = run.needs(last).unwrap().unwrap().frames;
    assert!(all > 2);
    let told = std::cell::RefCell::new(Vec::new());
    let (stop, go) = (AtomicBool::new(false), AtomicBool::new(false));
    let data = |at: usize| &samples[at][..];
    let own = run.picture_told(
        last,
        data,
        &stop,
        |_| 0,
        |left| {
            told.borrow_mut().push(left);
            stop.store(told.borrow().len() == 3, Ordering::Relaxed);
        },
    );
    assert_eq!(own.unwrap_err(), Error::Stopped);
    assert_eq!(told.take(), [all, all - 1, all - 2]);
    assert_eq!(run.needs(last).unwrap().unwrap().frames, all - 2);
    let own = run.picture_told(last, data, &go, |_| 0, |left| told.borrow_mut().push(left));
    assert_eq!(own.unwrap(), push().picture(last, data, &go).unwrap());
    assert!(told.take().into_iter().eq((1..=all - 2).rev()));
}

/// The caller says which pictures are worth keeping: they stay, whenever they were of use.
#[test]
fn what_is_worth_most_is_kept() {
    let film = film(PLAIN, 12);
    let go = AtomicBool::new(false);
    let area = u64::from(PLAIN.size.0) * u64::from(PLAIN.size.1);
    let of = |which: usize| &film[which][..];
    let mut run = Run::new(Limits::default());
    for own in &film {
        run.push(own).unwrap();
    }
    for which in 0..film.len() {
        run.picture(which, of, &go).unwrap();
    }
    let is_held = |run: &Run, which| run.needs(which).unwrap() == Some(Needs::default());
    // The first pictures, which were of use longest ago.
    let early = |which: usize| 100 - u64::try_from(which).unwrap();
    run.let_go_by(4 * area, early);
    assert_eq!((run.held(), is_held(&run, 0), is_held(&run, 11)), (4 * area, true, false));
    // And while others are decoded there is only just room for what they need.
    run.set_max_pixels(10 * area);
    let last = run.picture_by(11, of, &go, early).unwrap();
    assert!(is_held(&run, 0) && run.held() <= 10 * area);
    let mut other = Run::new(Limits { max_pixels: 10 * area, ..Limits::default() });
    for own in &film {
        other.push(own).unwrap();
    }
    assert_eq!(other.picture(11, of, &go).unwrap(), last);
}

/// What comes after a sample that is lost is not sound, and not whole, until something begins anew.
#[test]
fn what_comes_after_a_loss_is_not_sound() {
    let film =
        film(Asked { more: "--kf-min-dist=5 --kf-max-dist=5 --lag-in-frames=0", ..PLAIN }, 9);
    let go = AtomicBool::new(false);
    let mut run = Run::new(Limits::default());
    let mut seen = [0; 2];
    let mut is_lost = false;
    for (i, own) in film.iter().enumerate() {
        if i == 2 {
            assert!(!run.push(&[]).is_ok_and(|own| own.shows || own.sound));
            is_lost = true;
            continue;
        }
        let said = run.push(own).unwrap();
        is_lost &= !said.begins;
        assert_eq!((said.shows, said.sound), (true, !is_lost), "{i}");
        let of = |which: usize| if which == 2 { &[][..] } else { &film[which][..] };
        let found = run.picture(i, of, &go);
        assert_eq!(found.is_ok_and(|own| own.unwrap().complete), !is_lost, "{i}");
        seen[usize::from(is_lost)] += 1;
    }
    assert!(seen[0] > 2 && seen[1] > 1, "{seen:?}");
}

/// Numbers of samples stay those of their caller, whatever becomes of one.
#[test]
fn a_sample_too_dear_to_read_counts_all_the_same() {
    let film =
        film(Asked { more: "--kf-min-dist=2 --kf-max-dist=2 --lag-in-frames=0", ..PLAIN }, 4);
    let mut poor = Run::new(Limits { max_work: 1, ..Limits::default() });
    for (i, own) in film.iter().enumerate() {
        assert_eq!(poor.push(own), Err(Error::WorkLimit));
        assert_eq!(poor.len(), i + 1);
    }
}

/// All of them, some at once.
fn checks(all: &[Asked], check: fn(Asked)) {
    std::thread::scope(|scope| {
        for part in all.chunks(all.len().div_ceil(6)) {
            scope.spawn(|| part.iter().for_each(|&asked| check(asked)));
        }
    });
}

const PLAIN: Asked =
    Asked { drawn: Drawn::Waves, size: (200, 136), layout: 0, depth: 8, coarse: 30, more: "" };

#[test]
fn every_layout_and_depth() {
    let mut all = Vec::new();
    for layout in 0..4 {
        for depth in [8, 10, 12] {
            for (drawn, size, coarse) in [
                (Drawn::Waves, (131, 77), 20),
                (Drawn::Screen, (160, 96), 40),
                (Drawn::Noise, (66, 70), 5),
                (Drawn::Waves, (70, 33), 0),
                (Drawn::Waves, (1, 1), 30),
            ] {
                all.push(Asked { drawn, size, layout, depth, coarse, ..PLAIN });
            }
        }
    }
    checks(&all, check);
}

#[test]
fn every_tool() {
    let mut all = Vec::new();
    for more in [
        "--sb-size=64",
        "--sb-size=128",
        "--tile-columns=1 --tile-rows=1 --sb-size=64",
        "--enable-qm=1 --qm-min=0 --qm-max=8",
        "--enable-qm=1 --qm-min=8 --qm-max=15",
        "--aq-mode=1",
        "--aq-mode=2",
        "--deltaq-mode=3",
        "--deltaq-mode=2 --delta-lf-mode=1",
        "--reduced-tx-type-set=1",
        "--cdf-update-mode=0",
        "--sharpness=3",
        "--sharpness=7",
        "--max-partition-size=8",
        "--min-partition-size=32",
        "--enable-cdef=0",
        "--enable-restoration=0",
        "--enable-restoration=1 --cpu-used=3",
        "--enable-filter-intra=0 --enable-intra-edge-filter=0",
        "--film-grain-test=1",
        "--film-grain-test=5",
        "--film-grain-test=10",
        "--film-grain-test=16",
        "--superres-mode=1 --superres-denominator=9 --superres-kf-denominator=9",
        "--superres-mode=1 --superres-denominator=13 --superres-kf-denominator=13 --enable-restoration=1",
        "--superres-mode=1 --superres-denominator=16 --superres-kf-denominator=16 --film-grain-test=5",
    ] {
        for (layout, depth, coarse) in [(0, 8, 35), (2, 10, 20), (1, 12, 50), (3, 10, 10)] {
            // (avifenc, which makes those of 12 bits with more colours, does not stretch.)
            let layout = if more.contains("superres") && depth == 12 { 0 } else { layout };
            all.push(Asked { layout, depth, coarse, more, ..PLAIN });
        }
    }
    // Grain of colours where the last column and row are of one of light; and as much as there is at that light (15).
    for more in ["--film-grain-test=5", "--film-grain-test=15"] {
        for layout in [0, 1, 2] {
            all.push(Asked { size: (131, 77), layout, more, ..PLAIN });
        }
    }
    // An average of 5 by 5 around the last row, where the rows are odd.
    all.push(Asked {
        drawn: Drawn::Noise,
        size: (99, 151),
        depth: 10,
        coarse: 20,
        more: "--enable-restoration=1 --cpu-used=1 --enable-cdef=0",
        ..PLAIN
    });
    checks(&all, check);
}

#[test]
fn copied_blocks_and_palettes() {
    let mut all = Vec::new();
    for layout in 0..3 {
        for (depth, coarse, more) in [
            (8, 10, "--tune-content=screen"),
            (10, 30, "--tune-content=screen --cpu-used=3"),
            (8, 0, "--tune-content=screen --cpu-used=3"),
            (8, 25, "--tune-content=screen --sb-size=64 --tile-columns=1 --cpu-used=4"),
            (12, 45, "--tune-content=screen --enable-intrabc=0"),
        ] {
            all.push(Asked { drawn: Drawn::Screen, size: (420, 260), layout, depth, coarse, more });
        }
    }
    // Colours as bright as there are, and next to each other as much of the last plane.
    for (layout, coarse, more) in [
        (0, 10, "--tune-content=screen --cpu-used=1"),
        (2, 10, "--tune-content=screen --cpu-used=1"),
        (2, 0, "--tune-content=screen --cpu-used=1 --enable-intrabc=0"),
    ] {
        all.push(Asked { drawn: Drawn::Colours, size: (160, 160), layout, coarse, more, ..PLAIN });
    }
    checks(&all, check);
}

#[test]
fn squares_in_four_that_end_at_the_edge() {
    let mut all = Vec::new();
    for (layout, size, coarse, more) in
        [(0, (210, 114), 45, "--cpu-used=1"), (3, (178, 114), 25, "--cpu-used=0")]
    {
        all.push(Asked { drawn: Drawn::Screen, size, layout, coarse, more, ..PLAIN });
    }
    all.push(Asked { size: (306, 66), coarse: 45, more: "--cpu-used=1", ..PLAIN });
    checks(&all, check);
}

/// Found by counting what films have: those of [`films`] had none of it.
#[test]
fn films_of_large_and_split_blocks_and_without_loss() {
    let mut all = Vec::new();
    for (size, coarse, more) in [
        // Transforms split twice.
        ((136, 224), 30, "--cpu-used=0 --sb-size=128 --min-partition-size=64"),
        // Blocks that go so far past the edge that whole transforms are there.
        ((224, 224), 20, "--cpu-used=2 --sb-size=128 --min-partition-size=128"),
        // Blocks of 128 by 64 with something left after prediction.
        ((352, 296), 45, "--cpu-used=2 --sb-size=128 --min-partition-size=64"),
        ((114, 98), 0, "--cpu-used=3"),
    ] {
        all.push(Asked { size, coarse, more, ..PLAIN });
    }
    checks(&all, check_film);
}

/// All of the frame turns and grows at once, and segments are as they were in the frame before.
#[test]
fn films_that_a_camera_makes() {
    let mut all = Vec::new();
    for (drawn, size, coarse, more) in [
        (Drawn::Camera, (200, 136), 40, "--cpu-used=2"),
        (Drawn::Camera, (200, 136), 25, "--cpu-used=3 --resize-mode=2 --lag-in-frames=0"),
        (Drawn::Camera, (200, 136), 25, "--cpu-used=1 --resize-mode=1 --resize-denominator=11"),
        // Masks in blocks too large for wedges.
        (Drawn::Camera, (224, 224), 20, "--cpu-used=1 --min-partition-size=64"),
        (Drawn::Screen, (200, 136), 45, "--cpu-used=2 --aq-mode=1"),
        (Drawn::Noise, (200, 136), 45, "--cpu-used=3 --aq-mode=1"),
    ] {
        all.push(Asked { drawn, size, coarse, more, ..PLAIN });
    }
    all.push(Asked {
        drawn: Drawn::Camera,
        layout: 2,
        depth: 10,
        coarse: 40,
        more: "--cpu-used=2",
        ..PLAIN
    });
    checks(&all, check_film);
}

#[test]
fn films() {
    let mut all = Vec::new();
    for (layout, depth) in [(0, 8), (2, 8), (3, 8), (0, 10), (0, 12)] {
        for (drawn, coarse) in [(Drawn::Waves, 12), (Drawn::Waves, 45), (Drawn::Screen, 30)] {
            all.push(Asked { drawn, layout, depth, coarse, more: "--cpu-used=4", ..PLAIN });
        }
    }
    for more in [
        "--cpu-used=1",
        "--cpu-used=3 --lag-in-frames=0",
        "--cpu-used=3 --sb-size=64 --tile-columns=1 --tile-rows=1",
        "--cpu-used=3 --max-partition-size=8",
        "--cpu-used=3 --reduced-reference-set=1",
        "--cpu-used=3 --enable-obmc=0",
        "--cpu-used=3 --enable-warped-motion=0",
        "--cpu-used=3 --enable-global-motion=0",
        "--cpu-used=3 --enable-cdef=0 --enable-restoration=0 --loopfilter-control=0",
        "--cpu-used=3 --error-resilient=1",
        "--cpu-used=3 --sframe-dist=3",
        "--cpu-used=3 --frame-parallel=1",
        "--cpu-used=3 --cdf-update-mode=2",
        "--cpu-used=3 --aq-mode=1 --deltaq-mode=1 --delta-lf-mode=1",
        "--cpu-used=3 --film-grain-test=3",
        "--cpu-used=3 --resize-mode=1 --resize-denominator=11 --resize-kf-denominator=16",
        "--cpu-used=3 --resize-mode=2 --lag-in-frames=0",
        "--cpu-used=3 --superres-mode=2",
    ] {
        all.push(Asked { coarse: 25, more, ..PLAIN });
    }
    // Blocks that lap over more than they may, some of which are of this frame.
    let more = "--rt --cpu-used=5 --aq-mode=3 --lag-in-frames=0";
    all.push(Asked { size: (320, 256), coarse: 45, more, ..PLAIN });
    // Small blocks that move as the frame does; and as large ones as there are of a frame twice as large.
    let more = "--cpu-used=1 --max-partition-size=8";
    all.push(Asked { drawn: Drawn::Screen, size: (136, 104), coarse: 15, more, ..PLAIN });
    let more = "--cpu-used=4 --resize-mode=1 --resize-denominator=16 --resize-kf-denominator=8 --sb-size=128 --min-partition-size=128";
    all.push(Asked { drawn: Drawn::Camera, size: (520, 400), coarse: 40, more, ..PLAIN });
    checks(&all, check_film);
}
