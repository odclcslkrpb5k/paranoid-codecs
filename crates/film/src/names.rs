//! What codecs are called: the names of Matroska, and of the systems that films came from, as MP4 has them.

use crate::line::DEEP;

/// What is known of a codec by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) codec: [u8; 4],
    /// The name under which MP4 has what sets the codec up, if it is the same there, or its decoder here takes either.
    pub(crate) setup: [u8; 4],
    /// How many pictures may be stored before one that is shown before them.
    pub(crate) depth: usize,
}

/// The name of what sets a codec up, where MP4 has none.
pub(crate) const PRIVATE: [u8; 4] = *b"priv";

/// Pictures whose order is that in which they are shown.
const NONE: usize = 0;
/// MPEG-1, 2 and 4 make a picture of one that is shown after it, and never of more.
const ONE: usize = 1;

/// What Matroska calls a codec; and [`Named::codec`], [`Named::setup`] and [`Named::depth`].
type Name = (&'static [u8], [u8; 4], [u8; 4], usize);

/// The names of Matroska (<https://www.matroska.org/technical/codec_specs.html>), and what they are here. A name that ends in `/` stands for
/// all that begin with it. The first that fits is right.
const NAMES: [Name; 50] = [
    (b"V_MPEG4/ISO/AVC", *b"avc1", *b"avcC", DEEP),
    (b"V_MPEGH/ISO/HEVC", *b"hvc1", *b"hvcC", DEEP),
    (b"V_AV1", *b"av01", *b"av1C", NONE),
    (b"V_VP9", *b"vp09", PRIVATE, NONE),
    (b"V_VP8", *b"vp08", PRIVATE, NONE),
    (b"V_MPEG1", *b"mpg1", PRIVATE, ONE),
    (b"V_MPEG2", *b"mpg2", PRIVATE, ONE),
    (b"V_MPEG4/ISO/", *b"mp4v", *b"esds", ONE),
    (b"V_MPEG4/MS/V3", *b"MP43", PRIVATE, NONE),
    (b"V_THEORA", *b"theo", PRIVATE, NONE),
    (b"V_DIRAC", *b"drac", PRIVATE, DEEP),
    (b"V_MJPEG", *b"jpeg", PRIVATE, NONE),
    (b"V_FFV1", *b"FFV1", PRIVATE, NONE),
    (b"V_REAL/RV10", *b"RV10", PRIVATE, ONE),
    (b"V_REAL/RV20", *b"RV20", PRIVATE, ONE),
    (b"V_REAL/RV30", *b"RV30", PRIVATE, ONE),
    (b"V_REAL/RV40", *b"RV40", PRIVATE, ONE),
    (b"V_MPEGI/ISO/VVC", *b"vvc1", *b"vvcC", DEEP),
    (b"A_AAC", *b"mp4a", *b"esds", NONE),
    (b"A_AAC/", *b"mp4a", *b"esds", NONE),
    (b"A_AC3", *b"ac-3", PRIVATE, NONE),
    (b"A_AC3/", *b"ac-3", PRIVATE, NONE),
    (b"A_EAC3", *b"ec-3", PRIVATE, NONE),
    (b"A_MPEG/", *b"mpga", PRIVATE, NONE),
    (b"A_OPUS", *b"Opus", *b"dOps", NONE),
    (b"A_VORBIS", *b"vorb", PRIVATE, NONE),
    (b"A_FLAC", *b"fLaC", *b"dfLa", NONE),
    (b"A_ALAC", *b"alac", *b"alac", NONE),
    (b"A_DTS", *b"dtsc", PRIVATE, NONE),
    (b"A_DTS/EXPRESS", *b"dtse", PRIVATE, NONE),
    (b"A_DTS/LOSSLESS", *b"dtsl", PRIVATE, NONE),
    (b"A_TRUEHD", *b"mlpa", PRIVATE, NONE),
    (b"A_MLP", *b"mlp ", PRIVATE, NONE),
    (b"A_WAVPACK4", *b"wvpk", PRIVATE, NONE),
    (b"A_TTA1", *b"TTA1", PRIVATE, NONE),
    (b"A_REAL/14_4", *b"14_4", PRIVATE, NONE),
    (b"A_REAL/28_8", *b"28_8", PRIVATE, NONE),
    (b"A_REAL/COOK", *b"cook", PRIVATE, NONE),
    (b"A_REAL/SIPR", *b"sipr", PRIVATE, NONE),
    (b"A_REAL/ATRC", *b"atrc", PRIVATE, NONE),
    (b"A_REAL/RALF", *b"ralf", PRIVATE, NONE),
    (b"S_TEXT/UTF8", *b"utf8", PRIVATE, NONE),
    (b"S_TEXT/ASS", *b"ass ", PRIVATE, NONE),
    (b"S_TEXT/SSA", *b"ssa ", PRIVATE, NONE),
    (b"S_TEXT/WEBVTT", *b"wvtt", PRIVATE, NONE),
    // (As WebM had it first: with two lines before the text, the cue's name and its settings.)
    (b"D_WEBVTT/SUBTITLES", *b"webv", PRIVATE, NONE),
    (b"D_WEBVTT/CAPTIONS", *b"webv", PRIVATE, NONE),
    (b"S_VOBSUB", *b"mp4s", PRIVATE, NONE),
    (b"S_HDMV/PGS", *b"pgs ", PRIVATE, NONE),
    (b"S_DVBSUB", *b"dvbs", PRIVATE, NONE),
];

/// The codec that Matroska calls this.
pub(crate) fn of_matroska(own: &[u8]) -> Named {
    let fits = |name: &[u8]| own == name || name.ends_with(b"/") && own.starts_with(name);
    let found = NAMES.iter().find(|name| fits(name.0));
    found.map_or(Named { codec: *b"????", setup: PRIVATE, depth: DEEP }, |own| Named {
        codec: own.1,
        setup: own.2,
        depth: own.3,
    })
}

/// The numbers of sound in WAV files that have a name in MP4, or here.
const NUMBERS: [(u16, [u8; 4]); 13] = [
    (0x0001, *b"ipcm"),
    (0x0003, *b"fpcm"),
    (0x0006, *b"alaw"),
    (0x0007, *b"ulaw"),
    (0x0050, *b"mpga"),
    (0x0055, *b"mpga"),
    (0x00FF, *b"mp4a"),
    (0x0270, *b"atr3"),
    (0x2000, *b"ac-3"),
    (0x2001, *b"dtsc"),
    (0x566F, *b"vorb"),
    // (The first two bytes of the long name of `ATRAC3plus`, which has no number.)
    (0xAABF, *b"at3p"),
    (0xF1AC, *b"fLaC"),
];

/// The codec that WAV files give this number. One without a name is `ms` and its number, as in `QuickTime`.
pub(crate) fn of_wave(number: u16) -> [u8; 4] {
    let found = NUMBERS.iter().find(|own| own.0 == number).map(|own| own.1);
    let [high, low] = number.to_be_bytes();
    found.unwrap_or([b'm', b's', high, low])
}

/// Two letters of a language (ISO 639-1, as Windows and DVDs have them), and the three of ISO 639-2 that mean the same, of which Matroska has the older
/// where there are two: those languages that films have mostly. (`iw` and `in` are what Hebrew and Indonesian were before 1989, and still are on DVDs.)
const LANGUAGES: [(&[u8; 2], &[u8; 3]); 64] = [
    (b"en", b"eng"),
    (b"de", b"ger"),
    (b"fr", b"fre"),
    (b"es", b"spa"),
    (b"it", b"ita"),
    (b"pt", b"por"),
    (b"nl", b"dut"),
    (b"sv", b"swe"),
    (b"da", b"dan"),
    (b"no", b"nor"),
    (b"nb", b"nob"),
    (b"nn", b"nno"),
    (b"fi", b"fin"),
    (b"is", b"ice"),
    (b"pl", b"pol"),
    (b"cs", b"cze"),
    (b"sk", b"slo"),
    (b"sl", b"slv"),
    (b"hr", b"hrv"),
    (b"sr", b"srp"),
    (b"bs", b"bos"),
    (b"mk", b"mac"),
    (b"bg", b"bul"),
    (b"ro", b"rum"),
    (b"hu", b"hun"),
    (b"ru", b"rus"),
    (b"uk", b"ukr"),
    (b"be", b"bel"),
    (b"et", b"est"),
    (b"lv", b"lav"),
    (b"lt", b"lit"),
    (b"tr", b"tur"),
    (b"el", b"gre"),
    (b"sq", b"alb"),
    (b"he", b"heb"),
    (b"iw", b"heb"),
    (b"ar", b"ara"),
    (b"fa", b"per"),
    (b"ur", b"urd"),
    (b"hi", b"hin"),
    (b"bn", b"ben"),
    (b"ta", b"tam"),
    (b"te", b"tel"),
    (b"ja", b"jpn"),
    (b"ko", b"kor"),
    (b"zh", b"chi"),
    (b"vi", b"vie"),
    (b"th", b"tha"),
    (b"id", b"ind"),
    (b"in", b"ind"),
    (b"ms", b"may"),
    (b"tl", b"tgl"),
    (b"ca", b"cat"),
    (b"eu", b"baq"),
    (b"gl", b"glg"),
    (b"cy", b"wel"),
    (b"ga", b"gle"),
    (b"la", b"lat"),
    (b"af", b"afr"),
    (b"ka", b"geo"),
    (b"hy", b"arm"),
    (b"az", b"aze"),
    (b"kk", b"kaz"),
    (b"mn", b"mon"),
];

/// A language by the first two letters of a name such as `en` or `en-us`.
pub(crate) fn language(own: &[u8]) -> Option<[u8; 3]> {
    let (two, rest) = own.split_first_chunk::<2>()?;
    if rest.first().is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    LANGUAGES.iter().find(|own| own.0.eq_ignore_ascii_case(two)).map(|own| *own.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_the_first_that_fits() {
        for (own, wanted) in [
            (&b"V_MPEG4/ISO/AVC"[..], b"avc1"),
            (b"V_MPEG4/ISO/ASP", b"mp4v"),
            (b"V_MPEG4/MS/V3", b"MP43"),
            (b"A_AAC/MPEG4/LC/SBR", b"mp4a"),
            (b"A_MPEG/L3", b"mpga"),
            (b"A_DTS", b"dtsc"),
            (b"A_DTS/LOSSLESS", b"dtsl"),
            (b"V_VP80", b"????"),
            (b"", b"????"),
        ] {
            assert_eq!(&of_matroska(own).codec, wanted);
        }
        assert_eq!((of_wave(0x55), of_wave(0x161)), (*b"mpga", *b"ms\x01\x61"));
    }
}
