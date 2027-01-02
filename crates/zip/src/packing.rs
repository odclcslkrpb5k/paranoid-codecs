//! The packings other than deflate (APPNOTE 4.4.5), which the strict reader refuses and [`crate::Ordinary`] has.

use crate::{Error, Meter};

/// Numbers of packings.
const DEFLATE64: u16 = 9;
const BZIP2: u16 = 12;
const LZMA: u16 = 14;
/// Zstandard, also by the number that it had for a few months of 2020.
const ZSTD_FIRST: u16 = 20;
const ZSTD: u16 = 93;
const XZ: u16 = 95;

/// Whether a packing can be read.
pub(crate) const fn is_known(method: u16) -> bool {
    matches!(method, 0 | 8 | DEFLATE64 | BZIP2 | LZMA | ZSTD_FIRST | ZSTD | XZ)
}

/// What is said of all damage.
const BAD: Error = Error::Damaged("its packed data");
/// And of data behind its end.
const BEHIND: Error = Error::Damaged("something lies behind its packed data");

/// Unpacks `size` bytes: no more, and no fewer.
pub(crate) fn unpack(
    method: u16,
    packed: &[u8],
    size: usize,
    meter: &mut Meter,
) -> Result<Vec<u8>, Error> {
    let max_work = meter.left();
    let mut spend = |units: u64| meter.spend(units.min(max_work));
    let data = match method {
        DEFLATE64 => {
            let how = paranoid_inflate::Raw { limit: size, reserve: 0, max_work };
            let mut work = 0;
            let (out, used) = paranoid_inflate::inflate64_used(packed, how, &mut work);
            spend(work)?;
            match out.problem {
                None if used != packed.len() => return Err(BEHIND),
                None => out.data,
                Some(paranoid_inflate::Error::WorkLimit) => return Err(Error::WorkLimit),
                Some(paranoid_inflate::Error::AllocationFailed) => return Err(Error::OutOfMemory),
                Some(_) => return Err(BAD),
            }
        }
        BZIP2 => {
            let limits = paranoid_bzip2::Limits { max_output: size, max_work };
            let out = paranoid_bzip2::unpack(packed, limits);
            spend(out.spent)?;
            match out.problem {
                None if out.behind > 0 => return Err(BEHIND),
                None => out.data,
                Some(paranoid_bzip2::Error::WorkLimit) => return Err(Error::WorkLimit),
                Some(paranoid_bzip2::Error::OutOfMemory) => return Err(Error::OutOfMemory),
                Some(paranoid_bzip2::Error::Unsupported(what)) => {
                    return Err(Error::Unsupported(what));
                }
                Some(_) => return Err(BAD),
            }
        }
        ZSTD | ZSTD_FIRST => {
            let limits = paranoid_zstd::Limits { max_output: size, max_work };
            let out = paranoid_zstd::unpack(packed, limits);
            spend(out.spent)?;
            match out.problem {
                None if out.behind > 0 => return Err(BEHIND),
                None => out.data,
                Some(paranoid_zstd::Error::WorkLimit) => return Err(Error::WorkLimit),
                Some(paranoid_zstd::Error::OutOfMemory) => return Err(Error::OutOfMemory),
                Some(paranoid_zstd::Error::Unsupported(what)) => {
                    return Err(Error::Unsupported(what));
                }
                Some(_) => return Err(BAD),
            }
        }
        LZMA | XZ => {
            let limits = paranoid_lzma::Limits { max_output: size, max_work };
            let out = if method == XZ {
                paranoid_lzma::unpack_xz(packed, limits)
            } else {
                // The version of the packer, how many bytes of properties follow (5), and these.
                let Some((&[_, _, 5, 0], rest)) = packed.split_first_chunk() else {
                    return Err(BAD);
                };
                let (properties, rest) = rest.split_first_chunk().ok_or(BAD)?;
                let size = u64::try_from(size).unwrap_or(u64::MAX);
                paranoid_lzma::unpack_raw(*properties, size, rest, limits)
            };
            spend(out.spent)?;
            match out.problem {
                None => out.data,
                Some(paranoid_lzma::Error::WorkLimit) => return Err(Error::WorkLimit),
                Some(paranoid_lzma::Error::OutOfMemory) => return Err(Error::OutOfMemory),
                Some(paranoid_lzma::Error::Unsupported(what)) => {
                    return Err(Error::Unsupported(what));
                }
                Some(_) => return Err(BAD),
            }
        }
        _ => return Err(Error::Unsupported("the way it is packed")),
    };
    if data.len() == size { Ok(data) } else { Err(BAD) }
}
