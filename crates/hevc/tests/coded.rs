//! What headers say, for hardware that decodes, against what `FFmpeg` reads in them (its filter `trace_headers`).
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

mod x265;

use paranoid_hevc::{Coded, CodedSlice, Error, Kind, Limits, Run, Sequence, Settings, cut, units};
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use x265::{Asked, Drawn, moving};

/// The fields of one unit's header, each by its name as the standard has it, with the bit at which it is told.
#[derive(Default)]
struct Told {
    title: String,
    all: BTreeMap<String, Vec<(usize, i64)>>,
    /// Those that are told one after the other, whatever their names.
    places: Vec<usize>,
}

impl Told {
    fn get(&self, name: &str) -> Option<i64> {
        self.all.get(name).map(|own| own[0].1)
    }

    /// What is not told is 0.
    fn num(&self, name: &str) -> i64 {
        self.get(name).unwrap_or(0)
    }

    fn is(&self, name: &str) -> bool {
        self.num(name) != 0
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.all.get(name).map(|own| own[0].0)
    }
}

/// What `FFmpeg` reads in the headers of a film.
fn told(film: &[u8]) -> Vec<Told> {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("coded-{}-{number}.265", std::process::id()));
    std::fs::write(&path, film).unwrap();
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-nostdin", "-nostats", "-f", "hevc", "-i"]).arg(&path);
    command.args(["-c", "copy", "-bsf:v", "trace_headers", "-f", "null", "-"]);
    let out = command.output().unwrap();
    std::fs::remove_file(&path).unwrap();
    // (Without `-nostats` it writes how far it is into the midst of a line.)
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stderr);
    let mut all: Vec<Told> = Vec::new();
    // (Before it begins it looks at what the film is, and says so by another name.)
    for line in text.lines().filter_map(|own| own.strip_prefix("[trace_headers @ ")) {
        let line = line.split_once("] ").unwrap().1;
        let mut words = line.split_whitespace();
        let field = line.split_once(" = ").and_then(|(_, value)| {
            let at = words.next()?.parse().ok()?;
            Some((at, words.next()?.to_string(), value.trim().parse().ok()?))
        });
        if let Some((at, name, value)) = field {
            let own = all.last_mut().unwrap();
            own.places.push(at);
            own.all.entry(name).or_default().push((at, value));
        } else {
            all.push(Told { title: line.to_string(), ..Told::default() });
        }
    }
    all
}

