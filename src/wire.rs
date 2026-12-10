//! Length-prefixed frame parsing for both bincode wire formats.
//!
//! File layout (both formats) is a concatenation of frames:
//!
//! ```text
//! frame := length_prefix payload[length_prefix]
//! ```
//!
//! * bincode 1.x (`legacy`): every integer, including the frame length, is
//!   encoded fixed-width little endian. Frame length is always 8 bytes.
//! * bincode 2.x default `standard()`: integers use the varint scheme from
//!   [`crate::varint`], and endianness of widened values is little endian.

use crate::error::{Offset, ReadError};
use crate::varint;

/// Identifies a supported on-disk wire format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireFormat {
    /// bincode 1.x: fixed-width little endian integers.
    Legacy,
    /// bincode 2.x `standard()`: varint integers, little endian widening.
    Varint,
}

/// A located frame inside a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// Byte offset of the frame's length prefix.
    pub prefix_at: Offset,
    /// Byte offset of the frame's payload.
    pub payload_at: Offset,
    /// Advertised payload length in bytes.
    pub length: usize,
}

impl Frame {
    /// Total bytes occupied by the frame, prefix included.
    pub fn total_size(&self) -> usize {
        self.payload_at - self.prefix_at + self.length
    }
}

/// Parses every frame of a file under the `Legacy` (bincode 1) hypothesis.
///
/// Length claims are validated against the remaining input before any
/// allocation decision, so a hostile first byte can never trigger the
/// bincode 1 multi-petabyte allocation failure.
pub fn parse_legacy_frames(input: &[u8]) -> Result<Vec<Frame>, ReadError> {
    let mut frames = Vec::new();
    let mut pos = 0usize;
    while pos < input.len() {
        let prefix_at = pos;
        if input.len() - pos < 8 {
            return Err(ReadError::UnexpectedEnd {
                at: prefix_at,
                wanted: 8,
                available: input.len() - pos,
            });
        }
        let raw = u64::from_le_bytes(input[pos..pos + 8].try_into().unwrap());
        pos += 8;
        let length = usize::try_from(raw).map_err(|_| ReadError::LengthExceedsInput {
            at: prefix_at,
            claimed: raw,
            remaining: input.len() - pos,
        })?;
        if length > input.len() - pos {
            return Err(ReadError::LengthExceedsInput {
                at: prefix_at,
                claimed: raw,
                remaining: input.len() - pos,
            });
        }
        frames.push(Frame {
            prefix_at,
            payload_at: pos,
            length,
        });
        pos += length;
    }
    Ok(frames)
}

/// Parses every frame of a file under the `Varint` (bincode 2) hypothesis.
pub fn parse_varint_frames(input: &[u8]) -> Result<Vec<Frame>, ReadError> {
    let mut frames = Vec::new();
    let mut pos = 0usize;
    while pos < input.len() {
        let prefix_at = pos;
        let (raw, prefix_size) = varint::decode_u64(&input[pos..])?;
        pos += prefix_size;
        let length = usize::try_from(raw).map_err(|_| ReadError::LengthExceedsInput {
            at: prefix_at,
            claimed: raw,
            remaining: input.len() - pos,
        })?;
        if length > input.len() - pos {
            return Err(ReadError::LengthExceedsInput {
                at: prefix_at,
                claimed: raw,
                remaining: input.len() - pos,
            });
        }
        frames.push(Frame {
            prefix_at,
            payload_at: pos,
            length,
        });
        pos += length;
    }
    Ok(frames)
}

/// Parses frames under an explicit format choice.
pub fn parse_frames(input: &[u8], format: WireFormat) -> Result<Vec<Frame>, ReadError> {
    match format {
        WireFormat::Legacy => parse_legacy_frames(input),
        WireFormat::Varint => parse_varint_frames(input),
    }
}

