# paranoid-tar

Lists what is in a tar archive that may have been made to do harm: those of the seventies, of POSIX (ustar and pax) and of
GNU. What is odd is **told** (`Oddity`), of the archive and of each entry, and what cannot be told for sure is not read.

```rust
use paranoid_tar::{Kind, Tar};

fn files(data: &[u8]) -> Result<(), paranoid_tar::Error> {
    for item in Tar::open(data, 10_000_000_000)?.items() {
        // The path is fit to be joined to a folder; a name is not.
        if let (Kind::File, Some(path)) = (item.kind(), item.path()?) {
            println!("{path}: {} bytes", item.data()?.len());
        }
    }
    Ok(())
}
```

It never touches a disk, and copies no data: an entry's is a piece of the archive. Work is charged before it is done, memory
is reserved with a check, and nothing panics. A `.tar.gz` has to be unpacked first.

## Decisions

- **The size that is said before an entry counts for where the next head stands**, and is only for the entry itself, not for
  another head between the two. Readers that go by the head's own size there can be shown entries that others do not see; that
  was found in several of them in 2025.
- **Where a size is no number, or a sum is wrong, reading ends** (`Broken`), with what was read till then. Looking for the
  next head that seems right would be a guess, and a way to hide one.
- **Names and sizes that are said for all entries at once are not followed** (`ForAll`). No program writes them, and a long
  name for each of a million entries would cost much.
- **Links, folders and devices have no data, whatever size they have**, as for most programs (`SizeWithoutData`).
- **Files without their holes are told and not read.** Their forms are four, and a wrong reading would look right.
- **`name` is for people, `path` is for the disk**, as in `paranoid-zip`; where names lead is judged by `paranoid-paths` for
  both. A `\` is a character of the name here, as files of Unix have it in their names. Whether it leads outside is judged as
  Windows would. **An entry may be a link, and a later one may lie behind it: whoever unpacks links must see to that.**
- **Two entries of one name are marked** (`SameName`). In an archive that was added to, the last is the one meant.
- The whole archive is in memory.
