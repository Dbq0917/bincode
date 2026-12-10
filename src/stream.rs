//! Single-pass frame decoding.
//!
//! Once the wire format is known (or probed from the first frame), this
//! module walks the file exactly once: read a length, bounds-check it against
//! the remaining bytes, decode the payload, and verify full consumption
//! before moving to the next frame.

use crate::error::ReadError;
use crate::record::{decode_record, DecodableRecord};
use crate::varint;
use crate::wire::{Frame, WireFormat};

/// Reads the next frame length at `pos`, returning the length and the size of
/// its prefix. All claims are checked against `remaining` before returning.
fn read_length(input: &[u8], pos: usize, format: WireFormat) -> Result<(usize, usize), ReadError> {
    let remaining = input.len() - pos;
    match format {
        WireFormat::Legacy => {
            if remaining < 8 {
                return Err(ReadError::UnexpectedEnd {
                    at: pos,
                    wanted: 8,
                    available: remaining,
                });
            }
            let raw = u64::from_le_bytes(input[pos..pos + 8].try_into().unwrap());
            let length = usize::try_from(raw).map_err(|_| ReadError::LengthExceedsInput {
                at: pos,
                claimed: raw,
                remaining,
            })?;
            if length > remaining - 8 {
                return Err(ReadError::LengthExceedsInput {
                    at: pos,
                    claimed: raw,
                    remaining: remaining - 8,
                });
            }
            Ok((length, 8))
        }
        WireFormat::Varint => {
            let (raw, prefix_size) = varint::decode_u64(&input[pos..])?;
            let length = usize::try_from(raw).map_err(|_| ReadError::LengthExceedsInput {
                at: pos,
                claimed: raw,
                remaining,
            })?;
            if length > remaining - prefix_size {
                return Err(ReadError::LengthExceedsInput {
                    at: pos,
                    claimed: raw,
                    remaining: remaining - prefix_size,
                });
            }
            Ok((length, prefix_size))
        }
    }
}

/// Decodes every record in one forward pass with no intermediate frame list.
pub fn decode_all<T: DecodableRecord>(
    input: &[u8],
    format: WireFormat,
    prefetched: Option<PrefetchedFrame<T>>,
) -> Result<Vec<T>, ReadError> {
    let mut pos = 0usize;
    let mut records = Vec::new();

    if let Some(prefetch) = prefetched {
        if prefetch.frame.prefix_at != 0 {
            return Err(ReadError::FrameSizeMismatch {
                at: prefetch.frame.prefix_at,
                advertised: prefetch.frame.length,
                consumed: prefetch.frame.prefix_at,
            });
        }
        pos = prefetch.frame.payload_at + prefetch.frame.length;
        records.push(prefetch.record);
    }

    while pos < input.len() {
        let prefix_at = pos;
        let (length, prefix_size) = read_length(input, pos, format)?;
        let payload_at = prefix_at + prefix_size;
        let frame = Frame {
            prefix_at,
            payload_at,
            length,
        };
        let record = decode_record::<T>(input, frame, format)?;
        records.push(record);
        pos = payload_at + length;
    }
    Ok(records)
}

/// A first frame already decoded during detection, reusable by the streaming
/// pass so the first record is not decoded twice.
#[derive(Debug)]
pub struct PrefetchedFrame<T> {
    /// The located first frame.
    pub frame: Frame,
    /// The record decoded from it.
    pub record: T,
}

/// Iterator state for lazy single-pass reading.
pub struct StreamIter<'a, T> {
    input: &'a [u8],
    pos: usize,
    format: WireFormat,
    marker: core::marker::PhantomData<T>,
}

impl<'a, T: DecodableRecord> Iterator for StreamIter<'a, T> {
    type Item = Result<T, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.input.len() {
            return None;
        }
        let prefix_at = self.pos;
        let next = (|| {
            let (length, prefix_size) = read_length(self.input, self.pos, self.format)?;
            let payload_at = prefix_at + prefix_size;
            let frame = Frame {
                prefix_at,
                payload_at,
                length,
            };
            let record = decode_record::<T>(self.input, frame, self.format)?;
            self.pos = payload_at + length;
            Ok(record)
        })();
        if next.is_err() {
            // Halt iteration after the first error; the caller keeps the error.
            self.pos = self.input.len();
        }
        Some(next)
    }
}

/// Creates a lazy single-pass iterator. Detection must already have run.
pub fn stream_iter<T: DecodableRecord>(input: &[u8], format: WireFormat) -> StreamIter<'_, T> {
    StreamIter {
        input,
        pos: 0,
        format,
        marker: core::marker::PhantomData,
    }
}
