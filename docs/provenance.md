# Provenance of copied code

Every file copied from another repository, where from, and what changed (docs/plan.md §6;
tools/check-structure rule 9 checks that each file with a "Copied from" header is listed here).

| File | Source | Licence | Changes |
|---|---|---|---|
| crates/inflate/src/lib.rs | odclcslkrpb5k/mainsheet at ef1998bbcdab5b9c58c600640dc524f044f2bb8c, crates/flate/src/lib.rs (`mainsheet-flate`) | MIT, the same owner | The crate renamed `paranoid-inflate`; documentation made general (any caller, not only PDF). The code unchanged |
| crates/inflate/tests/inflate.rs | odclcslkrpb5k/mainsheet at ef1998bbcdab5b9c58c600640dc524f044f2bb8c, crates/flate/tests/inflate.rs | MIT, the same owner | The crate renamed |
| fuzz/fuzz_targets/inflate.rs | odclcslkrpb5k/mainsheet at ef1998bbcdab5b9c58c600640dc524f044f2bb8c, fuzz/fuzz_targets/inflate.rs, with its seeds (fuzz/seeds/inflate) | MIT, the same owner | The crate renamed |
| crates/lzw/src/lib.rs | odclcslkrpb5k/mainsheet at ef1998bbcdab5b9c58c600640dc524f044f2bb8c, crates/filters/src/lzw.rs | MIT, the same owner | A crate of its own (`paranoid-lzw`) with its own output and error types; generalised from PDF's one variant to `Variant` (bit order, 2 to 8 literal bits, early change) for GIF and TIFF; tests written new (crates/lzw/tests/lzw.rs) |
| crates/pixels/src/pyramid.rs | odclcslkrpb5k/cartouche at 7f3fd7958595577d9af54cd75482dc94e375c989, crates/pipeline/src/pyramid.rs | MIT, the same owner | Generalised from RGB/RGBA to 1–4 components with optional alpha (`Channels`); `halve` made public; rows read through `Raster::row`; the tests moved to crates/pixels/tests/pyramid.rs (Cartouche's four kept, more added); Cartouche's desktop pan-step measurement left out |