/// Locates only the first frame, without scanning or allocating for the rest
/// of the file. Used by format detection to keep its cost independent of file
/// size. Length claims are still validated against the remaining input.
pub fn first_frame(input: &[u8], format: WireFormat) -> Result<Frame, ReadError> {
    if input.is_empty() {
        return Err(ReadError::UnexpectedEnd {
            at: 0,
            wanted: 1,
            available: 0,
        });
    }
    match format {
        WireFormat::Legacy => {
            if input.len() < 8 {
                return Err(ReadError::UnexpectedEnd {
                    at: 0,
                    wanted: 8,
                    available: input.len(),
                });
            }
            let raw = u64::from_le_bytes(input[..8].try_into().unwrap());
            let length = usize::try_from(raw).map_err(|_| ReadError::LengthExceedsInput {
                at: 0,
                claimed: raw,
                remaining: input.len() - 8,
            })?;
            if length > input.len() - 8 {
                return Err(ReadError::LengthExceedsInput {
                    at: 0,
                    claimed: raw,
                    remaining: input.len() - 8,
                });
            }
            Ok(Frame {
                prefix_at: 0,
                payload_at: 8,
                length,
            })
        }
        WireFormat::Varint => {
            let (raw, prefix_size) = varint::decode_u64(input)?;
            let length = usize::try_from(raw).map_err(|_| ReadError::LengthExceedsInput {
                at: 0,
                claimed: raw,
                remaining: input.len() - prefix_size,
            })?;
            if length > input.len() - prefix_size {
                return Err(ReadError::LengthExceedsInput {
                    at: 0,
                    claimed: raw,
                    remaining: input.len() - prefix_size,
                });
            }
            Ok(Frame {
                prefix_at: 0,
                payload_at: prefix_size,
                length,
            })
        }
    }
}

/// Bounds-checked cursor over one frame payload.
///
/// Every reader tracks how many bytes it consumes; record decoders are
/// expected to finish exactly at the frame boundary.
pub struct Cursor<'a> {
    payload: &'a [u8],
    pos: usize,
    format: WireFormat,
}

impl<'a> Cursor<'a> {
    /// Creates a cursor over `payload`.
    pub fn new(payload: &'a [u8], format: WireFormat) -> Self {
        Self {
            payload,
            pos: 0,
            format,
        }
    }

    /// Offset already consumed inside the payload.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Total payload length.
    pub fn len(&self) -> usize {
        self.payload.len()
    }

    /// Whether the payload is empty.
    pub fn is_empty(&self) -> bool {
        self.payload.is_empty()
    }

    /// Wire format governing integer encoding.
    pub fn format(&self) -> WireFormat {
        self.format
    }

