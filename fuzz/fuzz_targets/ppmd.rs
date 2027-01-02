//! `PPMd`: no more than is wanted, and no more work than is allowed.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_ppmd::{Limits, RarModel, RarRange, Settings, unpack};

/// The most bytes that are unpacked, the most memory, and the most work for that: 64 million units.
const LIMITS: Limits = Limits { max_output: 1 << 18, max_memory: 1 << 24, max_work: 1 << 26 };

fuzz_target!(|data: &[u8]| {
    let Some((settings, packed)) = data.split_first_chunk() else { return };
    let mut settings = Settings::from_7z(*settings);
    // (A model with little memory is full sooner, and there is more to be seen in a second.)
    settings.memory %= 1 << 17;
    // The model for RAR, of which the work is asked for while it goes on.
    if let Ok(mut model) = RarModel::new(settings, LIMITS.max_work) {
        let (mut range, mut spent) = (RarRange::new(packed), 0);
        for _ in 0..3_000 {
            if model.byte(&mut range).is_err() || spent > LIMITS.max_work {
                break;
            }
            spent += model.take_work();
        }
    }
    for size in [3_000, 77] {
        let out = unpack(packed, settings, size, LIMITS);
        // (The last byte may cost more than was left.)
        assert!(out.spent <= LIMITS.max_work + 1_000_000);
        let wanted = usize::try_from(size).unwrap();
        assert!(out.data.len() <= wanted && (out.problem.is_some() || out.data.len() == wanted));
    }
});
