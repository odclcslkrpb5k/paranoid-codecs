# paranoid-7z

Lists what is in a 7z archive that may have been made to do harm, and unpacks it. What is odd is **told** (`Oddity`).

```rust
use paranoid_7z::{Limits, SevenZip};

fn files(data: &[u8]) -> Result<(), paranoid_7z::Error> {
    let limits = Limits { max_output: 1 << 30, max_work: 60_000_000_000 };
    let archive = SevenZip::open(data, limits)?;
    for at in 0..archive.blocks() {
        let block = archive.block(at, limits);
        for item in archive.items().filter(|item| item.block() == Some(at)) {
            // The path is fit to be joined to a folder; a name is not.
            println!("{:?}: {} bytes", item.path(), item.cut(&block.data)?.len());
        }
    }
    Ok(())
}
```

## Decisions

- **Written from the description in the LZMA SDK** (`7zFormat.txt`, `Methods.txt`), which is in the public domain.
- **Methods**: LZMA, LZMA2, deflate (also with a window of 64 KB), bzip2, `PPMd`, Zstandard, none; differences, the code of eight
  processors, and BCJ2. Encryption is told, and not read.
- **A model of `PPMd` may have 1 GB**, and takes no more than its file can fill.
- **A block is unpacked whole**, as its files are packed together: a caller that wants them all pays for it once. One that wants the
  last file of a large block has to unpack what is before it too; the format has no other way.
- **Steps are a tree of at most eight**: what would be a ring, or would be used twice, is refused when the head is read.
- **Sizes are not believed**: memory is reserved as it is filled, and lists grow as they are read.
- **What is said twice of the files is refused**: programs would differ in which counts.
- **Where names lead** is judged by `paranoid-paths`, as in `paranoid-zip` and `paranoid-tar`. **An entry may be a link, and a later one
  may lie behind it: whoever unpacks links must see to that.**