fn sequence_is(own: &Sequence, told: &Told) {
    let num = |name: &str| told.num(name);
    let layers = num("sps_max_sub_layers_minus1");
    let last = |name: &str| num(&format!("{name}[{layers}]"));
    let format = own.format;
    let layout = match (format.grey, format.halved) {
        (true, _) => 0,
        (_, (true, true)) => 1,
        (_, (true, false)) => 2,
        _ => 3,
    };
    let numbers: [(&str, i64, i64); 26] = [
        ("id", own.id.into(), num("sps_seq_parameter_set_id")),
        ("film", own.film.into(), num("sps_video_parameter_set_id")),
        ("profile", own.profile.number.into(), num("general_profile_idc")),
        ("level", own.profile.level.into(), num("general_level_idc")),
        ("high", own.profile.is_high.into(), num("general_tier_flag")),
        ("layout", layout, num("chroma_format_idc")),
        ("wide", own.size.0.into(), num("pic_width_in_luma_samples")),
        ("high", own.size.1.into(), num("pic_height_in_luma_samples")),
        ("depth", format.depth.into(), num("bit_depth_luma_minus8") + 8),
        ("colour depth", format.colour_depth.into(), num("bit_depth_chroma_minus8") + 8),
        ("time", own.time_bits.into(), num("log2_max_pic_order_cnt_lsb_minus4") + 4),
        ("kept", own.kept.into(), last("sps_max_dec_pic_buffering_minus1") + 1),
        ("late", own.late.into(), last("sps_max_num_reorder_pics")),
        ("waits", own.waits.into(), last("sps_max_latency_increase_plus1")),
        ("layers", own.layers.into(), layers + 1),
        ("block", own.blocks.0.into(), num("log2_min_luma_coding_block_size_minus3") + 3),
        (
            "blocks",
            (own.blocks.1 - own.blocks.0).into(),
            num("log2_diff_max_min_luma_coding_block_size"),
        ),
        (
            "transform",
            own.transforms.0.into(),
            num("log2_min_luma_transform_block_size_minus2") + 2,
        ),
        (
            "transforms",
            (own.transforms.1 - own.transforms.0).into(),
            num("log2_diff_max_min_luma_transform_block_size"),
        ),
        ("splits", own.splits.0.into(), num("max_transform_hierarchy_depth_inter")),
        ("own splits", own.splits.1.into(), num("max_transform_hierarchy_depth_intra")),
        ("sets", own.others.len().try_into().unwrap(), num("num_short_term_ref_pic_sets")),
        ("listed", own.long_before.unwrap_or(0).into(), num("num_long_term_ref_pics_sps")),
        ("stored", own.stored.map_or(0, |own| own.depths.0.into()), {
            i64::from(told.is("pcm_enabled_flag")) + num("pcm_sample_bit_depth_luma_minus1")
        }),
        ("stored sizes", own.stored.map_or(3, |own| own.sizes.0.into()), {
            num("log2_min_pcm_luma_coding_block_size_minus3") + 3
        }),
        ("hidden", own.hidden[1].into(), {
            num("conf_win_right_offset") * if format.halved.0 { 2 } else { 1 }
        }),
    ];
    for (name, own, wanted) in numbers {
        assert_eq!(own, wanted, "{name}");
    }
    let range = own.range;
    for (own, name) in [
        (own.uneven, "amp_enabled_flag"),
        (own.scaling.is_some(), "scaling_list_enabled_flag"),
        (own.offsets, "sample_adaptive_offset_enabled_flag"),
        (own.stored.is_some_and(|own| own.kept), "pcm_loop_filter_disabled_flag"),
        (own.long_before.is_some(), "long_term_ref_pics_present_flag"),
        (own.old_vectors, "sps_temporal_mvp_enabled_flag"),
        (own.smooth, "strong_intra_smoothing_enabled_flag"),
        (own.screen.is_fields, "field_seq_flag"),
        (range.rotate, "transform_skip_rotation_enabled_flag"),
        (range.skip_codes, "transform_skip_context_enabled_flag"),
        (range.differences, "implicit_rdpcm_enabled_flag"),
        (range.said_differences, "explicit_rdpcm_enabled_flag"),
        (range.rough, "intra_smoothing_disabled_flag"),
        (range.fine_weights, "high_precision_offsets_enabled_flag"),
        (range.sizes_kept, "persistent_rice_adaptation_enabled_flag"),
    ] {
        assert_eq!(own, told.is(name), "{name}");
    }
    for bit in 0..32 {
        let name = format!("general_profile_compatibility_flag[{bit}]");
        assert_eq!(own.profile.like << bit >> 31 == 1, told.is(&name), "{name}");
    }
}

fn settings_are(own: &Settings, told: &Told) {
    let num = |name: &str| told.num(name);
    let count = |name: &str| num(name) + 1;
    let tiles = own.tiles.as_ref().map_or((1, 1), |own| own.counts);
    let some = own.some_colour_steps;
    for (name, own, wanted) in [
        ("id", i64::from(own.id), num("pps_pic_parameter_set_id")),
        ("sequence", own.sequence.try_into().unwrap(), num("pps_seq_parameter_set_id")),
        ("more", own.more_bits.into(), num("num_extra_slice_header_bits")),
        ("first", own.others.counts[0].into(), count("num_ref_idx_l0_default_active_minus1")),
        ("second", own.others.counts[1].into(), count("num_ref_idx_l1_default_active_minus1")),
        ("step", own.step.into(), num("init_qp_minus26") + 26),
        ("depth", own.step_depth.unwrap_or(0).into(), num("diff_cu_qp_delta_depth")),
        ("blue", own.colour_steps.0.into(), num("pps_cb_qp_offset")),
        ("red", own.colour_steps.1.into(), num("pps_cr_qp_offset")),
        ("across", tiles.0.try_into().unwrap(), count("num_tile_columns_minus1")),
        ("down", tiles.1.try_into().unwrap(), count("num_tile_rows_minus1")),
        ("flat", own.strengths.flat.into(), num("pps_beta_offset_div2")),
        ("change", own.strengths.change.into(), num("pps_tc_offset_div2")),
        ("apart", own.others.apart.into(), num("log2_parallel_merge_level_minus2") + 2),
        ("skip", own.largest_skip.into(), num("log2_max_transform_skip_block_size_minus2") + 2),
        ("steps", some.map_or(0, |own| own.depth.into()), num("diff_cu_chroma_qp_offset_depth")),
        ("shift", own.offset_shifts.0.into(), num("log2_sao_offset_scale_luma")),
        ("shifts", own.offset_shifts.1.into(), num("log2_sao_offset_scale_chroma")),
    ] {
        assert_eq!(own, wanted, "{name}");
    }
    for (own, name) in [
        (own.dependent, "dependent_slice_segments_enabled_flag"),
        (own.said_output, "output_flag_present_flag"),
        (own.signs_hidden, "sign_data_hiding_enabled_flag"),
        (own.others.said_codes, "cabac_init_present_flag"),
        (own.others.own_alone, "constrained_intra_pred_flag"),
        (own.skips, "transform_skip_enabled_flag"),
        (own.step_depth.is_some(), "cu_qp_delta_enabled_flag"),
        (own.slice_colour_steps, "pps_slice_chroma_qp_offsets_present_flag"),
        (own.others.weighted[0], "weighted_pred_flag"),
        (own.others.weighted[1], "weighted_bipred_flag"),
        (own.exact, "transquant_bypass_enabled_flag"),
        (own.tiles.is_some(), "tiles_enabled_flag"),
        (own.rows_apart, "entropy_coding_sync_enabled_flag"),
        (own.across_slices, "pps_loop_filter_across_slices_enabled_flag"),
        (own.said_strengths, "deblocking_filter_control_present_flag"),
        (own.own_strengths, "deblocking_filter_override_enabled_flag"),
        (own.strengths.off, "pps_deblocking_filter_disabled_flag"),
        (own.scaling.is_some(), "pps_scaling_list_data_present_flag"),
        (own.others.said_orders, "lists_modification_present_flag"),
        (own.header_more, "slice_segment_header_extension_present_flag"),
        (own.from_light, "cross_component_prediction_enabled_flag"),
        (some.is_some(), "chroma_qp_offset_list_enabled_flag"),
    ] {
        assert_eq!(own, told.is(name), "{name}");
    }
}

