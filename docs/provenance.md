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
| .claude/settings.json, .claude/hooks/guard-push, guard-wait and their tests | odclcslkrpb5k/mainsheet at bcd3781f0f17d7250278732d239e16cad71e6ae9, the same paths | MIT, the same owner | guard-push's references to the plan |
| tools/wait-for | odclcslkrpb5k/mainsheet at bcd3781f0f17d7250278732d239e16cad71e6ae9, tools/wait-for | MIT, the same owner | None |
| tools/fuzz, tools/soak, tools/soak-inner | odclcslkrpb5k/mainsheet at bcd3781f0f17d7250278732d239e16cad71e6ae9, the same paths | MIT, the same owner | Names; this repository's targets, weights and timeouts; inputs to 128 KiB; a target without seeds allowed |
| crates/font/src/lib.rs, crates/font/src/truetype.rs, crates/font/src/cff.rs | odclcslkrpb5k/mainsheet at 2daabb7319cfd5b4f0826c82ccf72c50cb5a7dce, the same paths (`mainsheet-font`) | MIT, the same owner | The crate renamed `paranoid-font`; Type 1, the glyph names and the PDF encodings left out, and with them CFF's names, CIDs and encodings; memory reserved fallibly; CFF's stack an array, its DICTs lists; the Standard encoding as runs of numbers |
| crates/font/src/reader.rs | odclcslkrpb5k/mainsheet at 2daabb7319cfd5b4f0826c82ccf72c50cb5a7dce, crates/bytes/src/lib.rs (`mainsheet-bytes`) | MIT, the same owner | What the fonts use of it, private, with the crate's own error |
| crates/unicode/src/tables.rs | Unicode 15.0's character data, as Perl's Unicode::UCD carries it, by tools/unicode-tables | Unicode licence | Made, not copied: only what is used, as ranges and pairs |
| crates/font/tests/truetype.rs, crates/font/tests/cff.rs | odclcslkrpb5k/mainsheet at 2daabb7319cfd5b4f0826c82ccf72c50cb5a7dce, the same paths | MIT, the same owner | The crate renamed; the tests of names, encodings and CIDs left out, one of charsets added; the real font is Noto Sans, from the build image |
| crates/jxl/src/tables.rs | libjxl/libjxl at 191cf7e134add38459a460624ddb5fe7a16a176c, lib/jxl: image_metadata.cc, dec_transforms-inl.h, quant_weights.cc, ac_context.h, quantizer.h, loop_filter.cc, cms/opsin_params.h | BSD-3-Clause (THIRD-PARTY-NOTICES.md) | Numbers only, as Rust tables; tools/reference/jxl-tables.py compares them |
| crates/jxl/src (the rest) | Written after libjxl at the same commit, whose way of computing it follows; no text is copied | BSD-3-Clause (THIRD-PARTY-NOTICES.md) | Our own code |