    fn take(&mut self, size: usize) -> Result<&'a [u8], ReadError> {
        if size > self.payload.len() - self.pos {
            return Err(ReadError::UnexpectedEnd {
                at: self.pos,
                wanted: size,
                available: self.payload.len() - self.pos,
            });
        }
        let slice = &self.payload[self.pos..self.pos + size];
        self.pos += size;
        Ok(slice)
    }

    /// Reads a `u64` in the frame's wire format.
    pub fn read_u64(&mut self) -> Result<u64, ReadError> {
        match self.format {
            WireFormat::Legacy => {
                let bytes = self.take(8)?;
                Ok(u64::from_le_bytes(bytes.try_into().unwrap()))
            }
            WireFormat::Varint => {
                let (value, consumed) = varint::decode_u64(&self.payload[self.pos..])?;
                self.pos += consumed;
                Ok(value)
            }
        }
    }

    /// Reads an `i64` in the frame's wire format.
    pub fn read_i64(&mut self) -> Result<i64, ReadError> {
        match self.format {
            WireFormat::Legacy => {
                let bytes = self.take(8)?;
                Ok(i64::from_le_bytes(bytes.try_into().unwrap()))
            }
            WireFormat::Varint => Ok(varint::decode_i64(self.read_u64()?)),
        }
    }

    /// Reads a `u32` in the frame's wire format.
    pub fn read_u32(&mut self) -> Result<u32, ReadError> {
        match self.format {
            WireFormat::Legacy => {
                let bytes = self.take(4)?;
                Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
            }
            WireFormat::Varint => Ok(self.read_u64()? as u32),
        }
    }

    /// Reads a single `u8`.
    pub fn read_u8(&mut self) -> Result<u8, ReadError> {
        Ok(self.take(1)?[0])
    }

    /// Reads a boolean (`0`/`1` byte in both formats).
    pub fn read_bool(&mut self) -> Result<bool, ReadError> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(ReadError::InvalidVarintMarker {
                marker: other,
                expected: "bool",
            }),
        }
    }

    /// Reads an `f64` (fixed 8 bytes, little endian, in both formats).
    pub fn read_f64(&mut self) -> Result<f64, ReadError> {
        let bytes = self.take(8)?;
        Ok(f64::from_le_bytes(bytes.try_into().unwrap()))
    }

    /// Reads a length-prefixed UTF-8 string without any unchecked allocation.
    pub fn read_string(&mut self, field: &'static str) -> Result<String, ReadError> {
        let length_at = self.pos;
        let raw_length = self.read_u64()?;
        let length = usize::try_from(raw_length).map_err(|_| ReadError::InvalidInnerLength {
            field,
            at: length_at,
            claimed: raw_length,
            remaining: self.payload.len() - self.pos,
        })?;
        if length > self.payload.len() - self.pos {
            return Err(ReadError::InvalidInnerLength {
                field,
                at: length_at,
                claimed: raw_length,
                remaining: self.payload.len() - self.pos,
            });
        }
        let bytes = self.take(length)?;
        match core::str::from_utf8(bytes) {
            Ok(text) => Ok(text.to_owned()),
            Err(_) => Err(ReadError::InvalidUtf8 {
                field,
                at: length_at,
            }),
        }
    }

    /// Reads a length-prefixed byte vector, checking the length before
    /// allocating.
    pub fn read_bytes(&mut self, field: &'static str) -> Result<Vec<u8>, ReadError> {
        let length_at = self.pos;
        let raw_length = self.read_u64()?;
        let length = usize::try_from(raw_length).map_err(|_| ReadError::InvalidInnerLength {
            field,
            at: length_at,
            claimed: raw_length,
            remaining: self.payload.len() - self.pos,
        })?;
        if length > self.payload.len() - self.pos {
            return Err(ReadError::InvalidInnerLength {
                field,
                at: length_at,
                claimed: raw_length,
                remaining: self.payload.len() - self.pos,
            });
        }
        Ok(self.take(length)?.to_vec())
    }

    /// Asserts the cursor consumed exactly the whole frame.
    ///
    /// This is the per-record self-evidence requirement: any over- or
    /// under-consumption relative to the advertised frame length is an error
    /// rather than silently shifted boundaries.
    pub fn expect_fully_consumed(&self, frame: Frame) -> Result<(), ReadError> {
        if self.pos != self.payload.len() {
            return Err(ReadError::FrameSizeMismatch {
                at: frame.prefix_at,
                advertised: frame.length,
                consumed: self.pos,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_length_overflow_is_an_error_not_an_allocation() {
        // Claim 12 TiB in the first frame while the file has no payload.
        let mut file = (12u64 * 1024 * 1024 * 1024 * 1024).to_le_bytes().to_vec();
        file.extend_from_slice(b"junk");
        let err = parse_legacy_frames(&file).unwrap_err();
        assert!(matches!(err, ReadError::LengthExceedsInput { .. }));
    }

    #[test]
    fn varint_length_overflow_is_an_error_not_an_allocation() {
        // 253 marker => 8-byte u64 length, claim u64::MAX.
        let mut file = vec![varint::U64_BYTE];
        file.extend_from_slice(&u64::MAX.to_le_bytes());
        let err = parse_varint_frames(&file).unwrap_err();
        assert!(matches!(err, ReadError::LengthExceedsInput { .. }));
    }

    #[test]
    fn truncated_legacy_prefix_is_rejected() {
        let err = parse_legacy_frames(&[0, 0, 0]).unwrap_err();
        assert!(matches!(err, ReadError::UnexpectedEnd { .. }));
    }

    #[test]
    fn empty_file_has_no_frames() {
        assert!(parse_legacy_frames(&[]).unwrap().is_empty());
        assert!(parse_varint_frames(&[]).unwrap().is_empty());
    }
}