/// Where the pictures that are held are told, and those of long before: how many bits.
fn bits_of_sets(told: &Told) -> (usize, usize) {
    // What comes first after either.
    const NEXT: [&str; 4] = [
        "slice_temporal_mvp_enabled_flag",
        "slice_sao_luma_flag",
        "num_ref_idx_active_override_flag",
        "slice_qp_delta",
    ];
    let Some(from) = told.at("short_term_ref_pic_set_sps_flag") else { return (0, 0) };
    let end = NEXT.iter().find_map(|own| told.at(own)).unwrap();
    let long = told.at("num_long_term_sps").or(told.at("num_long_term_pics"));
    let first = long.unwrap_or(end);
    let is_set = told.is("short_term_ref_pic_set_sps_flag");
    (if is_set { 0 } else { first - from - 1 }, end - first)
}

fn slice_is(own: &CodedSlice, (sequence, settings): (&Sequence, &Settings), told: &Told) {
    let head = &own.header;
    let num = |name: &str| told.num(name);
    let or = |name: &str, usual: i64| told.get(name).unwrap_or(usual);
    assert_eq!(i64::from(own.first), num("slice_segment_address"));
    assert_eq!(own.is_part, told.is("dependent_slice_segment_flag"));
    // The header ends with a bit that is set, and others to the end of a byte.
    let end = (told.places.last().unwrap() + 1).div_ceil(8);
    assert_eq!(own.skip - own.guards, end);
    let count = or("num_entry_point_offsets", 0);
    assert_eq!(own.parts.len(), usize::try_from(count).unwrap());
    for (at, part) in own.parts.iter().enumerate() {
        assert_eq!(i64::from(*part), num(&format!("entry_point_offset_minus1[{at}]")) + 1);
    }
    if own.is_part {
        return;
    }
    assert_eq!(own.first, head.from);
    let kind = [Kind::Two, Kind::One, Kind::Own][usize::try_from(num("slice_type")).unwrap()];
    assert_eq!(head.kind, kind);
    assert_eq!((head.near_bits, head.long_bits), bits_of_sets(told));
    let lists = [kind != Kind::Own, kind == Kind::Two];
    for (list, is_there) in lists.into_iter().enumerate() {
        let usual = i64::from(settings.others.counts[list]) - 1;
        let count = or(&format!("num_ref_idx_l{list}_active_minus1"), usual) + 1;
        assert_eq!(i64::from(head.counts[list]), if is_there { count } else { 0 });
        assert_eq!(own.lists[list].len(), usize::from(head.counts[list]));
    }
    let steps = |name: &str, usual: i8| num(name) + i64::from(usual);
    let choices = or("five_minus_max_num_merge_cand", 5);
    let old = (kind != Kind::Own && told.is("slice_temporal_mvp_enabled_flag"))
        .then(|| (1 - or("collocated_from_l0_flag", 1), num("collocated_ref_idx")));
    assert_eq!(head.old.map(|own| (own.0.try_into().unwrap(), own.1.try_into().unwrap())), old);
    for (name, own, wanted) in [
        ("time", i64::from(head.time), num("slice_pic_order_cnt_lsb")),
        ("step", head.step.into(), num("slice_qp_delta") + i64::from(settings.step)),
        ("blue", head.colour_steps.0.into(), steps("slice_cb_qp_offset", settings.colour_steps.0)),
        ("red", head.colour_steps.1.into(), steps("slice_cr_qp_offset", settings.colour_steps.1)),
        ("choices", head.choices.into(), 5 - choices),
        ("shown", head.is_hidden.into(), 1 - or("pic_output_flag", 1)),
        ("light", head.offsets.0.into(), num("slice_sao_luma_flag")),
        ("colours", head.offsets.1.into(), num("slice_sao_chroma_flag")),
        ("second", head.no_second.into(), num("mvd_l1_zero_flag")),
        ("codes", head.other_codes.into(), num("cabac_init_flag")),
        ("some", head.some_colour_steps.into(), num("cu_chroma_qp_offset_enabled_flag")),
        ("across", head.across.into(), {
            let usual = i64::from(settings.across_slices);
            or("slice_loop_filter_across_slices_enabled_flag", usual)
        }),
        ("off", head.strengths.off.into(), {
            or("slice_deblocking_filter_disabled_flag", settings.strengths.off.into())
        }),
        ("flat", head.strengths.flat.into(), {
            let is_told = told.is("deblocking_filter_override_flag");
            let usual = if is_told { 0 } else { settings.strengths.flat.into() };
            or("slice_beta_offset_div2", usual)
        }),
    ] {
        assert_eq!(own, wanted, "{name}");
    }
    let is_weighted = settings.others.weighted[usize::from(kind == Kind::Two)];
    assert_eq!(head.weights.is_some(), is_weighted && kind != Kind::Own);
    let Some(weights) = &head.weights else { return };
    assert_eq!(i64::from(weights.shifts[0]), num("luma_log2_weight_denom"));
    let up = if sequence.range.fine_weights { 0 } else { sequence.format.depth - 8 };
    for (list, own) in weights.all.iter().enumerate() {
        for (at, own) in own.iter().enumerate().take(head.counts[list].into()) {
            let by = num(&format!("delta_luma_weight_l{list}[{at}]"));
            assert_eq!(i64::from(own[0].by), by + (1 << weights.shifts[0]));
            let more = num(&format!("luma_offset_l{list}[{at}]"));
            assert_eq!(i64::from(own[0].more), more << up);
        }
    }
}

