//! Streams made by lot, whose sound was compared with that of 3GPP's own programs, bit for bit; and what is not as it should be.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made streams, where a failure is a test failure"
)]

mod homes;

use paranoid_amr::{Decoder, Error, MOST};

/// Bytes after the first of each kind of frame that is known: speech, and then noise.
const NARROW: [usize; 9] = [12, 13, 15, 17, 19, 20, 26, 31, 5];
/// The same in wide AMR.
const WIDE: [usize; 10] = [17, 23, 32, 36, 40, 46, 50, 58, 60, 5];
/// Frames of a stream.
const FRAMES: usize = 240;

/// Numbers by lot.
struct Lot(u64);

impl Lot {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 24
    }

    fn below(&mut self, most: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(most).unwrap()).unwrap()
    }

    /// Whether it falls into so many of 100.
    fn of_100(&mut self, own: usize) -> bool {
        self.below(100) < own
    }
}

/// A stream by its number, frame by frame: of one mode, of one with damage, of all modes, of one with noise, of one with long silence, of all there
/// is, and of one with frames that say that all is as at the beginning.
fn stream(is_wide: bool, number: usize) -> Vec<Vec<u8>> {
    let sizes = if is_wide { &WIDE[..] } else { &NARROW };
    let homes = if is_wide { &homes::WIDE[..] } else { &homes::NARROW };
    let noise = sizes.len() - 1;
    let mode = number % noise;
    let mut lot = Lot(0x9E37_79B9_7F4A_7C15 ^ u64::try_from(number).unwrap() << 32);
    let (mut left, mut speaks) = (0, false);
    let mut all = Vec::new();
    for at in 0..FRAMES {
        let mut kind = mode;
        let mut is_good = true;
        match number % 7 {
            0 => {}
            1 => is_good = lot.of_100(90),
            2 => kind = lot.below(noise),
            3 => {
                kind = [mode, mode, mode, noise, 15][lot.below(5)];
                is_good = lot.of_100(95);
            }
            4 => {
                if left == 0 {
                    speaks = !speaks;
                    left = [3, 12, 60][lot.below(3)];
                }
                left -= 1;
                if !speaks {
                    kind = if lot.of_100(20) { noise } else { 15 };
                }
            }
            5 => {
                kind = lot.below(noise + 3);
                kind = if kind <= noise {
                    kind
                } else {
                    [14, 15][usize::from(!is_wide || kind & 1 == 1)]
                };
                is_good = lot.of_100(70);
            }
            _ => {
                kind = lot.below(noise);
                if at % 5 < 2 || lot.of_100(20) {
                    all.push(homes[kind].to_vec());
                    continue;
                }
            }
        }
        let mut own = vec![u8::try_from(kind << 3).unwrap() | u8::from(is_good) << 2];
        // (Some have mostly the same bits: they are the loudest and the softest.)
        let same = if lot.of_100(30) { Some([0, 255, 85][lot.below(3)]) } else { None };
        for _ in 0..sizes.get(kind).copied().unwrap_or(0) {
            let byte = lot.next().to_le_bytes()[0];
            own.push(if lot.of_100(60) { same.unwrap_or(byte) } else { byte });
        }
        all.push(own);
    }
    all
}

fn new(is_wide: bool) -> Decoder {
    Decoder::new(if is_wide { *b"sawb" } else { *b"samr" }).unwrap()
}

