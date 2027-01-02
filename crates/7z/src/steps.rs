//! Unpacks a folder, step by step.

use crate::head::{Folder, Source, Step, Streams};
use crate::{Error, Meter};
use paranoid_lzma::{Bcj2, Processor};
use paranoid_ppmd::Settings;
use std::borrow::Cow;

/// Numbers of methods (`DOC/Methods.txt` of the LZMA SDK).
mod method {
    /// As it is.
    pub(super) const COPY: u64 = 0;
    /// Differences.
    pub(super) const DELTA: u64 = 3;
    /// LZMA2.
    pub(super) const LZMA2: u64 = 0x21;
    /// LZMA.
    pub(super) const LZMA: u64 = 0x03_0101;
    /// Filters for the code of processors, by the older numbers.
    pub(super) const X86: u64 = 0x0303_0103;
    /// The same with four parts.
    pub(super) const BCJ2: u64 = 0x0303_011B;
    /// Of `PowerPC`.
    pub(super) const POWER_PC: u64 = 0x0303_0205;
    /// Of Itanium.
    pub(super) const IA64: u64 = 0x0303_0401;
    /// Of ARM.
    pub(super) const ARM: u64 = 0x0303_0501;
    /// Of ARM with instructions of 16 bits.
    pub(super) const ARM_THUMB: u64 = 0x0303_0701;
    /// Of SPARC.
    pub(super) const SPARC: u64 = 0x0303_0805;
    /// `PPMd`, which predicts a byte by those before it.
    pub(super) const PPMD: u64 = 0x03_0401;
    /// Deflate, as in zip.
    pub(super) const DEFLATE: u64 = 0x04_0108;
    /// Deflate with a longer window.
    pub(super) const DEFLATE64: u64 = 0x04_0109;
    /// bzip2.
    pub(super) const BZIP2: u64 = 0x04_0202;
    /// Zstandard, by its number in zip, and by that of a program that had it first.
    pub(super) const ZSTD: u64 = 0x04_015D;
    /// And that one.
    pub(super) const ZSTD_OLD: u64 = 0x04F7_1101;
    /// Encryption with AES.
    pub(super) const AES: u64 = 0x06F1_0701;
}

/// Units for a step, for each byte that a filter or a copy goes through, and for each that is unpacked by deflate.
const STEP_WORK: u64 = 1000;
const FILTER_WORK: u64 = 4;
const DEFLATE_WORK: u64 = 8;

/// The most memory that a model of `PPMd` may have. 7-Zip gives it 192 MB at its highest level, and 1 GB if told to.
/// (It is only taken for a file that can fill it, and each byte is charged.)
const MODEL_MEMORY: usize = 1 << 30;

/// What a step made, and why it ended before its end.
type Made = (Vec<u8>, Option<Error>);

/// The output of the last step: all that there is, if that one has a problem.
pub(crate) fn unpack(
    streams: &Streams<'_>,
    folder: &Folder,
    most: usize,
    meter: &mut Meter,
) -> Result<Made, Error> {
    let last = folder.steps.get(folder.last).ok_or(Error::Damaged("the steps of a folder"))?;
    step(streams, folder, last, most, meter)
}