/// Compares all that is said of a film: how many slices there were, and of these the parts of others.
fn compare(film: &[u8]) -> (usize, usize) {
    let samples: Vec<_> = cut(film).collect();
    let mut run = Run::new(Limits::default());
    for own in &samples {
        run.push(own).unwrap();
    }
    let all = told(film);
    let (mut sequences, mut settings) = (BTreeMap::new(), BTreeMap::new());
    let mut slices = Vec::new();
    // (By title and not by kind: the same title may come for a unit that is read twice.)
    for own in &all {
        if own.title == "Sequence Parameter Set" {
            sequences.insert(own.num("sps_seq_parameter_set_id"), own);
        } else if own.title == "Picture Parameter Set" {
            settings.insert(own.num("pps_pic_parameter_set_id"), own);
        } else if own.title == "Slice Segment Header" {
            let set = settings[&own.num("slice_pic_parameter_set_id")];
            slices.push((sequences[&set.num("pps_seq_parameter_set_id")], set, own));
        }
    }
    let mut slices = slices.into_iter();
    let (mut count, mut parts) = (0, 0);
    for (at, sample) in samples.iter().enumerate() {
        let own: Coded<'_> = run.coded(at, sample).unwrap().unwrap();
        assert!(own.is_whole, "{at}");
        for slice in &own.slices {
            let (sequence, settings, told) = slices.next().unwrap();
            sequence_is(own.sequence, sequence);
            settings_are(own.settings, settings);
            assert_eq!(i64::from(own.unit), told.num("nal_unit_type"));
            assert_eq!(i64::from(own.layer), told.num("nuh_temporal_id_plus1") - 1);
            slice_is(slice, (own.sequence, own.settings), told);
            assert_eq!(sample[slice.at.start - 3..slice.at.start], [0, 0, 1]);
            for one in slice.lists.iter().flatten() {
                let same = |own: &&paranoid_hevc::Kept| {
                    (own.sample, own.order, own.is_long) == (one.sample, one.order, one.is_long)
                };
                assert!(own.held.iter().find(same).is_some_and(|own| own.is_used));
            }
            count += 1;
            parts += usize::from(slice.is_part);
        }
        let (wide, high) = own.sequence.size;
        let side = |long: u32| long.div_ceil(1 << own.sequence.blocks.1);
        assert_eq!(
            own.tiles.each_ref().map(|own| own.iter().sum::<u32>()),
            [side(wide), side(high)]
        );
    }
    assert!(slices.next().is_none());
    (count, parts)
}

