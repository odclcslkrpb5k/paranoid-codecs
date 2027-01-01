//! Deflate of arbitrary data, in pieces: what is made is read again, and is hardly larger. The first byte picks the effort and the pieces.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_deflate::{Effort, Zlib};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, input)) = data.split_first() else { return };
    let effort = [Effort::Fast, Effort::Normal, Effort::Small][usize::from(pick % 3)];
    // (Twice, with as many bytes between as the first says: so that far repeats are there too.)
    let own = [input, &vec![pick; usize::from(pick) * 200], input].concat();
    let (mut writer, mut made) = (Zlib::new(effort).unwrap(), Vec::new());
    for piece in own.chunks(usize::from(pick) * 77 + 1) {
        writer.push(piece, &mut made).unwrap();
    }
    writer.finish(&mut made).unwrap();
    assert!(made.len() <= own.len() + 16 + own.len() / 3000);
    let back = paranoid_inflate::zlib(&made, own.len() + 1);
    assert!(back.problem.is_none() && back.data == own);
});