/// (It calls itself for each step that leads to this one, and steps are a tree of at most 8.)
fn step(
    streams: &Streams<'_>,
    folder: &Folder,
    own: &Step,
    most: usize,
    meter: &mut Meter,
) -> Result<Made, Error> {
    meter.spend(1, STEP_WORK)?;
    let size = usize::try_from(own.size).ok().filter(|size| *size <= most).ok_or(Error::Limit)?;
    let none = || Cow::Borrowed([].as_slice());
    let mut inputs: [Cow<'_, [u8]>; crate::head::MOST_INPUTS] = [none(), none(), none(), none()];
    let sources = folder.sources.iter().skip(own.first_input).take(own.inputs);
    for (to, source) in inputs.iter_mut().zip(sources) {
        *to = match *source {
            Source::Packed(at) => Cow::Borrowed(
                *streams.packed.get(at).ok_or(Error::Damaged("the list of packed data"))?,
            ),
            Source::Step(at) => {
                let before = folder.steps.get(at).ok_or(Error::Damaged("the steps of a folder"))?;
                let (data, problem) = step(streams, folder, before, most, meter)?;
                if let Some(problem) = problem {
                    return Err(problem);
                }
                Cow::Owned(data)
            }
        };
    }
    let (data, mut problem) = run(own, inputs, size, meter)?;
    if problem.is_none() && data.len() != size {
        problem = Some(Error::Sum);
    }
    Ok((data, problem))
}

/// What a filter works on in place.
fn owned(input: Cow<'_, [u8]>) -> Result<Vec<u8>, Error> {
    match input {
        Cow::Owned(data) => Ok(data),
        Cow::Borrowed(data) => {
            let mut out = Vec::new();
            out.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
            out.extend_from_slice(data);
            Ok(out)
        }
    }
}

fn run(
    own: &Step,
    inputs: [Cow<'_, [u8]>; 4],
    size: usize,
    meter: &mut Meter,
) -> Result<Made, Error> {
    let bad = Error::Damaged("the properties of a step");
    if own.method == method::AES {
        return Err(Error::Unsupported("encryption"));
    }
    let properties = own.properties().ok_or(Error::Unsupported("a method that is not known"))?;
    let wanted = if own.method == method::BCJ2 { 4 } else { 1 };
    if own.inputs != wanted {
        return Err(Error::Damaged("the steps of a folder"));
    }
    let [input, calls, jumps, which] = inputs;
    let left = meter.left();
    let limits = paranoid_lzma::Limits { max_output: size, max_work: left };
    let of_lzma = |out: paranoid_lzma::Unpacked, meter: &mut Meter| {
        meter.spend(1, out.spent)?;
        Ok((out.data, out.problem.map(Error::from)))
    };
    let processor = match own.method {
        method::COPY => {
            // (A copy may be longer than what is wanted: 7-Zip fills up what it encrypts.)
            meter.spend(input.len(), FILTER_WORK)?;
            let mut data = owned(input)?;
            data.truncate(size);
            return Ok((data, None));
        }
        method::LZMA => {
            let properties = properties.try_into().map_err(|_e| bad)?;
            return of_lzma(paranoid_lzma::unpack_raw(properties, own.size, &input, limits), meter);
        }
        method::LZMA2 => {
            let &[window] = properties else { return Err(bad) };
            return of_lzma(paranoid_lzma::unpack_lzma2(window, &input, limits), meter);
        }
        method::BCJ2 => {
            let parts = Bcj2 { main: &input, calls: &calls, jumps: &jumps, which: &which };
            return of_lzma(paranoid_lzma::unpack_bcj2(parts, own.size, limits), meter);
        }
        method::DELTA => {
            let &[far] = properties else { return Err(bad) };
            meter.spend(input.len(), FILTER_WORK)?;
            let mut data = owned(input)?;
            paranoid_lzma::undelta(&mut data, usize::from(far).saturating_add(1));
            return Ok((data, None));
        }
        method::DEFLATE | method::DEFLATE64 => {
            meter.spend(size, DEFLATE_WORK)?;
            let how = paranoid_inflate::Raw { limit: size, reserve: 0, max_work: meter.left() };
            let mut work = 0;
            let (out, _) = if own.method == method::DEFLATE64 {
                paranoid_inflate::inflate64_used(&input, how, &mut work)
            } else {
                paranoid_inflate::inflate_used(&input, how, &mut work)
            };
            meter.spend(1, work)?;
            return Ok((out.data, out.problem.map(Error::from)));
        }
        method::PPMD => {
            let settings = Settings::from_7z(properties.try_into().map_err(|_e| bad)?);
            let limits = paranoid_ppmd::Limits {
                max_output: size,
                max_memory: MODEL_MEMORY,
                max_work: left,
            };
            let out = paranoid_ppmd::unpack(&input, settings, own.size, limits);
            meter.spend(1, out.spent)?;
            return Ok((out.data, out.problem.map(Error::from)));
        }
        method::BZIP2 => {
            let limits = paranoid_bzip2::Limits { max_output: size, max_work: left };
            let out = paranoid_bzip2::unpack(&input, limits);
            meter.spend(1, out.spent)?;
            return Ok((out.data, out.problem.map(Error::from)));
        }
        method::ZSTD | method::ZSTD_OLD => {
            let limits = paranoid_zstd::Limits { max_output: size, max_work: left };
            let out = paranoid_zstd::unpack(&input, limits);
            meter.spend(1, out.spent)?;
            return Ok((out.data, out.problem.map(Error::from)));
        }
        method::X86 => Processor::X86,
        method::POWER_PC => Processor::PowerPc,
        method::IA64 => Processor::Ia64,
        method::ARM => Processor::Arm,
        method::ARM_THUMB => Processor::ArmThumb,
        method::SPARC => Processor::Sparc,
        other => Processor::of(other).ok_or(Error::Unsupported("a method that is not known"))?,
    };
    let start = match *properties {
        [] => 0,
        [a, b, c, d] => u32::from_le_bytes([a, b, c, d]),
        _ => return Err(bad),
    };
    if !start.is_multiple_of(processor.alignment()) {
        return Err(bad);
    }
    meter.spend(input.len(), FILTER_WORK)?;
    let mut data = owned(input)?;
    processor.undo(start, &mut data);
    Ok((data, None))
}