/// A number for a sound (FNV-1a).
fn sum(own: &[i16]) -> u64 {
    own.iter().flat_map(|own| own.to_le_bytes()).fold(0xCBF2_9CE4_8422_2325, |sum, own| {
        (sum ^ u64::from(own)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// What the sounds of the streams are, by [`sum`]. 3GPP's programs make the same (see `written`).
const SUMS: [[u64; 28]; 2] = [
    [
        0x1D98_05C9_E311_35D7,
        0xEA35_E3D9_5FCC_6497,
        0x06DE_34A9_5DBD_98C2,
        0x079F_4A83_D204_E3CF,
        0x413F_ED7B_ECB2_2790,
        0x605F_BF11_2650_4180,
        0xEA10_BE99_82AF_A332,
        0x07BA_A826_7A5E_DAF3,
        0xC4F6_A6D9_5B94_8791,
        0x225A_49FD_4AFC_F180,
        0x4258_2171_8C9B_CD53,
        0xCAFA_116F_6A4A_F897,
        0x356A_D951_A264_BD8E,
        0xE0B5_377D_0C3A_2BFC,
        0x31EF_5CCC_2008_F716,
        0x62C7_6805_A5DC_36FF,
        0x264F_D772_C78D_30B4,
        0x1353_BABB_11FB_3766,
        0x85AF_DC8B_84A6_BE3B,
        0x1564_E3F1_32EE_FDDE,
        0x5496_98A9_5595_F918,
        0xD68E_3E0D_02AB_83E8,
        0x4E35_95DC_7C62_B83E,
        0xCFAF_C30F_DE7E_64CE,
        0xE1A6_95F5_068F_4351,
        0x6B17_C12F_8359_91F0,
        0xCC88_AF6B_E6C7_2E28,
        0xD196_602F_F7B3_73C0,
    ],
    [
        0x043D_BB2D_8790_571B,
        0xF4EE_A3F8_633B_3593,
        0xB01B_C5A7_C2DE_36ED,
        0x4132_BCD7_5CC6_FCA3,
        0xDCF0_BDA0_A692_A617,
        0x6DF0_F3FE_3AE4_652C,
        0x88FA_C588_6005_14AF,
        0xA380_29BE_4C19_1A71,
        0x0B0F_8F52_B7D9_22FF,
        0x6C2E_6DAC_13C9_1CAE,
        0x80AE_CA24_3D70_FA95,
        0x515F_EAEB_F16C_9EFB,
        0xECE3_8E48_C38D_FA62,
        0x5B3C_3E17_3577_297C,
        0x23CA_C7D3_5E7C_5E9F,
        0xB13D_46CB_E104_108C,
        0x2935_C126_9959_39DB,
        0x50C5_2BF3_A200_AA49,
        0x9D5B_2892_82CA_85B5,
        0xA1A7_9203_ADDF_EDA1,
        0x9B1C_498A_5142_680D,
        0xB510_21F9_736D_2231,
        0x850F_3814_113A_0FDD,
        0x08EC_9542_B846_3471,
        0x22DF_4A21_D773_6E79,
        0xB502_9EBF_BBCD_6148,
        0xE797_F1FC_6C48_6157,
        0x42AD_2350_625A_21FD,
    ],
];

#[test]
fn streams_by_lot() {
    for (is_wide, sums) in [false, true].into_iter().zip(SUMS) {
        for (number, theirs) in sums.into_iter().enumerate() {
            let data = stream(is_wide, number).concat();
            let mut decoder = new(is_wide);
            let own = decoder.frame(&data).unwrap();
            assert_eq!(own.samples.len(), FRAMES * if is_wide { 320 } else { 160 });
            assert_eq!(sum(own.samples), theirs, "wide {is_wide}, {number}");
        }
    }
}

/// Writes the streams as files, and their sound, for 3GPP's programs: `decoder -mime FILE OUT` of TS 26.173, and `decoder FILE OUT` of TS 26.073 made
/// with `-DMMS_IO`.
#[test]
#[ignore = "for a comparison by hand"]
fn written() {
    for is_wide in [false, true] {
        for number in 0..28 {
            let mark = if is_wide { &b"#!AMR-WB\n"[..] } else { b"#!AMR\n" };
            let data = stream(is_wide, number).concat();
            let at = format!("{}/amr-{is_wide}-{number:02}", env!("CARGO_TARGET_TMPDIR"));
            std::fs::write(format!("{at}.amr"), [mark, &data].concat()).unwrap();
            let mut decoder = new(is_wide);
            let own = decoder.frame(&data).unwrap().samples;
            let bytes: Vec<u8> = own.iter().flat_map(|own| own.to_le_bytes()).collect();
            std::fs::write(format!("{at}.amr.our"), bytes).unwrap();
            std::fs::write(format!("{at}.sum"), format!("0x{:016X}", sum(own))).unwrap();
        }
    }
}

#[test]
fn one_by_one_as_together() {
    for is_wide in [false, true] {
        let frames = stream(is_wide, 5);
        let mut decoder = new(is_wide);
        let whole = decoder.frame(&frames.concat()).unwrap().samples.to_vec();
        decoder.reset();
        let mut parts = Vec::new();
        for own in &frames {
            assert_eq!(decoder.long(own[0]), Some(own.len()));
            let is_good = own[0] & 4 != 0 || own[0] >> 3 == 15;
            let is_lost = is_wide && own[0] >> 3 == 14;
            let own = decoder.frame(own).unwrap();
            assert_eq!(own.is_damaged, !is_good || is_lost);
            assert_eq!(own.samples.len(), new(is_wide).samples());
            parts.extend_from_slice(own.samples);
        }
        assert_eq!(parts, whole);
    }
}

#[test]
fn as_at_the_beginning() {
    for (is_wide, homes) in [(false, &homes::NARROW[..]), (true, &homes::WIDE)] {
        for home in homes {
            let mut decoder = new(is_wide);
            assert!(decoder.frame(home).unwrap().samples.iter().all(|own| *own == 8));
            let speech = stream(is_wide, 2).concat();
            decoder.reset();
            let after = decoder.frame(&speech).unwrap().samples.to_vec();
            let sound = decoder.frame(home).unwrap().samples.to_vec();
            assert!(sound.iter().any(|own| *own != 8), "it is heard once more");
            assert_eq!(decoder.frame(&speech).unwrap().samples, after);
        }
    }
}

#[test]
fn what_is_not_whole() {
    assert_eq!(Decoder::new(*b"mp4a").unwrap_err(), Error::Unknown);
    for is_wide in [false, true] {
        let frames = stream(is_wide, 0);
        let mut decoder = new(is_wide);
        let long = decoder.samples();
        assert_eq!(decoder.rate(), if is_wide { 16000 } else { 8000 });
        assert_eq!(decoder.frame(&[]).unwrap().samples, []);
        // (A frame that is cut is made from what came before, as one that is lost. So is one of a kind that nobody knows; and nothing after it is read.)
        let mut cut = frames[..3].concat();
        cut.pop();
        let own = decoder.frame(&cut).unwrap();
        assert_eq!((own.samples.len(), own.is_damaged), (long * 3, true));
        let own = own.samples.to_vec();
        decoder.reset();
        let unknown = [&frames[..2].concat()[..], &[13 << 3 | 4], &frames[3]].concat();
        assert_eq!(decoder.long(13 << 3), None);
        assert_eq!(decoder.frame(&unknown).unwrap().samples, own);
        let nothing = [15 << 3 | 4; MOST + 1];
        assert_eq!(decoder.frame(&nothing[1..]).unwrap().samples.len(), MOST * long);
        assert_eq!(decoder.frame(&nothing).unwrap_err(), Error::TooLong);
    }
}

#[test]
fn noise_of_other_telephones_is_skipped() {
    // (Of GSM's enhanced full rate, of TDMA's, and of the PDC's: nothing for this decoder.)
    let mut decoder = new(false);
    for (kind, long) in [(9u8, 7), (10, 6), (11, 6)] {
        assert_eq!(decoder.long(kind << 3), Some(long));
        let own = [&[kind << 3 | 4][..], &vec![0; long - 1], homes::NARROW[7]].concat();
        let own = decoder.frame(&own).unwrap();
        assert_eq!((own.samples.len(), own.is_damaged), (320, false));
        decoder.reset();
    }
}
