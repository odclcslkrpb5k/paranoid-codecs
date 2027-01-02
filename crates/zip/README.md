# paranoid-zip

Opens zip archives that may have been made to do harm. There are two ways in, which share no choice:

- **`Archive::open`** for formats that are kept in a zip file (EPUB, XPS and the like). Every byte is accounted for, and a
  file that says one thing in two ways is refused: no two readers can see different things in what it takes.
- **`Ordinary::open`** for the archives that people send each other. Comments, a program before the archive, links, unknown
  fields and packings, names in old encodings: all of it is normal there. What is odd is **told** (`Oddity`), of the archive
  and of each entry, and an entry that cannot be read safely is not read.

```rust
use paranoid_zip::{Kind, Meter, Ordinary};

fn files(data: &[u8]) -> Result<(), paranoid_zip::Error> {
    let mut meter = Meter::new(10_000_000_000); // about ten seconds
    for item in Ordinary::open(data, &mut meter)?.items() {
        // The path is fit to be joined to a folder; a name is not.
        if let (Kind::File, Some(path)) = (item.kind(), item.path()?) {
            let content = Ordinary::read(item, 100 << 20, &mut meter)?;
            println!("{path}: {} bytes", content.len());
        }
    }
    Ok(())
}
```

It never touches a disk. Everything is charged to the caller's meter before it is done, memory is reserved with a check, and
nothing panics.

## Decisions

- **From Mainsheet.** `Archive` and its rules are Mainsheet's `mainsheet-zip` (the same owner; docs/provenance.md), with
  its tests. Changed: the sorting, which cannot panic here and compares more often, so that names cost more units.
- **Two types, and not a switch.** What makes `Ordinary` mild cannot reach `Archive`. The fuzz target holds one against the
  other: whatever `Archive` opens, `Ordinary` opens with the same entries and the same content, and finds nothing odd in how
  the file is laid out.
- **The directory counts** in `Ordinary` where it and the header beside the data disagree, as for most programs; the entry is
  marked `HeadersDisagree`. A scanner that wants to be sure refuses archives with that mark.
- **Entries that share bytes are not read.** By sharing, 42 KB can hold 5 GB without one entry that looks large. With that
  closed, what an archive unpacks to is at most 1,032 times its size, and `limit` and the meter hold it to less.
- **`name` is for people, `path` is for the disk.** `path` has no root, drive, `..`, `\` or control character, and is none if
  the name leads outside. Not looked at: names that Windows keeps for devices, and links. **An entry may be a link, and a
  later one may lie behind it: whoever unpacks links must see to that**, or leave them out (`Kind::Link`).
- **Names without a mark are UTF-8 if they are valid as that**, and else code page 437. The format says 437 for all of them,
  but most programs of today write UTF-8 and some forget the mark.
- **No walk over the entries if the directory is missing**: an archive that was cut short is refused. That could come later.
- **`Ordinary` reads what real archives have**: stored, deflate (also with 64 KB), bzip2, LZMA, Zstandard and XZ. The strict rules allow the
  first two. Encryption and other packings are told (`Error::Unsupported`).
- The whole archive is in memory, and an entry is unpacked at once.

## Measured

Against Python's `zipfile`, over the 316 archives at hand (69,384 entries): names, sizes, times and the checksum of what was
unpacked are the same in 314. Of the other two, one is packed with Zstandard, and one has a name in UTF-8 in an extra field,
which Python passes over.
