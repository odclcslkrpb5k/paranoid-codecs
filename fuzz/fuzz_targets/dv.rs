//! DV of any bytes. Never a panic; and picture and sound are as large as the frame says.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_dv::{info, picture, sound};

fuzz_target!(|data: &[u8]| {
    let Some((times, data)) = data.split_first() else { return };
    // (A whole frame is large: what there is, again and again, makes one.)
    let mut data = data.to_vec();
    if let (1, Ok(own)) = (times % 4, info(&data)) {
        data = data.iter().copied().cycle().take(own.size).collect();
    }
    let told = info(&data);
    if let Ok(own) = picture(&data) {
        assert_eq!(told, Ok(own.info));
        for plane in &own.planes {
            assert_eq!(plane.samples.len(), plane.width * plane.height);
        }
        assert_eq!((own.planes[0].width, own.planes[0].height), (own.info.width, own.info.height));
    }
    if let Ok(Some(own)) = sound(&data) {
        assert!(own.samples.len().is_multiple_of(usize::try_from(own.channels).unwrap()));
    }
});