/// A film of nine small pictures.
fn film(layout: usize, depth: u32, more: &'static str) -> Vec<u8> {
    let asked = Asked { drawn: Drawn::Waves, size: (208, 128), layout, depth, coarse: 30, more };
    moving(asked, 9, (5, 2))
}

/// All that `x265` says of itself in its headers.
#[test]
fn headers_are_as_ffmpeg_reads_them() {
    let mut parts = 0;
    for (layout, depth, more) in [
        (1, 8, "--ctu 16 --bframes 3 --b-pyramid --weightb"),
        (1, 10, "--ctu 32 --bframes 0 --ref 4 --weightp --wpp --no-sao"),
        (2, 10, "--ctu 64 --max-tu-size 16 --bframes 2 --wpp --slices 2 --deblock 2:-3"),
        (3, 12, "--ctu 16 --bframes 4 --cbqpoffs 3 --crqpoffs -5 --tskip --weightb --weightp"),
        (0, 8, "--ctu 32 --rect --amp --no-deblock --constrained-intra --no-signhide"),
        (
            1,
            8,
            "--ctu 16 --scaling-list default --cu-lossless --tu-intra-depth 3 --tu-inter-depth 2",
        ),
        (1, 8, "--ctu 16 --keyint 4 --min-keyint 4 --open-gop --bframes 2 --temporal-layers 2"),
        (3, 8, "--ctu 16 --no-strong-intra-smoothing --no-temporal-mvp --aq-mode 2 --opt-qp-pps"),
    ] {
        let (count, some) = compare(&film(layout, depth, more));
        assert!(count >= 9, "{more}: {count}");
        parts += some;
    }
    assert_eq!(parts, 0);
}

/// Units with their length before them lie after it; what is cut off is said, and a picture without any slice that can be read too.
#[test]
fn where_slices_lie_and_what_is_missing() {
    let film = film(1, 8, "--ctu 16 --bframes 3 --wpp --slices 2");
    let samples: Vec<_> = cut(&film).collect();
    let mut head = vec![1; 21];
    head.extend([0xFF, 3]);
    let (mut boxed, mut starts) = (Vec::new(), Vec::new());
    for sample in &samples {
        let (mut all, mut some) = (Vec::new(), Vec::new());
        for own in units(sample) {
            let kind = own[0] >> 1;
            if (32..35).contains(&kind) {
                head.extend([kind, 0, 1]);
                head.extend(u16::try_from(own.len()).unwrap().to_be_bytes());
                head.extend(own);
                continue;
            }
            all.extend(u32::try_from(own.len()).unwrap().to_be_bytes());
            if kind < 32 {
                some.push(all.len()..all.len() + own.len());
            }
            all.extend(own);
        }
        boxed.push(all);
        starts.push(some);
    }
    let mut run = Run::new(Limits::default());
    run.setup(&head).unwrap();
    for own in &boxed {
        run.push(own).unwrap();
    }
    for (at, own) in boxed.iter().enumerate() {
        let said = run.coded(at, own).unwrap().unwrap();
        assert_eq!(said.slices.iter().map(|own| own.at.clone()).collect::<Vec<_>>(), starts[at]);
        assert!(said.is_whole && said.slices.len() == 2);
        // The second slice's header is cut off.
        let cut_off = &own[..starts[at][1].start + 4];
        let said = run.coded(at, cut_off).unwrap().unwrap();
        assert!(!said.is_whole && said.slices.len() == 1);
        let none = run.coded(at, &[]).unwrap().unwrap();
        assert!(!none.is_whole && none.slices.is_empty());
    }
    assert!(run.coded(samples.len(), &[]).unwrap().is_none());
    assert_eq!(run.held(), 0);
    let mut run = Run::new(Limits { max_work: run.spent(), ..Limits::default() });
    run.setup(&head).unwrap();
    run.push(&boxed[0]).unwrap();
    let long = vec![0; 1 << 20];
    assert_eq!(run.coded(0, &long).map(|own| own.is_some()), Err(Error::WorkLimit));
}
