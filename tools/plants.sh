# shellcheck shell=bash
# shellcheck disable=SC2329 # prove-checks calls each function by its name
#
# The planted bugs of tools/plants.txt, one function each, run at the top of a copy of the tree by the
# standard's prove-checks (TS-5). A plant changes a value by arithmetic no lint can reason about,
# keeps its line as rustfmt would have it, and keeps bindings used: one that fails at an earlier
# step proves nothing (./dev tools/plant-try NAME says so in seconds). Definitions only: this file is sourced.

# --- structure -----------------------------------------------------------------------------
plant_unit_tests_never_run() {
  printf '\n[lib]\ntest = false\n' >> crates/qoi/Cargo.toml
}
plant_unsafe_call() {
  printf '\n/// # Safety\n/// None.\npub unsafe fn raw() {}\npub fn planted() {\n    // SAFETY: none needed.\n    unsafe { raw() }\n}\n' \
    >> crates/pixels/src/lib.rs
}
plant_unsafe_exception() {
  printf '\n#[expect(unsafe_code, reason = "planted")]\npub fn planted() {}\n' >> crates/pixels/src/lib.rs
}
plant_constant_unexplained() {
  printf '\npub const PLANTED_SEED: u64 = 0x9e37_79b9_7f4a_7c15;\n' >> crates/pixels/src/lib.rs
}
plant_no_panic_block_weakened() {
  sed -i '/^    clippy::arithmetic_side_effects,$/d' crates/jpeg/src/lib.rs
}
plant_crate_without_workspace_lints() {
  mkdir -p crates/planted/src
  printf '[package]\nname = "planted"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n' \
    > crates/planted/Cargo.toml
  printf 'pub fn planted() {}\n' > crates/planted/src/lib.rs
}
plant_crate_without_readme() {
  rm crates/lzw/README.md
}
plant_readme_without_decisions() {
  sed -i 's/^## Decisions$/## Notes/' crates/png/README.md
}
plant_crate_not_in_default_members() {
  sed -i '/^    "crates\/pixels",$/d' Cargo.toml
}
plant_member_profile() {
  printf '\n[profile.release]\noverflow-checks = false\n' >> crates/pixels/Cargo.toml
}
plant_inexact_pin() {
  sed -i 's/^proptest = { version = "=1.12.0"/proptest = { version = "1.12.0"/' Cargo.toml
}
plant_member_own_version() {
  sed -i 's/^proptest.workspace = true$/proptest = "1"/' crates/pixels/Cargo.toml
}
# proptest is in the lockfile as a dev-dependency; as a normal one it would ship.
plant_runtime_dependency() {
  sed -i 's/^\[dev-dependencies\]$/[dependencies]/' crates/pixels/Cargo.toml
}
plant_expired_waiver() {
  sed -i 's/^ignore = \[\]$/ignore = [\n    { id = "RUSTSEC-2020-0071", reason = "expires 2020-01-01: planted" },\n]/' deny.toml
}
plant_copied_without_provenance() {
  sed -i '/^| crates\/pixels\/src\/pyramid.rs /d' docs/provenance.md
}
plant_lockfile_drift() {
  sed -i 's/^proptest = { version = "=1.12.0"/proptest = { version = "=1.11.0"/' Cargo.toml
}

plant_log_committed() {
  printf 'planted\n' > docs/planted.log
}

# --- text and scripts ----------------------------------------------------------------------
plant_hidden_character() {
  printf '\n// planted\xe2\x80\x8b here\n' >> crates/pixels/src/lib.rs
}
# Spelled in two parts here, so this file does not itself hold the shape the scan looks for.
plant_private_key_committed() {
  printf -- '-----BEGIN OPENSSH %s KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n' PRIVATE > docs/planted-key.txt
}
plant_unquoted_shell_variable() {
  printf '\nplanted() { ls %s1; }\n' '$' >> tools/mutants
}
plant_script_not_executable() {
  chmod -x tools/mutants
}

plant_plant_named_twice() {
  # A plant takes the name of another.
  printf '%s() {\n  true\n}\n' plant_plant_named_twice >>tools/plants.sh
}
plant_push_guard_allows_no_verify() {
  sed -i "s/^no_verify=.*/no_verify='^planted-never-matches\$'/" .claude/hooks/guard-push
}
plant_push_guard_allows_force() {
  sed -i "s/^rewrite=.*/rewrite='^planted-never-matches\$'/" .claude/hooks/guard-push
}
plant_wait_guard_allows_loops() {
  sed -i "s/^loop=.*/loop='^planted-never-matches\$'/" .claude/hooks/guard-wait
}

# --- format and lints ----------------------------------------------------------------------
plant_unformatted() {
  printf '\npub fn   planted( ) {}\n' >> crates/pixels/src/lib.rs
}
plant_indexing_in_jpeg() {
  printf '\n#[must_use]\npub fn planted(v: &[u32]) -> u32 {\n    v[0]\n}\n' >> crates/jpeg/src/lib.rs
}
plant_arithmetic_in_jpeg() {
  printf '\n#[must_use]\npub fn planted(a: u32, b: u32) -> u32 {\n    a + b\n}\n' >> crates/jpeg/src/lib.rs
}
plant_unwrap_in_pixels() {
  printf '\n#[must_use]\npub fn planted(v: Option<u32>) -> u32 {\n    v.unwrap()\n}\n' >> crates/pixels/src/lib.rs
}
plant_thread_in_jpeg() {
  printf '\npub fn planted() {\n    let _ = std::thread::spawn(|| ());\n}\n' >> crates/jpeg/src/lib.rs
}
plant_misspelled_lint() {
  sed -i 's/^dbg_macro = "deny"$/dbg_macroo = "deny"/' Cargo.toml
}
plant_lint_without_canary() {
  sed -i 's/^dbg_macro = "deny"$/dbg_macro = "deny"\nmem_forget = "deny"/' Cargo.toml
}
plant_lint_group_without_priority() {
  sed -i 's/^pedantic = { level = "deny", priority = -1 }$/pedantic = "deny"/' Cargo.toml
}

# --- dependencies --------------------------------------------------------------------------
# option-ext is MPL-2.0, not allowed; a plain cargo-deny passes it as a dev-dependency.
plant_disallowed_license_in_dev_dependency() {
  sed -i 's/^proptest = { version = "=1.12.0", default-features = false, features = \["std"\] }$/&\noption-ext = "=0.2.0"/' Cargo.toml
  sed -i 's/^proptest.workspace = true$/proptest.workspace = true\noption-ext.workspace = true/' crates/pixels/Cargo.toml
  cargo generate-lockfile --quiet
}

