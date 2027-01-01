//! Pictures of 16 bits a sample.

use paranoid_pixels::{Channels, Deep, Error, Raster, Size};

#[test]
fn white_stays_white() {
    let size = Size::new(3, 1).unwrap();
    let raster = Raster::new(size, Channels::GREY, vec![0, 128, 255]).unwrap();
    let deep = Deep::of(&raster).unwrap();
    assert_eq!((deep.size(), deep.channels()), (size, Channels::GREY));
    assert_eq!(deep.samples(), [0, 0x8080, 0xFFFF]);
    assert_eq!(deep.into_samples().len(), 3);
}

#[test]
fn there_are_as_many_samples_as_there_are_to_be() {
    let size = Size::new(2, 2).unwrap();
    for count in [0, 11, 13] {
        let found = Deep::new(size, Channels::RGB, vec![0; count]);
        let wanted = Error::WrongLength { expected: 12, found: u64::try_from(count).unwrap() };
        assert_eq!(found.unwrap_err(), wanted);
    }
    assert!(Deep::new(size, Channels::RGB, vec![0; 12]).is_ok());
}
