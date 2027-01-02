# paranoid-rar

Lists what is in a RAR archive that may have been made to do harm, and unpacks it. What is odd is **told** (`Oddity`). It does not write
RAR, and will not.

```rust
use paranoid_rar::{Limits, Rar};

fn files(volumes: &[&[u8]]) -> Result<(), paranoid_rar::Error> {
    let limits = Limits { max_output: 1 << 30, max_work: 60_000_000_000 };
    // Mostly one file; if there are more, all of them in their order.
    let archive = Rar::open(volumes, limits)?;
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

- **Written from RARLAB's description of the heads of RAR 5, and after libarchive's two readers** (BSD licence). RARLAB's own source
  may not be used to make a packer; it was not read, nor was any program made from it.
- **What is read**: archives of RAR 3, 4, 5 and 6, and those of RAR 7 that do not use its longer distances: stored, packed with codes,
  with the model (`PPMd`), solid, in volumes, and behind a program that unpacks them (up to 1 MB of it).
- **What is not**: encryption, and the packing of RAR 1, 2 and 7, for which there is no description that may be used. These are told for
  each file, and the others are read.
- **Filters**: RAR 3 puts small programs into an archive, which change the data. They are **not run**. The five that RAR itself has are known by
  their checksum and done here; another one is told as unsupported.
- **Filters are done when a block is whole**: copies are of the data before them, so what was unpacked is its own window, and no
  other is needed.
- **Where libarchive and archives of RAR differ, the archives are right**: the byte that means "no byte" for the model stays as
  it was from one file to the next, where nothing is said of it. Their checksums showed it.
- **A solid archive is one block**: a caller that wants all files pays for it once, one that wants the last has to unpack those before.
- **Sizes are not believed**: memory is reserved as it is filled. Only a model takes what it asks for, 256 MB at most.
- **Heads that are damaged end the list** and do not hide what is before them: see `Rar::problem`.
- **When a file was changed** is told as it is kept: RAR 5 has seconds in Greenwich, the older ones the clock of an unknown place.
- **Checksums**: CRC-32, and `BLAKE2sp` where RAR 5 has it.
- **Where names lead** is judged by `paranoid-paths`, as in `paranoid-zip`. **An entry may be a link, and a later one may lie behind
  it: whoever unpacks links must see to that.**
