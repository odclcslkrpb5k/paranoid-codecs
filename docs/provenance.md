# Provenance of copied code

Every file copied from another repository, where from, and what changed (docs/plan.md §6;
tools/check-structure rule 9 checks that each file with a "Copied from" header is listed here).

| File | Source | Licence | Changes |
|---|---|---|---|
| crates/pixels/src/pyramid.rs | odclcslkrpb5k/cartouche at 7f3fd7958595577d9af54cd75482dc94e375c989, crates/pipeline/src/pyramid.rs | MIT, the same owner | Generalised from RGB/RGBA to 1–4 components with optional alpha (`Channels`); `halve` made public; rows read through `Raster::row`; the tests moved to crates/pixels/tests/pyramid.rs (Cartouche's four kept, more added); Cartouche's desktop pan-step measurement left out |
