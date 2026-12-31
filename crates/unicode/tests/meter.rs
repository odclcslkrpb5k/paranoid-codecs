//! What a character is said to cost against the clock (docs/plan.md §3): every kind of text that could be slow, timed in a release
//! build (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    reason = "a test timing the rules: built texts, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;

use clock::Clock;
use paranoid_unicode::{LEVELS_WORK, Levels, ORDER_WORK};
use std::time::Duration;

/// How many characters each text has: a few milliseconds of them.
const LONG: usize = 100_000;

/// Something in directions in directions, this deep, over and over.
fn nested(opens: &str, deep: usize, within: &str, close: char) -> String {
    let one = format!(
        "{}{within}{}",
        opens.repeat(deep),
        close.to_string().repeat(deep * opens.chars().count())
    );
    one.chars().cycle().take(LONG).collect()
}

fn texts() -> Vec<(&'static str, String)> {
    let long = |part: &str| part.chars().cycle().take(LONG).collect::<String>();
    vec![
        ("words", long("words and so on. ")),
        ("words the other way", long("אב גד, ")),
        ("numbers", long("1,$+")),
        ("brackets", long("()")),
        ("brackets with a letter", long("(א)a")),
        ("brackets in brackets", nested("(", 60, &",".repeat(300), ')')),
        ("brackets that do not close", "(".repeat(63) + &"]".repeat(LONG)),
        ("isolates that do not end", long("\u{2068},")),
        ("short isolates", long("\u{2067}a\u{2069}")),
        ("deep isolates", nested("\u{2067}\u{2066}", 60, "a", '\u{2069}')),
        ("deep, then of three levels", "\u{202B}\u{202A}".repeat(61) + &long("a1א")),
        ("removed", long("a\u{AD}\u{AD}\u{AD}")),
    ]
}

#[test]
fn every_text_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    for (name, text) in texts() {
        let text: Vec<char> = text.chars().collect();
        let count = text.len() as u64;
        let levels = Levels::new(&text, None).unwrap();
        timed(&format!("{name}, levels"), &|| {
            let _own = std::hint::black_box(Levels::new(&text, None));
            count * LEVELS_WORK
        });
        timed(&format!("{name}, order"), &|| {
            let _own = std::hint::black_box(levels.order());
            count * ORDER_WORK
        });
    }
}

/// Fails if each unit of work takes too long.
fn timed(name: &str, one: &dyn Fn() -> u64) {
    /// So many units take some 10 ms: the time a thread has had is not told more finely.
    const ENOUGH: u64 = 1 << 22;
    let (mut best, mut units) = (f64::MAX, 0);
    // What is too dear is timed again after a while: the machine may have been busy with something else.
    for round in 0..6 {
        if round > 0 {
            if best / units as f64 <= 4.0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        for _ in 0..3 {
            units = one();
            let times = (ENOUGH / units).max(1);
            let start = Clock::now();
            for _ in 0..times {
                units = one();
            }
            best = best.min(start.elapsed().as_nanos() as f64 / times as f64);
        }
    }
    let ns = best / units as f64;
    eprintln!("{name:80} {units:>12} units {ns:>8.3} ns/unit");
    assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
}