# --- behaviour -----------------------------------------------------------------------------
plant_failing_test() {
  printf '\n#[test]\nfn planted() {\n    assert_eq!(1, 2, "planted");\n}\n' >> crates/pixels/tests/pyramid.rs
}
plant_deleted_test() {
  perl -0pi -e 's/\n#\[test\]\nfn rasters_hold_exactly_their_samples\(\) \{.*?\n\}\n//s' crates/pixels/tests/pyramid.rs
}
# A named constant, not a loop's text: refactors of the filters stranded three earlier versions
# of this plant (2026-12-20). Doubled, colour rounding no longer matches libjpeg's.
plant_rounding_differs_from_libjpeg() {
  sed -i 's/^const ONE_HALF: i32 = 1 << (SCALEBITS - 1);$/const ONE_HALF: i32 = 1 << SCALEBITS;/' crates/jpeg/src/output.rs
}
# Each component's IDCT at the scale's size: chroma upsampled where libjpeg-turbo decodes it larger.
plant_chroma_always_upsampled() {
  # (Without a new return, which moved a line of the panic inventory: an earlier step.)
  sed -i 's/^    while size < 8$/    while size < min.min(8)/' crates/jpeg/src/decoder.rs
}
# The defects of 2026-12-21, put back.
plant_jpeg_last_table_wins() {
  # Every component's quantisation table is taken again at each scan, not only at its first.
  sed -i 's/^            \&\& p\.quant\.is_none()$/            \&\& p.quant.is_none_or(|q| q.len() == 64)/' crates/jpeg/src/decoder.rs
}
plant_jpeg_adobe_before_jfif() {
  sed -i 's/^            (3, Some(0)) if !self\.jfif => ColorSpace::Rgb,$/            (3, Some(0)) => ColorSpace::Rgb,/' crates/jpeg/src/lib.rs
}
plant_png_key_not_masked() {
  sed -i 's/^    v \& u16::MAX\.checked_shr(16u32\.saturating_sub(u32::from(depth)))\.unwrap_or(0)$/    v \& u16::MAX.checked_shr(u32::from(depth) >> 8).unwrap_or(0)/' crates/png/src/lib.rs
}
plant_png_raw_deflate_accepted() {
  sed -i 's/^            accept_raw: false,$/            accept_raw: true,/' crates/png/src/lib.rs
}
plant_jpeg_restart_number_ignored() {
  # Any restart marker is taken for the one due.
  sed -i 's/wrapping_sub(RST0)\.wrapping_sub(due) & 7,$/wrapping_sub(RST0).wrapping_sub(due) \& (due >> 7),/' crates/jpeg/src/huffman.rs
}
plant_jpeg_fill_read_again() {
  # A run of 0xFF is read again at every restart, as it first was.
  sed -i 's/fill\.saturating_sub(1)/fill.unbounded_shr(31)/' crates/jpeg/src/huffman.rs
}
plant_jpeg_bad_code_unnoticed() {
  sed -i 's/^        self\.damaged || self\.insufficient()$/        self.insufficient()/' crates/jpeg/src/huffman.rs
}
plant_png_failing_data_dropped() {
  sed -i 's/chunk\.range(0)/chunk.range(if chunk.crc_ok { 0 } else { usize::MAX })/' crates/png/src/lib.rs
}
plant_png_nothing_decoded_shown() {
  sed -i 's/if rows == 0 {/if rows == usize::MAX {/' crates/png/src/lib.rs
}
plant_infallible_allocation() {
  # The output buffer as it was: vec! aborts where a reservation fails. (In the release build alone, which the
  # inventory reads: a test finds it in the other.)
  sed -i 's/^        None => repeated(len, 0u8)?,$/        None if cfg!(debug_assertions) => repeated(len, 0u8)?,\n        None => vec![0u8; len],/' crates/jpeg/src/output.rs
}
plant_limits_ignored() {
  sed -i 's/^    if width > limits.max_side$/    if width > limits.max_side.saturating_mul(2)/' crates/jpeg/src/lib.rs
}
plant_truncation_unreported() {
  sed -i 's/^        self\.starved || self\.padding > self\.count$/        self.starved/' crates/jpeg/src/huffman.rs
}
plant_scan_visits_uncounted() {
  sed -i 's/^            meter\.spend(scan_work(&scan, planes, mcus, info\.progressive))?;$/            meter.spend(scan_work(\&scan, planes, mcus, info.progressive) >> 20)?;/' crates/jpeg/src/decoder.rs
}
plant_late_failure_unreported() {
  sed -i 's/^    \*work = work\.saturating_add(spent);$/    *work = work.saturating_add(if result.is_ok() { spent } else { 0 });/' crates/jpeg/src/lib.rs
}
plant_band_rows_shifted() {
  sed -i 's/fill\.rows(index\.saturating_mul(band_rows), out)/fill.rows(index.saturating_mul(band_rows).saturating_sub(index.min(1)), out)/' crates/jpeg/src/output.rs
}
plant_threads_outside_their_module() {
  sed -i 's/^    let row_len = width\.saturating_mul(components)\.max(1);$/    let row_len = std::thread::scope(|_s| width.saturating_mul(components).max(1));/' crates/jpeg/src/output.rs
}
# Inflate and LZW (moved from Mainsheet, whose plants these were).
plant_inflate_distance_unchecked() {
  sed -i 's/^            \.checked_sub(distance)$/            .checked_sub(distance.min(available))/' crates/inflate/src/lib.rs
}
plant_inflate_limit_ignored() {
  # The limit is held twice in Output::ensure, by its check and by the cap on growth: both go.
  sed -i 's/^        if wanted > limit {$/        if wanted > limit.saturating_add(usize::MAX) {/' crates/inflate/src/lib.rs
  sed -i 's/^            self\.grow_to(wanted\.max(step)\.max(4096)\.min(limit))?;$/            self.grow_to(wanted.max(step).max(4096).min(limit | usize::MAX))?;/' crates/inflate/src/lib.rs
}
plant_inflate_fast_distance_unchecked() {
  # The fast loop copies a reference that reaches before the start instead of leaving it to
  # the checked step, which refuses it.
  sed -i 's/^    if distance > at {$/    if distance > at.wrapping_add(usize::MAX >> 1) {/' crates/inflate/src/lib.rs
}
plant_inflate_fast_period_short() {
  # A short-distance match copies one byte too few before its 8-byte chunks.
  sed -i 's/^        let head = period\.wrapping_sub(distance)\.min(length);$/        let head = period.wrapping_sub(distance).min(length).saturating_sub(1);/' crates/inflate/src/lib.rs
}
plant_inflate_fast_room_short() {
  # The fuzzing find of 2026-12-21: the room kept leaves out the pass's literals, and nothing
  # checks a match's own room, so its last chunk is skipped near the end of the output.
  sed -i 's/^const FAST_ROOM: usize = LITERALS_PER_REFILL + 258 + COPY_OVERRUN;$/const FAST_ROOM: usize = 258 + COPY_OVERRUN;/' crates/inflate/src/lib.rs
  sed -i 's/^    if at\.saturating_add(length)\.saturating_add(COPY_OVERRUN) > o\.len() {$/    if at.saturating_add(length) > o.len().saturating_add(usize::MAX >> 1) {/' crates/inflate/src/lib.rs
}
plant_inflate_match_short_of_bits() {
  # The fast loop takes a match with fewer bits buffered than the longest one needs.
  sed -i 's/^const MATCH_BITS: u32 = LITERAL_BITS + 5 /const MATCH_BITS: u32 = LITERAL_BITS - 5 /' crates/inflate/src/lib.rs
}
plant_inflate_parts_not_followed() {
  # The reader stops at the end of the first part instead of stepping into the next.
  sed -i 's/^        while self\.pos >= self\.input\.len() {$/        while self.pos >= self.input.len() \&\& self.rest.len() > usize::MAX - 1 {/' crates/inflate/src/lib.rs
}
plant_inflate_stored_read_ahead_kept() {
  # A stored block copied straight from the input leaves the read-ahead bits in the buffer.
  sed -i 's/^        self\.bits\.buf = 0;$/        self.bits.buf |= 0;/' crates/inflate/src/lib.rs
}
plant_inflate_word_copy_overlapping() {
  # Words copied when the match overlaps itself: a word reads bytes not yet written.
  sed -i 's/^        if distance >= WORD \&\& copy <= SHORT_MATCH/        if distance >= 3 \&\& copy <= SHORT_MATCH/' crates/inflate/src/lib.rs
}
plant_png_in_place_wrong_row_above() {
  sed -i 's/^            Some(above) => head\.get(above\.saturating_mul(stride)\.\.to)/            Some(above) => head.get(above.saturating_mul(stride | 1)..to)/' crates/png/src/pixels.rs
}
plant_png_strip_first_row_clobbered() {
  # The second row of a 16-bit image reads its row above where it was inflated, which the first
  # output row has overwritten, instead of the saved copy.
  sed -i 's/^            1 => unfilter(kind, &first, line, bpp),$/            1 => unfilter(kind, head.get(1..from).unwrap_or_default(), line, bpp),/' crates/png/src/pixels.rs
}
plant_png_in_place_stale_rows() {
  # Rows past where the data breaks keep their inflated bytes instead of zeros.
  sed -i 's/^    raw\.truncate(done\.saturating_mul(stride));$/    raw.truncate(rows.saturating_mul(stride));/' crates/png/src/pixels.rs
}
plant_lzw_early_change_flipped() {
  sed -i 's/^        Self { msb_first: true, literal_bits: 8, early_change }$/        Self { msb_first: true, literal_bits: 8, early_change: !early_change }/' crates/lzw/src/lib.rs
}
plant_lzw_bit_order_flipped() {
  sed -i 's/^    if variant\.msb_first {$/    if variant.msb_first == (variant.literal_bits > 8) {/' crates/lzw/src/lib.rs
}
plant_alpha_bleeds() {
  sed -i 's/^    if !channels.alpha() {$/    if channels.count() > 0 {/' crates/pixels/src/pyramid.rs
}
# PNG and GIF (docs/plan.md §4.3, §4.4).
# A tie between the left and upper predictors can never change the result (when they differ,
# the corner wins), so the plant breaks the upper-versus-corner tie, which can.
plant_png_paeth_tie() {
  sed -i 's/^    let chosen = if t <= lo { hi } else { below };$/    let chosen = if t < lo { hi } else { below };/' crates/png/src/pixels.rs
}
plant_png_key_ignored() {
  sed -i 's/\.all(|(k, v)| \*k == v))$/.all(|(k, v)| *k == !v))/' crates/png/src/pixels.rs
}
plant_png_crc_unchecked() {
  sed -i 's/^        let crc_ok = crc32(&\[kind, data\]) == u32::from_be_bytes(\*crc);$/        let crc_ok = crc32(\&[kind, data]) != u32::from_be_bytes(*crc).wrapping_add(1);/' crates/png/src/chunks.rs
}
plant_png_sequence_unchecked() {
  sed -i 's/^                if u32_at(chunk\.data, 0) != Some(sequence) {$/                if u32_at(chunk.data, 0) == Some(sequence.wrapping_add(1 << 31)) {/' crates/png/src/lib.rs
}
plant_png_frame_unpaid() {
  sed -i 's/^const FRAME_WORK: u64 = 4096;$/const FRAME_WORK: u64 = 4096 >> 12;/' crates/png/src/lib.rs
}
plant_png_metadata_unbounded() {
  sed -i 's/^const MAX_METADATA: usize = 16 << 20;$/const MAX_METADATA: usize = 16 << 30;/' crates/png/src/lib.rs
}
plant_inflate_blocks_free() {
  sed -i 's/^                    self\.spend(DYNAMIC_BLOCK_WORK)?;$/                    self.spend(DYNAMIC_BLOCK_WORK >> 10)?;/' crates/inflate/src/lib.rs
}
plant_brotli_commands_free() {
  # A command may take no bits and write nothing.
  sed -i 's/^            self\.meter\.charge(COMMAND_WORK)?;$/            self.meter.charge(COMMAND_WORK \/ 32)?;/' crates/brotli/src/meta.rs
}
plant_brotli_words_not_counted() {
  # A word is taken to be as long as the copy that names it, whatever its shape adds.
  sed -i 's/^                self\.out\.word(copy, number, left)?$/                self.out.word(copy, number, left)?.min(copy)/' crates/brotli/src/meta.rs
}
plant_brotli_any_window() {
  sed -i 's/^                    1 => return Err(Error::BadWindow),$/                    1 => 9,/' crates/brotli/src/meta.rs
}
plant_film_numbers_turned() {
  # The order of the bytes of plain sound is told the wrong way round.
  sed -i 's/u8::from(flags \& HIGH_FIRST == 0)/u8::from(flags \& HIGH_FIRST != 0)/' crates/film/src/mp4.rs
}
plant_pcm_rest_of_a_block_lost() {
  # What a packet of a DVD adds to the rest of the one before is counted as if there were none.
  sed -i 's/^    rest\.count = rest\.count\.saturating_add(more\.len())\.min(BLOCK);$/    rest.count = more.len().min(BLOCK);/' crates/pcm/src/disc.rs
}
plant_pcm_without_an_end_heard() {
  # A number that has no end is played.
  sed -i 's/if !own\.is_finite() {/if own.is_nan() {/' crates/pcm/src/lib.rs
}
plant_flac_damage_heard() {
  # Nearly any checksum of a frame will do.
  sed -i 's/^        if sum(bytes\.get(\.\.end)?) != 0 {$/        if sum(bytes.get(..end)?) == 1 {/' crates/flac/src/lib.rs
}
plant_flac_sums_cut_off() {
  # Sums are made in 32 bits where they do not fit.
  sed -i 's/^    let is_small = most <= 32;$/    let is_small = most <= 40;/' crates/flac/src/parts.rs
}
plant_alac_zeros_uncounted() {
  # What comes after a run of zeros is taken as it is stored.
  sed -i 's/^            more = u32::from(count < 65535);$/            more = u32::from(count < 1);/' crates/alac/src/parts.rs
}
plant_alac_channels_mixed_up() {
  # Two of eight channels are where the other should be.
  sed -i 's/^            \&\[2, 6, 7, 0, 1, 4, 5, 3\],$/            \&[2, 7, 6, 0, 1, 4, 5, 3],/' crates/alac/src/lib.rs
}
plant_film_two_in_one() {
  # What lies in one stream with AC-3 has another number than the one it is looked for by.
  sed -i 's/self\.part = if is_plain { PLAIN } else { EXACT };/self.part = if is_plain { PLAIN } else { PLAIN - 1 };/' crates/film/src/packets.rs
}
plant_film_lamps_in_their_order() {
  # A screen's lamps are taken to be red, green and blue, where the first is green.
  sed -i 's/let \[gx, gy, bx, by, rx, ry, wx, wy\] = pairs(own)?;/let [rx, ry, gx, gy, bx, by, wx, wy] = pairs(own)?;/' crates/film/src/facts.rs
}
plant_film_tier_untold() {
  sed -i 's/^        is_high_tier: first \& 32 != 0,$/        is_high_tier: first \& 64 != 0,/' crates/film/src/facts.rs
}
plant_film_page_sum_unread() {
  # A page is taken for what it says, whatever its sum.
  sed -i 's/ == u32::from_le_bytes(\*told)$/ == u32::from_le_bytes(*told) || !after.is_empty()/' crates/film/src/ogg.rs
}
plant_film_wave_turned() {
  # WAV has its highest byte first.
  sed -i 's/numbers(&mut track, every, true)/numbers(\&mut track, every, false)/' crates/film/src/plain.rs
}
plant_film_late_forgotten() {
  # What a decoder is late by is not counted in what an MP3 says of its beginning.
  sed -i 's/^const LATE: u32 = 529;/const LATE: u32 = 0;/' crates/film/src/bare.rs
}
plant_film_frames_ended_by_damage() {
  # After something else no frame is found any more.
  sed -i 's/self\.is_sure = found\.is_some();/self.is_sure = false;/' crates/film/src/bare.rs
}
plant_film_flac_counts_samples() {
  # The number of a frame is taken for that of its first sample.
  sed -i 's/(i64::from(info\.long), 1) };/(i64::from(info.long \& 1), 1) };/' crates/film/src/bare.rs
}
plant_film_more_channels_apart() {
  # More channels of a time are a sample of their own.
  sed -i 's/is_more: kind == 1 || number > 0/is_more: number > 0/' crates/film/src/frames.rs
}
plant_film_table_begins_again() {
  # A table of CAF that is read in parts begins anew with each.
  sed -i '/fn entries(/,/^    }$/s/^        self\.table = Some(table);/        self.table = self.table.map(|own| Table { left: table.left, ..own });/' crates/film/src/plain.rs
}
plant_tiff_resolution_turned() {
  # How densely pixels lie across is told as how densely they lie down.
  sed -i 's/282 => (&mut self\.x_resolution/282 => (\&mut self.y_resolution/;s/283 => (&mut self\.y_resolution/283 => (\&mut self.x_resolution/' crates/tiff/src/ifd.rs
}
plant_inflate_used_with_buffered() {
  # Bytes that are only buffered count as the stream's.
  sed -i 's/self\.pos\.saturating_sub(usize::try_from(self\.count \/ 8)/self.pos.saturating_sub(usize::try_from(self.count \/ 64)/' crates/inflate/src/lib.rs
}
plant_film_part_from_zero() {
  # The times of a stream that follows another begin at 0 again.
  sed -i 's/ends\.fold(self\.from, i64::max)/ends.fold(self.from, i64::min)/' crates/film/src/ogg.rs
}
plant_film_whole_picture_missed() {
  # A picture is found, and not the whole one that it is made of.
  sed -i 's/way\.key\.filter(|_| !way\.is_second)/way.key.filter(|_| way.is_second)/' crates/film/src/ogg.rs
}
plant_film_back_by_every_cue() {
  # A text from long ago is looked for from each cue of the pictures on, one after the other.
  sed -i '/fn back/,$ s/let is_own = cues\.iter()\.any(|own| own\.track == self\.number);$/let is_own = !cues.is_empty();/' crates/film/src/way.rs
}
plant_film_text_until_the_next() {
  # A text is shown until the next one, whatever is said of it.
  sed -i 's/if self\.is_said \&\& said\.is_some() {/if self.is_said \&\& said.is_some() \&\& self.all.is_empty() {/' crates/film/src/line.rs
}
plant_subtitles_brace_again() {
  # The end of a brace that has none is looked for from each one on.
  sed -i 's/^\( *\)has_brace = false;/\1has_brace = begins != 0;/' crates/subtitles/src/tags.rs
}
plant_subtitles_drawing_shown() {
  sed -i 's/self\.is_drawn = own > 0;/self.is_drawn = own > 9;/' crates/subtitles/src/ass.rs
}
plant_subtitles_sorted_loosely() {
  # Cues that begin together change places.
  sed -i 's/if other < one => right\.next()/if other <= one => right.next()/' crates/subtitles/src/file.rs
}
plant_dts_source_one_too_far() {
  # A channel after the core has its higher bands from the wrong one.
  sed -i 's/which\.before\.saturating_sub(1) } else { 0 };$/which.before.saturating_sub(0) } else { 0 };/' crates/dts/src/set.rs
}
plant_dts_halves_one_more() {
  # The smallest difference there can be in how the halves of the pitches are joined.
  sed -i 's/ 6_791_313,/ 6_791_314,/' crates/dts/src/factors.rs
}
plant_dts_shares_a_step_off() {
  # Channels that are in others are taken out of them a little too loud.
  sed -i 's/^                let own = \*MIXED\.get(own\.checked_mul(4)?\.checked_sub(3)?)?;$/                let own = *MIXED.get(own.checked_mul(4)?.checked_sub(2)?)?;/' crates/dts/src/core.rs
}
plant_dts_window_one_more() {
  # One number of the low channel's window is one more.
  sed -i 's/^    6103, 1930, /    6104, 1930, /' crates/dts/src/vectors.rs
}
plant_dts_damage_untold() {
  sed -i 's/^            is_damaged: is_lossless\.is_none(),$/            is_damaged: is_lossless == Some(true) \&\& self.count == 0,/' crates/dts/src/lib.rs
}
plant_truehd_noise_one_more() {
  # One number of the noise is one more.
  sed -i 's/^    30, 51, 22, 54, /    31, 51, 22, 54, /' crates/truehd/src/noise.rs
}
plant_truehd_part_in_the_way() {
  # A part whose channels the first has too is decoded over it.
  sed -i 's/ && !is_part && meets(own, &spans\[0\]);$/ \&\& is_part \&\& meets(own, \&spans[0]);/' crates/truehd/src/lib.rs
}
plant_truehd_damage_goes_on() {
  # After damage samples are foretold from what is no longer known.
  sed -i 's/(own\.state, own\.sum) = (State::Unknown, None);/own.sum = None;/' crates/truehd/src/lib.rs
}
plant_truehd_sum_of_half() {
  # The stream's own sum is compared with one whose halves are a bit off.
  sed -i 's/own ^ own\.wrapping_shr(16));$/own ^ own.wrapping_shr(17));/' crates/truehd/src/lib.rs
}
plant_vorbis_pairs_in_their_order() {
  # Pairs are told apart from the first on, not from the last.
  sed -i 's/in way\.pairs\.iter()\.rev() {/in \&way.pairs {/' crates/vorbis/src/lib.rs
}
plant_vorbis_half_a_part() {
  # A part that the packet ends in is heard as far as it goes.
  sed -i 's/^const LONGEST: usize = 32;$/const LONGEST: usize = 0;/' crates/vorbis/src/fine.rs
}
plant_vorbis_points_cut_too_soon() {
  # Points below 0 are as 0 for those that are foretold from them.
  sed -i 's/^            let own = own \& MOST;$/            let own = own.clamp(0, MOST);/' crates/vorbis/src/curve.rs
}
plant_opus_beyond_the_lowest() {
  # Two channels are made one also behind the lines that are there to be copied.
  sed -i 's/\.zip(two)\.take(from\.saturating_sub(start))/.zip(two)/' crates/opus/src/bands.rs
}
plant_opus_side_upside_down() {
  # Where one channel is heard, the side that is told upside down cancels the middle.
  sed -i 's/^            is_turned &= !self\.plan\.is_upright;$/            is_turned \&= !self.plan.is_upright || is_turned;/' crates/opus/src/bands.rs
}
plant_opus_gap_in_other_pieces() {
  # What fills in for a packet is not made in frames as long as the last.
  sed -i 's/^        self\.piece = kind\.samples\.min(MADE);$/        self.piece = kind.samples.max(MADE);/' crates/opus/src/stream.rs
}
plant_opus_order_of_ogg() {
  sed -i 's/^        own\.sort_unstable_by_key(|own| own\.place);$/        own.reverse();/' crates/opus/src/head.rs
}
plant_opus_damage_not_told() {
  sed -i 's/samples: sound, is_damaged }/samples: sound, is_damaged: is_damaged \&\& packet.is_empty() }/' crates/opus/src/lib.rs
}
plant_aac_sides_echoes_from_later() {
  # Echoes begin a line too high.
  sed -i 's/const ENDS: \[\[usize; 4\]; 3\] = \[\[8,/const ENDS: [[usize; 4]; 3] = [[9,/' crates/aac/src/apart.rs
}
plant_aac_sides_echoes_not_louder() {
  # Echoes that are too weak stay so.
  sed -i 's/const LOUDEST: f32 = 2\.0;/const LOUDEST: f32 = 1.0;/' crates/aac/src/apart.rs
}
plant_aac_sides_sudden_turned() {
  # What is sudden is turned by twice as much as is told.
  sed -i 's|turn(f64::from(eighths) / 8\.0)|turn(f64::from(eighths) / 4.0)|' crates/aac/src/apart.rs
}
plant_aac_sides_shape_too_new() {
  # Echoes follow the sound a little too fast.
  sed -i 's/const SAME_NEW: f32 = 0\.45;/const SAME_NEW: f32 = 0.5;/' crates/aac/src/apart.rs
}
plant_aac_sides_told_from_later() {
  sed -i 's/const TOLD_FROM: usize = 6;/const TOLD_FROM: usize = 7;/' crates/aac/src/apart.rs
}
plant_aac_sides_last_gain() {
  # The last step of loudness is taken as one of the others.
  sed -i 's/if gain == 7 { 4\.0 }/if gain == 7 { 3.363_586 }/' crates/aac/src/apart.rs
}
plant_aac_sides_more_too_far() {
  # The second channel tells of one part more than it does.
  sed -i 's/steps\.mix_more(part < more)/steps.mix_more(part <= more)/' crates/aac/src/apart.rs
}
plant_aac_sides_told_after_reset() {
  sed -i 's/self\.makers\.iter_mut()\.for_each(/self.makers.iter_mut().skip(1).for_each(/' crates/aac/src/high.rs
}
plant_aac_silence_never_ends() {
  # What is left of a sound becomes ever less, down to numbers that take processors many times as long.
  sed -i 's/const NOTHING: f32 = 1e-15;/const NOTHING: f32 = 0.0;/' crates/aac/src/split.rs
}
plant_aac_loudness_of_another() {
  # How loud a stream is once it was made more even is taken for how loud it is.
  sed -i 's/^    let is_as_it_is = matches!(way, 0 | ANY_WAY) \&\& /    let is_as_it_is = way <= ANY_WAY \&\& /' crates/aac/src/loud.rs
}
plant_aac_echoes_go_on() {
  # Where there are no high sounds any longer, those before are still heard.
  sed -i 's/^            split\.hush(end);$/            split.hush(end.max(64));/' crates/aac/src/high.rs
}
plant_aac_last_mix_kept() {
  # A frame that tells nothing of its two sides is taken to have changed nothing.
  sed -i 's/^        self\.count = count\.max(1);$/        self.count = count;/' crates/aac/src/split.rs
}
plant_aac_old_levels_kept() {
  # Levels of bands that a new header does not have are still there for the next one.
  sed -i 's/^            own\.fill(0);$/            own.get_mut(..0).unwrap_or_default().fill(0);/' crates/aac/src/told.rs
}
plant_aac_noise_too_quiet() {
  sed -i 's/quarters(loud\.into()) \/ all\.sqrt()/quarters(loud.into()) * 0.9 \/ all.sqrt()/' crates/aac/src/shape.rs
}
plant_aac_damage_not_told() {
  sed -i 's/^            is_damaged: !self\.is_whole,$/            is_damaged: !self.is_whole \&\& at == u64::MAX,/' crates/aac/src/lib.rs
}
plant_aac_noise_goes_on() {
  # Noise does not begin anew where a frame stands alone: it is another after a jump.
  sed -i 's/^        if is_alone || self\.lot\.0 == 0 {$/        if self.lot.0 == 0 || is_alone \&\& second > 1 {/' crates/aac/src/unified.rs
}
plant_aac_lost_goes_on() {
  # After a lost frame those are read too that need it.
  sed -i 's/^        if self\.is_lost && !is_alone {$/        if self.is_lost \&\& !is_alone \&\& bits.is_over() {/' crates/aac/src/unified.rs
}
plant_aac_half_of_last_turned() {
  # What the block before has in the other half of the waves has the wrong sign.
  sed -i 's/^            around(before, &last, -1\.0, to);$/            around(before, \&last, 1.0, to);/' crates/aac/src/across.rs
}
plant_aac_speech_untilted() {
  # What was tilted before it was stored is tilted back too little where speech is pulses.
  sed -i 's/^            last = \*own + TILT \* last;$/            last = *own + 0.9 * TILT * last;/' crates/aac/src/speech.rs
}
plant_aac_endless_sound_told() {
  # Sound that is no number is given out as if it were some.
  sed -i 's/all(|own| own\.abs() <= MOST))/all(|own| own.abs() != MOST))/' crates/aac/src/unified.rs
}
plant_aac_tones_stretched_apart() {
  # The products of two bands turn too little from one time to the next.
  sed -i 's/^        let angle = if part <= rest { angle } else { -angle };$/        let angle = if part <= rest { 0.9 * angle } else { -angle };/' crates/aac/src/stretch.rs
}
plant_aac_not_stretched_again() {
  # Where other bands follow only the last frame is stretched for them, not the one before it.
  sed -i 's/^        if self\.held\.len() < SLOTS {$/        if self.held.len() < 2 {/' crates/aac/src/upper.rs
}
plant_aac_foretold_early() {
  # Levels follow from how loud low sounds are a time later.
  sed -i 's/^            for (own, by) in louds\.iter()\.take(end)\.rev()/            for (own, by) in louds.iter().skip(1).take(end).rev()/' crates/aac/src/foretold.rs
}
plant_aac_told_after_reset() {
  # After a reset it is still known how much was left of tones.
  sed -i 's/^        \*self = Self::NEW;$/        let (modes, tones, last) = (self.modes, self.tones, self.last);\n        *self = Self { modes, tones, last, ..Self::NEW };/' crates/aac/src/told.rs
}
plant_aac_stretched_not_repeated() {
  # At a quarter of the rate there is nothing above what is stretched four times.
  sed -i 's/^        if is_deep {$/        if is_deep \&\& crosses.most > 4 {/' crates/aac/src/upper.rs
}
plant_aac_limits_of_copies() {
  # Stretched bands are kept from being too loud in the parts that copies have.
  sed -i 's/^    if told\.stretch\.is_some() { &tables\.other_limits }/    if told.stretch.is_none() { \&tables.other_limits }/' crates/aac/src/upper.rs
}
plant_mpa_places_of_all_windows() {
  # In mixed blocks all short windows have the border of the first.
  sed -i 's/^                lasts\.get(block)\.is_some_and(|own| band < \*own)$/                lasts.get(block).is_some() \&\& lasts.iter().any(|own| band < *own)/' crates/mpa/src/third.rs
}
plant_mpa_places_louder() {
  # A channel of places has louder high bands with the codes that mean it elsewhere.
  sed -i 's/Part::read(&mut bits, is_one, header\.is_placed && channel == 1)/Part::read(\&mut bits, is_one, header.is_placed \&\& channel > 1)/' crates/mpa/src/third.rs
}
plant_mpa_damage_sounds_on() {
  # What was read of a damaged frame goes on into the next one.
  sed -i '/^            self\.third\.hush();$/d' crates/mpa/src/lib.rs
}
plant_mpa_scales_not_again() {
  # Scales that are those of the half before are read anew.
  sed -i 's/^            if !again {$/            if !again || size > 2 {/' crates/mpa/src/third.rs
}
plant_ac3_row_of_strategies() {
  # Exponents that three blocks have are taken to be finer than they are.
  sed -i 's/^                2 | 3 => 2,$/                2 => 2,/' crates/ac3/src/plan.rs
}
plant_ac3_borders_not_softened() {
  # Only the first of the waves that are made of lower ones is softened, and not where they begin again.
  sed -i 's/is_border: is_again || from == begin,/is_border: !is_again \&\& from == begin,/' crates/ac3/src/sound.rs
}
plant_ac3_turned_too_far() {
  # Left and right are made of sum and difference where one of them has none.
  sed -i 's/fold(END, |end, own| end\.min(own\.to))/fold(0, |end, own| own.to.max(end))/' crates/ac3/src/sound.rs
}
plant_ac3_noise_too_quiet() {
  sed -i 's/^const NOISE: f32 = 0\.707;$/const NOISE: f32 = 0.5;/' crates/ac3/src/sound.rs
}
plant_ac3_changes_of_its_own_bands() {
  # The shared channel's bands are counted from its own first.
  sed -i 's/^    change(own\.changes, &mut mask);$/    change(own.changes, mask.get_mut(first..).unwrap_or_default());/; s/^fn change(changes: &\[Change\], mask: &mut \[i32; BANDS\]) {$/fn change(changes: \&[Change], mask: \&mut [i32]) {/' crates/ac3/src/allocation.rs
}
plant_ac3_wrong_sum_heard() {
  sed -i 's/reading\.filter(|_| part\.is_whole)/reading.filter(|_| part.is_whole || part.header.size > 0)/' crates/ac3/src/lib.rs
}
plant_ac3_places_not_told() {
  # Channels that come in a second frame are taken to be those of its mode.
  sed -i 's/info\.map\.filter(|_| part\.is_whole)/info.map.filter(|_| !part.is_whole)/' crates/ac3/src/lib.rs
}
plant_mpa_joint_as_stereo() {
  # Bands that both channels share are read for each.
  sed -i 's/^            if channel == 0 || at < header\.joint {$/            if channel == 0 || at <= header.joint {/' crates/mpa/src/layers.rs
}
plant_mpa_wrong_sum_heard() {
  sed -i 's/read\.sum != Some(false) || !self\.has_sums/read.sum != Some(false) || self.has_sums/' crates/mpa/src/lib.rs
}
plant_mpa_row_of_steps() {
  # One number of a table is another.
  sed -i 's/^const SMALL: \[u8; 16\] = \[0, 17, 18, 3, 19, 4, 5, 16,/const SMALL: [u8; 16] = [0, 17, 18, 3, 19, 5, 4, 16,/' crates/mpa/src/layers.rs
}
plant_film_alone_unsaid() {
  # Only the keys of sound can be begun with, though more of it stands alone.
  sed -i 's/^        last.max(self.alone(data, sample)).map_or/        last.min(self.alone(data, sample)).map_or/' crates/film/src/tables.rs
}
plant_film_some_forced() {
  # A film's texts are all taken to be forced where some are.
  sed -i 's/^const ALL_FORCED: u32 = 0x8000_0000;$/const ALL_FORCED: u32 = 0xC000_0000;/' crates/film/src/mp4.rs
}
plant_film_mp3_as_aac() {
  # The number of MP3 within an MP4 is taken for one of AAC's.
  sed -i 's/^            0x40 | 0x66..=0x68 => codec,$/            0x40 | 0x66..=0x69 | 0x6B => codec,/; /^            0x69 | 0x6B => \*b"mpga",$/d' crates/film/src/mp4.rs
}
plant_film_near_too_late() {
  # A place after the time that is looked for is taken all the same.
  sed -i 's/^                Shown::Nothing if self\.from > self\.base\.first => {$/                Shown::Nothing if self.from > u64::MAX.wrapping_shr(1) => {/' crates/film/src/near.rs
}
plant_film_near_from_any_picture() {
  # The index of a part begins with whatever picture comes first.
  sed -i 's/let landing = if is_first { Landing::Done } else { Landing::Key };/let landing = if is_first { Landing::Key } else { Landing::Done };/' crates/film/src/packed.rs
}
plant_film_near_reads_all() {
  # No place is tried: it reads on from the last that is known.
  sed -i 's/if span <= SMALL || far <= NEAR {/if span <= SMALL || far > NEAR {/' crates/film/src/near.rs
}
plant_film_near_sound_as_packets() {
  # What looks like a packet is taken for one, wherever reading begins.
  sed -i 's/lists, is_adrift: !is_first,/lists, is_adrift: is_first,/' crates/film/src/packets.rs
}
plant_mpeg2_numbers_not_cut_off() {
  # A number of a block can have more than 12 bits.
  sed -i 's/^    let v = v\.clamp(-2048, 2047) as i16;$/    let v = v.clamp(-32768, 32767) as i16;/' crates/mpeg2/src/slice.rs
}
plant_mpeg2_left_out_stands_still() {
  # What is left out of a picture made of two does not move as the last did.
  sed -i 's/^                self\.predict(place, &Moves { has: self\.had, vectors: self\.last, \.\.still })$/                self.predict(place, \&Moves { has: self.had, ..still })/' crates/mpeg2/src/slice.rs
}
plant_mpeg2_weights_of_the_last() {
  # A picture has the weights that came last, and not its own.
  sed -i 's/self\.known\.weights\.get(weights)\.ok_or/self.known.weights.last().filter(|_| weights < WEIGHTS).ok_or/' crates/mpeg2/src/run.rs
}
plant_mpeg2_damage_not_handed_on() {
  # What is made of a damaged picture is said to be whole.
  sed -i 's/^                let whole = made\.whole \&\& !made\.lacks \&\& sound;$/                let whole = made.whole \&\& (sound || !made.lacks);/' crates/mpeg2/src/run.rs
}
plant_mpeg2_closed_group_believed() {
  # A picture that needs an earlier one after all is not made again with it.
  sed -i 's/made\.lacks \&\& own\.spares \&\& own\.past\.is_some()/made.lacks \&\& !own.spares \&\& own.past.is_some()/' crates/mpeg2/src/run.rs
}
plant_mpeg2_blocks_made_again() {
  # A macroblock is made as often as it comes.
  sed -i 's/get_mut(place)\.filter(|own| !\*\*own)\.ok_or(Broken)?;$/get_mut(place).ok_or(Broken)?;/' crates/mpeg2/src/slice.rs
}
plant_mpeg2_stop_not_heard() {
  # Whoever wants the picture no more waits for it all the same.
  sed -i 's/^                if stop\.load(Ordering::Relaxed) {$/                if stop.load(Ordering::Relaxed) \&\& number > 99 {/' crates/mpeg2/src/run.rs
}
plant_mpeg2_one_on_threads() {
  # The rows of MPEG-1, whose slices go on in the next, are cut in two for two threads.
  sed -i '/^    let threads = *if sequence\.is_two/,/;$/s/else { 1 }/else { 2 }/' crates/mpeg2/src/frame.rs
}
plant_h264_pieces_of_coefficients_mixed() {
  # Macroblocks of a piece have the coefficients of the first one.
  sed -i 's/Block { from: block.from.saturating_add(before), ..\*block }/Block { from: block.from.saturating_add(before.min(1)), ..*block }/' crates/h264/src/picture.rs
}
plant_h264_slice_runs_into_the_next() {
  # A damaged slice goes on where the next one is.
  sed -i 's/        own.end = end;/        own.end = if end == 0 { 0 } else { usize::MAX };/' crates/h264/src/picture.rs
}
plant_h264_pieces_damage_unsaid() {
  # Nothing is said of damage in a piece.
  sed -i 's/            self.is_whole \&= own.is_whole;/            self.is_whole \&= own.is_whole || own.done > 0;/' crates/h264/src/picture.rs
}
plant_h264_pieces_beside_the_wrong_one() {
  # A piece takes vectors from the top of the other picture.
  sed -i 's/motion.get(plane)?.get(base..)?/motion.get(plane)?.get(base.min(1)..)?/' crates/h264/src/picture.rs
}
plant_h264_pieces_lose_the_damaged() {
  # What is known of damaged macroblocks is not kept.
  sed -i 's/^                \*to = \*motion;$/                if block.slice != u32::MAX {\n                    *to = *motion;\n                }/' crates/h264/src/picture.rs
}
plant_h264_side_not_limited() {
  # A film can be wider than the caller allows.
  sed -i 's/if width\.max(height) > self\.limits\.max_side || pixels/if pixels/' crates/h264/src/run.rs
}
plant_h264_own_field_not_filled() {
  # What is missing in a second field is not as the first.
  sed -i 's/^    let spare = spare::<T>(whole);$/    let spare = spare::<T>(whole).filter(|_| !whole.is_second);/' crates/h264/src/make.rs
}
plant_h264_lower_kind_not_noted() {
  # Of a pair that breaks off after its upper macroblock, the lower one is filled up as if it had lines of its own.
  sed -i 's/^            own\.is_field = is_field;$/            own.is_field \&= is_field;/' crates/h264/src/slice.rs
}
plant_h264_false_code_read() {
  # A code that is none is read as if it were one.
  sed -i 's/^                        2 | 7 => Err(NO_CODE),$/                        2 | 7 => Ok((all.wrapping_add(1), 1)),/' crates/h264/src/codes.rs
}
plant_h264_sums_go_round() {
  # A sample of 14 bits and what is added to it go round at 2^15.
  sed -i 's/own\.cast_signed()\.saturating_add(more)/own.cast_signed().wrapping_add(more)/' crates/h264/src/make.rs
}
plant_h264_fields_cut_apart() {
  # The two fields of a frame are cut into two samples.
  sed -i 's/self\.open\.as_mut()\.filter(|_| placed\.other\.is_some()) {$/self.open.as_mut().filter(|own| own.is_pair) {/' crates/h264/src/heads.rs
}
plant_reel_damage_not_handed_on() {
  # A picture that is made of a damaged one is called whole.
  sed -i 's/uses\.iter()\.all(|own| C::is_whole(&own\.1) == Some(true))/uses.iter().all(|own| C::is_whole(\&own.1).is_some())/' crates/reel/src/crew.rs
}
plant_h264_doubt_not_handed_on() {
  # What is made of a picture that is in doubt is said to be sound.
  sed -i 's/^            entry\.doubt |= doubt \&\& !is_sure;$/            entry.doubt |= doubt \&\& is_sure;/' crates/h264/src/run.rs
}
plant_h264_slices_lie_elsewhere() {
  # A slice is said to begin a byte after it does.
  sed -i 's/^        let at = unit\.at\.\.unit\.at\.saturating_add(unit\.data\.len());$/        let at = unit.at.saturating_add(1)..unit.at.saturating_add(unit.data.len());/' crates/h264/src/picture.rs
}
plant_h264_worth_not_heard() {
  # What the caller wants to keep is not looked at.
  sed -i 's/let own = |own| worth(self\.known\.sample(own));/let own = |own| worth(self.known.sample(own)).min(1);/' crates/h264/src/run.rs
}
plant_h264_half_of_an_edge_lost() {
  # The last bit of how far two samples are from each other is not put back.
  sed -i 's/^    more(&half, &mean(&quarter, &odd(p0, q0)))$/    more(\&half, \&mean(\&quarter, \&odd(p0, p0)))/' crates/h264/src/bytes.rs
}
plant_h264_second_rounded_up() {
  # The second sample from an edge is the mean rounded up.
  sed -i 's/less(&mean(next, middle), &odd(next, middle));/less(\&mean(next, middle), \&odd(next, next));/' crates/h264/src/bytes.rs
}
plant_reel_piece_at_the_end() {
  # A piece that waits is put behind all others, also those that wait for it.
  sed -i 's/^        if piece < \*own {$/        if piece < *own \&\& *own == u32::MAX {/' crates/reel/src/crew.rs
}
plant_reel_stop_not_heard() {
  # Whoever wants the picture no more waits for it all the same.
  sed -i 's/stop\.load(Ordering::Relaxed)/stop.load(Ordering::Acquire) \&\& usize::MAX == 9/' crates/reel/src/crew.rs
}
plant_reel_newest_goes_first() {
  # What was just of use is let go of first.
  sed -i 's/spare\.min_by_key(/spare.max_by_key(/' crates/reel/src/lib.rs
}
plant_reel_needed_frame_let_go() {
  # Where there is little room, a frame is let go of just before the one that needs it.
  sed -i 's/\*own >= number\.max(1)/*own > number.max(1)/' crates/reel/src/lib.rs
}
plant_reel_last_of_use_let_go() {
  # For room elsewhere what was of use last goes first.
  sed -i 's/self\.held\.iter()\.min_by_key(/self.held.iter().max_by_key(/' crates/reel/src/lib.rs
}
plant_reel_worth_by_itself() {
  # What is made of a frame does not count for what it is worth.
  sed -i 's/^                    to\.0 = to\.0\.max(worth);$/                    to.0 = to.0.max(worth.min(1));/' crates/reel/src/lib.rs
}
plant_reel_worth_of_what_is_held() {
  # What is made of a frame counts for it, though it is there itself.
  sed -i 's/^            let Some(&(worth, false)) = all\.get(number) else { continue };$/            let Some(\&(worth, _)) = all.get(number) else { continue };/' crates/reel/src/lib.rs
}
plant_reel_next_not_thought_of() {
  # What the next sample may be made of is worth no more than what it shows.
  sed -i 's/to\.0 = to\.0\.max(next);/to.0 = to.0.max(next.min(1));/' crates/reel/src/lib.rs
}
plant_av1_places_not_kept() {
  # What is in the places after the last sample may go first.
  sed -i 's/^        self\.places\.into_iter()\.flatten()$/        self.places.into_iter().flatten().skip(8)/' crates/av1/src/run.rs
}
plant_vp9_places_not_kept() {
  # What is in the places after the last sample may go first.
  sed -i 's/^        let places = self\.places\.into_iter()\.flatten()\.map(samples_of);$/        let places = self.places.into_iter().skip(8).flatten().map(samples_of);/' crates/vp9/src/run.rs
}
plant_vp8_places_not_kept() {
  # What is in the places after the last sample may go first.
  sed -i 's/^        self\.places\.into_iter()\.flatten()\.map(samples_of)\.chain(last)$/        self.places.into_iter().skip(3).flatten().map(samples_of).chain(last)/' crates/vp8/src/run.rs
}
plant_h264_held_not_kept() {
  # What is held for others after the last sample may go first.
  sed -i 's/^        self\.buffer\.held\.iter()\.filter_map(|own| own\.frame)$/        self.buffer.held.iter().skip(99).filter_map(|own| own.frame)/' crates/h264/src/run.rs
}
plant_hevc_rows_codes_of_others() {
  # A row that takes more of the one above takes again how likely its values are, and hands that on.
  sed -i 's/if \*self\.taken == 0 {/if *self.taken < u32::MAX {/' crates/hevc/src/wave.rs
}
plant_hevc_rows_wait_for_ever() {
  # A slice that ends within a row does not say so to the row below.
  sed -i 's/if self\.end != End::Row {/if self.end == End::Broken {/' crates/hevc/src/wave.rs
}
plant_hevc_rows_trust_the_header() {
  # A row is taken as it was read apart, wherever the one before it ended.
  sed -i 's/            \&\& begins$/            \&\& (begins || row > 0)/' crates/hevc/src/wave.rs
}
plant_hevc_rows_follow_too_closely() {
  # A row goes on a square too early.
  sed -i 's/let wanted = col.saturating_add(2)/let wanted = col.saturating_add(1)/' crates/hevc/src/wave.rs
}
plant_hevc_rows_work_mixed() {
  # Squares of a row have the work of the first one.
  sed -i 's/from: from.from.after(before), to: from.to.after(before)/from: from.from.after(before), to: from.to/' crates/hevc/src/grid.rs
}
plant_hevc_rows_broken_taken() {
  # A row is taken that is damaged.
  sed -i 's/(end == End::Slice || end == End::Row)/(end != End::None)/' crates/hevc/src/wave.rs
}
plant_hevc_held_not_kept() {
  # What is held for others after the last sample may go first.
  sed -i 's/^        self\.held\.iter()\.map(|own| own\.number)$/        self.held.iter().skip(99).map(|own| own.number)/' crates/hevc/src/run.rs
}
plant_mpeg2_worth_not_heard() {
  # What the caller wants to keep is not looked at.
  sed -i 's/let own = |own| worth(self\.known\.sample(own));/let own = |own| worth(self.known.sample(own)).min(1);/' crates/mpeg2/src/run.rs
}
plant_film_h264_unasked() {
  # The feature is on unless it is turned off, so that every player has the codec in it.
  sed -i 's/^h264 = \["dep:paranoid-h264"\]$/default = ["h264"]\n&/' crates/film/Cargo.toml
}
plant_film_waits_for_lost_pictures() {
  # Sound is held back for the first picture of a stream that nothing here can read.
  sed -i 's/^            own\.has_pictures |= scan\.as_ref()\.is_some_and(|own| !own\.is_blind());$/            own.has_pictures |= scan.is_some();/' crates/film/src/packed.rs
}
plant_film_not_yet_unsaid() {
  # What is not known yet is said not to be there, or to be the last that is.
  sed -i 's/^        if later == self\.all\.len() \&\& !whole {$/        if self.all.is_empty() \&\& !whole {/' crates/film/src/ivf.rs
}
plant_film_pieces_not_joined() {
  # Only the frame that goes back is moved, and none after it.
  sed -i 's/^            self\.piece = shown\.saturating_sub(time);$//' crates/film/src/ivf.rs
}
plant_film_notes_without_end() {
  # A film may say as much as it likes.
  sed -i 's/^        self\.all\.len() >= MOST_NOTES || self\.room == 0$/        self.all.len() >= MOST_NOTES.wrapping_mul(8) || self.room == 0/' crates/film/src/note.rs
}
plant_film_notes_of_another_track() {
  # A tag is taken to be of the track with that number, and not of the one that has it for life.
  sed -i 's/all\.entry\.for_life == own/all.entry.number == own/' crates/film/src/mkv.rs
}
plant_film_mkv_not_certain() {
  # The picture that is known is taken for the one that is shown, though another may come that is shown before it.
  sed -i 's/^        if later <= self\.depth \&\& !is_whole {$/        if later == 0 \&\& !is_whole {/' crates/film/src/line.rs
}
plant_film_mkv_too_late() {
  # A place after the time that is looked for is taken all the same.
  sed -i 's/^        if self\.from <= self\.first {$/        if self.from > self.high || self.first <= self.from {/' crates/film/src/way.rs
}
plant_film_mkv_unknown_is_damage() {
  # An element of a cluster that is not known ends it.
  sed -i 's/^            || around\.is_some()$/            || around == Some(0)/; s/^            || size(end\.saturating_sub(self\.at)) <= LONGEST_HEAD;$/            || size(end) <= LONGEST_HEAD.min(1);/' crates/film/src/mkv.rs
}
plant_film_mkv_cut_off() {
  # A sample that the film does not hold to its end is one like the others.
  sed -i 's/^            if next > length {$/            if at > length {/' crates/film/src/mkv.rs
}
plant_film_mkv_lead_forgotten() {
  # What was taken off each sample is not put back.
  sed -i 's/^        to\.extend_from_slice(lead);$/        to.extend_from_slice(lead.get(..0).unwrap_or(lead));/' crates/film/src/lib.rs
}
plant_film_mkv_lace_by_itself() {
  # The lengths of a lace are not told from the one before.
  sed -i 's/^    Some((used, last\.checked_add(more)?))$/    Some((used, last.min(0).checked_add(more)?))/' crates/film/src/mkv.rs
}
plant_film_mkv_index_unbounded() {
  # What the index takes is not counted.
  sed -i 's/^    \*room = room\.checked_sub(bytes)\.ok_or(Error::TooLarge)?;$/    *room = room.checked_sub(bytes.min(1)).ok_or(Error::TooLarge)?;/' crates/film/src/line.rs
}
plant_film_mkv_by_how_much_is_given() {
  # The head of a block that is longer than what is given at once is taken for damage.
  sed -i 's/^            self\.keep = Some(Keep { id: id::BLOCK, from: begins, end: to });$/            self.at = to.max(end);/' crates/film/src/mkv.rs
}
plant_film_edit_ignored() {
  # Sound and picture begin where their tables do, and not where the film says.
  sed -i 's/^    late\.saturating_sub(from)$/    late.saturating_sub(from.min(0))/' crates/film/src/mp4.rs
}
plant_film_moments_not_grouped() {
  # Each moment of sound is a sample: millions of them.
  sed -i 's/^        if !are_moments || self\.shifts\.is_some() {$/        if are_moments || self.shifts.is_some() {/' crates/film/src/tables.rs
}
plant_film_fragment_pushed_late() {
  # A fragment that begins before the last one ended is moved after it, and with it all that follow.
  sed -i 's/^                own\.clock = time;$/                own.clock = time.max(own.ends);/' crates/film/src/mp4.rs
}
plant_film_run_of_any_number() {
  sed -i 's/^        if count > room {$/        if count > room.max(1 << 33) {/' crates/film/src/mp4.rs
}
plant_film_past_the_end() {
  # A frame that the file does not hold to its end is one like the others.
  sed -i 's/^            if ends > length {$/            if begins > length {/' crates/film/src/ivf.rs
}
plant_film_index_unbounded() {
  sed -i 's/^            let allowed = most\.checked_div(.*$/            let allowed = most.max(1 << 24);/' crates/film/src/ivf.rs
}
plant_film_fields_apart() {
  # The second field of a frame is a picture of its own.
  sed -i 's/^                    own\.is_pair = true;$/                    own.is_pair = own.lines == 3;/' crates/film/src/pictures.rs
  sed -i '/^                    own\.is_pair = own\.lines == 3;$/{n;s/return Ok(());/own.is_repeated = false;/}' crates/film/src/pictures.rs
}
plant_film_gap_searched() {
  # What lies between packets is taken for the next one's.
  sed -i 's/^                    let gap = step\.saturating_sub(PACKET);$/                    let gap = step.saturating_sub(step);/' crates/film/src/packets.rs
}
plant_film_times_that_jump() {
  # A clock that begins anew ahead of the last is believed, and the film stands still for hours.
  sed -i 's/ <= FAR;$/ <= ROUND;/' crates/film/src/packed.rs
}
plant_film_late_time_unheard() {
  # Pictures before the first time are counted from 0, and there they stay.
  sed -i 's/^            own\.shown = own\.shown\.saturating_add(by);$/            own.shown = own.shown.saturating_add(by.min(0));/' crates/film/src/packed.rs
}
plant_film_list_too_late() {
  # What comes before the list of streams is lost.
  sed -i 's/^                self\.at = first;$/                self.at = self.at.max(first);/' crates/film/src/packets.rs
}
plant_film_order_by_kind_alone() {
  # Of H.264, no picture is waited for that is shown before one that was stored earlier.
  sed -i 's/^            for _ in late\.\.waiting {$/            for _ in late.wrapping_div(64)..waiting {/' crates/film/src/packed.rs
}
plant_film_led_by_what_is_missing() {
  # From a place on, also pictures are given that are made of one before it.
  sed -i 's/ if turn > first => self\.landing,$/ if turn != first => self.landing,/' crates/film/src/packed.rs
}
plant_film_begin_too_late() {
  # Where to begin is only the last place before a sample, also if it is made of what comes before that.
  sed -i 's/^        let is_led = shown(number) < shown(begin);$/        let is_led = shown(number).is_none();/' crates/film/src/lib.rs
}
plant_film_codec_by_the_pieces() {
  # Which codec a stream is of depends on how much of it is read at once.
  sed -i 's/self\.mpeg\.is_some() \&\& self\.coded\.is_some())$/self.mpeg.is_some() \&\& self.coded.is_none())/' crates/film/src/packed.rs
}
plant_film_rate_believed() {
  # Pictures without a time stay where a wrong rate has put them.
  sed -i 's/filter(|_| self\.untold > 1) else/filter(|_| self.untold > 1 << 30) else/' crates/film/src/packed.rs
}
plant_film_parameters_uncounted() {
  sed -i 's/^            let more = scan\.more();$/            let more = scan.more().wrapping_shr(30);/' crates/film/src/packed.rs
}
plant_h264_never_entered_untold() {
  # A film that says nowhere but at its beginning that it can be entered cannot be.
  sed -i 's/ || own\.is_own \&\& self\.untold > UNTOLD,$/ || own.is_own \&\& self.untold > UNTOLD << 20,/' crates/h264/src/heads.rs
}
plant_reel_frames_told_late() {
  # A frame is told of once it is no longer wanted.
  sed -i 's/^\( *\)each(count);$/\1each(count.saturating_sub(1));/' crates/reel/src/crew.rs
}
plant_film_packed_index_unbounded() {
  sed -i 's/^        \*room = room\.checked_sub(bytes)\.ok_or(Error::TooLarge)?;$/        *room = room.saturating_sub(bytes);/' crates/film/src/packed.rs
}
plant_lzw_string_shifted() {
  # A string's place in the output is one byte late.
  sed -i 's/^        start = out\.pos;$/        start = out.pos.wrapping_add(1);/' crates/lzw/src/lib.rs
}
plant_png_refused_work_counted() {
  # What the PNG in an icon asked for and did not get counts as done, so nothing is left for a smaller one.
  sed -i 's/^            self\.max = self\.spent;$/            self.spent = spent;/' crates/png/src/lib.rs
}
plant_jxl_bands_counted_each() {
  # How many bands a table of steps has is read for each colour, though it is said once for all three: what comes after is wrong.
  sed -i 's/^    Ok(\[Bands::read(bits, count)?, Bands::read(bits, count)?, Bands::read(bits, count)?\])$/    let first = Bands::read(bits, count)?;\n    let again = crate::num::size(bits.read(4)?).wrapping_add(1);\n    Ok([first, Bands::read(bits, again)?, Bands::read(bits, again)?])/' crates/jxl/src/quant.rs
}
plant_heif_notes_of_another() {
  # The first notes are taken, whatever they are of.
  sed -i 's/found = found.or(is_free.then_some(id));/found = found.or((is_free || id > 0).then_some(id));/' crates/heif/src/notes.rs
}
plant_heif_notes_cut_off() {
  # Notes are given that are not all there.
  sed -i 's/    Ok(is_all.then_some(data))/    Ok((is_all || !data.is_empty()).then_some(data))/' crates/heif/src/notes.rs
}
plant_jxl_notes_damaged() {
  # Packed notes are given that are damaged.
  sed -i 's/        None => Ok(Some(own.data)),/        None | Some(Packed::Truncated) => Ok(Some(own.data)),/' crates/jxl/src/notes.rs
}
plant_png_deep_key_ignored() {
  # Of 16 bits, the colour that is not to be seen is known by its first sample only.
  sed -i 's/colours\.iter()\.zip(key)\.all(/colours.iter().zip(key).take(1).all(/' crates/png/src/pixels.rs
}
plant_tiff_exif_says_of_pixels() {
  # How pixels are stored is copied too.
  sed -i 's/own == Kind::Page \&\& !OF_PICTURE\.contains/own == Kind::Other \&\& !OF_PICTURE.contains/' crates/tiff/src/exif.rs
}
plant_tiff_deep_alpha_rounded_down() {
  # Colours of 16 bits are divided by alpha without rounding.
  sed -i 's/saturating_mul(65535)\.saturating_add(alpha \/ 2)/saturating_mul(65535).saturating_add(alpha \/ 4)/' crates/tiff/src/convert.rs
}
plant_jxl_part_numbers_kept() {
  # The last byte of the number of each part of a file in boxes is taken for data.
  sed -i 's/place.start.saturating_add(4).min(place.end)/place.start.saturating_add(3).min(place.end)/' crates/jxl/src/header.rs
}
plant_jxl_damage_unsaid() {
  # A part that cannot be read leaves a hole, and nothing says so.
  sed -i 's/^    missing\.damage(own\.is_err());$/    missing.damage(own.is_err() \&\& f.width == 0);/' crates/jxl/src/frame.rs
}
plant_jxl_small_whatever_is_wanted() {
  # A smaller picture is given where it is as high as is wanted, but not as wide.
  sed -i 's/^        let (wide, high) = wanted\.unwrap_or((u32::MAX, u32::MAX));$/        let (wide, high) = wanted.map_or((u32::MAX, u32::MAX), |(w, h)| (w.saturating_sub(1), h));/' crates/jxl/src/film.rs
}
plant_jxl_waves_folded_wrong() {
  # In a picture half as wide the fast waves are added to the slow ones they look like, where they are to be taken away.
  sed -i 's/^                \*slot = own \* cosine - far \* sine;$/                *slot = own * cosine + far * sine;/' crates/jxl/src/dct.rs
}
plant_jxl_colours_smaller_twice() {
  # In a smaller picture colours that have fewer samples lose as many again, and are doubled to be as large.
  sed -i 's/^        let (across, down) = times(own, by);$/        let (across, down) = times((own.0 \/ 99, 0), by);/; s/^    let done = by\.trailing_zeros();$/    let done = by.trailing_zeros() \/ 99;/' crates/jxl/src/frame.rs
  sed -i 's/^                let small_by = times(at(\&self\.halved, c), by);$/                let small_by = times((0, 0), by);/' crates/jxl/src/vardct.rs
}
plant_jxl_rows_seen_apart() {
  # Of a picture made some rows at a time, filters see nothing of the rows below.
  sed -i 's/^        let shown = if last { h } else { end\.saturating_sub(edge)\.saturating_mul(side) };$/        let shown = if last { h } else { end.saturating_mul(side) };/' crates/jxl/src/frame.rs
}
plant_jxl_all_samples_held() {
  # There is room for the samples of the whole picture, though only some rows are made at a time.
  sed -i 's/^    let most = grid\.blocks\.1\.min(of_group\.saturating_add(more));$/    let most = grid.blocks.1.max(more);/' crates/jxl/src/frame.rs
}
plant_jxl_table_one_off() {
  # Where one property says how a number is foretold, the leaf next to the right one is taken.
  sed -i 's/^                let place = property\.clamp(-REACH, REACH - 1)\.wrapping_add(REACH);$/                let place = property.wrapping_add(1).clamp(-REACH, REACH - 1).wrapping_add(REACH);/' crates/jxl/src/modular.rs
}
plant_jxl_time_in_ticks() {
  # A picture of a film is shown for as many milliseconds as there are ticks, however long a tick is.
  sed -i 's/^        let own = all\.saturating_add(ticks \/ 2)\.checked_div(ticks)\.unwrap_or(0);$/        let own = if all == 0 { ticks \/ u64::MAX } else { u64::from(count) };/' crates/jxl/src/header.rs
}
plant_jxl_ghost_of_the_one_before() {
  # The small picture that came before one picture of a film is taken for a part of the next.
  sed -i '/^        self\.kept\.fresh = None;$/d' crates/jxl/src/film.rs
}
plant_jxl_alpha_whole_among_eighths() {
  # Alpha is taken to be as large as the picture in the small one that comes before it.
  sed -i 's/^        let side = |v: u32| f\.side(v)\.div_ceil(size(up)\.max(1));$/        let side = |v: u32| size(v).div_ceil(size(up).max(1));/' crates/jxl/src/frame.rs
}
plant_avif_first_owners_only() {
  # Of the boxes that say what is said of items only the first is read, though some files have one for each.
  sed -i 's/^        all\.into_iter()\.find_map(|(_, data)| {$/        all.into_iter().take(1).find_map(|(_, data)| {/' crates/heif/src/file.rs
}
plant_avif_unknown_unsaid() {
  # What has to be known to show a picture, and is not, is not told.
  sed -i 's/^                said\.unknown |= which \& top > 0;$/                said.unknown |= which \& top > u32::from(u16::MAX);/' crates/heif/src/file.rs
}
plant_avif_turned_the_other_way() {
  # A quarter of a turn is with the clock.
  sed -i 's/^            b"irot" => self\.turns = u8::try_from(from\.small(1)? \& 3)\.ok()?,$/            b"irot" => self.turns = u8::try_from(from.small(1)?.wrapping_neg() \& 3).ok()?,/' crates/heif/src/file.rs
}
plant_threads_nobody_tests() {
  # A crate has the feature, and the gate builds and tests it without.
  sed -i '/^threaded=(/s/ paranoid-avif / /' check
}
plant_avif_missing_cell_unsaid() {
  # A frame of a grid that cannot be read is left out, and nothing says so.
  sed -i 's/^\( *\)missing\.unread(error);$/\1missing.damage(width == 0);/' crates/heif/src/make.rs
}
plant_avif_early_whatever_it_cost() {
  # A frame read on a thread is taken though there is less work left than it was.
  sed -i 's/^        \*work <= limits\.max_work \&\& !why/        *work < u64::MAX \&\& !why/' crates/heif/src/make.rs
}
plant_avif_bands_one_row_off() {
  # Each band of rows but the first begins with the row after its own.
  sed -i 's/^            bands\.push((i\.saturating_mul(rows), out, false));$/            bands.push((i.saturating_mul(rows).saturating_add(i.min(1)), out, false));/' crates/heif/src/lib.rs
}
plant_avif_threads_for_frames_without_end() {
  # Threads are begun for every frame a grid says it has, be they 65,536.
  sed -i 's/^    if all > MOST_EARLY { 1 } else { threads\.max(1) }$/    if all \/ 99 > MOST_EARLY { 1 } else { threads.max(1) }/' crates/heif/src/make.rs
}
plant_av1_tiles_in_turn_only() {
  # Tiles are never read at once: all is as it was, and takes as long as with one thread.
  sed -i 's/^    if threads < 2 || !in_rows /    if threads < 99 || !in_rows /' crates/av1/src/apart.rs
}
plant_av1_apart_mends_lost() {
  # How a tile's squares are mended stays with the tile.
  sed -i 's/^            if \*from != Mend::None {$/            if *from != Mend::None \&\& *to != Mend::None {/' crates/av1/src/tile.rs
}
plant_av1_apart_codes_lost() {
  # The next frame begins as if the last tile had left nothing.
  sed -i 's/^            let last = frame\.codes_last\.is_some_and(|own| size(own) == number);$/            let last = frame.codes_last.is_some_and(|own| size(own) == number.wrapping_add(1));/' crates/av1/src/apart.rs
}
plant_av1_rows_on_one() {
  # There is never room to make rows of squares on more than one thread.
  sed -i 's/^    let mut rooms = rooms(threads, || Room::new(layout, own\.0)\.map(Some))?;$/    let mut rooms = rooms(threads.min(1), || Room::new(layout, own.0).map(Some))?;/' crates/av1/src/bands.rs
}
plant_av1_square_above_right_unseen() {
  # Of the row above only the square right above one is there when it is made.
  sed -i 's/^const AHEAD: usize = 2;$/const AHEAD: usize = 1;/' crates/av1/src/bands.rs
}
plant_av1_tail_not_taken() {
  # The last lines of the row above are not taken over for the filters.
  sed -i 's/^                plane\.samples\.iter_mut()\.zip(tail)\.for_each(|(slot, v)| \*slot = \*v);$/                plane.samples.iter_mut().zip(tail).take(0).for_each(|(slot, v)| *slot = *v);/' crates/av1/src/bands.rs
}
plant_av1_strips_seen_a_line_off() {
  # The line right before a strip that is mended is taken for both lines before it.
  sed -i 's/^                for y in \[top\.wrapping_sub(2), top\.wrapping_sub(1), end, last\] {$/                for y in [top.wrapping_sub(1), top.wrapping_sub(1), end, last] {/' crates/av1/src/bands.rs
}
plant_av1_in_one_go_too_early() {
  # A frame that is made in one go does not wait until those it is made of are read.
  sed -i 's/^        if job\.before\.is_none() \&\& !slot/        if !job.in_one \&\& !slot/' crates/av1/src/craft.rs
}
plant_av1_unfinished_is_damaged() {
  # A frame of which nothing is known yet, as it is still being made, counts as damaged.
  sed -i 's/own\.is_whole\.get() == Some(\&false);$/own.is_whole.get() != Some(\&true);/' crates/av1/src/obu.rs
}
plant_reel_left_piece_is_read() {
  # A piece that was left before its end counts as read.
  sed -i 's/map_or_else(Came::Failed, |is_all| Came::Piece(which, is_all))$/map_or_else(Came::Failed, |is_all| Came::Piece(which, is_all || which < 9))/' crates/reel/src/crew.rs
}
plant_av1_codes_of_pieces_lost() {
  # What the next frame begins with is lost, if tiles are read at once.
  sed -i 's/^            self\.codes = self\.codes\.take()\.or(own\.codes);$/            self.codes = self.codes.take().or(own.codes.filter(|_| self.in_one));/' crates/av1/src/craft.rs
}
plant_av1_left_tile_begins_anew() {
  # A tile that was left is gone on with as if its first row came next.
  sed -i 's/^            row: self\.row,$/            row: self.rows.0,/' crates/av1/src/tile.rs
}
plant_avif_film_threads_forgotten() {
  # A film asked for on threads is read on one, and only its colours are made on more.
  sed -i 's/^        Own { decoder: on_threads(own\.decoder, threads), \.\.own }$/        Own { decoder: on_threads(own.decoder, threads.min(1)), ..own }/' crates/avif/src/film.rs
}
plant_avif_threads_never_begun() {
  # There is never room for a thread: all is as it was, and takes as long as with one.
  sed -i 's/^    if !room(others\.len()) {$/    if !room(others.len()) || others.len() < 99 {/' crates/heif/src/parallel.rs
}
plant_avif_layers_unasked() {
  # The sharpest layer is shown whichever the file means.
  sed -i 's/^    Choice { point: said\.point, layer: said\.layer }$/    Choice { point: said.point, layer: None }/' crates/avif/src/frames.rs
}
plant_avif_film_parts_uneven() {
  # Each row of the table of parts is for one part too many.
  sed -i 's/is_some_and(|first| size(first) <= self\.part)/is_some_and(|first| size(first) < self.part)/' crates/heif/src/film.rs
}
plant_avif_film_work_uncounted() {
  # What a film's frames cost is not paid.
  sed -i 's/^        meter\.spend(own\.decoder\.spent()\.saturating_sub(before))?;$/        meter.spend(own.decoder.spent().min(before) \/ 1000)?;/' crates/avif/src/film.rs
}
plant_avif_film_plays_for_ever() {
  # A film that is to play once does not say so.
  sed -i 's/^        return Some(1);$/        return Some(0);/' crates/heif/src/film.rs
}
plant_heic_film_as_stored() {
  # Pictures of a film come in the order in which they are stored.
  sed -i 's/^        self\.turns\.sort_unstable();$/        self.turns.sort_unstable_by_key(|own| own.1);/' crates/heic/src/film.rs
}
plant_heic_film_early_shown() {
  # Pictures that are made of what comes before the film's first are shown, damaged as they are.
  sed -i 's/(!said\.shows || is_early)/(!said.shows \&\& is_early)/' crates/heic/src/film.rs
}
plant_heic_film_work_uncounted() {
  # What the pictures of a film cost is not paid.
  sed -i 's/^            let found = own\.run\.picture(number, data, &GO);$/&\n            let _spent = own.run.setup(\&NO_CONFIG);/' crates/heic/src/film.rs
}
plant_heic_lengths_of_two_bytes() {
  # How many bytes are before each unit is taken for 1 or 2, never more.
  sed -i 's/usize::try_from(own \& 3)/usize::try_from(own \& 1)/' crates/heic/src/frames.rs
}
plant_heic_colours_left_dark() {
  # Colours with fewer bits than light stay as they are, and are taken for half as strong.
  sed -i 's/Samples::Wide(own) if less > 0 =>/Samples::Wide(own) if less > 7 =>/' crates/heic/src/frames.rs
}
plant_heif_settings_unpaid() {
  # What is said of a frame is read for nothing.
  sed -i 's/^    let long = length(&data)\.saturating_add(length(said\.config\.unwrap_or_default()));$/    let long = length(\&data);/' crates/heif/src/make.rs
}
plant_heif_layers_the_other_way() {
  # The last picture is undermost.
  sed -i 's/^    for \&(id, place) in all {$/    for \&(id, place) in all.iter().rev() {/' crates/heif/src/derived.rs
}
plant_heif_place_before_the_first_lost() {
  # Places are taken to be 0 or more.
  sed -i 's/u16::try_from(v)\.ok()?\.cast_signed()\.into()/u16::try_from(v).ok()?.into()/' crates/heif/src/derived.rs
}
plant_heif_layers_unpaid() {
  # The pixels of each picture laid over others are hardly paid for.
  sed -i 's/pixels\.saturating_mul(PIXEL_WORK\.saturating_add(PUT_WORK))/pixels.min(PIXEL_WORK.saturating_add(PUT_WORK))/' crates/heif/src/derived.rs
}
plant_heif_other_kind_unsaid() {
  # Another picture than the one the file means is shown, and called whole.
  sed -i 's/^                own\.other = kind\.is_some();$/                own.other = false;/' crates/heif/src/file.rs
}
plant_vp9_damage_unsaid() {
  # A tile that ends before all is read is called whole.
  sed -i '/^ *self\.is_there \&= !self\.bools\.is_over();$/d' crates/vp9/src/tile.rs
}
plant_vp9_doubt_not_handed_on() {
  # A picture made of what may be missing is called complete.
  sed -i 's/own\.complete \&= !entry\.doubt;/own.complete \&= true;/' crates/vp9/src/run.rs
}
plant_vp9_frames_free() {
  # A frame costs nothing but for its samples and bytes.
  sed -i 's/^const FRAME_WORK: u64 = 20_000;/const FRAME_WORK: u64 = 0;/' crates/vp9/src/lib.rs
}
plant_vp9_scaled_without_part() {
  # Where a block begins in a frame of another size is taken to whole samples.
  sed -i 's/wrapping_mul(16)) \& 15;/wrapping_mul(16)) \& 7;/' crates/vp9/src/inter.rs
}
plant_vp9_learned_too_fast() {
  # Probabilities follow what was read a little more than they should.
  sed -i 's/^const NUMBERS_PACE: Pace = Pace { enough: 24, most: 112 };/const NUMBERS_PACE: Pace = Pace { enough: 24, most: 113 };/' crates/vp9/src/codes.rs
}
plant_vp9_last_colours_too_wide() {
  # The last edge of halved colours is filtered as far as any.
  sed -i 's/if is_last(across) { far\.min(1) }/if is_last(across) { far.min(2) }/' crates/vp9/src/edges.rs
}
plant_vp9_segments_forgotten() {
  # Which segment a block was of is not kept for later frames.
  sed -i 's/^            self\.parts = Some(number);$/            self.parts = None;/' crates/vp9/src/run.rs
}
plant_vp9_tail_bits_shifted() {
  # The bits of the largest numbers begin one too early where samples have more than 8.
  sed -i 's/let more = 12usize\.saturating_sub/let more = 11usize.saturating_sub/' crates/vp9/src/tile.rs
}
plant_vp9_frame_read_twice() {
  # Making a frame that was only just read costs as much as if it were read again.
  sed -i 's/number(at) == own\.checked_add(1))$/number(at) == own.checked_add(3))/' crates/reel/src/crew.rs
}
plant_vp9_block_cut_at_a_band() {
  # Of a block in two rows of another frame only the part in the first is made.
  sed -i 's/^                first = first\.wrapping_add(high);$/                first = first.max(around.1).max(high);/' crates/vp9/src/inter.rs
}
plant_vp9_middle_filter_left_out() {
  # Where some samples of an edge are filtered as far as any, the others are filtered as if they were not flat.
  sed -i 's/^    if flatter != flat {$/    if !is_any(\&flatter) {/' crates/vp9/src/edges.rs
}
plant_vp9_cut_eights_filtered() {
  # Edges in the middle of eight samples of colours are filtered too where the frame ends in them.
  sed -i 's/\&\& x\.wrapping_add(1) >= self\.eights\.0;/\&\& x.wrapping_sub(1) >= self.eights.0;/' crates/vp9/src/edges.rs
}
plant_dv_emphasis_turned() {
  # Tapes for the home are said to have louder high tones if they have not.
  sed -i 's/kind\.wrapping_shr(6) == 1$/kind.wrapping_shr(6) == 3/' crates/dv/src/sound.rs
}
plant_vp8_damage_unsaid() {
  # A part that ends before all is read is called whole.
  sed -i 's/(any, is_whole) = (false, false);/(any, is_whole) = (false, true);/' crates/vp8/src/make.rs
}
plant_vp8_doubt_not_handed_on() {
  # A picture made of what may be missing is called complete.
  sed -i 's/own\.complete \&= !entry\.doubt;/own.complete \&= true;/' crates/vp8/src/run.rs
}
plant_vp8_frames_free() {
  # A frame costs nothing but for its samples and bytes.
  sed -i 's/^const FRAME_WORK: u64 = 4_000;/const FRAME_WORK: u64 = 0;/' crates/vp8/src/lib.rs
}
plant_vp8_both_swapped() {
  # The golden frame and the other change places, as they do not in libvpx.
  sed -i 's/^        2 => moves\[2\],$/        2 => 2,/' crates/vp8/src/header.rs
}
plant_vp8_step_held_once() {
  # How coarse a part is, is held to what there is only once all is added.
  sed -i '/^ *let own = own\.clamp(0, COARSEST);$/d' crates/vp8/src/left.rs
}
plant_vp8_corners_smoothed() {
  # What is more than a corner between squares is changed as if it were none.
  sed -i 's/let few = if WIDE { off \& sharp } else { off };/let few = off;/' crates/vp8/src/smooth.rs
}
plant_hevc_damage_unsaid() {
  # A picture whose squares are all there is called whole, though one of its slices was damaged.
  sed -i 's/^        let is_whole = self\.wrong\.is_none() \&\& /        let is_whole = /' crates/hevc/src/picture.rs
}
plant_hevc_older_sequence_used() {
  # A sequence that cannot be read leaves the one before it as it is.
  sed -i '/^                    sequences\.fill(None);$/d' crates/hevc/src/lib.rs
}
plant_hevc_colours_too_coarse() {
  # Steps of whole colours are not kept to 51, as in libde265 1.0.16, which therefore does not show it.
  sed -i 's/^        _ if !halved => step\.min(51),$/        _ if !halved => step,/' crates/hevc/src/edges.rs
}
plant_hevc_sizes_a_step_late() {
  # How large numbers are is taken for larger one too late.
  sed -i 's/if rest >= 3i32\.wrapping_shl(kept_rice)/if rest > 3i32.wrapping_shl(kept_rice)/' crates/hevc/src/residual.rs
}
plant_hevc_offsets_over_slices() {
  # Offsets look at the other side of an edge of slices that filters stop at.
  sed -i 's/later\.is_none_or(|own| own\.across)/later.is_some()/' crates/hevc/src/offsets.rs
}
plant_hevc_strong_edges_everywhere() {
  # A side counts as flat only when it is flatter than it has to be.
  sed -i 's/< flat\.wrapping_shr(2)$/< flat.wrapping_shr(3)/' crates/hevc/src/edges.rs
}
plant_hevc_samples_too_cheap() {
  # Work for the samples of a picture is not paid.
  sed -i 's/^const SAMPLE_WORK: u64 = 50;/const SAMPLE_WORK: u64 = 5;/' crates/hevc/src/lib.rs
}
plant_hevc_vectors_as_if_nearer() {
  # A vector to a picture further off is made to fit from the wrong of the two distances.
  sed -i 's/by\.scaled(from, self\.made\.order\.wrapping_sub(target\.order))/by.scaled(from, other.order.wrapping_sub(target.order))/' crates/hevc/src/vectors.rs
}
plant_hevc_mean_rounded_down() {
  # Where a block is the mean of two others a half is rounded down.
  sed -i 's/^            let half = 1i16\.wrapping_shl(shift);$/            let half = 1i16.wrapping_shl(shift).wrapping_sub(1);/' crates/hevc/src/blend.rs
}
plant_hevc_doubt_not_handed_on() {
  # A picture that is made of one that is missing is called whole.
  sed -i 's/== Some(&true) && !entry\.doubt;/== Some(\&true) \&\& !entry.is_hidden;/' crates/hevc/src/run.rs
}
plant_reel_begun_twice() {
  # A picture that was begun at an earlier call, and is done by now, is begun again.
  sed -i '/^        self\.opened = self\.opened\.max(self\.turn);$/d' crates/reel/src/crew.rs
}
plant_reel_ahead_for_nothing() {
  # Pictures that are begun ahead of their time are not counted among those that are held.
  sed -i 's/pixels: board\.pixels() };$/pixels: 0 };/' crates/reel/src/crew.rs
}
plant_reel_free_ahead() {
  # What was done ahead of its time is not paid for.
  sed -i 's/^\( *\)let paid = self\.paid\.saturating_add(paid);$/\1let is_new = u64::from(self.opened <= self.turn);\n\1let paid = self.paid.saturating_add(paid.wrapping_mul(is_new));/' crates/reel/src/crew.rs
}
plant_h264_start_code_between_pieces() {
  # Two zeros at the end of a piece, and what comes after them in the next one, are not seen.
  sed -i 's/near\.get(\.\.34)/near.get(..33)/; s/near\.len() < 34/near.len() < 33/' crates/h264/src/bits.rs
}
plant_h264_second_colour_as_first() {
  # Both colours are smoothed by the limits of the first.
  sed -i 's/^        \[0usize, 1, 2\]\.map(|kind| self\.limits(kind, blocks, way))$/        [0usize, 1, 1].map(|kind| self.limits(kind, blocks, way))/' crates/h264/src/edges.rs
}
plant_h264_four_as_one() {
  # An edge between two blocks has one strength, if only one of them is the same all over.
  sed -i 's/if is_plain(one) && is_plain(other) {/if is_plain(one) || is_plain(other) {/' crates/h264/src/edges.rs
}
plant_hevc_bands_from_the_first() {
  # Of a block that lies in two bands the second part is taken a line too high.
  sed -i 's/let next = y\.wrapping_add(count);/let next = y.wrapping_add(count).wrapping_sub(1);/' crates/hevc/src/blend.rs
}
plant_hevc_row_of_another() {
  # A picture that lies where it was decoded has its rows from the first that is stored, and not from the first that is shown.
  sed -i 's/(y\.saturating_add(own\.above), own\.left/(y.saturating_sub(own.above), own.left/' crates/hevc/src/lib.rs
}
plant_hevc_slices_begin_elsewhere() {
  # Bytes that are only there as guards are left out where it is told where a slice's squares begin.
  sed -i 's/^        let skip = UNIT_HEAD\.saturating_add(bits\.next_byte())\.saturating_add(guards);$/        let skip = UNIT_HEAD.saturating_add(bits.next_byte());/' crates/hevc/src/coded.rs
}
plant_hevc_slices_lie_elsewhere() {
  # Where a unit lies is told without what tells where it begins.
  sed -i 's/^            let from = data\.len()\.saturating_sub(left\.len())\.saturating_add(before);$/            let from = data.len().saturating_sub(left.len()).saturating_add(before.min(3));/' crates/hevc/src/coded.rs
}
plant_hevc_sets_too_long() {
  # What is told of the pictures that are held is said to be a bit longer than it is.
  sed -i 's/^        own\.marks\.near = bits\.at()\.saturating_sub(from);$/        own.marks.near = bits.at().saturating_sub(from).saturating_add(1);/' crates/hevc/src/slice.rs
}
plant_film_hevc_unasked() {
  # The feature is on unless it is turned off, so that every player has the codec in it.
  sed -i 's/^hevc = \["dep:paranoid-hevc"\]$/default = ["hevc"]\n&/' crates/film/Cargo.toml
}
plant_av1_two_colours_wide() {
  # Two columns or rows of colours of a palette are kept as two, not four: what comes after them is read wrong.
  sed -i 's/^                let more = if side < 4 { 2 } else { 0 };$/                let more = if side < 2 { 2 } else { 0 };/' crates/av1/src/tile.rs
}
plant_av1_damage_unsaid() {
  # One whole tile is enough to call a picture whole.
  sed -i 's/whole &= tile\.decode();$/whole |= tile.decode();/' crates/av1/src/obu.rs
}
plant_av1_vectors_cut_short() {
  # Blocks of other frames are taken from a sample or more nearer the edge than they are.
  sed -i 's/^const OUTSIDE: i32 = 128;/const OUTSIDE: i32 = 120;/' crates/av1/src/vectors.rs
}
plant_av1_neighbours_too_near() {
  # How neighbours moved does not count where it is a little different.
  sed -i 's/^const NEIGHBOUR_FAR: i32 = 256;/const NEIGHBOUR_FAR: i32 = 100;/' crates/av1/src/inter.rs
}
plant_av1_warps_refused() {
  # A block that slants less than it may is moved as if it did not.
  sed -i 's/far(across, 7) < most/far(across, 4) < most/' crates/av1/src/inter.rs
}
plant_av1_filter_of_long_blocks() {
  # Narrow blocks have the filter of others.
  sed -i 's/^        1 if side <= 4 => 5,$/        1 if side <= 2 => 5,/' crates/av1/src/inter.rs
}
plant_av1_held_uncounted() {
  # Of the frames held for others only the last counts.
  sed -i 's/others\.fold(\(pixels(.*)\), u64::saturating_add)$/others.fold(\1, |_all, own| own)/' crates/av1/src/obu.rs
}
plant_av1_holes_for_a_whole() {
  # A sharper picture is shown however little of it there is.
  sed -i 's/if own\.is_some() \&\& whole(found) \&\& !whole(own) {/if own.is_some() \&\& whole(found) \&\& found == own {/' crates/av1/src/obu.rs
}
plant_av1_two_formats() {
  # A picture goes on with frames of another format, which the probe and the decoder take differently.
  sed -i 's/^        if shown {$/        if shown \&\& data.is_empty() {/' crates/av1/src/obu.rs
}
plant_av1_lost_frame_unsaid() {
  # Frames made of an old one, for the one that took its place could not be read, are called whole.
  sed -i 's/own\.is_whole = OnceLock::from(false));$/own.is_whole = OnceLock::from(true));/' crates/av1/src/obu.rs
}
plant_av1_made_of_damage_unsaid() {
  # A frame made of damaged ones is called whole.
  sed -i 's/!used\.iter()\.flatten()\.any(is_damaged);$/!used.iter().flatten().take(0).any(is_damaged);/' crates/av1/src/obu.rs
}
plant_av1_end_not_seen() {
  # Blocks go on after the end of what there is, out of nothing.
  sed -i 's/^            if self\.broken || self\.symbols\.is_over() {$/            if self.broken || self.symbols.is_over() \&\& self.row == u32::MAX {/' crates/av1/src/tile.rs
}
plant_av1_next_picture_instead() {
  # A picture that comes after the first takes its place.
  sed -i 's/^                TIME if found\.is_some() || now\.is_some() => break,$/                TIME if found.is_none() \&\& now.is_some() => break,/' crates/av1/src/obu.rs
}
plant_av1_refused_uncounted() {
  # The numbers of all samples after it are one less than the caller's.
  sed -i 's/^        let paid = spend(&mut self\.work, self\.limits, bytes(data));$/        let paid = Ok::<(), Error>(spend(\&mut self.work, self.limits, bytes(data))?);/' crates/av1/src/run.rs
}
plant_av1_worth_not_heard() {
  # What the caller wants to keep is not looked at.
  sed -i 's/let own = |own| worth(self\.film\.sample(own));/let own = |own| worth(self.film.sample(own)).min(1);/' crates/av1/src/run.rs
}
plant_av1_samples_past_16_bits() {
  # What a sharp filter makes of deep samples goes round.
  sed -i 's/less: if two { LESS } else { 0 },/less: if two { LESS \/ 8 } else { 0 },/' crates/av1/src/inter.rs
}
plant_av1_unsound_unsaid() {
  # What comes after a sample that is lost is called sound.
  sed -i 's/\.is_some_and(|own| !own\.doubt);$/.is_some_and(|own| own.long > 0);/' crates/av1/src/run.rs
}
plant_av1_vectors_of_ten_bits_low() {
  # Of samples of ten bits the upper two are filtered with the lower eight, for which there is no room.
  sed -i 's/^            deep: depth > 8,$/            deep: depth > 10,/' crates/av1/src/inter.rs
}
plant_dds_solid_squares_clear() {
  # The colours of BC2 and BC3 may be nothing, as BC1's may.
  sed -i 's/^    let between = if first > second || solid {$/    let between = if first > second || !solid {/' crates/dds/src/blocks.rs
}
plant_dds_ends_share_no_bit() {
  # Each end of BC7's second way has a bit of its own, and not each two.
  sed -i 's/^                if i == 1 \&\& way\.more == More::Each {$/                if i == 1 \&\& way.more != More::None {/' crates/dds/src/blocks.rs
}
plant_dds_smaller_sizes_flat() {
  # A volume's layers are not counted before its next size.
  sed -i 's/^            at\.saturating_add(own\.saturating_mul(deep))$/            at.saturating_add(own.saturating_mul(deep.min(1)))/' crates/dds/src/lib.rs
}
plant_exr_lost_places_not_searched() {
  # A file whose list of places was never written is searched from the wrong place, and shown as nothing.
  sed -i 's/^        let mut at = self\.document\.pieces;$/        let mut at = self.document.pieces.saturating_mul(2);/' crates/exr/src/paint.rs
}
plant_exr_damaged_code_refuses_all() {
  # One piece whose code is damaged is the end of the whole picture.
  sed -i 's/^    let Some(code) = Code::read(&mut bits, least, most)? else { return Ok(false) };$/    let code = Code::read(\&mut bits, least, most)?.ok_or(Error::OutOfMemory)?;/' crates/exr/src/piz.rs
}
plant_exr_alpha_left_in() {
  # What is mixed with alpha is mixed once more, and not taken out.
  sed -i 's|a < 1\.0 { 1\.0 / a }|a < 1.0 { 1.0 * a }|' crates/exr/src/paint.rs
}
plant_exr_wave_always_small() {
  # Values of all 16 bits are unwaved as if they had fewer.
  sed -i 's/^            if count <= 1 << 14 {$/            if count <= 1 << 17 {/' crates/exr/src/piz.rs
}
plant_exr_runs_of_nothing_ignored() {
  sed -i 's/^            at = at\.saturating_add(if count == 0 { 64 } else { count });$/            at = at.saturating_add(count.max(1));/' crates/exr/src/dwa.rs
}
plant_exr_layer_before_picture() {
  # A layer is shown though a later part has the picture itself.
  sed -i 's/^            if let Some(own) = colours(&part\.channels, b"") {$/            if let Some(own) = named(part, meter)? {/' crates/exr/src/paint.rs
}
plant_hdr_run_digits_forgotten() {
  # Each run is counted by itself, and long ones, which are said in several digits, come out short.
  sed -i 's/^            shift = shift\.saturating_add(8);$/            shift = shift.saturating_add(0);/' crates/hdr/src/rows.rs
}
plant_hdr_cut_row_keeps_last() {
  # A row that is cut short is shown with how bright the one before it was.
  sed -i 's/^        \*pixel = \[0; 4\];$/        pixel[0] = 0;/' crates/hdr/src/rows.rs
}
plant_light_no_number_is_white() {
  sed -i 's/(v \* self\.by)\.min(BRIGHTEST) } else { 0\.0 };$/(v * self.by).min(BRIGHTEST) } else { 1.0 };/' crates/pixels/src/light.rs
}
plant_light_white_moves() {
  # Colours of another white are brought away from that of sRGB.
  sed -i 's|scaled(EYE, \[r2 / r, g2 / g, b2 / b\])|scaled(EYE, [r / r2, g / g2, b / b2])|' crates/pixels/src/light.rs
}
plant_xcf_lowest_layer_in_its_mode() {
  # Every layer is taken for the lowest, which is shown as it is, and no mode is used.
  sed -i 's/^            let first = std::mem::replace(bare, false);$/            let first = std::mem::replace(bare, true);/' crates/xcf/src/paint.rs
}
plant_xcf_effects_are_damage() {
  # A sound file with an effect on a layer is called damaged.
  sed -i 's/^    const LEFT_OUT: Self = Self { left_out: true, \.\.Self::NOTHING };$/    const LEFT_OUT: Self = Self { left_out: false, ..Self::DAMAGED };/' crates/xcf/src/missing.rs
}
plant_xcf_mask_not_used() {
  sed -i 's/^                11 => masked = value != Some(0),$/                11 => masked = value == Some(2),/' crates/xcf/src/file.rs
}
plant_xcf_effects_not_said() {
  # A layer with an effect on it is shown without it, and nobody is told.
  sed -i 's/^const EFFECTS: u32 = 20;$/const EFFECTS: u32 = 99;/' crates/xcf/src/file.rs
}
plant_xcf_groups_without_end() {
  # A small file may ask for gigabytes to work in.
  sed -i 's/^const MAX_ROOM: usize = 1 << 24;$/const MAX_ROOM: usize = 1 << 40;/' crates/xcf/src/paint.rs
}
plant_xcf_early_bands_unpaid() {
  # A band made on a thread is taken without its work being counted.
  sed -i 's/^            && painter\.meter\.spend(spent)\.is_ok()$/            \&\& spent > 0/' crates/xcf/src/paint.rs
}
plant_xcf_half_a_band_shown() {
  # Where the work ends, what threads made beyond it stays.
  sed -i 's/^                out\.get_mut(done\.\.)\.unwrap_or_default()\.fill(0);$/                out.get_mut(done..).unwrap_or_default();/' crates/xcf/src/paint.rs
}
plant_xcf_alone_whatever_its_mode() {
  # A layer that is dissolved is shown as if it were not, if it is alone.
  sed -i 's/^            DISSOLVE => false,$/            DISSOLVE => true,/' crates/xcf/src/paint.rs
}
plant_xcf_profile_with_its_own_curve() {
  # The profile of a file that stores light says another curve than the picture has.
  sed -i 's/^        icc = Some(if document\.seen {$/        icc = Some(if document.seen || !own.is_empty() {/' crates/xcf/src/lib.rs
}
plant_psd_selection_taken_for_alpha() {
  # A selection someone kept beside the colours is taken for what the picture lets through.
  sed -i 's/^            return Some(count\.cast_signed() < 0);$/            return Some(count.cast_signed() != 0);/' crates/psd/src/parts.rs
}
plant_psd_white_left_in() {
  sed -i 's/^                    \*v = unmixed(\*v, alpha);$/                    *v = unmixed(*v, alpha | 255);/' crates/psd/src/colour.rs
}
plant_psd_blank_picture_shown() {
  # A file saved without its picture is shown as the blank one that is there instead.
  sed -i 's/^                0x421 => self\.picture = /                0x422 => self.picture = /' crates/psd/src/parts.rs
}
plant_raw_sensor_taken_for_picture() {
  # What a sensor saw, packed as a lossless JPEG, is taken for the picture.
  sed -i 's/^                0xC0\.\.=0xC2 => {$/                0xC0..=0xC3 => {/' crates/raw/src/lib.rs
}
plant_raw_small_preview_enough() {
  # A thumbnail in the structure is enough, and the large picture in a maker's own place is not looked for.
  sed -i 's/^const ENOUGH: u32 = 1000;$/const ENOUGH: u32 = 10;/' crates/raw/src/lib.rs
}
plant_raw_plain_tiff_claimed() {
  sed -i 's/^    search\.raw = raw;$/    search.raw = raw || first > 0;/' crates/raw/src/ifd.rs
}
plant_ico_blank_picture_shown() {
  # A bitmap of which there is only the header is a picture, and no other is tried.
  sed -i 's/filter(|pixels| !pixels\.is_empty())/filter(|pixels| pixels.len() < usize::MAX)/' crates/bmp/src/lib.rs
}
plant_ico_first_failure_final() {
  # When the best picture of an icon is damaged none is shown.
  sed -i 's/best(&info\.entries, wanted, &tried)/best(\&info.entries, wanted, \&[])/' crates/ico/src/lib.rs
}
plant_ico_smallest_not_covering() {
  # The picture for a size need cover it only one way.
  sed -i 's/entry\.width >= width \&\& entry\.height >= height;$/entry.width >= width || entry.height >= height;/' crates/ico/src/lib.rs
}
plant_bmp_short_palette_overrun() {
  # A palette goes on into the pixels when it is said to be longer than the room before them.
  sed -i 's/^            let room = pixels\.map_or(rest\.len(), |at| at\.saturating_sub(end))\.min(rest\.len());$/            let room = pixels.map_or(rest.len(), |_| rest.len()).min(rest.len());/' crates/bmp/src/header.rs
}
plant_bmp_mask_upside_down() {
  # An icon's mask is read from the top while its colours are from the bottom.
  sed -i '/^pub(crate) fn mask/,$s/{ rows\.next() } else { rows\.next_back() }/{ rows.next_back() } else { rows.next() }/' crates/bmp/src/pixels.rs
}
plant_tga_clear_picture_left_clear() {
  # A picture whose alpha nobody wrote is shown as nothing.
  sed -i '/^            Alpha::Unsaid if complete /s/pixel\[3\] == 0/pixel[3] == 9/' crates/tga/src/lib.rs
}
plant_tga_corner_ignored() {
  sed -i 's/^        if self\.from_right {$/        if self.from_right \&\& self.from_top {/' crates/tga/src/lib.rs
}
plant_pnm_levels_not_rounded() {
  # Samples are brought to eight bits by cutting off, not to the nearest.
  sed -i 's/^        let sum = v\.min(most)\.saturating_mul(255)\.saturating_add(most \/ 2);$/        let sum = v.min(most).saturating_mul(255).saturating_add(most \/ 200);/' crates/pnm/src/lib.rs
}
plant_pnm_cut_file_called_whole() {
  sed -i 's/^            pairs\.len() >= len$/            pairs.len() >= len \/ 2/' crates/pnm/src/lib.rs
}
plant_qoi_colours_misplaced() {
  # A colour seen is kept where another is looked for.
  sed -i 's/^            \.wrapping_add(a\.wrapping_mul(11));$/            .wrapping_add(a.wrapping_mul(13));/' crates/qoi/src/lib.rs
}
plant_qoi_cut_file_called_whole() {
  sed -i 's/^        let Some(&first) = data\.next() else { return false };$/        let Some(\&first) = data.next() else { return data.as_slice().is_empty() };/' crates/qoi/src/lib.rs
}
plant_webp_frames_past_the_end() {
  # The frames are looked for from the wrong place: bytes past the end the file says it has count.
  sed -i 's/^            end: chunks\.len()\.saturating_add(head\.len()),$/            end: data.len(),/' crates/webp/src/container.rs
}
plant_webp_level_nought_smoothed() {
  # A lossy frame that says its edges are not smoothed is smoothed by what its parts say.
  sed -i 's/^                if level == 0 {$/                if level < 0 {/' crates/webp/src/lossy.rs
}
plant_webp_corners_smoothed_wide() {
  # An edge that is a corner of the picture's own is smoothed as widely as any.
  sed -i 's/^        let sharp = i16::from(sharp)\.wrapping_neg();$/        let sharp = i16::from(sharp \&\& simple).wrapping_neg();/' crates/webp/src/lossy.rs
}
plant_webp_guess_off_by_one() {
  # One of the fourteen lossless guesses takes the wrong neighbour.
  sed -i 's/^        9 => row\.along(|_, t, r, _| average(t, r)),$/        9 => row.along(|l, t, _, _| average(t, l)),/' crates/webp/src/lossless.rs
}
plant_webp_end_not_seen() {
  # What is read past the end of lossless data is taken for data.
  sed -i 's/^        self\.count < 0$/        self.count < i32::MIN + 1/' crates/webp/src/bits.rs
}
plant_webp_tables_without_end() {
  # Prefix codes may take as much memory as they are given bytes for.
  sed -i 's/^const MAX_ENTRIES: usize = 1 << 24;$/const MAX_ENTRIES: usize = 1 << 40;/' crates/webp/src/lossless.rs
}
plant_webp_pixels_unpaid() {
  # Lossless pixels are decoded, and put in their places, for nothing.
  sed -i 's/^const PIXEL_WORK: u64 = 12;$/const PIXEL_WORK: u64 = 12 >> 4;/' crates/webp/src/lossless.rs
  sed -i 's/^        meter\.each(count, 4)?;$/        meter.each(count, 4 >> 3)?;/' crates/webp/src/lib.rs
}
plant_svg_inherited_for_nothing() {
  # Dashes said once, far around, are read for each line for nothing.
  sed -i 's#^            self\.meter\.spend(read_work(list))?;$#            self.meter.spend(read_work(list) >> 20)?;#' crates/svg/src/draw.rs
}
plant_svg_light_is_cheap() {
  # A gradient mixed as light costs what any other does.
  sed -i 's#^const LIGHT_WORK: u64 = 100;$#const LIGHT_WORK: u64 = 100 >> 4;#' crates/svg/src/gradient.rs
}
plant_svg_tiles_grow() {
  # A pattern within a pattern is as large as that allows, not as the picture does.
  sed -i 's#self\.picture\.0)#self.side.0)#; s#self\.picture\.1)#self.side.1)#' crates/svg/src/paint.rs
}
plant_svg_text_without_end() {
  # One text may have as many characters as its work allows.
  sed -i 's#^const MAX_CHARS: usize = 1 << 20;$#const MAX_CHARS: usize = 1 << 40;#' crates/svg/src/text.rs
}
plant_webp_far_codes() {
  # Pixels whose codes lie all over the memory cost no more than others.
  sed -i 's#^        self\.meter\.each(count, far)?;$#        self.meter.each(count, far >> 20)?;#' crates/webp/src/lossless.rs
}
plant_webp_chunks_unpaid() {
  # Any number of chunks is walked for nothing.
  sed -i 's#^const BYTE_WORK: u64 = 1;$#const BYTE_WORK: u64 = 1 >> 1;#' crates/webp/src/container.rs
}
plant_webp_alpha_fades() {
  # Alpha that is not there is made up from what is.
  sed -i 's#samples\.chunks_mut(line)\.take(rows)#samples.chunks_mut(line).take(rows.max(height))#' crates/webp/src/container.rs
}
plant_gif_interlace_misordered() {
  sed -i 's/&\[(0, 8), (4, 8), (2, 4), (1, 2)\]/\&[(0, 8), (2, 4), (4, 8), (1, 2)]/' crates/gif/src/lib.rs
}
plant_gif_surplus_data_damages() {
  sed -i 's/^                paranoid_lzw::decode(&data, variant, count)$/                paranoid_lzw::decode(\&data, variant, count.saturating_add(1))/' crates/gif/src/lib.rs
}
plant_gif_pixels_unpaid() {
  sed -i 's/^const PIXEL_WORK: u64 = 6;$/const PIXEL_WORK: u64 = 6 >> 3;/' crates/gif/src/lib.rs
}
plant_gif_transparency_ignored() {
  sed -i 's/^            \*slot = \[0, 0, 0, 0\];$/            *slot = [0, 0, 0, 255];/' crates/gif/src/lib.rs
}
# CCITT (docs/plan.md §4.1e).
plant_ccitt_code_wrong() {
  # White runs of 20 and 21 exchanged: our encoder and decoder still agree, and libtiff does not.
  sed -i 's/"0001000",/"PLANT",/; s/"0010111",/"0001000",/; s/"PLANT",/"0010111",/' crates/ccitt/src/codes.rs
}
plant_ccitt_first_element_passed_over() {
  # An element above at the first pixel is taken for one the first code is already past.
  sed -i 's/b == a0 \&\& !start/b == a0 \&\& (!start || b == 0)/' crates/ccitt/src/lib.rs
}
plant_ccitt_rows_free() {
  sed -i 's/^const ROW_WORK: u64 = 16;$/const ROW_WORK: u64 = 16 >> 5;/' crates/ccitt/src/lib.rs
}
plant_ccitt_leftovers_made_rows() {
  # What is left of a damaged row is read as a row of its own, and moves the page.
  sed -i 's/ends == 0 \&\& self\.marks == Marks::Rows {/ends > 9 \&\& self.marks == Marks::Rows {/' crates/ccitt/src/lib.rs
}
plant_new_panic_site() {
  printf '\n#[must_use]\npub fn planted(v: &std::cell::RefCell<u8>) -> u8 {\n    let a = v.borrow_mut();\n    let b = v.borrow_mut();\n    a.wrapping_add(*b)\n}\n' >> crates/pixels/src/lib.rs
}
plant_tool_pin_without_review() {
  sed -i 's/^ARG PARANOID_TOOLS_REV=.*/ARG PARANOID_TOOLS_REV=0123456789abcdef0123456789abcdef01234567/' Dockerfile
}
plant_nul_hides_a_character() {
  # A NUL makes git, and once a checker, take the file for binary.
  printf '\n// planted \0 \xe2\x80\x8b here\n' >> crates/pixels/src/lib.rs
}
# TIFF (docs/plan.md §4.1f).
plant_tiff_order_ignored() {
  # Two-byte samples are read in one order whatever the file says.
  sed -i 's/^        if self\.little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }$/        if self.little { u16::from_le_bytes(b) } else { u16::from_ne_bytes(b) }/' crates/tiff/src/ifd.rs
}
plant_tiff_alpha_left_in() {
  sed -i 's/^        if self\.layout\.alpha == Some(Alpha { associated: true }) {$/        if self.layout.alpha == Some(Alpha { associated: false }) {/' crates/tiff/src/convert.rs
}
plant_tiff_checksum_unread() {
  sed -i 's/^        problem => Ok((decoded\.data, problem\.is_none())),$/        problem => Ok((decoded.data, problem != Some(paranoid_inflate::Error::Truncated))),/' crates/tiff/src/unpack.rs
}
plant_tiff_bytes_read_for_nothing() {
  # A strip's bytes cost nothing, so that many strips may name the same ones.
  sed -i 's/^const INPUT_WORK: u64 = 4;$/const INPUT_WORK: u64 = 4 >> 3;/' crates/tiff/src/unpack.rs
}
plant_tiff_missing_strip_unnoticed() {
  # (Packed or not: each has its line.)
  sed -i 's/^\( *let whole = .*\)data\.len() >= expected;$/\1data.len() <= expected;/' crates/tiff/src/unpack.rs
}
plant_bytes_pushed_unreserved() {
  # A Vec<u8> grows in code std holds compiled: once, no line of the inventory showed it.
  printf '\n/// Planted.\npub fn planted(v: &mut Vec<u8>) {\n    v.push(1);\n}\n' >> crates/tiff/src/lib.rs
}
plant_crate_without_panic_list() {
  sed -i '/^paranoid-tiff$/d' tools/panic-crates.txt
}
plant_lzw_table_cleared_whole() {
  # 64 KB cleared for every image, a pixel each though they be (2026-12-22, before it was pushed).
  sed -i 's/^    entries\.resize(codes_of(first_width), Entry::NONE);$/    entries.resize(codes_of(first_width).max(MAX_CODES), Entry::NONE);/' crates/lzw/src/lib.rs
}
plant_tiff_palette_in_planes() {
  # A palette's index beside another sample, in planes, is taken for red.
  sed -i 's/^    let planes = if layout\.planar \&\& !coloured {/    let planes = if layout.planar \&\& (!coloured || count > 1) {/' crates/tiff/src/convert.rs
}
# The gate's scope (tools/scope).
plant_scope_forgets_dependents() {
  sed -i 's/ --invert \([^ ]*\) --edges/ --depth 0 --package \1 --edges/' tools/scope
}
plant_scope_passes_over_an_unknown_path() {
  sed -i 's/^    \*) echo all ;;$/    *) ;;/' tools/scope
}
plant_scope_misses_what_a_test_reads() {
  sed -i 's/^    tools\/reference\/tiff\.c) echo paranoid-tiff ;;$/    tools\/reference\/tiff.c) ;;/' tools/scope
}
plant_scope_misses_another_crates_tests() {
  sed -i '/^    crates\/avif\/tests\/build\/\* | /d' tools/scope
}
# XML (docs/plan.md §4.1g).
plant_xml_entities_unasked() {
  sed -i 's/^        if parameter || !self\.options\.internal_entities {$/        if parameter {/' crates/xml/src/doctype.rs
}
plant_xml_empty_entities_free() {
  sed -i 's/^        let counted = text\.len()\.saturating_add(ENTITY_USE);$/        let counted = text.len().saturating_add(ENTITY_USE >> 8);/' crates/xml/src/reader.rs
}
plant_xml_scope_outlives_its_element() {
  sed -i 's/^            self\.bindings\.truncate(closed\.outside);$/            self.bindings.truncate(closed.outside.max(self.bindings.len()));/' crates/xml/src/reader.rs
}
plant_xml_twice_by_namespace_unseen() {
  sed -i 's/^\(        let (Bound::At(i), Bound::At(j)) = \)(a\.bound, b\.bound) else/\1(a.bound, Bound::None) else/' crates/xml/src/reader.rs
}
plant_xml_stops_uncharged() {
  sed -i 's/^            self\.spend(STOP_WORK)?;$/            self.spend(STOP_WORK >> 8)?;/' crates/xml/src/chars.rs crates/xml/src/reader.rs
}
# Vector drawing (docs/plan.md §4.1h).
plant_vector_passed_pixels_uncharged() {
  sed -i 's/^const PASSED_WORK: u64 = 4;$/const PASSED_WORK: u64 = 4 >> 3;/' crates/vector/src/fill.rs
}
plant_vector_inner_corner_cut() {
  # The inner side of a corner goes straight across: holes where lines are short.
  sed -i 's/^        if cross < 0\.0 {$/        if cross < -9.0 {/' crates/vector/src/stroke.rs
}
plant_vector_left_of_the_image_lost() {
  sed -i 's/^        put(sums, 0, single(out) \* way);$/        put(sums, 0, single(out) * way * 0.5);/' crates/vector/src/fill.rs
}
# SVG (docs/plan.md §4.1i).
plant_svg_use_loops() {
  sed -i 's/^        if self\.used\.contains(&target) {$/        if self.used.contains(\&target) \&\& self.used.len() > 99 {/' crates/svg/src/draw.rs
}
plant_svg_bomb_shows_nothing() {
  sed -i 's/^        Err(Error::WorkLimit) => drawing\.missing\.add(Missing::LIMITED),$/        Err(Error::WorkLimit) => return Err(Error::WorkLimit),/' crates/svg/src/draw.rs
}
plant_svg_specificity_ignored() {
  # Of two rules the later wins, however little its selector says.
  sed -i 's/^\( *\)let weight = (d\.important, 1, rule\.specificity);$/\1let weight = (d.important, 1, rule.specificity >> 31);/' crates/svg/src/css.rs
}
plant_font_row_unpaid() {
  # A row of a store costs nothing.
  sed -i 's/fuel.spend_usize(region_work).ok()?;/fuel.spend_usize(region_work.min(1)).ok()?;/' crates/font/src/vary.rs
}
plant_font_widths_unpaid() {
  # Whoever sets text does not pay for widths.
  sed -i 's/fuel.spend(most.saturating_sub(own.remaining()))?;/fuel.spend(most.saturating_sub(own.remaining()).min(1))?;/' crates/font/src/face.rs
}
plant_font_points_unpaid() {
  # Room is made for points before they are paid.
  sed -i 's/^        fuel.spend_usize(count.saturating_add(4))?;/        fuel.spend_usize(count.min(4))?;/' crates/font/src/truetype.rs
}
plant_font_private_again() {
  # Each font DICT may have a whole Private DICT of the largest size.
  sed -i 's/left.bytes = left.bytes.checked_sub/left.bytes = MAX_PRIVATE.checked_sub/' crates/font/src/cff.rs
}
plant_font_subrs_again() {
  # And all the subroutines there can be.
  sed -i 's/left.subrs = left.subrs.checked_sub/left.subrs = MAX_SUBRS.checked_sub/' crates/font/src/cff.rs
}
plant_font_nibble_passed() {
  # A nibble that stands for nothing is passed over.
  sed -i '/Nothing stands for it/,+1s/_ => return Err(Error::Malformed),/_ => {}/' crates/font/src/cff.rs
}
plant_font_points_nowhere() {
  # Points may be no numbers.
  sed -i 's/let near = |p: &Point| p.x.abs() <= FARTHEST/let near = |p: \&Point| p.x.abs() <= f64::INFINITY/' crates/font/src/cff.rs
}
plant_font_far_places() {
  # Glyphs may stand anywhere.
  sed -i 's/^const FARTHEST: i32 = 1 << 21;/const FARTHEST: i32 = i32::MAX;/' crates/font/src/layout.rs
}
plant_font_two_ways() {
  # A part that goes backward is done in a lookup that goes forward.
  sed -i 's/if depth == 0 \&\& lookup.is_backward => {/if depth == 0 || lookup.is_backward => {/' crates/font/src/apply.rs
}
plant_font_line_gap() {
  # A font may want its lines closer than they are high.
  sed -i 's/line_gap: line_gap.max(0),/line_gap,/' crates/font/src/face.rs
}
plant_svg_drawing_not_as_listed() {
  sed -i '/^shapes\/rect\/ch-values/d' crates/svg/tests/suite-differs.txt
}
plant_svg_gradient_links_unbounded() {
  sed -i 's/^const MAX_LINKS: usize = 32;$/const MAX_LINKS: usize = 32 << 6;/' crates/svg/src/paint.rs
}
plant_svg_gradient_ends_lost() {
  sed -i 's/^        let ends = \[whole(mixed(first)), whole(mixed(last))\];$/        let ends = [whole(mixed(last)), whole(mixed(last))];/' crates/svg/src/gradient.rs
}
plant_svg_link_called_damage() {
  # A sound drawing that links to a picture beside it is called damaged.
  sed -i '/^fn address/,/^}/s/return Ok(Err(Missing::LEFT_OUT))/return Ok(Err(Missing::DAMAGED))/' crates/svg/src/image.rs
}
plant_svg_undrawn_in_silence() {
  # A picture that cannot be had is left out, and the drawing called whole.
  sed -i '/^        let (width, height) = match self\.own_size/,/^        };$/s/self\.missing\.add(missing);/self.missing.add(missing.when(false));/' crates/svg/src/image.rs
}
plant_svg_clip_loops() {
  sed -i 's/^        if self\.within\.contains(&clip) {$/        if self.within.contains(\&clip) \&\& self.within.len() > 99 {/' crates/svg/src/apart.rs
}
plant_svg_clipped_twice() {
  # A layer's own painting is clipped by what the layer is clipped by.
  sed -i 's/^        let result = paint(self, &Place { clip: None, \.\.\*place });$/        let result = paint(self, \&Place { clip: through[0], ..*place });/' crates/svg/src/apart.rs
}
plant_svg_values_read_for_nothing() {
  # An element drawn often has its long values read again each time, and nothing is charged.
  sed -i 's/^        Ok(meter\.spend(length\.saturating_mul(VALUE_BYTE_WORK))?)$/        Ok(meter.spend(length.min(1).saturating_mul(VALUE_BYTE_WORK))?)/' crates/svg/src/css.rs
}
plant_svg_fonts_sought_for_nothing() {
  # The caller goes through all its fonts for each character that none has, for nothing.
  sed -i 's/^const WITH_WORK: u64 = 1 << 18;$/const WITH_WORK: u64 = 1 << 6;/' crates/svg/src/text.rs
}
plant_svg_missing_letters_in_silence() {
  # A letter no font has is left out, and the picture is called whole.
  sed -i '/^        if let Some(found) = glyph(self, other) {$/,/^        Ok(own/s/^        self\.missing\.add(Missing::LEFT_OUT);$/        self.missing.add(Missing::NOTHING);/' crates/svg/src/text.rs
}
plant_svg_matrix_costs_as_one() {
  # A filter's matrix of thousands of cells is charged as none.
  sed -i '/^        let each = count(matrix\.values\.len())/s/(PLAIN_WORK)/(0)/' crates/svg/src/effects.rs
}
plant_svg_filter_frame_unbounded() {
  # The frame a filter works on grows with the numbers in the file, not with the picture.
  sed -i 's/^        let most = (((high\.x - low\.x) \/ 2\.0)\.max(1\.0), ((high\.y - low\.y) \/ 2\.0)\.max(1\.0));$/        let most = (9000.0f64, 9000.0f64);/' crates/svg/src/filter.rs
}
plant_svg_filter_loops() {
  # An element shown by its own filter is filtered again, and again.
  sed -i 's/^            if self\.within\.contains(&element) {$/            if self.within.contains(\&element) \&\& self.within.len() > 99 {/' crates/svg/src/filter.rs
}
plant_svg_filter_keeps_all() {
  # Every picture a filter makes on its way is kept, however many.
  sed -i 's/^const MAX_HELD: usize = 24;$/const MAX_HELD: usize = 24_000;/' crates/svg/src/filter.rs
}
plant_svg_picture_read_again() {
  # A picture a drawing carries is decoded anew each time it is shown.
  sed -i 's/ kept\.of == of && kept\.wanted == wanted;$/ kept.of == of \&\& kept.wanted == (0, 0);/' crates/svg/src/image.rs
}
plant_svg_drawings_nest_free() {
  # A drawing carried within a drawing has nearly all the levels there are.
  sed -i 's/^            max_depth: self\.limits\.max_depth\.saturating_sub(place\.depth)\.saturating_sub(LEVELS),$/            max_depth: self.limits.max_depth.saturating_sub(place.depth \/ LEVELS),/' crates/svg/src/image.rs
}
plant_svg_tile_unbounded() {
  # A pattern's tile is made as large as the file says.
  sed -i 's/^            let most = most\.saturating_mul(2);$/            let most = most.saturating_mul(2000);/' crates/svg/src/paint.rs
}
plant_unicode_neighbours_as_changed() {
  # A stretch of text looks at what has become of the one beside it, not at what the text says of it.
  sed -i 's/self\.said\.get(i)\.copied()/self.level.get(i).copied()/' crates/unicode/src/bidi.rs
}
plant_unicode_table_altered() {
  # A table is changed by hand.
  sed -i 's/ (0x41, 0x300, 0xC0),/ (0x41, 0x300, 0xC1),/' crates/unicode/src/tables.rs
}
plant_unicode_flags_come_apart() {
  # Two flags beside each other are one word.
  sed -i 's/^            (L::RI, L::RI) => self\.half_flag, .*$/            (L::RI, L::RI) => true,/' crates/unicode/src/lines.rs
}
plant_unicode_currency_leaves_its_bracket() {
  # A sign before a bracket with a number in it may end a line.
  sed -i 's/^                \*slot = Break::No;$/                *slot = Break::May;/; s/^            \*slot = Break::No;$/            *slot = Break::May;/' crates/unicode/src/lines.rs
}
plant_font_lookups_nest_deep() {
  # A lookup that calls itself twice goes on far deeper than it may.
  sed -i 's/^const MAX_DEPTH: u8 = 6;$/const MAX_DEPTH: u8 = 60;/' crates/font/src/apply.rs
}
plant_font_grows_without_end() {
  # One glyph may become any number of them.
  sed -i 's/^        if len\.saturating_add(more) > self\.most {$/        if len.saturating_add(more) > self.most.saturating_mul(9999) {/' crates/font/src/apply.rs
}
# Fonts (docs/plan.md §4.1j).
plant_font_khmer_vowel_stays() {
  sed -i 's/^        } else if kind(items, i) == BEFORE {$/        } else if kind(items, i) == BEFORE \&\& below > 9 {/' crates/font/src/khmer.rs
}
plant_font_burmese_kinzi_ignored() {
  # `ng` over the next letter is taken for one before it.
  sed -i 's/^    let over = end >= 3 /    let over = end >= 99 /' crates/font/src/myanmar.rs
}
plant_font_universal_order_kept() {
  # Signs that are drawn before their letter stay where they are written.
  sed -i 's/^const DRAWN_BEFORE: Kinds = of(&\[24, 28\]);$/const DRAWN_BEFORE: Kinds = of(\&[28, 28]);/' crates/font/src/universal.rs
}
plant_font_sign_behind_its_consonant() {
  # A sign that is said after a consonant and written before it stays behind.
  sed -i 's/^                Side::Left => SIGN_BEFORE,$/                Side::Left => AFTER_POST,/' crates/font/src/indic.rs
}
plant_font_lone_sign_without_circle() {
  sed -i 's/^const BROKEN: usize = 5;$/const BROKEN: usize = 9;/' crates/font/src/indic.rs
}
plant_font_grammar_looks_for_nothing() {
  # What a syllable's rules look at in vain is not paid for.
  sed -i 's/^        fuel\.spend_usize(looked\.saturating_add(4))?;$/        fuel.spend_usize(looked.min(4))?;/' crates/font/src/indic.rs
}
plant_font_components_free() {
  # A glyph within a glyph costs nothing, so that eight deep multiply without end.
  sed -i 's/^        making\.fuel\.spend(GLYPH_FUEL)?;$/        making.fuel.spend(GLYPH_FUEL.min(u64::from(depth == 0)))?;/;s/^\( *\)    making\.fuel\.spend(1)?;$/\1    making.fuel.spend(0)?;/' crates/font/src/truetype.rs
}
plant_font_paints_cut_in_silence() {
  # Paints too deep within each other are left out, and the letter called whole.
  sed -i '/^        if depth >= MAX_DEPTH {$/,/^        }$/s/self\.complete = false;/self.complete \&= true;/' crates/font/src/picture.rs
}
plant_font_forms_not_followed() {
  # Points a form does not name stay where they are.
  sed -i 's/^                    follow_the_told(&own, &mut moved, &told, first, last);$/                    follow_the_told(\&own, \&mut moved, \&told, last, first);/' crates/font/src/vary.rs
}
plant_svg_wrong_value_hides_good() {
  # A value that is not known takes the place of one said before it.
  sed -i 's/^        Key::Fill | Key::Stroke => paint(value)\.is_some(),$/        Key::Fill | Key::Stroke => paint(value).is_some() || !value.is_empty(),/' crates/svg/src/style.rs
}
plant_vector_outlines_without_end() {
  # An outline may have as many points as there is work for.
  sed -i 's/^    pub const MAX_POINTS: usize = 1 << 22;$/    pub const MAX_POINTS: usize = 1 << 40;/' crates/vector/src/outline.rs
}
plant_vector_unseen_dashes_cut() {
  # Dashes far outside the picture are cut one by one.
  sed -i 's/^\( *\)if turns >= 1\.0 {$/\1if turns >= f64::MAX {/' crates/vector/src/outline.rs
}
plant_svg_wide_blur_spreads_more() {
  # A blur on a smaller copy does not allow for what making the copy and drawing it large blur too.
  sed -i 's/(spread - side \/ 4\.0)/(spread + side \/ 4.0)/' crates/svg/src/blur.rs
}
plant_svg_light_flatter_when_larger() {
  # The surface that is lit is as high in pixels however large it is drawn.
  sed -i 's/^\( *\)let height = light\.height \* frame\.upward();$/\1let height = light.height * frame.upward().min(1.0);/' crates/svg/src/filter.rs
}
plant_svg_values_without_end() {
  # A style may give a million elements everything, whatever memory that takes.
  sed -i 's/^const MAX_VALUES: usize = 1 << 22;$/const MAX_VALUES: usize = 1 << 40;/' crates/svg/src/css.rs
}
plant_vector_overlaps_added_up() {
  # A line that goes back over itself is drawn thicker at its edges.
  sed -i 's/^\( *\)if winding\.abs() > 1\.5 {$/\1if winding.abs() > 1.0e9 {/' crates/vector/src/fill.rs
}
plant_svg_layer_part_forgotten() {
  # What a layer puts on another is not noted as painted, so that groups within groups are lost.
  sed -i 's/^        self\.use_part(area);$/        self.use_part(Area { width: 0, height: 0, ..area });/' crates/svg/src/canvas.rs
}
plant_font_letter_after_a_gone_one_skipped() {
  # When a rule takes a glyph away, the one after it is passed over.
  sed -i 's/^            i = next\.unwrap_or(i\.saturating_add(1))\.max(i);$/            i = next.unwrap_or(0).max(i.saturating_add(1));/' crates/font/src/apply.rs
}
plant_font_marks_of_two_parts_joined() {
  # Marks on different parts of a ligature are made one.
  sed -i 's/^        \*apart = Some(passed);$/        *apart = Some(passed || i64::MAX > 0);/;s/^        Ok(passed)$/        Ok(true)/' crates/font/src/apply.rs
}
plant_font_bitmap_sizes_mixed_up() {
  # Of the sizes a font has pictures in the first is taken, not the largest.
  sed -i 's/^            if best\.as_ref()\.is_none_or(|(known, _)| high > \*known)$/            if best.as_ref().is_none_or(|(known, _)| high > *known \&\& *known == 0)/' crates/font/src/picture.rs
}
plant_svg_row_inside_lost() {
  # Where a shape covers pixels whole, one of each row is left out.
  sed -i 's/^        inside\.fill(colour);$/        inside.split_first_mut().map_or(\&mut [][..], |(_, rest)| rest).fill(colour);/' crates/svg/src/canvas.rs
}
plant_font_features_free() {
  # A font that names the same lookups over and over is gone through for nothing.
  sed -i '/^pub(crate) fn lookups($/,/^}$/s/^            fuel\.spend(4)?;$/            fuel.spend(0)?;/' crates/font/src/layout.rs
}
plant_font_accent_by_the_wrong_number() {
  sed -i 's/^        (193, 200, 124),$/        (193, 200, 125),/' crates/font/src/cff.rs
}
plant_font_too_many_arguments() {
  sed -i 's/^pub const MAX_STACK: usize = 48;$/pub const MAX_STACK: usize = 49;/' crates/font/src/cff.rs
}
plant_dct_factor_one_more() {
  # One factor of the transform is a little off.
  sed -i '0,/22725/s//22735/' crates/dct/src/lib.rs
}
plant_mpeg4_packets_left_unsaid() {
  # Damage that looks like macroblocks without data is not told.
  sed -i 's/ \&\& self\.find(0)\.is_none();$/;/' crates/mpeg4/src/blocks.rs
}
plant_mpeg4_times_believed() {
  # The length of a time is as the header says, whatever comes after it.
  sed -i 's/^\( *\)self\.time_bits = found\.unwrap_or(self\.time_bits);/\1self.time_bits = found.map_or(self.time_bits, |_| self.time_bits);/' crates/mpeg4/src/header.rs
}
plant_mpeg4_damage_not_handed_on() {
  # A picture that is made of a damaged one says that it is whole.
  sed -i 's/let whole = made\.whole \&\& !made\.lacks \&\& sound;/let whole = made.whole \&\& !made.lacks \&\& (sound || number < usize::MAX);/' crates/mpeg4/src/run.rs
}
plant_mpeg4_direct_from_the_first() {
  # The second motion of a picture between two is the first less the whole one, also where nothing is added: another rounding.
  sed -i 's/if delta == 0 { of(before\.wrapping_sub(all)) }/if delta == 9 { of(before.wrapping_sub(all)) }/' crates/mpeg4/src/moves.rs
}
plant_adpcm_last_forgotten() {
  # The seven lowest bits of what a block of QuickTime's begins with are 0, and not what they were.
  sed -i 's/saturating_abs() < 0x80$/saturating_abs() < 0/' crates/adpcm/src/lib.rs
}
plant_adpcm_steps_end_early() {
  # The largest step is never reached.
  sed -i 's/step\.clamp(0, 88)/step.clamp(0, 87)/' crates/adpcm/src/lib.rs
}
plant_gsm_goes_round() {
  # What is too loud goes round to the other sign.
  sed -i 's/self\.last\.saturating_add(self\.last)/self.last.wrapping_add(self.last)/' crates/gsm/src/lib.rs
}
plant_amr_goes_round() {
  # What is too loud goes round to the other sign.
  sed -i 's/high(own\.saturating_add(1 << 15))/high(own.wrapping_add(1 << 15))/' crates/amr/src/ops.rs
}
plant_amr_farthest_goes_nearer() {
  # Where a frame is missing after sound from the farthest place there is, that is taken from one place nearer.
  sed -i 's/if self\.back < FARTHEST {/if self.back > FARTHEST {\n                self.back = FARTHEST;\n            } else if self.back < FARTHEST {/' crates/amr/src/narrow.rs
}
plant_amr_short_throat_moves_all() {
  # The filter of sixteen places forgets what only that of twenty needs.
  sed -i 's/skip(HIGH\.saturating_sub(order))/skip(order.saturating_sub(order))/' crates/amr/src/wide_above.rs
}
plant_amr_never_at_the_beginning() {
  # A frame that says that all is as at the beginning does not set it so.
  sed -i 's/^        if is_home {/        if is_home \&\& self.was_home {/' crates/amr/src/narrow.rs
}
plant_amr_cut_frame_takes_no_time() {
  # What is lost at the end of a packet is left out.
  sed -i 's/None => (lost, &\[\]\[\.\.\]),/None if rest.is_empty() => (lost, \&[][..]),\n                None => break,/' crates/amr/src/lib.rs
}
plant_film_amr_channels_believed() {
  # Phones say that their one channel is two.
  sed -i 's/Sound { channels: 1, rate: \*rate, bits }/Sound { channels, rate: *rate, bits }/' crates/film/src/mp4.rs
}
plant_film_avi_empty_takes_no_time() {
  # An empty chunk is passed over, and with it its time.
  sed -i 's/if unit > 0 { size\.into() } else { 1 }/if unit > 0 { size.into() } else { u64::from(size > 0) }/' crates/film/src/avi.rs
}
plant_film_range_of_avid_unread() {
  # What Avid's box says of the range of samples is passed over.
  sed -i 's/^    range(track);$/    if track.id > 0 \&\& track.pixel.0 == 0 {\n        range(track);\n    }/' crates/film/src/mp4.rs
}
plant_film_mxf_open_groups_closed() {
  # Decoding can begin only where the index says that nothing before is needed, and not with each picture that stands for itself.
  sed -i 's/let begins = flags & 0x80 > 0 || flags & 0x70 == 0x40;/let begins = flags \& 0x80 > 0;/' crates/film/src/mxf_index.rs
}
plant_film_mxf_lost_end_believed() {
  # The last part is where the first one says, also if the file is cut off before.
  sed -i 's/if self\.way == Way::Blind {$/if matches!(self.way, Way::Blind | Way::Back) {/' crates/film/src/mxf.rs
}
plant_film_mxf_index_believed() {
  # Whatever an index says of where elements are is taken for true.
  sed -i 's/if item\.and_then(Item::element) == wanted {/if item.is_some() \&\& wanted.is_some() {/' crates/film/src/mxf.rs
}
plant_film_mxf_order_backwards() {
  # What an index says of the order in which pictures are shown is read the other way round.
  sed -i 's/number\.checked_add_signed(own\.moved\.into())/number.checked_add_signed(own.moved.saturating_neg().into())/' crates/film/src/mxf.rs
}
plant_film_mxf_marks_heard() {
  # The marks below each number of a tape's sound are taken for part of it.
  sed -i 's/u32::from_le_bytes(\*own)\.wrapping_shr(4)/u32::from_le_bytes(*own).wrapping_shr(3)/' crates/film/src/mxf.rs
}
plant_film_avi_walk_begins_late() {
  # Without an index the first sample is not seen.
  sed -i 's/self\.at = self\.samples\.map_or(0, |own| own\.0);/self.at = self.samples.map_or(0, |own| own.0.saturating_add(4));/' crates/film/src/avi.rs
}
plant_film_dts_on_discs_alone() {
  # DTS of a broadcast is taken for no sound, unless it has the rarer number.
  sed -i 's/(0x82 | 0x8A, _) => /(0x8A, _) => /' crates/film/src/packed.rs
}
plant_dct_fine_rounds_down() {
  # Samples of the finer transform are cut off, and not taken to the nearest.
  sed -i 's/^const HALF: i32 = 1 << (FIRST - 1);/const HALF: i32 = 0 << (FIRST - 1);/' crates/dct/src/fine.rs
}
plant_mjpeg_fields_change_places() {
  # The lines of the two fields are taken for each other's.
  sed -i 's/let is_top = found.info.first != Some(First::Bottom);/let is_top = found.info.first == Some(First::Bottom);/' crates/mjpeg/src/lib.rs
}
plant_mjpeg_field_ignored() {
  # Which field a sample says that it begins with is not heard.
  sed -i 's/which @ (1 | 2), \.\.\]) => field = Some(\*which)/which @ (1 | 2), ..]) => field = Some(*which \& 1)/' crates/mjpeg/src/stored.rs
}
plant_mjpeg_alpha_as_stored() {
  # How much is seen of what is behind is taken for how opaque a pixel is.
  sed -i 's/\*own = !\*own;/*own = own.rotate_left(8);/' crates/mjpeg/src/lib.rs
}
plant_mjpeg_lines_above_seen() {
  # What Avid stores above the picture is shown, and the lowest lines are not.
  sed -i 's/let from = lines(self.above).saturating_mul(own.stride);/let from = lines(self.above \& 1).saturating_mul(own.stride);/' crates/mjpeg/src/lib.rs
}
plant_mjpeg_lone_field_is_whole() {
  # That a field is not there is not said.
  sed -i 's/complete \&= second.as_ref().is_some_and(/complete \&= second.as_ref().is_none_or(/' crates/mjpeg/src/lib.rs
}
plant_ffv1_run_goes_on() {
  # Runs of a plane go on from those of the plane before.
  sed -i '/^            self\.run = 0;$/d' crates/lossless/src/ffv1/slice.rs
}
plant_ffv1_green_is_blue() {
  # That green and blue have changed places in films of 9 to 15 bits is not known.
  sed -i 's/(9..=15).contains(&depth)/(9..=9).contains(\&depth)/' crates/lossless/src/ffv1/slice.rs
}
plant_ffv1_16_bits_unsigned() {
  # Samples of 16 bits are guessed as others are.
  sed -i 's/let is_signed = info.depth == 16/let is_signed = info.depth == 17/' crates/lossless/src/ffv1/slice.rs
}
plant_ffv1_sum_unread() {
  # A slice with a wrong sum is taken for whole.
  sed -i 's/crc::sum(whole) == 0;/crc::sum(whole) < u32::MAX;/' crates/lossless/src/ffv1/mod.rs
}
plant_ffv1_damage_forgotten() {
  # A picture that goes on from a damaged one is taken for whole.
  sed -i 's/is_whole: before.is_none_or(|own| own.is_whole),/is_whole: true,/' crates/lossless/src/ffv1/mod.rs
}
plant_ffv1_slices_over_each_other() {
  # Slices that cover each other count as if each had its own place.
  sed -i 's/is_free.then_some((own, less))/(is_free || less < usize::MAX).then_some((own, less))/' crates/lossless/src/ffv1/mod.rs
}
plant_ffv1_empty_one_is_before() {
  # A picture after an empty sample goes on from that.
  sed -i 's/Some(own) if !own.said.shows => own.before,/Some(own) if !own.said.shows \&\& own.pixels > 0 => own.before,/' crates/lossless/src/ffv1/mod.rs
}
plant_film_headers_dropped() {
  # The headers before a picture of MPEG-4 or VC-1 are taken for nothing's.
  sed -i 's/if part == Part::Picture$/if self.mark.take_if(|_| part == Part::Head \&\& self.next.is_none()).is_none()/' crates/film/src/pictures.rs
}
plant_film_vc1_never_longer() {
  sed -i 's/fields = if bits.flag()? { 3 } else { 2 };/fields = if bits.flag()? { 4 } else { 2 };/' crates/film/src/older.rs
}
plant_film_page_told_again() {
  # A broadcast's page that goes on is taken for one that begins.
  sed -i 's/own \& 0x0C != 0/own \& 0x0C != 4/' crates/film/src/packed.rs
}
plant_dvb_any_page() {
  # Pages of others are looked at too.
  sed -i 's/self.pages.is_none_or(|own| own.contains(&page))/self.pages.is_none_or(|own| own.contains(\&page) || page < 9)/' crates/subtitles/src/pictures/dvb.rs
}
plant_dvb_holes_filled() {
  sed -i 's/if own != 1 || !has_holes {/if own != 0 || !has_holes {/' crates/subtitles/src/pictures/dvb.rs
}
plant_dvb_corner_forgotten() {
  sed -i 's/y.saturating_add(self.corner.1)/y.saturating_add(self.corner.0)/' crates/subtitles/src/pictures/dvb.rs
}
plant_dvb_again_and_again() {
  # A packet may write the same pixels as often as it likes.
  sed -i 's/^const AGAIN: u64 = 4;/const AGAIN: u64 = 4_000_000;/' crates/subtitles/src/pictures/dvb.rs
}
plant_vc1_box_as_headers() {
  sed -i 's/^const BOX: usize = 7;/const BOX: usize = 4;/' crates/vc1/src/run.rs
}
plant_film_wide_is_nothing() {
  # Loudspeakers of DTS-HD that WAV files have no name for are left out.
  sed -i 's/^const FURTHER: u32 = 0xC00;/const FURTHER: u32 = 0x800;/' crates/film/src/lossless.rs
}
plant_film_mixes_unskipped() {
  sed -i 's/for _ in 0..channels {$/for _ in 1..channels {/' crates/film/src/lossless.rs
}
plant_film_truehd_of_six() {
  # Of TrueHD the loudspeakers of the part for six channels are told, though there are more.
  sed -i 's/_ if more != 0 => more,/_ if more == 0 => more,/' crates/film/src/lossless.rs
}
plant_deflate_codes_too_long() {
  # Codes that would be too long are cut off, and nothing else becomes longer for it.
  sed -i 's/^    while taken > room {/    while taken > room.saturating_mul(99) {/' crates/deflate/src/codes.rs
}
plant_deflate_too_far_back() {
  # What was there before is not found anew after bytes were forgotten.
  sed -i 's/own.saturating_sub(0x8000)/own.saturating_sub(0x7FFF)/' crates/deflate/src/find.rs
}
plant_deflate_longer_forgotten() {
  # Something longer that begins one byte later is not taken.
  sed -i 's/if found.long > kept.long {/if found.long > kept.long \&\& found.long < 99 {/' crates/deflate/src/find.rs
}
plant_deflate_raw_grows() {
  sed -i 's/if self.is_raw \&\& raw <= best {/if self.is_raw \&\& raw < best \/ 2 {/' crates/deflate/src/ways.rs
}
plant_topng_paeth_order() {
  # Where two are as near, the wrong one is taken.
  sed -i 's/if two <= three { above }/if two < three { above }/' crates/topng/src/filter.rs
}
plant_topng_any_colour() {
  # A number without a colour is written.
  sed -i 's/if self.numbers < 256 \&\&/if self.numbers < 1 \&\&/' crates/topng/src/lib.rs
}
plant_topng_opaque_by_first() {
  sed -i 's/own.last() == Some(\&full)/own.first() == Some(\&full)/' crates/topng/src/whole.rs
}
plant_topng_profile_of_grey() {
  sed -i 's/(less.is_grey \&\& facts.icc.is_none())/(less.is_grey \&\& facts.icc.is_none_or(|own| own.len() < 99))/' crates/topng/src/whole.rs
}
plant_tomkv_list_elsewhere() {
  # The list tells places in the file, and not in the segment.
  sed -i 's/^            own\.cluster = place;$/            own.cluster = place.saturating_add(self.segment);/' crates/tomkv/src/lib.rs
}
plant_tomkv_length_of_all_ones() {
  # A length that stands for "not known" is written for 127 bytes.
  sed -i 's/if own < end\.wrapping_sub(1)/if own < end/' crates/tomkv/src/ebml.rs
}
plant_tomkv_too_early_taken() {
  # A time that does not fit into 15 bits is cut off.
  sed -i 's/i16::try_from(time\.checked_sub(from)?)\.ok()/i16::try_from(time.checked_sub(from)? \& 0x7FFF).ok()/' crates/tomkv/src/lib.rs
}
plant_tomkv_always_english() {
  # A track of no known language is said to be English.
  sed -i 's/own\.language\.unwrap_or("und")/own.language.unwrap_or("eng")/' crates/tomkv/src/lib.rs
}
plant_tomkv_end_untold() {
  # The last picture ends when it begins.
  sed -i 's/own\.lasts\.unwrap_or(each)/own.lasts.unwrap_or(each >> 40)/' crates/tomkv/src/lib.rs
}
plant_toffv1_carry_lost() {
  # What is carried over goes no further than the byte before.
  sed -i 's/^                if \*before > 0 {$/                if *before < u8::MAX {/' crates/toffv1/src/range.rs
}
plant_toffv1_line_of_colours_lost() {
  # A picture may be cut so that the last line of its colours is in no slice.
  sed -i 's/^    done >= up(side)$/    done > 0 || up(side) == 0/' crates/toffv1/src/setup.rs
}
plant_toffv1_green_and_blue() {
  # Green and blue do not change places where all films have it so.
  sed -i 's/let is_turned = (9\.\.=15)/let is_turned = (17..=17)/' crates/toffv1/src/slice.rs
}
plant_toffv1_end_untold() {
  # Slices do not end as a reader expects.
  sed -i 's/writer\.to\.close()/writer.to.end()/; s/^    pub(crate) fn close(/    #[expect(dead_code, reason = "planted")]\n&/' crates/toffv1/src/slice.rs crates/toffv1/src/range.rs
}
plant_toffv1_sixteen_bits_plain() {
  # Samples of 16 bits are guessed from as they are.
  sed -i 's/is_signed: info\.depth == 16/is_signed: info.depth > 16/' crates/toffv1/src/slice.rs
}
plant_toffv1_more_bits_taken() {
  # Samples of more bits than there are are written all the same.
  sed -i 's/all\.iter()\.all(|own| \*own <= most)/all.iter().all(|own| *own <= most | 1024)/' crates/toffv1/src/setup.rs
}
plant_tojpeg_fast_waves_mixed() {
  sed -i 's/mixed(odd, \[w7, -w5, w3, -w1\])/mixed(odd, [w7, -w5, w5, -w1])/' crates/tojpeg/src/turn.rs
}
plant_tojpeg_code_of_ones() {
  # The code of ones alone is given to a number.
  sed -i 's/let mut all = \[1u32; 257\];/let mut all = [0u32; 257];/' crates/tojpeg/src/codes.rs
}
plant_tojpeg_too_many_empty() {
  # More empty blocks are told at once than there are numbers for.
  sed -i 's/^const EMPTY_MOST: u32 = 0x7FFF;/const EMPTY_MOST: u32 = 0xFFFF;/' crates/tojpeg/src/scans.rs
}
plant_tojpeg_bits_out_of_order() {
  # The last bits of a block are written before the number that they come after.
  sed -i 's/^        to.number(table, number(zeros, 1), u32::from(\*own > 0), 1);/        rest.write(to);\n&/' crates/tojpeg/src/scans.rs
}
plant_tojpeg_range_untold() {
  # That black is 16 and not 0 is not said.
  sed -i 's/^    if !own\.is_full {$/    if own.is_full {/' crates/tojpeg/src/lib.rs
}
plant_tojpeg_planes_side_by_side() {
  # Lines of planes are taken to lie right after each other.
  sed -i 's/plane\.samples\.get(y\.saturating_mul(plane\.pitch)\.\.)/plane.samples.get(y.saturating_mul(wide)..)/' crates/tojpeg/src/planes.rs
}
plant_tojpeg_edge_dark() {
  sed -i 's/^            fill(light, wide);/            fill(light, whole);/' crates/tojpeg/src/planes.rs
}
plant_togif_codes_early() {
  # Codes become longer one too early.
  sed -i 's/^        if next == 1u32.wrapping_shl(long) {/        if next.saturating_add(1) == 1u32.wrapping_shl(long) {/' crates/togif/src/lzw.rs
}
plant_togif_never_emptied() {
  # Pixels that are clear again stay as they were.
  sed -i 's/if is_emptied { 2u8 } else { 1 }/if is_emptied { 3u8 } else { 1 }/' crates/togif/src/lib.rs
}
plant_togif_background_shown() {
  sed -i 's/(is_emptied \&\& palette.count < paint::MOST)/(is_emptied \&\& palette.count < 1)/' crates/togif/src/lib.rs
}
plant_togif_dots_all_one_way() {
  sed -i 's/add(here.get_mut(ahead), left, 7);/add(here.get_mut(ahead), left, 2);/' crates/togif/src/paint.rs
}
plant_togif_first_colours_for_all() {
  sed -i 's/let is_usual = self.usual.as_ref() == Some(\&palette);/let is_usual = self.usual.is_some();/' crates/togif/src/lib.rs
}
plant_huffyuv_last_column_read() {
  sed -i 's/plane.stored = size(info.width.wrapping_shr(across.into()));/plane.stored = plane.width.max(across.into());/' crates/lossless/src/huffyuv.rs
}
plant_huffyuv_last_row_dark() {
  sed -i 's/plane.fill(height, /plane.fill(height.saturating_add(1), /' crates/lossless/src/huffyuv.rs
}
plant_huffyuv_corner_whole() {
  # The median of more than 8 bits begins as it should, and not as films are stored.
  sed -i 's/plane.rows.first().copied().unwrap_or(0) & 0xFF;/plane.rows.first().copied().unwrap_or(0);/' crates/lossless/src/huffyuv.rs
}
plant_huffyuv_fields_unseen() {
  # Lines of two fields are guessed from those of the other one.
  sed -i 's/^const LINES_OF_A_FIELD: u32 = 288;/const LINES_OF_A_FIELD: u32 = 576;/' crates/lossless/src/huffyuv.rs
}
plant_huffyuv_first_codes() {
  # Colours of the first versions have the codes of light, and red and blue those of colours.
  sed -i 's/if is_rgb { &LIGHT } else { &COLOUR }/if is_rgb { \&COLOUR } else { \&LIGHT }/' crates/lossless/src/classic.rs
}
plant_screen_goes_by_the_last() {
  # What needs the last key picture is made of the one before it.
  sed -i 's/if is_key.unwrap_or(is_alone) {/if is_key.is_some() || is_alone {/' crates/oldvideo/src/run.rs
}
plant_screen_sum_unread() {
  # A square whose sum is wrong is taken for whole.
  sed -i 's/reserve: 0, verify: true, accept_raw/reserve: 0, verify: false, accept_raw/' crates/oldvideo/src/screen.rs
}
plant_screen_colours_turned() {
  # Of colours of two bytes, red and blue change places.
  sed -i 's/part(own >> 10), part(own >> 5), part(own)\]/part(own), part(own >> 5), part(own >> 10)]/' crates/oldvideo/src/screen.rs
}
plant_mjpeg_b_not_stuffed() {
  # A byte of 255 in format B is taken for the beginning of a marker.
  sed -i 's/^        put(&\[0\])?;$/        put(\&[])?;/' crates/mjpeg/src/stored.rs
}
plant_jpeg_usual_tables_swapped() {
  # Of the tables that are left out, that of the other components is taken.
  sed -i 's/usual::AC.get(ac)/usual::AC.get(ac ^ 1)/' crates/jpeg/src/decoder.rs
}
plant_jpeg_planes_not_stopped() {
  # Nobody hears that an image is wanted no more until it is there.
  sed -i 's/^        if cx == 0 {$/        if cx == usize::MAX {/' crates/jpeg/src/decoder.rs
}
plant_film_fields_backwards() {
  # What is stored first is taken for what is shown first.
  sed -i 's/is_upper_shown_first: matches!(order, 1 | 14)/is_upper_shown_first: matches!(order, 1 | 9)/' crates/film/src/mp4.rs
}
plant_oldvideo_half_drawn_begins() {
  # A picture is taken for whole when a line of it is drawn.
  sed -i 's/self.drawn >= self.width.saturating_mul(self.height)/self.drawn >= self.width/' crates/oldvideo/src/paper.rs
}
plant_oldvideo_old_book_unsaid() {
  # Entries that the picture before left are taken for its own.
  sed -i 's/\*is_known \&= number < self.known;/*is_known \&= number < 256;/' crates/oldvideo/src/cinepak.rs
}
plant_oldvideo_steps_back_unsaid() {
  # Pixels that are drawn twice count for others that are not drawn.
  sed -i 's/\*is_back |= own == 0;/*is_back |= own == 255;/' crates/oldvideo/src/animation.rs
}
plant_oldvideo_new_colours_for_all() {
  # A picture before the first new palette is given that one.
  sed -i 's/Entry { said, palette, key });/Entry { said, palette: palette | 1, key });/' crates/oldvideo/src/run.rs
}
plant_oldvideo_damage_forgotten() {
  # A picture made of a damaged one is said to be whole.
  sed -i 's/said.sound = is_whole \&\& (said.begins || is_sound) && key.is_some() == leans;/said.sound = is_whole \&\& (said.shows || is_sound) \&\& key.is_some() == leans;/' crates/oldvideo/src/run.rs
}
plant_oldvideo_books_begin_empty() {
  # A strip does not get the books of the one above it.
  sed -i 's/if flags \& 1 == 0$/if flags \& 1 == 1/' crates/oldvideo/src/cinepak.rs
}
plant_oldvideo_graphics_last_line() {
  # What is left over of three pairs of bytes is put together wrongly.
  sed -i 's/last = last.wrapping_shl(4)/last = last.wrapping_shl(3)/' crates/oldvideo/src/apple.rs
}
plant_oldvideo_mix_turned() {
  # The two colours between two others change places.
  sed -i 's/\[mix(a, b), mix(b, a)\]/[mix(b, a), mix(a, b)]/' crates/oldvideo/src/apple.rs
}
plant_oldvideo_unpacked_unseen() {
  # A picture that is not packed is read as if it were.
  sed -i 's/if data.len() == stride.saturating_mul(height) {/if data.len() == stride.saturating_mul(height).saturating_add(1) {/' crates/oldvideo/src/windows.rs
}
plant_film_palette_is_a_box() {
  # The palette before the boxes of a description is taken for a box.
  sed -i 's/two(all, 76) == Some(0);/two(all, 76) == Some(1);/' crates/film/src/mp4.rs
}
plant_film_repaint_late() {
  # New colours are said to begin a sample too late.
  sed -i 's/Repaint { before: own.line.count(), at, size }/Repaint { before: own.line.count().saturating_add(1), at, size }/' crates/film/src/avi.rs
}
plant_oldvideo_runs_past_the_edge() {
  # A run is followed as far as it says, though nothing of it can be seen: 255 steps for two bytes.
  sed -i 's/\.zip(x\.\.x\.saturating_add(count)\.min(paper\.wide()))$/.zip(x..x.saturating_add(count).max(paper.wide()))/' crates/oldvideo/src/windows.rs
}
plant_cineform_bands_of_the_other() {
  # Of a pair each picture has the finest bands of the other.
  sed -i 's/plan\.last == PAIRED\.last && which == 0/plan.last == PAIRED.last \&\& which > 0/' crates/cineform/src/frame.rs
}
plant_cineform_lines_unfilled() {
  # Lines of bands are not filled up to eight numbers.
  sed -i 's/^const FILLED: usize = 8;$/const FILLED: usize = 1;/' crates/cineform/src/frame.rs
}
plant_cineform_edge_of_another_channel() {
  # What is right of a narrow channel comes from a wider one before it.
  sed -i 's/own\.get_mut(\.\.bands\.width)\.unwrap_or_default()/own.get_mut(..).unwrap_or_default()/' crates/cineform/src/unfold.rs
}
plant_cineform_alpha_narrow() {
  # Alpha is given as it is stored, which is never wholly opaque.
  sed -i 's/wrapping_sub(256)\.wrapping_mul(8 \* 9400)/wrapping_sub(0).wrapping_mul(8 * 8192)/' crates/cineform/src/frame.rs
}
plant_cineform_fields_change_places() {
  # The lines of each field are put where the other's belong.
  sed -i 's/put(half(sum\.wrapping_sub(\*far)))/put(half(sum.wrapping_add(*far)))/' crates/cineform/src/unfold.rs
}
plant_cineform_damage_unsaid() {
  # Bands that break off are taken for whole ones.
  sed -i 's/^    Ok(jobs\.iter()\.all(|own| own\.0))$/    Ok(jobs.iter().all(|own| own.0 || threads > 0))/' crates/cineform/src/frame.rs
}
plant_apv_run_past_the_end() {
  # A block whose last noughts end it is taken for a damaged one.
  sed -i 's/^\( *\)if at > 64 {$/\1if at >= 64 {/' crates/apv/src/frame.rs
}
plant_apv_tail_read() {
  # The last plane of a tile begins where it would if nothing came after it.
  sed -i 's/^    let data = tile\.get(from\.\.)?;$/    let data = tile.get(from.max(tile.len().saturating_sub(long(sizes.get(plane)?)))..)?;/' crates/apv/src/frame.rs
}
plant_apv_tile_of_another() {
  # A tile's own number is not looked at.
  sed -i 's/if usize::from(u16::from_be_bytes(\[c, d\])) != number {/if usize::from(u16::from_be_bytes([c, d])) > number.max(99) {/' crates/apv/src/frame.rs
}
plant_apv_planes_of_before() {
  # Planes that a picture has not keep what was in the memory.
  sed -i 's/in planes\.iter_mut()\.zip(0\.\.) {/in planes.iter_mut().zip(0..info.kind.planes()) {/' crates/apv/src/frame.rs
}
plant_apv_fourth_as_few() {
  # A block with a wave just beyond the first four is made without it.
  sed -i 's/const FEW: usize = 10;/const FEW: usize = 11;/' crates/apv/src/frame.rs
}
plant_apv_pair_behind_the_end() {
  # Noughts to the end of a block are taken together with a number that is of the next block.
  sed -i 's/if to < 64 {/if to < 65 {/' crates/apv/src/frame.rs
}
plant_apv_cut_unseen() {
  # Bits that are not there are taken for noughts.
  sed -i 's/if bits\.is_over() {/if bits.is_over() \&\& last == 99 {/' crates/apv/src/frame.rs
}
plant_apv_pair_kinds() {
  # The kind of the next number is lost where two codes are looked up at once.
  sed -i 's/LEVELS as i32 + (level >> 8 & 255)/LEVELS as i32/' crates/apv/src/codes.rs
}
plant_film_apv_level() {
  # The level is told as it is stored.
  sed -i 's/Level::Number(level \/ 30, level % 30 \/ 3)/Level::Number(level \/ 10, level % 10)/' crates/film/src/facts.rs
}
plant_cineform_near_ones_all_plain() {
  # Near numbers are read several at a time, though one of them may be a large one.
  sed -i 's/^        if has_near {$/        if has_near || !rest.is_empty() {/' crates/cineform/src/codes.rs
}
plant_cineform_several_too_many() {
  # Of several numbers the last is taken though its bits are not all there.
  sed -i 's/long == 0 || long > bits\.left || count/long == 0 || long > 64 || count/' crates/cineform/src/codes.rs
}
plant_cineform_planes_of_before() {
  # A plane that a picture has not keeps what was in the memory.
  sed -i 's/in planes\.iter_mut()\.zip(0\.\.) {/in planes.iter_mut().zip(0..header.count) {/' crates/cineform/src/frame.rs
}
plant_cineform_shows_what_was_there() {
  # Where a band breaks off, what the last picture had there is taken.
  sed -i 's/^        self\.to\.fill(0);$/        self.to.iter_mut().take(1).for_each(|own| *own = 0);/' crates/cineform/src/frame.rs
}
plant_film_cineform_of_fields() {
  # CineForm of whole pictures is said to be of fields.
  sed -i 's/68 => is_interlaced = value & 1 == 0,/68 => is_interlaced = value > 0,/' crates/film/src/facts.rs
}
plant_dnxhd_below_the_middle() {
  # Numbers are taken to be the least that is stored so.
  sed -i 's/^pub(crate) const MIDDLE: i32 = 2;$/pub(crate) const MIDDLE: i32 = 0;/' crates/dnxhd/src/rows.rs
}
plant_dnxhd_weights_of_the_table() {
  # The kind 1271 has the weights that table D.1 says, and not those that films have.
  sed -i 's/kind(1271, 0, 3, 0, (0, 0))/kind(1271, 0, 0, 0, (0, 0))/' crates/dnxhd/src/header.rs
}
plant_dnxhd_fields_change_places() {
  # The second field is put where the first one is.
  sed -i 's/if header\.part == Part::Upper { Part::Lower } else { Part::Upper }/if header.part == Part::Lower { Part::Lower } else { Part::Upper }/' crates/dnxhd/src/frame.rs
}
plant_dnxhd_alpha_straight_on() {
  # All lines of alpha go from the left to the right.
  sed -i 's/if count & SIDE > 0 { count ^ (SIDE - 1) } else { count }/if count \& SIDE > 0 { count ^ (SIDE \/ 2 - 1) } else { count }/' crates/dnxhd/src/rows.rs
}
plant_dnxhd_damage_unsaid() {
  # A row that is cut off is taken for a whole one.
  sed -i 's/^            \*is_whole &= lay(header, (header\.part, header\.row(row)), &mut band, sizes);$/            let _ = lay(header, (header.part, header.row(row)), \&mut band, sizes);/' crates/dnxhd/src/frame.rs
}
plant_dnxhd_shows_what_was_there() {
  # Where a macroblock is not there, the picture shows what was in its memory before.
  sed -i 's/^                to\.fill(at\.saturating_mul(side), header\.grey());$/                let _ = (to, side, header.grey());/' crates/dnxhd/src/rows.rs
}
plant_film_dnxhr_half_of_its_colours() {
  # Of DNxHR 444 it is said that it has half of its colours.
  sed -i 's/matches!(kind, 1256 | 1270 | 1300 | 1301) => Chroma::Full/matches!(kind, 1256 | 1300 | 1301) => Chroma::Full/' crates/film/src/facts.rs
}
plant_prores_fields_change_places() {
  # The lines of the two fields are taken for each other's.
  sed -i 's/if top_first { \[upper, lower\] } else { \[lower, upper\] }/if top_first { [lower, upper] } else { [upper, lower] }/' crates/prores/src/frame.rs
}
plant_prores_alpha_from_nothing() {
  # What the first difference of a slice's alpha counts from is 0, and not one less.
  sed -i 's/^    let mut own = mask;$/    let mut own = 0u32;/' crates/prores/src/slice.rs
}
plant_prores_shows_what_was_there() {
  # Where a slice is not there, the picture shows what was in its memory before.
  sed -i 's/^        to\.fill(across, header\.grey());$/        let _ = (to, across);/' crates/prores/src/slice.rs
}
plant_prores_half_of_another() {
  # Where a field is not there, its lines show what was in the memory before.
  sed -i 's/if let Some(first) = missing {/if let Some(first) = missing.filter(|own| *own > 1) {/' crates/prores/src/frame.rs
}
plant_prores_short_codes_once() {
  # After a number that was looked up, the next is read by the book of this one.
  sed -i 's/^\( \{20\}\)(run, level) = (next_run, next_level);$/\1(run, level) = (next_run, next_level.min(level));/' crates/prores/src/slice.rs
}
plant_prores_damage_unsaid() {
  # A slice that is cut off is taken for a whole one.
  sed -i 's/Some(is_whole)$/Some(is_whole || macroblocks > 0)/' crates/prores/src/slice.rs
}
plant_dv_last_column_like_the_others() {
  # The last macroblocks of a line of 4:1:1 are taken to be four blocks wide.
  sed -i 's/const LAST: usize = 88;/const LAST: usize = 99;/' crates/dv/src/picture.rs
}
plant_dv_errors_unsaid() {
  # A block that says that it is damaged is taken for a good one.
  sed -i 's/wrapping_shr(4), 7 | 15)/wrapping_shr(4), 7 | 16)/' crates/dv/src/segment.rs
}
plant_dv_sound_of_12_bits_off() {
  # Loud numbers of 12 bits are made a little too large.
  sed -i 's/part\.wrapping_mul(256)/part.wrapping_mul(255)/' crates/dv/src/sound.rs
}
plant_film_dv_too_large() {
  # Frames of the finer kind of DV are taken to be larger than they are.
  sed -i 's/^\( *\)4 => 2,$/\14 => 3,/' crates/film/src/dv.rs
}
plant_film_dv_rest_unsaid() {
  # That the last frame is cut off is not told.
  sed -i 's/if rest > 0 { Err/if rest > length { Err/' crates/film/src/dv.rs
}
plant_film_dv_sound_inside_lost() {
  # The sound that DV has in its samples is a track without any.
  sed -i 's/stream\.sound = Some(tracks\.len());/stream.sound = Some(usize::MAX);/' crates/film/src/avi.rs
}
plant_film_windows_names_in_matroska() {
  # A codec that Matroska names as Windows does is not looked up.
  sed -i 's/crate::avi::named(\*own, setup)/(*own, named.setup)/' crates/film/src/entry.rs
}
plant_tiff_alpha_of_cmyk_lost() {
  # What says how opaque ink is, is taken for a spot colour.
  sed -i 's/photometric == Photometric::Palette {$/matches!(photometric, Photometric::Cmyk | Photometric::Palette) {/' crates/tiff/src/layout.rs
}
plant_png_probe_says_nothing() {
  # What a probe cost is only told if it went well.
  sed -i '0,/^    \*work = work\.saturating_add(meter\.spent);$/s//    *work = work.saturating_add(if result.is_ok() { meter.spent } else { 0 });/' crates/png/src/lib.rs
}
plant_reel_place_told_too_early() {
  # A place is told while pictures may still come before it, of films that let more than seven be late.
  sed -i 's/nth(late\.min(LATE))/nth(late.min(7))/' crates/reel/src/places.rs
}
plant_reel_new_part_unseen() {
  # What begins anew is not known to be shown after all before it.
  sed -i 's/if own\.0 != self\.last\.0 {/if own.0 > self.last.0.saturating_add(9) {/' crates/reel/src/places.rs
}
plant_vc1_colour_of_the_other_field_unmarked() {
  # Edges of colour between motions to different fields are taken for ones between the same.
  sed -i 's/own\.others\[0\] |= 0b11_0000;/own.others[0] |= 0;/' crates/vc1/src/fields.rs
}
plant_vc1_lines_smoothed_by_block() {
  # The lines of a field's block are smoothed as if they were of both fields.
  sed -i 's/(self\.by_lines && block < 4)\.then_some(block > 1)/(self.by_lines \&\& block > 9).then_some(block > 1)/' crates/vc1/src/blocks.rs
}
plant_vc1_markers_unread() {
  # The marks between rows are taken for data.
  sed -i 's/if has_markers && y\.saturating_add(1) < down/if has_markers \&\& y.saturating_add(999) < down/' crates/vc1/src/blocks.rs
}
plant_vc1_contrast_lost() {
  # A picture that is stored with half the contrast is made whole with a little less.
  sed -i 's/wrapping_sub(128)\.wrapping_mul(2)\.wrapping_add(128))/wrapping_sub(128).wrapping_mul(2).wrapping_add(127))/' crates/vc1/src/frame.rs
}
plant_vc1_small_pictures_large() {
  # Pictures that are stored half as wide are taken for ones as wide as the film.
  sed -i 's/own\.is_small = \[small & 1 == 1, small > 1\];/own.is_small = [small == 9, small > 1];/' crates/vc1/src/header.rs
}
plant_vc1_skipped_without_light() {
  # A picture that only shows the last again shows the first field without the light that the second gave it.
  sed -i 's/let light = other\.lights\.get(light)\.and_then(Option::as_ref);/let light = other.lights.get(light.saturating_add(9)).and_then(Option::as_ref);/' crates/vc1/src/frame.rs
}
plant_vc1_damage_in_a_field_unsaid() {
  # A field of which something is missing is said to be whole.
  sed -i 's/whole &= is_whole && !state\.lacks;/whole \&= is_whole || !state.lacks;/' crates/vc1/src/frame.rs
}
plant_h264_uses_one_field() {
  # Of a frame whose fields are in two samples only the first is said to be used.
  sed -i 's/\[one, other\.filter(|_| one != other)\]/[one, other.filter(|_| one == other)]/' crates/h264/src/run.rs
}
plant_dv_date_of_nobody() {
  # The date that says that there is none is taken for one.
  sed -i 's/const NONE: u8 = 70;/const NONE: u8 = 71;/' crates/dv/src/packs.rs
}
plant_film_asf_sound_left_strewn() {
  # Sound that is strewn over samples is given as it is stored.
  sed -i 's/if let Some(own) = stream\.strewn {/if let Some(own) = stream.strewn.filter(|own| own.span > 200) {/' crates/film/src/asf.rs
}
plant_film_asf_way_too_late() {
  # Who looks for a time begins after it, and does not go back.
  sed -i 's/if goal\.from > self\.first \&\& self\.is_late(false) {/if goal.from < self.first \&\& self.is_late(false) {/' crates/film/src/asf.rs
}
plant_film_asf_small_ones_at_once() {
  # Small samples that lie in one piece are one unit of time apart.
  sed -i 's/time = time\.wrapping_add(step\.into());/time = time.wrapping_add(step.min(1).into());/' crates/film/src/asf.rs
}
plant_film_asf_lead_kept() {
  # Samples are shown as much later as they are marked.
  sed -i 's/shown: i64::from(own\.time)\.saturating_sub(preroll),/shown: i64::from(own.time).max(preroll),/' crates/film/src/asf.rs
}
plant_film_avi_settings_with_the_slice() {
  # What sets up a codec ends one byte late.
  sed -i 's/if is_there { Some((name, own\.get(\.\.last)?)) }/if is_there { Some((name, own.get(..last.saturating_add(1))?)) }/' crates/film/src/avi.rs
}
plant_wma_side_the_wrong_way() {
  # Two channels that are stored as their sum and how they differ change places.
  sed -i 's/(\*sum + \*off, \*sum - \*off)/(*sum - *off, *sum + *off)/' crates/wma/src/older.rs
}
plant_wma_first_lines_as_loud_as_their_place() {
  # Without noise, version 1's lines are as loud as the curve is where they are, not three lines lower.
  sed -i 's/let loud = curve\.take(own\.end\.saturating_sub(start));/let _skipped = curve.take(start);\n        let loud = curve.take(own.end.saturating_sub(start));/' crates/wma/src/older.rs
}
plant_wma_kept_from_a_byte() {
  # A frame that goes on in the next packet forgets where in its first byte it began.
  sed -i 's/let from = bits\.at() & 7;/let from = bits.at().saturating_sub(usize::MAX);/' crates/wma/src/bits.rs
}
plant_wma_what_began_before_is_left_out() {
  # After a jump, the frame that began before it is not there: what follows is too early.
  sed -i 's/} else if offset > 0 \&\& is_good {/} else if offset > usize::MAX - 1 \&\& is_good {/' crates/wma/src/older.rs
}
plant_wma_pro_what_began_before_is_left_out() {
  sed -i 's/None if before > 0 \&\& before <= bits\.left() => own\.silent(to)?,/None if before > 0 \&\& before <= bits.left() => own.lose(),/' crates/wma/src/frames.rs
}
plant_wma_pro_third_channel_last() {
  # Of three channels that are joined the fixed way, the last is not between the others.
  sed -i 's/let rows = if count == 3 {/let rows = if count == 9 {/' crates/wma/src/pro.rs
}
plant_wma_pro_groups_of_none() {
  # Groups go on until all channels are in one, though a block has no more groups than channels.
  sed -i 's/for to in all\.iter_mut()\.take(left) {/for to in \&mut all {/' crates/wma/src/pro.rs
}
plant_wma_pro_apart_as_loud() {
  # Two channels are as loud where they are not joined as if they never were.
  sed -i 's|^const APART: f32 = 181\.0 / 128\.0;|const APART: f32 = 1.0;|' crates/wma/src/pro.rs
}
plant_wma_pro_last_packet() {
  # A frame whose packet says that more is to come is waited for, though it is whole.
  sed -i 's/ \&\& !self\.is_whole(\&kept) {/ \&\& !(self.is_whole(\&kept) \&\& before == 0) {/' crates/wma/src/frames.rs
}
plant_wma_pro_says_nothing_of_the_unknown() {
  sed -i 's/self\.is_partial |= self\.says\.is_extended \&\& count > 7;/self.is_partial |= self.says.is_extended \&\& count > 70_000;/' crates/wma/src/pro.rs
}
plant_wma_early_forgets_who_began_before() {
  # The time of a packet's sound would be off by what began before it.
  sed -i 's/let early = early\.saturating_add(lag);/let early = lag;/' crates/wma/src/frames.rs
}
plant_wma_lossless_wrong_part_for_first_encoders() {
  # How the first encoders changed the pace would be done as by later ones.
  sed -i 's/let from = if is_released { self\.at } else { 0 };/let from = if is_released { self.at } else { self.order };/' crates/wma/src/lossless.rs
}
plant_wma_lossless_heard_before_it_begins() {
  # Samples told as they are would be heard after a jump, at a time that is not theirs.
  sed -i 's/if own\.is_early() \&\& !self\.is_told {/if own.is_early() \&\& self.is_told {/' crates/wma/src/frames.rs
}
plant_wma_lossless_remembers_what_no_sample_can_be() {
  # Filters would learn from sums beyond what samples can be.
  sed -i 's/own\.min(range\.saturating_sub(1))\.max(range\.saturating_neg())/own.min(range).max(range.saturating_neg())/' crates/wma/src/lossless.rs
}
plant_wma_lossless_says_nothing_of_the_unknown() {
  sed -i 's/self\.is_partial = true;/self.is_partial = false;/' crates/wma/src/lossless.rs
}
plant_wma_voice_wave_as_ffmpeg_says() {
  # What is between two samples would be as FFmpeg's comment on its table says, and not as the table is.
  sed -i 's/(0\.5 + 0\.46 \* (own/(0.54 + 0.46 * (own/' crates/wma/src/voice.rs
}
plant_wma_voice_forgets_where_the_next_pulse_is() {
  # Where a frame has no place for a pulse, the next block takes the one from before the frame.
  sed -i 's/self\.next = again\.next;/self.next = 0;/' crates/wma/src/voice.rs
}
plant_wma_voice_highest_frequency_in_the_middle() {
  # FFmpeg 8 has the highest frequency in the wrong place, and that is heard.
  sed -i 's/turned(at, plain\[HALF\])/turned(at, plain[HALF \/ 2])/' crates/wma/src/smooth.rs
}
plant_wma_voice_nothing_is_less() {
  # A phase of -0 is one of 0: real files differed by it.
  sed -i 's/let way = if steps < 0\.0 {/let way = if steps.is_sign_negative() {/' crates/wma/src/smooth.rs
}
plant_wma_voice_low_sounds_stay() {
  # No real file asks for them to be taken away.
  sed -i 's/^const LOW: u32 = 8;/const LOW: u32 = 14;/' crates/wma/src/smooth.rs
}
plant_wma_voice_not_level() {
  # The filter that makes a voice softer would make it duller too.
  sed -i 's/^        if self\.is_level {/        if self.is_level \&\& self.order > ORDER {/' crates/wma/src/smooth.rs
}
plant_wma_voice_no_more_than_62_in_a_packet() {
  # Six bits that are all set say that six more follow.
  sed -i 's/^const MORE: usize = 63;/const MORE: usize = 64;/' crates/wma/src/voice.rs
}
plant_wma_voice_says_nothing_of_music() {
  # A player could not say why nothing is to be heard.
  sed -i 's/self\.is_partial = true;/self.is_partial = false;/' crates/wma/src/voice.rs
}
plant_wma_voice_what_began_before_is_left_out() {
  # After a jump all would be too early.
  sed -i 's/None if before > 0 => self\.silent(to)?,/None if before > 0 => {}/' crates/wma/src/voice.rs
}
plant_wma_short_curves_coarser() {
  # The curve of a short block is all of what its angles mean, only coarser.
  sed -i 's/^    for (to, wave) in to\.iter_mut()\.zip(waves) {/    let every = waves.len().checked_div(to.len()).unwrap_or(1).max(1);\n    for (to, wave) in to.iter_mut().zip(waves.iter().step_by(every)) {/' crates/wma/src/older.rs
}
plant_wma_call_without_end() {
  # One call makes four times as much sound as it may.
  sed -i 's/^const MOST: usize = 1 << 24;/const MOST: usize = 1 << 26;/' crates/wma/src/lib.rs
}
plant_zip_takes_one_too_many() {
  printf '\n/// Planted.\npub fn planted(own: &mut std::ops::Range<usize>) -> usize {\n    own.by_ref().zip(0..3).count()\n}\n' >> crates/pixels/src/lib.rs
}
plant_woff_trusts_the_size() {
  # The limit is looked at no more while outlines are written.
  sed -i 's/^        if bytes\.len() > self\.room() {$/        if bytes.len() > self.max {/' crates/woff/src/sfnt.rs
}
plant_woff_points_are_free() {
  sed -i 's/^        meter\.spend(u64::from(points)\.saturating_mul(POINT_WORK))?;$/        meter.spend(u64::from(points))?;/' crates/woff/src/glyphs.rs
}
plant_woff_steps_mirrored() {
  # One kind of step goes the other way down.
  sed -i 's/^            let y = (group \& 0x0C)\.wrapping_shl(2) | (byte \& 0x0F);$/            let y = (group \& 0x0C).wrapping_shr(2) | (byte \& 0x0F);/' crates/woff/src/glyphs.rs
}
plant_woff_places_overflow() {
  # Places keep two bytes though the outlines grew.
  sed -i 's/^        let is_long = self\.was_long || u16::try_from(halves)\.is_err();$/        let is_long = self.was_long || halves == u32::MAX;/' crates/woff/src/glyphs.rs
}
plant_film_set_without_the_picture_itself() {
  # Of a set of pictures that is told by another the picture itself is left out.
  sed -i 's/^\( *\)for (slot, own) in moved\.iter_mut()\.zip(self\.far\.iter()\.take(self\.all)\.chain(\[&0\])) {$/\1for (slot, own) in moved.iter_mut().zip(self.far.iter().take(self.all).chain([\&9])) {/' crates/film/src/facts.rs
}
plant_film_steps_go_on_after_their_end() {
  # A list of steps that ends early is read to where it could have ended.
  sed -i '/^fn avc_steps/,/^}/s/if last == 0 {/if last == 256 {/' crates/film/src/facts.rs
}
plant_film_range_told_wrong() {
  # The range of samples is taken for the bit before it.
  sed -i 's/^        self\.skip(3)?;$/        self.skip(2)?;/' crates/film/src/facts.rs
}
plant_av1_last_eight_of_a_row_not_filtered() {
  # A filter asks for one sample more than there is after the last of a row.
  sed -i 's/^            let long = TAPS\.wrapping_add(W)\.wrapping_sub(1);$/            let long = TAPS.wrapping_add(W);/' crates/av1/src/inter.rs
}
plant_av1_upper_bits_alone() {
  # What upper bits leave of a sum is rounded as if it were nothing.
  sed -i 's/^            let rest = low\.wrapping_sub(high\.wrapping_shl(LOW_BITS))\.wrapping_add(end\.round);$/            let rest = (low \& 63).wrapping_add(end.round);/' crates/av1/src/inter.rs
}
plant_av1_a_sum_beyond_white_goes_round() {
  # A sum of restoration that has more than 16 bits goes round, and white is black.
  sed -i 's/^        let sum = sum\.saturating_add(high(v3, t3));$/        let sum = sum.wrapping_add(high(v3, t3));/' crates/av1/src/mend.rs
}
plant_av1_nothing_is_a_sample() {
  # What is outside of a frame is taken for the most there is.
  sed -i 's/^const BITS: i16 = (1 << 12) - 1;$/const BITS: i16 = i16::MAX;/' crates/av1/src/lines.rs
}
plant_av1_edges_of_a_narrow_transform_left_out() {
  # Along the upper edge of a transform only its first four samples are filtered.
  sed -i 's/^            let wide = if down && is_edge { 1 } else/            let wide = if down \&\& is_edge \&\& x > 0 { 1 } else/' crates/av1/src/edges.rs
}
plant_dts_express_packed_again() {
  # A packed number that is too large for its levels begins again, and is not nothing.
  sed -i 's/^    if (0\.\.N)\.fold(1u32, |most, _| most\.wrapping_mul(all\.into())) <= own\.into() {$/    if N == 0 {/' crates/dts/src/express_bands.rs
}
plant_dts_express_later() {
  # Tones are heard a thirty-second of a frame too late.
  sed -i 's/^const LATER: usize = 22;$/const LATER: usize = 23;/' crates/dts/src/express_tones.rs
}
plant_dts_express_low_sign() {
  # The first low sample of a frame is half as much if it is below nothing, and not that.
  sed -i 's/^    let mut own = if bits\.flag() { -first } else { first };$/    let mut own = if bits.flag() { first * 0.5 } else { first };/' crates/dts/src/express.rs
}
plant_dts_express_noise_of_all() {
  # Noise is as loud as if a mix for two were two channels more.
  sed -i 's/^        let channels = u32::try_from(mixed)\.unwrap_or(u32::MAX);$/        let channels = u32::try_from(own.channels.max(mixed)).unwrap_or(u32::MAX);/' crates/dts/src/express.rs
}
plant_dts_express_damage_untold() {
  # The sum of a frame is not looked at.
  sed -i 's/^                if all != u16::from_be_bytes(\*sum) {$/                if all != u16::from_be_bytes(*sum) \&\& own.is_empty() {/' crates/dts/src/express.rs
}
plant_dts_part_numbers() {
  # All parts after the first belong to the frame before them, whatever their number.
  sed -i 's/ if last\.is_none_or(|last| number > last) => {$/ if last.is_none_or(|last| number >= last) => {/' crates/dts/src/stream.rs
}
plant_film_dts_first_number() {
  # A frame of DTS without a core begins with the number 0 alone.
  sed -i 's/^        let is_first = self\.number\.is_some() && self\.number == first\.number;$/        let is_first = self.number == Some(0) \&\& self.number == first.number;/' crates/film/src/frames.rs
}
plant_theora_doubt() {
  # A sample that shows a frame again is called sound though something was lost before it.
  sed -i 's/^        own\.complete &= self\.said(sample)\.sound;$/        own.complete |= self.said(sample).sound;/' crates/theora/src/run.rs
}
plant_theora_range_bits() {
  # How far a range of degrees goes has as many bits as 63 need, and not the most that is left.
  sed -i 's/bits\.read(long(62u32\.wrapping_sub(from)))/bits.read(long(63u32.wrapping_sub(from)))/' crates/theora/src/setup.rs
}
plant_theora_edges_beside() {
  # The right edge of a block is not smoothed where the next one stays.
  sed -i 's/^        if column\.wrapping_add(1) < blocks && own\.get(column\.wrapping_add(1)) == Some(&STAYS) {$/        if column > blocks \&\& own.get(column.wrapping_add(1)) == Some(\&STAYS) {/' crates/theora/src/make.rs
}
plant_theora_damage_unsaid() {
  # A sample that ends too early is called whole.
  sed -i 's/^        self\.is_whole = is_read && !bits\.is_over();$/        self.is_whole = is_read || bits.is_over();/' crates/theora/src/read.rs
}
plant_dts_express_noise_goes_on() {
  # After a reset noise goes on from where it was.
  sed -i '/^        self\.chance = Chance(1);$/d' crates/dts/src/express.rs
}
plant_wma_noise_goes_on() {
  # The same.
  sed -i '/^        self\.next_number = 0;$/d' crates/wma/src/older.rs
}
plant_tta_loud_end() {
  # A last frame whose length nobody tells is damaged, if it is loud and does not end with a byte.
  sed -i 's/^            if is_last {$/            if is_last \&\& to.is_empty() {/' crates/tta/src/lib.rs
}
plant_film_first_bytes() {
  # What a piece of subtitles is, is told by as many of its bytes as come at once.
  sed -i 's/^        self\.count >= needed$/        self.count >= needed.min(1)/' crates/film/src/packed.rs
}
plant_music_past_the_end() {
  # What a file of sound says of itself is looked for past its end.
  sed -i '/^            let own = own\.or((wants == 0)/d' crates/film/src/music.rs
}
plant_pgs_old_colours() {
  # Colours stay when a disc's subtitles begin anew.
  sed -i '/matches!(state & 0xC0, STARTS | AGAIN)/{n;d}' crates/subtitles/src/pictures/sets.rs
}
plant_pgs_past_the_edge() {
  # What reaches past the edge of the whole picture is said to be shown.
  sed -i 's/own\.min(size\.saturating_sub(skip))\.min(canvas\.saturating_sub(at))/own.min(size.saturating_sub(skip)).min(canvas.max(at))/' crates/subtitles/src/pictures.rs
}
plant_pgs_one_matrix() {
  # Colours of high definition are taken for those of standard definition.
  sed -i 's/const STANDARD: u32 = 576;/const STANDARD: u32 = 5760;/' crates/subtitles/src/pictures/sets.rs
}
plant_dvd_long_line() {
  # A line of a DVD's subtitle that is too long is cut, and nobody is told.
  sed -i 's/^            own => own,$/            own => own.min(to.len()),/' crates/subtitles/src/pictures/dvd.rs
}
plant_dvd_first_seen() {
  # Of a subtitle that comes little by little, it is shown as it is at first.
  sed -i 's/if state\.seen() > all\.best\.seen() {/if all.best.seen() == 0 {/' crates/subtitles/src/pictures/dvd.rs
}
plant_dvd_held_for_ever() {
  # What was held of a subtitle of a DVD is put before another, also if that makes no sense.
  sed -i 's/if is_joined && is_damaged {/if is_joined \&\& is_damaged \&\& own.is_empty() {/' crates/subtitles/src/pictures/dvd.rs
}
plant_film_dvd_two_times() {
  # A piece of a DVD's subtitle that has a time is always a new one.
  sed -i 's/^const SAME: i64 = 45_000;/const SAME: i64 = 450;/' crates/film/src/packed.rs
}
plant_film_pair_delay_kept() {
  # What is added to the times of one language is added to those of the next as well.
  sed -i 's/(called, title, later, has_begun) = (language(name), &\[\], 0, true);/(called, title, has_begun) = (language(name), \&[], true);/' crates/film/src/pair.rs
}
plant_film_pair_second_half() {
  # The second half of a subtitle, which the index can have a time for, is one of its own.
  sed -i 's/^const SAME: u64 = 500;/const SAME: u64 = 5;/' crates/film/src/pair.rs
}
plant_film_pair_unsorted() {
  # Subtitles stay as the index has them, though a search goes by their order.
  sed -i '/^        self\.all\.sort_unstable();$/d' crates/film/src/pair.rs
}
plant_film_pair_reads_on() {
  # A subtitle is looked for in all that is left of the file.
  sed -i 's/^const MOST: u64 = 1 << 17;/const MOST: u64 = 1 << 40;/' crates/film/src/pair.rs
}
plant_film_pair_first_language() {
  # Each language after the first gets the pieces of the second.
  sed -i 's/part: FIRST\.wrapping_add(line\.number)/part: FIRST.wrapping_add(line.number.min(1))/' crates/film/src/pair.rs
}
plant_film_fields_forgotten() {
  # A film of H.264 whose pictures may be fields is said to have none but whole ones.
  sed -i 's/own\.is_interlaced = Some(!is_whole);/own.is_interlaced = Some(false);/' crates/film/src/facts.rs
}
plant_film_index_always_first() {
  # An MP4 whose index comes last is said to have it first.
  sed -i 's/self\.is_late |= \&kind == b"mdat"/self.is_late |= \&kind == b"moov"/' crates/film/src/mp4.rs
}
plant_film_he_aac_is_lc() {
  # That there is more than LC is not seen where it is said behind it.
  sed -i 's/if first == 2 \&\& channels > 0 { more(\&mut bits) }/if first == 0 \&\& channels > 0 { more(\&mut bits) }/' crates/film/src/heard.rs
}
plant_film_wave_speakers_moved() {
  # The loudspeakers of a WAV file are read two bytes too early.
  sed -i 's/const LONG: (u16, usize) = (0xFFFE, 20);/const LONG: (u16, usize) = (0xFFFE, 18);/' crates/film/src/heard.rs
}
plant_dvd_chosen_all_seen() {
  # Of the colours that someone chose, none lets the film be seen.
  sed -i "s/if clear\.next() == Some(b'1') { 0 } else { 255 }/if clear.next() == Some(b'2') { 0 } else { 255 }/" crates/subtitles/src/pictures/dvd.rs
}
plant_film_sets_from_sound() {
  # Subtitles alone are counted from the first of them.
  sed -i 's/for line in self\.lines\.iter()\.filter(|own| own\.gather\.is_none())/for line in \&self.lines/' crates/film/src/packed.rs
}
plant_flv_high_byte() {
  # The highest byte of a time, which comes last, is left out.
  sed -i 's/number(4)?\.rotate_right(8)/number(4)?.wrapping_shr(8)/' crates/film/src/flv.rs
}
plant_flv_head_again() {
  # Who looks for a time finds the head of a film that was put behind another, and finds it again without an end.
  sed -i 's/^            if is_one(own) {$/            if is_one(own) \&\& !self.is_near {/' crates/film/src/flv.rs
}
plant_flv_later() {
  # How much later a picture is shown is not looked at.
  sed -i 's/time\.saturating_add(found\.later\.into())/time/' crates/film/src/flv.rs
}
plant_flv_too_late() {
  # A place that is too late is taken all the same.
  sed -i 's/^        } else if self\.is_late(false) {$/        } else if self.is_late(false) \&\& way.from == 0 {/' crates/film/src/flv.rs
}
plant_flv_past_its_tag() {
  # A packet among several may go past the end of its tag.
  sed -i 's/^            end <= several\.end$/            end >= several.begins.into()/' crates/film/src/flv.rs
}
plant_flv_seconds() {
  # How long a film is, is told in seconds, and not in thousandths of one.
  sed -i 's/let long = whole(own \* 1000\.0)/let long = whole(own)/' crates/film/src/amf.rs
}
plant_mpeg4_flash_spare() {
  # Something is made of a picture that Flash says nothing is made of.
  sed -i 's/if !is_both \&\& !head\.is_spare {/if !is_both {/' crates/mpeg4/src/run.rs
}
plant_mpeg4_flash_long() {
  # Flash's long numbers are the short ones.
  sed -i 's/if long { 11 } else { 7 }/if long { 7 } else { 11 }/' crates/mpeg4/src/blocks.rs
}
plant_vc1_older_patterns_end_with_slices() {
  # Which blocks have numbers is not foretold over the edge of a slice.
  sed -i 's/let above = at.checked_sub(self.frame.shape.across);/let above = self.above(0, at);/' crates/vc1/src/older/blocks.rs
}
plant_vc1_older_zeros_one_less() {
  # The second escape of Windows Media Video passes over one less.
  sed -i 's/Version::Seven | Version::Eight => 0,/Version::Seven | Version::Eight => usize::from(is_made),/' crates/vc1/src/older/blocks.rs
}
plant_vc1_older_scale_of_mpeg4() {
  # Large scales of first numbers are as MPEG-4 has them.
  sed -i 's/(_, true) => scale.wrapping_add(8),/(_, true) => scale.wrapping_add(8).max(scale.wrapping_mul(2).wrapping_sub(16)),/' crates/vc1/src/older/blocks.rs
}
plant_vc1_older_motions_from_anywhere() {
  # Motions of quarters can begin far out of sight.
  sed -i 's/first < most \&\& first > least/first < i32::MAX \&\& first > least/' crates/vc1/src/older/blocks.rs
}
plant_vc1_older_halves_go_down() {
  # A flat block that lies between two samples is the lower one.
  sed -i 's/first.saturating_add(4).wrapping_shr(3)/first.saturating_add(3).wrapping_shr(3)/' crates/vc1/src/older/cut.rs
}
plant_vc1_older_cuts_rounded_alike() {
  # Halves that are 4 wide are rounded as those that are 8 wide.
  sed -i 's/\[23170, 30274, 12540\]/[23168, 30272, 12536]/' crates/vc1/src/older/cut.rs
}
plant_vc1_older_other_kind_unsaid() {
  # The other kind of pictures is taken for the usual one.
  sed -i 's/kind == 0 \&\& film.has_others \&\& bits.flag()/kind > 1 \&\& film.has_others \&\& bits.flag()/' crates/vc1/src/older/head.rs
}
plant_vc1_older_loss_unsaid() {
  # Nothing is said of pictures that are made of one that was lost.
  sed -i 's/let doubt = !is_alone \&\& (self.doubt || is_doubted);/let doubt = !is_alone \&\& is_doubted;/' crates/vc1/src/older/run.rs
}
plant_vc1_older_edges_rough() {
  # Edges of blocks stay as they are.
  sed -i 's/    if film.is_smoothed {/    if film.is_smoothed \&\& shape.across == 0 {/' crates/vc1/src/older/frame.rs
}
plant_mpeg4_real_pieces_without_end() {
  # The same is read for as many pieces as say it.
  sed -i 's/^pub(crate) const TIMES: usize = 2;/pub(crate) const TIMES: usize = 200;/' crates/mpeg4/src/real_blocks.rs
}
plant_mpeg4_real_edges_by_the_first() {
  # An edge is smoothed as the block before it has it.
  sed -i 's/if after > 0 { after } else { before }/if before > 0 { before } else { after }/' crates/dct/src/edges.rs
}
plant_mpeg4_real_long_goes_round() {
  # Long motions go round a step too early.
  sed -i 's/own < -63 {/own < -62 {/' crates/mpeg4/src/real_blocks.rs
}
plant_mpeg4_real_colour_coarse() {
  # One scale of colour is the coarsest.
  sed -i 's/7\.\.=9 => scale/7..=8 => scale/' crates/mpeg4/src/real_blocks.rs
}
plant_mpeg4_real_time_without_turn() {
  # The time is not known to begin anew.
  sed -i 's/if far > HALF {/if far > HALF.wrapping_mul(4) {/; s/far < HALF\.wrapping_neg() {/far < HALF.wrapping_mul(-4) {/' crates/mpeg4/src/real.rs
}
plant_mpeg4_real_first_codes() {
  # The longest codes of first numbers say the same as shorter ones.
  sed -i 's/if size == 9 { 128 } else { 0 }/if size == 10 { 128 } else { 0 }/' crates/mpeg4/src/real_blocks.rs
}
plant_mpeg4_real_joined_twice() {
  # A piece that was read as the end of the one before is read again.
  sed -i 's/taken = is_joined\.into(),/taken = usize::from(is_joined \&\& number > 99),/' crates/mpeg4/src/real_blocks.rs
}
plant_adpcm_flash_turns() {
  # The steps of Flash's differences of 5 bits grow too slowly.
  sed -i 's/8, 10, 13, 16\]/8, 10, 12, 16]/' crates/adpcm/src/lib.rs
}
plant_dsd_first_alone() {
  # The first part of a frame has its filter to the end.
  sed -i 's/find(|own| at < own\.0)/find(|own| at <= own.0)/' crates/dsd/src/packed.rs
}
plant_dsd_one_told() {
  # A table of one number has a bit that says how it is told, as FFmpeg reads it.
  sed -i 's/^            if long > 1 {/            if long > 1 || bits.flag() {/' crates/dsd/src/packed.rs
}
plant_dsd_end_unseen() {
  # A frame that has bytes left at its end is taken.
  sed -i 's/(-ZEROS\.\.8)/(-ZEROS..800)/' crates/dsd/src/packed.rs
}
plant_dsd_too_loud() {
  # A sample can be more than 24 bits have room for.
  sed -i 's/\.clamp(-LOUDEST, LOUDEST)/.clamp(-2 * LOUDEST, 2 * LOUDEST)/' crates/dsd/src/slow.rs
}
plant_disc_low_first() {
  # Of DSF bits are not turned.
  sed -i 's/            1 => true,/            1 | 8 => false,/; s/            8 => false,/            0 => true,/' crates/film/src/disc.rs
}
plant_backward_too_soon() {
  # The filters are made anew a shape too early.
  sed -i 's/if number % CYCLE == CYCLE \/ 2 - 1 {/if number % CYCLE == CYCLE \/ 2 - 2 {/' crates/realaudio/src/backward.rs
}
plant_backward_never_older() {
  # What is older than the window has is forgotten.
  sed -i 's/\*older = \*older \* LEFT + like/*older = *older * LEFT * 0.5 + like/' crates/realaudio/src/backward.rs
}
plant_backward_short_heard() {
  # A frame that is too short is decoded as far as it goes.
  sed -i 's/let Some(frame) = frame\.first_chunk::<SIZE>() else {/let Some(frame) = frame.first_chunk::<{ SIZE - 1 }>() else {/' crates/realaudio/src/backward.rs
}
plant_cook_noise_goes_on() {
  # After a jump the noise is another one.
  sed -i 's/^        self\.noise = SEED;/        self.noise |= SEED;/' crates/realaudio/src/cook.rs
}
plant_sipro_never_new() {
  # After sound that grew beyond all measure the decoder goes on with it.
  sed -i 's/if !is_good {/if !is_good \&\& !is_whole {/' crates/realaudio/src/sipro.rs
}
plant_sipro_other_side() {
  # Between two samples, those before and those after are a third off.
  sed -i 's/place\.wrapping_add(1))\.step_by(3)/place.wrapping_add(0)).step_by(3)/' crates/realaudio/src/sipro.rs
}
plant_sipro_lag_free() {
  # The second echo may be further from the first than can be told.
  sed -i 's/clamp(20, 134)/clamp(20, 135)/' crates/realaudio/src/sipro.rs
}
plant_sipro_lines_as_told() {
  # Lines that lie too close to each other stay there.
  sed -i 's/max(before + GAP \/ 2\.0)/max(before + GAP \/ 9.0)/' crates/realaudio/src/sipro_wide.rs
}
plant_sipro_short_counts() {
  # A packet that is too short is made sound of.
  sed -i 's/let is_whole = packet\.len() == self\.size();/let is_whole = packet.len() <= self.size();/' crates/realaudio/src/sipro.rs
}
plant_sipro_one_filter() {
  # A frame of the wide kind is heard through one filter from its start.
  sed -i 's/self\.after = \[last, /self.after = [older, /' crates/realaudio/src/sipro_wide.rs
}
plant_first_filters_whole() {
  # Filters that do not fit 16 bits are used as they are.
  sed -i 's/^    own\.map(short)$/    own.map(|own| own)/' crates/realaudio/src/first.rs
}
plant_first_signed_gains() {
  # A product beyond 31 bits is moved down with its sign.
  sed -i 's/own\.wrapping_mul(size)\.wrapping_shr(moved)\.cast_signed()/own.wrapping_mul(size).cast_signed().wrapping_shr(moved)/' crates/realaudio/src/first.rs
}
plant_first_goes_on() {
  # After an overflow the filter remembers what it had.
  sed -i 's/if !is_whole {$/if !is_whole \&\& lag > 200 {/' crates/realaudio/src/first.rs
}
plant_first_other_filter() {
  # Where the middle of two filters is none, the older is taken though the frame is louder.
  sed -i 's/if energy <= old_energy {/if energy >= old_energy {/' crates/realaudio/src/first.rs
}
plant_film_real_zero_of_whole() {
  # A picture that is whole in its packet keeps the longer film's time.
  sed -i 's/i64::from(own)\.saturating_sub(self\.zero\.unwrap_or(0))/i64::from(own).saturating_sub(self.zero.map_or(0, |_| 0))/' crates/film/src/real.rs
}
plant_film_real_zero_of_list() {
  # The list of places is asked for the time that is counted from the start.
  sed -i 's/own\.0 <= time\.saturating_add(zero)/own.0 <= time.saturating_add(zero).min(time)/' crates/film/src/real.rs
}
plant_woven_marks_unasked() {
  # A mark is believed though the film marks all blocks.
  sed -i 's/^        let is_first = is_mark \&\& self\.is_marked == Some(true);/        let is_first = is_mark;/' crates/film/src/woven.rs
}
plant_woven_never_waits() {
  # From elsewhere on, the first block that comes is taken for the first of its set.
  sed -i 's/is_waiting: is_elsewhere,/is_waiting: is_elsewhere \&\& self.now.is_some(),/' crates/film/src/woven.rs
}
plant_woven_any_track() {
  # Blocks of pictures are taken for rows of the sound.
  sed -i 's/\&\& number == track$/\&\& number <= track/' crates/film/src/woven.rs
}
plant_cook_last_way() {
  # Of bands that matter as little, the last one is given more bits.
  sed -i 's/(best, \.\.)| worth < \*best)/(best, ..)| worth <= *best)/' crates/realaudio/src/cook.rs
}
plant_cook_shares_turned() {
  # Left has what is told of right.
  sed -i 's/(\*left, \*right) = (own \* one, own \* two)/(*left, *right) = (own * two, own * one)/' crates/realaudio/src/cook.rs
}
plant_cook_loud_at_once() {
  # What a frame says of loudness counts for its own first half.
  sed -i 's/in self\.gains\.iter()\.zip(self\.gains\.iter()\.skip(1))/in gains.iter().zip(gains.iter().skip(1))/' crates/realaudio/src/cook.rs
}
plant_cook_speakers_as_told() {
  # Channels stay in the order of the file.
  sed -i 's/^            own\.place = usize::try_from(before\.count_ones())\.unwrap_or(0);/            own.place = own.place.max(usize::try_from(before.leading_zeros()).unwrap_or(0) \/ 32);/' crates/realaudio/src/cook.rs
}
plant_cook_half_a_byte() {
  # The second of two channels begins after its first byte.
  sed -i 's/own\.get(own\.len()\.wrapping_shr(1)\.\.)?/own.get(own.len().div_ceil(2)..)?/' crates/realaudio/src/cook.rs
}
plant_cook_codes_by_eight() {
  # Codes of nine bits are looked for as if they had eight.
  sed -i 's/if u32::from(own\.0) > QUICK {/if u32::from(own.0) > QUICK + 1 {/' crates/realaudio/src/book.rs
}
plant_real_time_turned() {
  # A picture that is shown earlier than its packet's time is shown later.
  sed -i 's/time\.saturating_sub(i64::from(last\.wrapping_sub(own) & TURN))/time.saturating_add(i64::from(last.wrapping_sub(own) \& TURN))/' crates/film/src/real.rs
}
plant_real_rest_forgotten() {
  # Of a picture that begins within a packet it is not kept how much is left of that.
  sed -i 's/let rest = if within\.whole\.is_none() && !is_whole/let rest = if within.whole.is_some() \&\& !is_whole/' crates/film/src/real.rs
}
plant_real_odd_first() {
  # Of woven sound the odd packets come first.
  sed -i 's/if number % 2 == 1 { rows\.div_ceil(2) }/if number.is_multiple_of(2) { rows.div_ceil(2) }/' crates/film/src/real_heads.rs
}
plant_real_swaps_left() {
  # Sipro's parts stay where they are.
  sed -i 's/^                set(to, other, first);/                set(to, other, first.max(second));/' crates/film/src/real_heads.rs
}
plant_real_next_seen() {
  # A packet is believed though none follows it.
  sed -i 's/new(next)\.is_some() || next\.starts_with/!next.is_empty() || next.starts_with/' crates/film/src/real.rs
}
plant_real_list_unread() {
  # Where decoding can begin is not looked up.
  sed -i 's/if (self\.at\.\.length)\.contains(&self\.lists) {/if (length..self.at).contains(\&self.lists) {/' crates/film/src/real.rs
}
plant_disc_table_believed() {
  # A table of frames is taken though its first one is elsewhere.
  sed -i 's/^            Some(18) => /            Some(18 | 25) => /' crates/film/src/plain.rs
}
plant_musepack_sides_turned() {
  # Of a sum and a difference the wrong one goes to each ear.
  sed -i 's/(\*one + \*other, \*one - \*other)/(*one - *other, *one + *other)/' crates/musepack/src/lib.rs
}
plant_musepack_table_mended() {
  # The number that Musepack's own table lacks is there.
  sed -i 's/const ALL: u32 = 601_080_390;/const ALL: u32 = 601_080_391;/' crates/musepack/src/eight.rs
}
plant_musepack_noise_goes_on() {
  # After a reset noise goes on where it was.
  sed -i '/^        self\.noise = Noise::new();$/d' crates/musepack/src/lib.rs
}
plant_musepack_level_guessed() {
  # Who lands in version 7 hears bands as loud as if their level had been told.
  sed -i 's/levels: \[\[UNKNOWN; 3\]; BANDS\]/levels: [[1; 3]; BANDS]/' crates/musepack/src/sound.rs
}
plant_musepack_cut_unsaid() {
  # A packet that is cut off is not said to be damaged.
  sed -i 's/ || bits\.is_over();/;/' crates/musepack/src/lib.rs
}
plant_pack_one_more() {
  # The frame after the last that is counted begins a bit too early.
  sed -i 's/next = next\.saturating_add(11);/next = next.saturating_add(10);/' crates/film/src/music.rs
}
plant_pack_across_groups() {
  # How long a frame is, where that goes on in the next group of four bytes.
  sed -i 's/let low = group(at\.saturating_add(1))/let low = group(at)/' crates/film/src/pack.rs
}
plant_nellymoser_mean() {
  # The level at which bits are given out is a little off.
  sed -i 's/^const PART: i32 = 4228;/const PART: i32 = 4300;/' crates/nellymoser/src/share.rs
}
plant_nellymoser_noise_goes_on() {
  # After a reset noise goes on where it was.
  sed -i 's/(self\.last, self\.noise) = (\[0\.0; HALF\], SEED);/self.last = [0.0; HALF];/' crates/nellymoser/src/lib.rs
}
plant_speex_exact_cosine() {
  # A number of a cosine as mathematics has it, and not libspeex.
  sed -i 's/own \* (0\.041_487_747 + /own * (0.041_666_667 + /' crates/speex/src/filter.rs
}
plant_speex_lost_as_wide() {
  # The lowest sounds of what is made up are taken away as in a wide stream.
  sed -i 's/lift(to\.as_flattened_mut(), false, /lift(to.as_flattened_mut(), self.is_wide, /' crates/speex/src/narrow.rs
}
plant_speex_folded_not_turned() {
  # What is taken over from below is not turned around.
  sed -i 's/-(Self::FOLDED \* b \* loud))/Self::FOLDED * b * loud)/' crates/speex/src/upper.rs
}
plant_speex_ears_swapped() {
  # Each ear hears what the other should.
  sed -i 's/(\*one \* self\.ears\.0, \*two \* self\.ears\.1)/(*one * self.ears.1, *two * self.ears.0)/' crates/speex/src/lib.rs
}
plant_speex_short_unsaid() {
  # What is cut off is taken for what fills the last byte.
  sed -i 's/ || !rest\.flag();/ || rest.flag();/' crates/speex/src/bits.rs
}
plant_ape_guess() {
  # Where the end of a frame does not tell which way it is counted, always the first is taken.
  sed -i 's/if far\[1\] > far\[0\]/if far[1] > self.long/' crates/ape/src/lib.rs
}
plant_ape_between() {
  # One of the sums of the other kind of 24 bits is cut off.
  sed -i 's/if way == Way::Narrow { cut } else { sum }/if way == Way::Wide { sum } else { cut }/' crates/ape/src/filter.rs
}
plant_ape_sum_unsaid() {
  # The end of a frame is not compared.
  sed -i 's/self\.left > 0 || /self.left < u32::MAX || /' crates/ape/src/lib.rs
}
plant_ape_old_steps() {
  # Before 3.95 a step of none counts as none.
  sed -i 's/if own == 0 \&\& self\.is_new { 0 }/if own == 0 { 0 }/' crates/ape/src/channel.rs
}
plant_film_ape_groups() {
  # A frame that begins within a group begins with it.
  sed -i 's/get(skip\.\.)/get(skip \& 1..)/' crates/film/src/monkey.rs
}
plant_tta_way() {
  # What is learned from the sample two before is half as much.
  sed -i 's/way(second, 2), way(step, 2)/way(second, 2), way(step, 1)/' crates/tta/src/channel.rs
}
plant_tta_sum_unsaid() {
  # A frame's sum is not compared.
  sed -i 's/^        if sum(own) != u32::from_le_bytes(\*told) {$/        if sum(own) != u32::from_le_bytes(*told) \&\& own.is_empty() {/' crates/tta/src/lib.rs
}
plant_film_tag_before() {
  # What a tag before other music said is forgotten.
  sed -i 's/then(|| (self\.at, std::mem::take(&mut self\.notes)))/then(|| (self.at, Notes::default()))/' crates/film/src/bare.rs
}
plant_wavpack_within() {
  # A part of the other channel can grow to more than the whole of it.
  sed -i 's/^            by\.wrapping_add(step)\.min(WHOLE)$/            by.wrapping_add(step).min(WHOLE + 1)/' crates/wavpack/src/passes.rs
}
plant_wavpack_same_bits() {
  # Last bits that are all the same are ones in all that is above 0.
  sed -i 's/^            let last = own & 1;$/            let last = i32::from(own > 0);/' crates/wavpack/src/finish.rs
}
plant_wavpack_sum_unsaid() {
  # What the samples add up to is not compared.
  sed -i 's/^        if add(all) != head\.sum {$/        if add(all) != head.sum \&\& all.is_empty() {/' crates/wavpack/src/block.rs
}
plant_wavpack_noise_level() {
  # How loud a channel is of late follows too fast.
  sed -i 's/^const SLOWLY: u32 = 8;$/const SLOWLY: u32 = 7;/' crates/wavpack/src/words.rs
}
plant_wavpack_dsd_slope() {
  # What helped to guess a bit is not learned.
  sed -i 's/^        if up ^ down < 0 {$/        if up ^ down > 0 {/' crates/wavpack/src/dsd.rs
}
plant_wavpack_bits_turned() {
  # Of eight bits at once the lowest is taken for the first.
  sed -i 's/if own & (0x80 >> (at % 8)) > 0/if own \& (0x01 << (at % 8)) > 0/' crates/dsd/src/slow.rs
}
plant_film_wavpack_near() {
  # A place that is too late is taken for the time that is looked for.
  sed -i 's/^            Some(head) if at < way\.high\.0 && head\.first <= way\.goal => {$/            Some(head) if at < way.high.0 \&\& head.first >= way.goal => {/' crates/film/src/music.rs
}
plant_film_ape_entries() {
  # The last entry of a tag at the end is not read.
  sed -i 's/^        let Some(left) = self\.left\.checked_sub(1) else { return Ok(None) };$/        let Some(left) = self.left.checked_sub(2) else { return Ok(None) };/' crates/film/src/ape.rs
}
plant_theora_long_run() {
  # After the longest run the next one is always of the other kind.
  sed -i 's/^            self\.is_told = self\.left == LONGEST;$/            self.is_told = self.left > LONGEST;/' crates/theora/src/bits.rs
}
plant_realvideo_long_run() {
  # A picture in which nothing changed is refused, as FFmpeg does.
  sed -i 's/if own > self\.whats\.len() {/if own >= self.whats.len() {/' crates/realvideo/src/piece.rs
}
plant_realvideo_second_colour() {
  # The second colour is smoothed by what is told of itself.
  sed -i 's/if is_down \&\& number == 2 {/if is_down \&\& number == 9 {/' crates/realvideo/src/smooth.rs
}
plant_realvideo_times_go_on() {
  # Times do not begin again.
  sed -i 's/a\.wrapping_sub(b) \& 0x1FFF;/a.wrapping_sub(b) \& 0xFFFF;/' crates/realvideo/src/run.rs
}
plant_realvideo_width() {
  # A width as it would be if it were a multiple of 16.
  sed -i 's/\[160, 172, 240/[160, 176, 240/' crates/realvideo/src/head.rs
}
plant_realvideo_joined_once() {
  # Of a piece that was cut in three the last part is lost.
  sed -i 's/while next < pieces\.len() \&\& after_it\.is_none() {/if next < pieces.len() \&\& after_it.is_none() {/' crates/realvideo/src/frame.rs
}
plant_realvideo_read_twice() {
  # Macroblocks are read as often as pieces tell of them.
  sed -i 's/is_none_or(Option::is_some) {/is_none_or(|own| own.is_some() \&\& own.is_none()) {/' crates/realvideo/src/piece.rs
}
plant_film_index_given_up() {
  # An index that was made free is never read.
  sed -i 's/matches!(&kind, b"free" | b"skip" | b"hoov")/matches!(\&kind, b"hoov")/' crates/film/src/mp4.rs
}
plant_film_first_form() {
  # A track of two descriptions tells of the first, whatever its samples have.
  sed -i 's/chunks\.filter(|_| count > 1)/chunks.filter(|_| count > 2)/' crates/film/src/mp4.rs
}
plant_indeo3_not_rounded() {
  # The line above a cell stays as it is.
  sed -i 's/filter(|_| steps > 7)/filter(|_| steps > 70)/' crates/indeo3/src/cell.rs
}
plant_indeo3_halves() {
  # Of samples that are there twice only the left one counts for each block, and not for a cell.
  sed -i 's/let mut from = if is_first { evened(above) } else { above };/let mut from = if is_first || y % 8 == 0 { evened(above) } else { above };/' crates/indeo3/src/cell.rs
}
plant_indeo3_behind() {
  # What is behind the end of a sample is read.
  sed -i 's/own\.get(\.\.long)\.unwrap_or(own)/own.get(..long.saturating_add(99)).unwrap_or(own)/' crates/indeo3/src/head.rs
}
plant_indeo3_half() {
  # A side of 8 is not cut into 4 and 4.
  sed -i 's/if side <= 8 {/if side < 8 {/' crates/indeo3/src/frame.rs
}
plant_indeo3_place() {
  # A picture is made of what is in its own place.
  sed -i 's/if head\.place == 0 { second } else { first }/if head.place == 0 { first } else { second }/' crates/indeo3/src/run.rs
}
plant_indeo3_left_unseen() {
  # What is left as it is counts as known.
  sed -i 's/has_motion || block\.left == 4/has_motion || block.left <= 4/' crates/indeo3/src/cell.rs
}
plant_indeo5_all_steps() {
  # Blocks with nothing stored have steps in all bands.
  sed -i 's/has_all_steps && number == 0/has_all_steps \&\& number < 9/' crates/indeo5/src/frame.rs
}
plant_indeo5_empty_stays() {
  # A band that is empty does not move.
  sed -i 's/if is_empty && !(own.as_first && first.len() == count)/if is_empty \&\& (!own.as_first || !first.is_empty())/' crates/indeo5/src/band.rs
}
plant_indeo5_chain() {
  # A picture of the first kind is made of the last, whatever that is.
  sed -i 's/Kind::Chain => chain,/Kind::Chain => side.or(chain),/' crates/indeo5/src/run.rs
}
plant_indeo5_sum_of_all() {
  # The sum is over what is not to be seen too.
  sed -i 's/for own in row.iter().take(width) {/for own in row.iter().take(width.max(self.width)) {/' crates/indeo5/src/frame.rs
}
plant_indeo5_halves() {
  # Motions of smaller bands are cut and not rounded.
  sed -i 's/saturating_add(ratio.wrapping_shr(1))/saturating_add(ratio.wrapping_shr(9))/' crates/indeo5/src/band.rs
}
plant_indeo5_second_band() {
  # What is high downwards counts a little more.
  sed -i 's/\[1, -6, 1\]/[1, -7, 1]/' crates/indeo5/src/frame.rs
}
plant_indeo5_outside() {
  # Beyond the last row is nothing.
  sed -i 's/y.min(last).max(0)/y.min(last.wrapping_add(1)).max(0)/' crates/indeo5/src/moved.rs
}
plant_indeo5_old_first() {
  # Only blocks of both ways go on from the one before.
  sed -i 's/is_small, is_carried: true, order }/is_small, is_carried: !is_small, order }/' crates/indeo5/src/tables.rs
}
plant_indeo5_old_step() {
  # Steps are a little smaller.
  sed -i 's/^const PARTS: u32 = 9;/const PARTS: u32 = 10;/' crates/indeo5/src/tables.rs
}
plant_indeo5_old_quarter() {
  # No quarter of a block counts twice.
  sed -i 's/let half = if is_small { 2 } else { 4 };/let half = if is_small { 0 } else { 4 };/' crates/indeo5/src/haar.rs
}
plant_indeo5_old_rounds() {
  # Four bands are cut and not rounded.
  sed -i 's/low.wrapping_add(upright).wrapping_add(2)/low.wrapping_add(upright).wrapping_add(1)/' crates/indeo5/src/frame.rs
}
plant_indeo5_old_ways() {
  # What blocks are is not kept for the next picture.
  sed -i 's/own.is_old \&\& number != 0/own.is_old \&\& number == 9/' crates/indeo5/src/old.rs
}
plant_indeo5_steps_taken() {
  # A band has the steps of the first though it has none.
  sed -i 's/own.steps_as_first \&\& own.has_steps/own.steps_as_first/' crates/indeo5/src/band.rs
}
plant_svq1_from_outside() {
  # A block may come from one sample too far on the right.
  sed -i 's/let most = all\.saturating_sub(N)\.saturating_sub(at)\.saturating_mul(2);/let most = all.saturating_sub(N).saturating_sub(at).saturating_mul(2).saturating_sub(1);/' crates/svq1/src/frame.rs
}
plant_svq1_colours_cut() {
  # Half a row of colours is left out, as FFmpeg does.
  sed -i 's/if plane > 0 { own\.div_ceil(4) } else { own }/if plane > 0 { own \/ 4 } else { own }/' crates/svq1/src/frame.rs
}
plant_svq1_motion_goes_on() {
  # Motions beyond 31 do not go round.
  sed -i 's/wrapping_add(32) \& 63;/wrapping_add(32) \& 127;/' crates/svq1/src/frame.rs
}
plant_svq1_first_row() {
  # In the first row the middle one of three is expected too.
  sed -i 's/        if row == 0 {/        if row == usize::MAX {/' crates/svq1/src/frame.rs
}
plant_svq1_lost_unseen() {
  # A lost sample leaves no doubt.
  sed -i 's/                own\.doubt = true;/                own.doubt = false;/' crates/svq1/src/run.rs
}
plant_svq3_part_not_cut() {
  # How much of a motion is taken is only rounded to halves, and not cut off in twelfths before.
  sed -i 's/Some(own\.wrapping_add(3)\.div_euclid(6))/Some(own.wrapping_add(4).div_euclid(6))/' crates/svq3/src/piece.rs
}
plant_svq3_read_twice() {
  # Macroblocks are read as often as pieces tell of them.
  sed -i 's/if \*self\.done\.get(at)? {/if *self.done.get(at)? \&\& first == at.wrapping_add(1) {/' crates/svq3/src/piece.rs
}
plant_svq3_mark() {
  # The bytes of the mark's remainder come in the other order.
  sed -i 's/zip(\[low, high, low, high\])/zip([high, low, high, low])/' crates/svq3/src/head.rs
}
plant_svq3_tail() {
  # The last bytes of a piece stay where they are.
  sed -i 's/self\.tail\.iter()\.chain(self\.own\.iter()\.skip(self\.tail\.len()))/self.own.iter().chain(self.tail.iter().skip(self.own.len()))/' crates/svq3/src/head.rs
}
plant_svq3_across_pieces() {
  # Blocks are made of what is in another piece.
  sed -i 's/above: since >= across }/above: since >= across || y > 0 }/' crates/svq3/src/piece.rs
}
plant_svq3_fine() {
  # Coarse scales are read as the fine ones are.
  sed -i 's/if self\.scale < FINE_BELOW {/if self.scale <= FINE_BELOW {/' crates/svq3/src/piece.rs
}
plant_film_real_second_times() {
  # Pictures of RealVideo 2 are shown when their packets say, which is in the order they are stored in.
  sed -i 's/b"RV20" => (bits\.wrapping_shr(30), Some(bits\.wrapping_shr(10) \& TURN)),/b"RV20" => (bits.wrapping_shr(30), None),/' crates/film/src/real_heads.rs
}
plant_atrac_minus_is_plus() {
  # Plain and coded numbers of ATRAC3 have the other sign.
  sed -i 's/if bits\.flag() { -own } else { own }/if bits.flag() { own } else { -own }/' crates/atrac/src/three.rs
}
plant_atrac_blocks_as_ffmpeg() {
  # The last block of a frame of ATRAC3 is left out.
  sed -i 's/let count = bits\.count(5)\.wrapping_add(1);/let count = bits.count(5).max(1);/' crates/atrac/src/three.rs
}
plant_atrac_levels_now() {
  # A frame is not made as loud as the next one begins.
  sed -i 's/\*to = own \* slope \* by + last;/*to = own * slope + last * by;/' crates/atrac/src/three.rs
}
plant_atrac_tones_alone() {
  # Tones are where nothing else is, and not added to it.
  sed -i 's/        \*to += tone;/        *to = if *tone == 0.0 { *to } else { *tone };/' crates/atrac/src/three.rs
}
plant_atrac_long_as_short() {
  # Long blocks of the first ATRAC have their lines where short ones do.
  sed -i 's/let at = if is_short {/let at = if is_short || from > 0 {/' crates/atrac/src/one.rs
}
plant_atrac_high_too_soon() {
  # The high band of the first ATRAC comes as many samples too soon as the others need.
  sed -i 's/self\.second\.join(&both, self\.later\.iter()\.chain(high), to);/self.second.join(\&both, high.iter().chain(\&self.later), to);/' crates/atrac/src/one.rs
}
plant_atrac_real_as_it_is() {
  # The bytes of RealMedia are taken as they are.
  sed -i 's/is_mixed: format\.codec == REAL,/is_mixed: format.codec == ONE,/' crates/atrac/src/lib.rs
}
plant_atrac_past_the_end() {
  # A frame that does not begin as one is played nevertheless.
  sed -i 's/if bits\.read(begins\.0) != begins\.1 {/if bits.read(begins.0) == 1 {/' crates/atrac/src/three.rs
}
plant_atrac_plus_noise_alike() {
  # Every band has the same noise.
  sed -i 's/begins\.wrapping_add(band\.wrapping_mul(BAND))/begins.wrapping_add(band.wrapping_mul(SAMPLES))/' crates/atrac/src/plus.rs
}
plant_atrac_plus_noise_own_side() {
  # Noise is as loud as the unit's number says, not the band's sides.
  sed -i 's/is_swapped\.get(band)/is_swapped.get(unit)/' crates/atrac/src/plus.rs
}
plant_atrac_plus_slope_too_soon() {
  # A band begins with the slope that its own frame ends with.
  sed -i 's/\.zip(slope(before))/.zip(slope(now))/' crates/atrac/src/plus.rs
}
plant_atrac_plus_low_elsewhere() {
  # The channel for low sounds comes a place too late.
  sed -i 's/const LOW: usize = 3;/const LOW: usize = 4;/' crates/atrac/src/plus.rs
}
plant_atrac_plus_tones_of_no_band() {
  # Tones of bands that are not there fade in the next frame.
  sed -i 's/now\.tones\.silence(channel, band);/now.tones.silence(channel, band ^ 1);/' crates/atrac/src/plus.rs
}
plant_atrac_plus_lines_not_as_first() {
  # What the second channel has of the first is where it says it is silent.
  sed -i 's/\.filter(|_| code == 0)/.filter(|_| code != 0)/' crates/atrac/src/plus/read.rs
}
plant_atrac_plus_weights_swapped() {
  # The weights of words are those of the other channel.
  sed -i 's/WORD_WEIGHTS\.get(usize::from(first\.is_some()))/WORD_WEIGHTS.get(usize::from(first.is_none()))/' crates/atrac/src/plus/read.rs
}
plant_atrac_plus_gain_steps() {
  # Gains reach the next level a sample too soon.
  sed -i 's/f32::from(quarter) \/ 4\.0/f32::from(quarter) \/ 3.0/' crates/atrac/src/plus/gains.rs
}
plant_atrac_plus_tone_ends_early() {
  # Tones end four samples too soon.
  sed -i 's/ends\.and_then(|own| past(own\.wrapping_add(1)))/ends.and_then(past)/' crates/atrac/src/plus/tones.rs
}
plant_atrac_plus_lead_too_short() {
  # Two frames are taken to be enough before one that is to be heard.
  sed -i 's/pub const LEAD: usize = 3;/pub const LEAD: usize = 2;/' crates/atrac/src/lib.rs
}
plant_film_mini_disc_mono() {
  # All that MiniDiscs have is taken for one channel.
  sed -i 's/        size: channels\.wrapping_mul(FIRST),/        size: FIRST,/' crates/film/src/sony.rs
}
plant_film_sony_secret_heard() {
  # Encrypted sound is handed on as if it were not.
  sed -i 's/if !matches!(two(own, 6)?, 0xFFFF | 0xFF80) {/if two(own, 6)? == 0 {/' crates/film/src/sony.rs
}
plant_film_sony_no_pair() {
  # That channels are coded as a pair is not said.
  sed -i 's/is_pair: all \& 0x2_0000 != 0,/is_pair: all \& 0x4_0000 != 0,/' crates/film/src/sony.rs
}
plant_film_sony_tag_as_head() {
  # The tag before Sony's head is taken for that head.
  sed -i "s/b'I' | b'e', b'D' | b'a'/b'I', b'D'/" crates/film/src/id3.rs
}
plant_aac_begins_anywhere() {
  # Frames of USAC that go on from the one before are said to be good to begin with.
  sed -i 's/self\.unified\.is_none() || frame\.first()\.is_some_and(|own| own \& 0x80 != 0)/self.unified.is_none() || !frame.is_empty()/' crates/aac/src/lib.rs
}
plant_film_real_past_the_end() {
  # Where a chunk ends after the file, more is asked for from there.
  sed -i 's/if least == 0 { Some(&\[\]\[\.\.\]) } else/if least > MOST { Some(\&[][..]) } else/' crates/film/src/real.rs
}
plant_film_sony_never_ends() {
  # What is not Sony's head is a part without bytes, and so the next is the same.
  sed -i 's/Form::Oma => (name, 0, u64::MAX, 0),/Form::Oma => (name, 0, 0, 0),/' crates/film/src/plain.rs
}
plant_qdm_sum_passed_over() {
  # A packet whose sum is wrong is heard all the same.
  sed -i 's/\.wrapping_add(low\.wrapping_mul(2)) != sum {/.wrapping_add(low.wrapping_mul(2)) != sum \&\& low > 255 {/' crates/qdm/src/lib.rs
}
plant_qdm_levels_stay() {
  # The levels of the spectrum's parts don't go down from packet to packet.
  sed -i 's/\*own = own\.saturating_sub(1);/*own = own.saturating_sub(0);/' crates/qdm/src/lib.rs
}
plant_qdm_lead_too_short() {
  # One packet is said to be enough after a jump.
  sed -i 's/pub const LEAD: usize = 2;/pub const LEAD: usize = 1;/' crates/qdm/src/lib.rs
}
plant_qdm_entries_stay() {
  # Entries that a packet does not tell are as loud as before.
  sed -i 's/if sum > 0 { sum\.wrapping_sub(1) } else { sum }/if sum > 0 { sum.wrapping_sub(0) } else { sum }/' crates/qdm/src/bands.rs
}
plant_qdm_shared_as_own() {
  # In bands that channels share, one of three is as far from 0 as elsewhere.
  sed -i 's/const THREE: \[f32; 2\] = \[0\.92, 0\.89\];/const THREE: [f32; 2] = [0.92, 0.92];/' crates/qdm/src/bands.rs
}
plant_qdm_corner_not_early() {
  # The bands just before a corner have some of both entries.
  sed -i 's/= \[(4, 1), (10, 4)\];/= [(4, 1), (10, 3)];/' crates/qdm/src/bands.rs
}
plant_qdm_cut_tone_heard() {
  # A tone that is not whole is heard, and no damage.
  sed -i 's/if bits\.is_over() {/if bits.is_over() \&\& line > 255 {/' crates/qdm/src/tones.rs
}
plant_qdm_line_not_turned() {
  # What a tone adds below the first line is not the other way round.
  sed -i 's/(2usize\.wrapping_sub(at), -1\.0)/(2usize.wrapping_sub(at), 1.0)/' crates/qdm/src/tones.rs
}
plant_qdm_one_channel_reset() {
  # A reset leaves the second half of the last wave.
  sed -i 's/inner\.last = \[\[0\.0; MOST_LINES\]; MOST_CHANNELS\];/inner.filter.reset();/' crates/qdm/src/lib.rs
}
plant_film_index_packed_in_packed() {
  # As much is unpacked as there is.
  sed -i 's/if decoded\.data\.len() >= room {/if decoded.data.len() > room {/' crates/film/src/mp4.rs
}
plant_film_plain_end_too_soon() {
  # Few bytes in hand near the end are taken for the end.
  sed -i 's/if own\.len() < PIECE \&\& wide(own\.len()) < left {/if left >= 24 {/' crates/film/src/plain.rs
}
plant_film_leads_in_a_circle() {
  # What is not the head of anything is wanted again and again: the reader's own limit ends that, with another error.
  sed -i 's/if own\.len() < PIECE \&\& wide(own\.len()) < left {/if left >= 24 || wide(own.len()) < left {/; s/None if own\.len() < crate::id3::HEAD => return None,/None if own.len() < PIECE => return None,/' crates/film/src/plain.rs
}
plant_qdm_first_noise_flat() {
  # The noise of a line is not in the next one.
  sed -i 's/to\.0 += real - before\.0;/to.0 += real - before.0 * 0.0;/' crates/qdm/src/first.rs
}
plant_qdm_first_ends_at_packet() {
  # Tones don't go on in the next packet.
  sed -i 's/let Some(own) = own\.get_mut(at % AHEAD)/let Some(own) = own.get_mut(at)/' crates/qdm/src/first.rs
}
plant_qdm_first_long_code() {
  # A code of 16 bits is never found.
  sed -i 's/u16::MAX\.wrapping_shr(16u32\.wrapping_sub((\*bits)\.into()))/1u16.wrapping_shl((*bits).into()).wrapping_sub(1)/' crates/qdm/src/bits.rs
}
plant_qdm_first_class() {
  # Two channels share the bits a second as one has them.
  sed -i 's/let one = if head\.channels == 2 { one\.wrapping_mul(3) \/ 2 }/let one = if head.channels == 3 { one.wrapping_mul(3) \/ 2 }/' crates/qdm/src/first.rs
}
plant_qdm_first_sum() {
  # A wrong sum is no damage.
  sed -i 's/if u16::from_le_bytes(\[byte(packet, 4), byte(packet, 5)\]) != sum {/if u16::from_le_bytes([byte(packet, 4), byte(packet, 5)]) > sum.saturating_add(9999) {/' crates/qdm/src/first.rs
}
plant_qdm_first_goes_on_after_damage() {
  # What sounded before damage goes on after it.
  sed -i 's/^                self\.silence();$/                self.tones.clear();/' crates/qdm/src/first.rs
}
plant_qdm_first_past_the_end() {
  # Noise may go on after the packet's end.
  sed -i 's/if at > 15 {/if at > 90 {/' crates/qdm/src/first.rs
}
plant_shorten_mean_not_rounded() {
  # The mean of the last blocks is cut off, as in the first versions.
  sed -i 's/let half = if block\.version < 2 { 0 } else { count\.wrapping_shr(1) };/let half = if block.version < 9 { 0 } else { count.wrapping_shr(1) };/' crates/shorten/src/channel.rs
}
plant_shorten_silence_keeps_mean() {
  # The oldest mean is taken for a newer one.
  sed -i 's/self\.oldest = self\.oldest\.wrapping_add(1);/self.oldest = self.oldest.wrapping_add(2);/' crates/shorten/src/channel.rs
}
plant_shorten_first_version_low() {
  # The first version's count of lowest bits is taken as those of the others.
  sed -i 's/let low = if block\.version == 0 { low\.checked_sub(1)/let low = if block.version == 9 { low.checked_sub(1)/' crates/shorten/src/channel.rs
}
plant_shorten_bytes_not_turned() {
  # What the program took the wrong way round stays so.
  sed -i 's/if self\.head\.is_swapped {/if self.head.is_swapped \&\& count > 9 {/' crates/shorten/src/lib.rs
}
plant_shorten_number_without_end() {
  # Of zeros for ever more are wanted for ever.
  sed -i 's/Err(Stop::Short) if !is_all \&\& own\.len() < self\.most() => return Step::More,/Err(Stop::Short) if !is_all => return Step::More,/' crates/shorten/src/lib.rs
}
plant_shorten_not_as_loud() {
  # What is louder than a sample can be goes round.
  sed -i 's/\*to = own\.clamp(!most, most);/*to = own.max(!most);/' crates/shorten/src/channel.rs
}
plant_shorten_length_unknown() {
  # A length that nobody told is 0.
  sed -i 's/track\.ends = Some(all)\.filter(|own| \*own > 0);\(.*\)/track.ends = Some(all).filter(|own| *own > 0 || self.is_short || length > 0);\1/' crates/film/src/music.rs
}
plant_vp6_smooths_more() {
  # The degree beside is taken for how much edges are smoothed.
  sed -i 's/let smooth = if head\.smooths { at(&SMOOTH, degree) }/let smooth = if head.smooths { at(\&SMOOTH, degree ^ 1) }/' crates/vp6/src/make.rs
}
plant_vp6_number_kept() {
  # The number that version 6.0 loses is there.
  sed -i 's/LEFT_OUT => own\.all\[0\]\[4\] = 0,/LEFT_OUT => own.all[0][4] |= 0,/' crates/vp6/src/make.rs
}
plant_vp6_vector_rounded_down() {
  # A vector goes back by whole samples only: what is between is taken from the wrong side.
  sed -i 's/if rest != 0 \&\& by < 0 { 1usize }/if rest != 0 \&\& by < -9 { 1usize }/' crates/vp6/src/guess.rs
}
plant_vp6_codes_last_first() {
  # Of codes that are as often, the one made last comes last.
  sed -i 's/list = put(rest, (sum, made), |other| other < sum);/list = put(rest, (sum, made), |other| other <= sum);/' crates/vp6/src/numbers.rs
}
plant_vp6_damage_unsaid() {
  # What is made of a damaged picture is said to be whole.
  sed -i 's/is_sound &= from\.is_some_and(|own| own\.is_whole);/is_sound \&= from.is_some();/' crates/vp6/src/make.rs
}
plant_vp6_doubt_not_handed_on() {
  # A picture made of what may be missing is called complete.
  sed -i 's/own\.complete \&= !entry\.doubt;/own.complete \&= true;/' crates/vp6/src/run.rs
}
plant_vp6_fields_alike() {
  # The second field of a square is taken from where the first is.
  sed -i 's/let down = if step > 1 { down }/let down = if step > 1 { down.saturating_sub(1) }/' crates/vp6/src/make.rs
}
plant_vp6_not_turned() {
  # A film whose lowest row comes first is shown upside down.
  sed -i 's/let row = if from_below { rows\.next_back() }/let row = if from_below \&\& high < 9 { rows.next_back() }/' crates/vp6/src/run.rs
}
plant_vp6_frames_unpaid() {
  # Only the frame's own bytes are paid for, not its samples.
  sed -i 's/spend(&mut self\.work, self\.limits, cost\.saturating_add(FRAME_WORK))?;/spend(\&mut self.work, self.limits, cost.min(FRAME_WORK))?;/' crates/vp6/src/run.rs
}
plant_film_near_nothing() {
  # A search is begun also where nothing is left to read.
  sed -i 's/(!reader\.wants\.is_empty())\.then_some(reader)/Some(reader)/' crates/film/src/lib.rs
}
plant_unicode_runs_joined_wrong() {
  # What follows a run from right to left is shown on its right.
  sed -i 's/if self\.level\.is_multiple_of(2) { (self, after) }/if self.level.is_multiple_of(1) { (self, after) }/' crates/unicode/src/bidi.rs
}
plant_unicode_bracket_holds_what_is_before() {
  # A letter before the bracket counts as one in it.
  sed -i 's/(pair\.with, pair\.against) = (with > from, against > from);/(pair.with, pair.against) = (with.is_some(), against > from);/' crates/unicode/src/bidi.rs
}
plant_unicode_cost_too_low() {
  # A character is said to cost next to nothing.
  sed -i 's/^pub const LEVELS_WORK: u64 = 64;/pub const LEVELS_WORK: u64 = 4;/' crates/unicode/src/bidi.rs
}
plant_svg_pictures_in_pictures() {
  # A picture that is a drawing gets the caller's pictures too.
  sed -i 's/match crate::render(data, size, self\.sources\.fonts, limits, &mut work)/match crate::render_with(data, size, self.sources, limits, \&mut work)/' crates/svg/src/image.rs
}
plant_svg_entities_anyway() {
  # Entities are expanded also if none are wanted.
  sed -i 's/^            internal_entities: limits\.max_entities > 0,/            internal_entities: true,/; s/^                max_entities: limits\.max_entities,/                max_entities: limits.max_entities.max(9),/' crates/svg/src/document.rs
}
plant_svg_goes_on_after_its_end() {
  # What comes after a drawing's end is taken for a part of it.
  sed -i 's/self\.is_full |= self\.open\.is_none();/self.is_full |= self.elements.is_empty();/' crates/svg/src/document.rs
}
plant_svg_unfinished_unsaid() {
  # A drawing that was not handed over to its end is said to be whole.
  sed -i 's/^        self\.open\.is_some()$/        self.open.is_some_and(|own| own > 9)/' crates/svg/src/document.rs
}
plant_film_heads_from_anywhere() {
  # The first headers are kept with the start code of the picture that comes after them.
  sed -i 's/all.truncate(all.len().saturating_sub(4))/all.truncate(all.len().saturating_sub(3))/' crates/film/src/pictures.rs
}
plant_zip_first_shared() {
  # The first of two that share bytes is not marked.
  sed -i 's/other.odd.add(Oddity::Overlaps)/other.odd.add(Oddity::HeadersDisagree)/' crates/zip/src/ordinary.rs
}
plant_zip_farthest() {
  # How far entries reached is forgotten at each one.
  sed -i 's/if its_end >= end {/if its_end >= end || end > 0 {/' crates/zip/src/ordinary.rs
}
plant_zip_shared_read() {
  # Entries that share bytes are unpacked.
  sed -i 's/item.odd.has(Oddity::Overlaps)/item.odd.has(Oddity::SameName)/' crates/zip/src/ordinary.rs
}
plant_zip_unclaimed() {
  # Bytes that no entry has are not told.
  sed -i 's/unclaimed > 0/unclaimed > 9/' crates/zip/src/ordinary.rs
}
plant_zip_shift() {
  # What stands before the archive does not shift the entries.
  sed -i 's/item.at.saturating_add(shift)/item.at.saturating_add(shift.min(1))/' crates/zip/src/ordinary.rs
}
plant_zip_sizes_lack() {
  # Sizes of 0 beside the data never disagree.
  sed -i 's/(may_lack \&\& own == 0)/(may_lack || own == 0)/' crates/zip/src/ordinary.rs
}
plant_zip_names_unpaid() {
  # Comparing names is not paid by how many there are.
  sed -i 's/usize::BITS\.saturating_sub(self\.items\.len()\.leading_zeros())/self.items.len().leading_zeros() > 999/' crates/zip/src/ordinary.rs
}
plant_zip_up() {
  # A name may lead out of the folder.
  sed -i 's/part == b".."/part == b"..."/' crates/paths/src/lib.rs
}
plant_zip_drive() {
  # A drive in a name is not seen.
  sed -i 's/matches!(name, \[letter, b'\'':'\'', ..\]/matches!(name, [letter, b'\'':'\'', b'\'':'\'', ..]/' crates/paths/src/lib.rs
}
plant_zip_ibm() {
  # Old names are read one place off.
  sed -i 's/usize::from(at % 32)/usize::from(at % 31)/' crates/zip/src/path.rs
}
plant_zip_capitals() {
  # Names that differ in capitals are two.
  sed -i 's/u8::to_ascii_lowercase/u8::to_owned/' crates/paths/src/lib.rs
}
plant_zip_checksum() {
  # The checksum is not looked at.
  sed -i 's/!= crc {/!= crc \&\& crc == 0 {/' crates/zip/src/lib.rs
}
plant_zip_strict_gap() {
  # Something between two entries of a document passes.
  sed -i 's/return refused("something lies between two entries");/return refused("something lies before the directory");/' crates/zip/src/local.rs
}
plant_ppmd_join() {
  # Free pieces are never joined.
  sed -i 's#if self\.until_join == 0 {#if self.until_join == 7_000 {#' crates/ppmd/src/model.rs
}
plant_ppmd_halve() {
  # Bytes that fall to nothing are kept.
  sed -i 's#if left != count {#if left == 0 {#' crates/ppmd/src/model.rs
}
plant_ppmd_more() {
  # A byte is found too easily in contexts with many.
  sed -i 's#reaches(15)#reaches(99)#' crates/ppmd/src/model.rs
}
plant_ppmd_end() {
  # What is left at the end is not looked at.
  sed -i 's#None if range\.is_done() => Ok(()),#None if range.is_done() || size > 0 => Ok(()),#' crates/ppmd/src/lib.rs
}
plant_ppmd_memory() {
  # All memory that is said is taken.
  sed -i 's#\.unwrap_or(usize::MAX)\.min(needed);#.unwrap_or(usize::MAX).max(needed / usize::MAX);#' crates/ppmd/src/lib.rs
}
plant_zip_behind() {
  # Data behind the end of deflate64 is let through.
  sed -i 's#None if used != packed\.len() =>#None if used > packed.len() =>#' crates/zip/src/packing.rs
}
plant_inflate_64() {
  # Deflate64 has no longer distances.
  sed -i 's#symbol\.checked_sub(30)#symbol.checked_sub(32)#' crates/inflate/src/lib.rs
}
plant_window_before() {
  # A copy from before the beginning is taken for one of nothing.
  sed -i 's#back == 0 || back > written || back#back == 0 || back > written.max(back) || back#' crates/window/src/lib.rs
}
plant_window_frames() {
  # A copy may reach into the frame before.
  sed -i 's#let written = self\.at\.wrapping_sub(self\.frame);#let written = self.at;#' crates/window/src/lib.rs
}
plant_tar_holes() {
  # The blocks with more holes are taken for heads.
  sed -i 's#field(482, 483) != \[0\]#field(482, 483) == [9]#' crates/tar/src/head.rs
}
plant_tar_two_sizes() {
  # The size that is said before an entry does not count.
  sed -i 's#before\.own\.size\.or(head\.size)#head.size.or(before.own.size)#' crates/tar/src/lib.rs
}
plant_tar_unpaid() {
  # Heads are free.
  sed -i 's#const HEAD_WORK: u64 = 1500;#const HEAD_WORK: u64 = 0;#' crates/tar/src/lib.rs
}
plant_gzip_sum() {
  # The checksum is not looked at.
  sed -i 's#u32::from_le_bytes(\*said) != sum ||#u32::from_le_bytes(*said) == !sum ||#' crates/gzip/src/lib.rs
}
plant_gzip_members() {
  # Members with nothing in them are free.
  sed -i 's#spend(MEMBER_WORK)?;#spend(MEMBER_WORK / 4000)?;#' crates/gzip/src/lib.rs
}
plant_bzip2_sum() {
  # The checksum of a block is not looked at.
  sed -i 's#sum::crc32(out\.from(begin)) != sum#sum::crc32(out.from(begin)) == 1#' crates/bzip2/src/lib.rs
}
plant_bzip2_all_sums() {
  # That of a stream is not looked at.
  sed -i 's#if sum == all {#if sum == all || all != 0 {#' crates/bzip2/src/lib.rs
}
plant_bzip2_run() {
  # A run of four is told wrong.
  sed -i 's#const RUN: u32 = 4;#const RUN: u32 = 5;#' crates/bzip2/src/block.rs
}
plant_bzip2_unpaid() {
  # Streams with nothing in them are free.
  sed -i 's#const STREAM_WORK: u64 = 500;#const STREAM_WORK: u64 = 0;#' crates/bzip2/src/lib.rs
}
plant_lzma_index() {
  # The index is not compared with the blocks.
  sed -i 's#if said != \*own {#if said != *own \&\& blocks.is_empty() {#' crates/lzma/src/xz.rs
}
plant_lzma_check() {
  # The checksum of a block is not looked at.
  sed -i 's#if is_right { Ok(()) } else { Err(Error::Sum) }#if is_right || !content.is_empty() { Ok(()) } else { Err(Error::Sum) }#' crates/lzma/src/xz.rs
}
plant_lzma_sparc() {
  # Calls of SPARC lead elsewhere.
  sed -i 's#\.wrapping_add(0x0100_0000)#.wrapping_add(0x0080_0000)#' crates/lzma/src/branch.rs
}
plant_lzma_order() {
  # The filters are undone in the order in which they were used.
  sed -i 's#head\.filters\.iter()\.rev()\.flatten()#head.filters.iter().flatten()#' crates/lzma/src/xz.rs
}
plant_lzma_bcj2_rest() {
  # Parts of BCJ2 that are too short pass.
  sed -i 's#if left == 0 && range\.is_done()#if left == 0 || range.is_done()#' crates/lzma/src/branch.rs
}
plant_zstd_sum() {
  # The checksum is not looked at.
  sed -i 's#if head\.has_sum {#if head.has_sum \&\& head.window == 1 {#' crates/zstd/src/lib.rs
}
plant_zstd_size() {
  # The size that a head says is not compared.
  sed -i 's#head\.size\.is_some_and(|said| said != size)#head.size.is_some_and(|said| said != size \&\& size > 1_000_000)#' crates/zstd/src/lib.rs
}
plant_zstd_frames() {
  # Frames with nothing in them are free.
  sed -i 's#meter\.spend(1, FRAME_WORK)?;#meter.spend(0, FRAME_WORK)?;#' crates/zstd/src/lib.rs
}
plant_seven_ring() {
  # Two steps may lead to one.
  sed -i 's#^\( *\)if std::mem::replace(is_joined, true) || std::mem::replace(is_used, true) {#\1*is_joined = true;\n\1if std::mem::replace(is_used, true) {#' crates/7z/src/head.rs
}
plant_seven_sum() {
  # The checksum of a file is not looked at.
  sed -i 's#part\.sum\.is_some_and(|sum| sum != crc32(&\[own\]))#part.sum.is_some_and(|sum| sum == 0)#' crates/7z/src/lib.rs
}
plant_seven_parts() {
  # Files may reach behind the end of their block.
  sed -i 's#\.filter(|end| \*end <= all)#.filter(|end| *end <= u64::MAX / 2)#' crates/7z/src/head.rs
}
plant_seven_kinds() {
  # A link is a device.
  sed -i 's#10 => Kind::Link#12 => Kind::Link#' crates/7z/src/files.rs
}
plant_rar_head_sum() {
  # The checksum of a head is not looked at.
  sed -i 's#if crc32(&\[all.get(..len).unwrap_or_default()\]) != sum {#if all.is_empty() \&\& crc32(\&[all]) != sum {#' crates/rar/src/head5.rs
}
plant_rar_old_head_sum() {
  # That of an older one.
  sed -i 's#if wanted != \[low, high\] {#if wanted != [low, high] \&\& len == 0 {#' crates/rar/src/head3.rs
}
plant_rar_blake() {
  # The newer checksum is taken for right.
  sed -i 's#Sum::Blake(sum) => sum == blake::blake2sp(own),#Sum::Blake(sum) => sum != [0; 32] || sum == blake::blake2sp(own),#' crates/rar/src/lib.rs
}
plant_rar_solid() {
  # Each file begins with nothing before it.
  sed -i 's#is_packed && file.is_solid#is_packed \&\& file.is_solid \&\& file.data.is_empty()#' crates/rar/src/list.rs
}
plant_rar_volumes() {
  # The first part of a file is all of it.
  sed -i 's#packed.parts.1 = self.parts.len();#packed.parts.1 = packed.parts.1.min(self.parts.len());#' crates/rar/src/list.rs
}
plant_rar_cut() {
  # A file whose end is in no volume is not told.
  sed -i 's#if self.waits {#if self.waits \&\& self.items.is_empty() {#' crates/rar/src/list.rs
}
plant_rar_far() {
  # Copies from far are as long as they say.
  sed -i 's#usize::from(far > 0x4_0000)#usize::from(far > 0x8_0000)#' crates/rar/src/lz5.rs
}
plant_rar_old_far() {
  # And in RAR 3.
  sed -i 's#usize::from(far >= 0x4_0000)#usize::from(far >= 0x4_0001)#' crates/rar/src/lz3.rs
}
plant_rar_escape() {
  # What means no byte is forgotten where nothing is said of it.
  sed -i 's#^\( *\)if flags & 0x40 != 0 {#\1if flags \& 0x40 == 0 {\n\1    self.escape = 2;\n\1} else {#' crates/rar/src/lz3.rs
}
plant_rar_low_times() {
  # The low bits of a distance are not repeated.
  sed -i 's#self.low_times = LOW_TIMES;#self.low_times = LOW_TIMES / 32;#' crates/rar/src/lz3.rs
}
plant_rar_picture() {
  # The colour between the others is not added to the third.
  sed -i 's#\*c = c.wrapping_add(\*b);#*c = c.wrapping_add(*b \& 127);#' crates/rar/src/filters.rs
}
plant_rar_sound() {
  # A weight is looked at once more often.
  sed -i 's#const PERIOD: u8 = 32;#const PERIOD: u8 = 31;#' crates/rar/src/filters.rs
}
plant_rar_calls() {
  # Jumps are not changed.
  sed -i 's#\*op == 0xE8 || jumps#*op == 0xE8 || !jumps#' crates/rar/src/filters.rs
}
plant_rar_arm() {
  # Places are those of the piece, not of the file.
  sed -i 's#at.wrapping_add(place.wrapping_mul(4)) / 4#(at % 4).wrapping_add(place.wrapping_mul(4)) / 4#' crates/rar/src/filters.rs
}
plant_rar_made_free() {
  # What is copied is free.
  sed -i 's#self.spend(bytes, MADE_WORK)#self.spend(bytes, MADE_WORK - 1)#' crates/rar/src/lib.rs
}
plant_rar_filters_free() {
  # Filters are free.
  sed -i 's#const BYTE_WORK: u64 = 3;#const BYTE_WORK: u64 = 0;#' crates/rar/src/filters.rs
}
plant_rar_before() {
  # It is looked for behind any program.
  sed -i 's#const MOST_BEFORE: usize = 1 <<#const MOST_BEFORE: usize = 2 <<#' crates/rar/src/lib.rs
}
plant_rar_old_versions() {
  # An older state has the name of the newest.
  sed -i 's#write!(self.names, ";{version}")#write!(self.names, ";{}", version / 1000)#' crates/rar/src/list.rs
}
plant_rar_unicode() {
  # A name has no upper halves.
  sed -i 's#u16::from_le_bytes(\[low, high\])),#u16::from_le_bytes([low, high \& 15])),#' crates/rar/src/head3.rs
}
plant_rar_remark() {
  # The sum of an old head is of its remark too.
  sed -i 's#FILE if flags & REMARK != 0 =>#FILE if flags \& REMARK != 0 \&\& len == 0 =>#' crates/rar/src/head3.rs
}
plant_ppmd_rar_ends() {
  # Bytes that are not there are not counted.
  sed -i 's#^\( *\)self\.at = self\.at\.saturating_add(1);#\1self.at = self.at.saturating_add(usize::from(self.at < self.data.len()));#' crates/ppmd/src/decode.rs
}
plant_imc_up() {
  # A band hides what is above it by a little less.
  sed -i 's#^const UP: f64 = 1\.0;#const UP: f64 = 0.99;#' crates/imc/src/share.rs
}
plant_imc_near() {
  # Bands hide each other as one from a little farther off.
  sed -i 's#^const NEAR: f64 = 0\.5;#const NEAR: f64 = 0.52;#' crates/imc/src/share.rs
}
plant_imc_tries() {
  # The level of the bits is sought less often.
  sed -i 's#^const TRIES: u32 = 15;#const TRIES: u32 = 14;#' crates/imc/src/share.rs
}
plant_imc_low() {
  # The first bands of the second set have bits by need.
  sed -i 's#^const LOW: usize = 4;#const LOW: usize = 3;#' crates/imc/src/share.rs
}
plant_imc_most() {
  # A line has no more than 5 bits.
  sed -i 's#^const MOST: i32 = 6;#const MOST: i32 = 5;#' crates/imc/src/share.rs
}
plant_imc_fine() {
  # Levels are a little off.
  sed -i 's#^const FINE: f64 = 0\.057_031_251;#const FINE: f64 = 0.055;#' crates/imc/src/lib.rs
}
plant_imc_empty_level() {
  # What a band with nothing in it leaves for the next block is its level.
  sed -i 's#^        \*to = 0\.0;#        *to += 0.0;#' crates/imc/src/lib.rs
}
plant_imc_reset_keeps() {
  # After a reset old sound goes on.
  sed -i 's#self\.channels\.fill(Channel::NEW);#self.channels.truncate(2);#' crates/imc/src/lib.rs
}
plant_imc_any_first() {
  # A block without levels of its own is a good start.
  sed -i 's#head\.levels != Levels::Before)#head.levels == Levels::Before)#' crates/imc/src/lib.rs
}
plant_film_intel_half() {
  # A block of Intel's sound is half as long.
  sed -i 's#\.saturating_mul(4)#.saturating_mul(2)#' crates/film/src/plain.rs
}
plant_film_avi_drifts() {
  # Sound goes by the rounded rate of its stream.
  sed -i 's#^const ROUNDED: u128 = 100;#const ROUNDED: u128 = 100_000;#' crates/film/src/avi.rs
}
plant_film_avi_any_rate() {
  # What describes the sound counts however far off it is.
  sed -i 's#^const ROUNDED: u128 = 100;#const ROUNDED: u128 = 1;#' crates/film/src/avi.rs
}
plant_film_avi_mp3_uneven() {
  # MP3 whose frames differ is counted as if they did not.
  sed -i 's#low_four(own, 20) == Some(2)#low_four(own, 20) < Some(3)#' crates/film/src/avi.rs
}
plant_film_avi_late() {
  # The beginning is told by the sound, not by its stream.
  sed -i 's#count\.time(stream\.count\.start);#count.time(0);#' crates/film/src/avi.rs
}
plant_apv_refill() {
  # Bits are not filled up often enough.
  sed -i 's#for _ in 0\.\.4 {#for _ in 0..8 {#' crates/apv/src/frame.rs
}
plant_apv_small() {
  # Waves are taken for small that are not.
  sed -i 's#^const SMALL: i16 = 4096;#const SMALL: i16 = 16_384;#' crates/apv/src/transform.rs
}
plant_apv_scale_up() {
  # The roughest tiles are not made larger.
  sed -i 's#if self\.up > 0 {#if self.up > 8 {#' crates/apv/src/frame.rs
}
plant_film_mxf_beyond() {
  # The head of a part is read beyond its size.
  sed -i 's#Some((item, pack(inside(own, item))?))#Some((item, pack(inside(own, Item { size: 88, ..item }))?))#' crates/film/src/mxf.rs
}
