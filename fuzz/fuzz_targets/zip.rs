//! Zip files: whatever is opened by the strict rules is what the format says it is, and every byte is accounted for; and
//! whatever they open is an ordinary archive too, with the same in it.
//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/71f534315472dbcc5e19e3456eb90a554fe0728c/fuzz/fuzz_targets/zip.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md).
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_zip::{Archive, Meter, Oddity, Ordinary, Rules, compare_names};

/// What may be done for one file: 16 million units.
const WORK: u64 = 1 << 24;
/// The most bytes of an entry that is unpacked.
const LIMIT: usize = 1 << 20;

fuzz_target!(|data: &[u8]| {
    let ordinary = Ordinary::open(data, &mut Meter::new(WORK));
    let by = |rules| Archive::open(data, rules, &mut Meter::new(WORK));
    for (rules, archive) in [Rules::Opc, Rules::Epub].map(|rules| (rules, by(rules))) {
        let Ok(archive) = archive else { continue };
        let mut meter = Meter::new(WORK);
        let mut last: Option<&[u8]> = None;
        for entry in archive.entries() {
            let name = entry.name();
            let same = |last| rules == Rules::Opc && compare_names(last, name).is_eq();
            assert!(!last.is_some_and(same), "two of one name");
            assert!(rules == Rules::Opc || str::from_utf8(name).is_ok(), "a name that is no text");
            assert!(
                archive.find(name).is_some_and(|found| found.name() == name),
                "not found again"
            );
            last = Some(name);
            if let Ok(unpacked) = Archive::read(entry, LIMIT, &mut meter) {
                assert_eq!(unpacked.len(), entry.size());
                assert!(!entry.is_folder() || unpacked.is_empty(), "something in a folder");
            }
        }
        // A byte before it or behind it, and it is refused.
        let longer = [data, b"\0"].concat();
        let longer = Archive::open(&longer, rules, &mut Meter::new(WORK));
        assert!(longer.is_err(), "a byte behind the end");

        // The other way finds the same, and nothing odd in the layout. (It may have had no work left.)
        let Ok(ordinary) = &ordinary else { continue };
        assert!(ordinary.oddities().is_none(), "{:?}", ordinary.oddities());
        assert_eq!(ordinary.items().len(), archive.entries().len());
        for item in ordinary.items() {
            let entry = archive.find(item.raw_name()).expect("the same names");
            assert_eq!(u64::try_from(entry.size()), Ok(item.size()));
            let odd = [
                Oddity::HeadersDisagree,
                Oddity::NoData,
                Oddity::Overlaps,
                Oddity::Extra,
                Oddity::LeadsOutside,
            ];
            assert!(!odd.iter().any(|&one| item.oddities().has(one)), "{:?}", item.oddities());
            let mut meter = [Meter::new(WORK); 2];
            let [a, b] = &mut meter;
            assert_eq!(Archive::read(entry, LIMIT, a), Ordinary::read(item, LIMIT, b));
        }
    }

    let Ok(ordinary) = ordinary else { return };
    let mut meter = Meter::new(WORK);
    for item in ordinary.items() {
        if let Ok(unpacked) = Ordinary::read(item, LIMIT, &mut meter) {
            assert_eq!(u64::try_from(unpacked.len()), Ok(item.size()));
            assert!(!item.oddities().has(Oddity::Overlaps));
        }
        if let Ok(Some(path)) = item.path() {
            assert!(!path.contains(['\\', '\0']), "{path:?}");
            let fits = |part: &str| !matches!(part, "" | "." | "..");
            assert!(path.split('/').all(fits), "{path:?}");
            let begin: Vec<char> = path.chars().take(2).collect();
            assert!(!matches!(begin[..], [drive, ':'] if drive.is_ascii_alphabetic()), "{path:?}");
        }
    }
});
