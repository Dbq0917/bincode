//! bincode 2.x variable-length integer wire format.
//!
//! This is *not* LEB128. bincode 2 encodes an integer as an optional width
//! discriminant byte followed by the value in fixed width little endian:
//!
//! * `0..=250`        -> the single byte itself
//! * `251` + `u16` LE -> 16 bit value
//! * `252` + `u32` LE -> 32 bit value
//! * `253` + `u64` LE -> 64 bit value
//! * `254`            -> 128 bit marker (out of range for `u64`)
//! * `255`            -> reserved

use crate::error::ReadError;

pub const SINGLE_BYTE_MAX: u8 = 250;
pub const U16_BYTE: u8 = 251;
pub const U32_BYTE: u8 = 252;
pub const U64_BYTE: u8 = 253;
pub const U128_MARKER: u8 = 254;
pub const RESERVED_MARKER: u8 = 255;

/// Returns `(value, bytes_consumed)` for a bincode 2 varint `u64`/`usize`.
///
/// `input` is the slice starting at the discriminant byte. The function never
/// reads past the end of the slice and never allocates based on decoded data.
pub fn decode_u64(input: &[u8]) -> Result<(u64, usize), ReadError> {
    let discriminant = *input.first().ok_or(ReadError::UnexpectedEnd {
        at: input.as_ptr() as usize,
        wanted: 1,
        available: 0,
    })?;
    match discriminant {
        0..=SINGLE_BYTE_MAX => Ok((discriminant as u64, 1)),
        U16_BYTE => {
            const WIDTH: usize = 3;
            if input.len() < WIDTH {
                return Err(ReadError::UnexpectedEnd {
                    at: input.as_ptr() as usize,
                    wanted: WIDTH,
                    available: input.len(),
                });
            }
            let value = u16::from_le_bytes([input[1], input[2]]);
            Ok((value as u64, WIDTH))
        }
        U32_BYTE => {
            const WIDTH: usize = 5;
            if input.len() < WIDTH {
                return Err(ReadError::UnexpectedEnd {
                    at: input.as_ptr() as usize,
                    wanted: WIDTH,
                    available: input.len(),
                });
            }
            let value = u32::from_le_bytes([input[1], input[2], input[3], input[4]]);
            Ok((value as u64, WIDTH))
        }
        U64_BYTE => {
            const WIDTH: usize = 9;
            if input.len() < WIDTH {
                return Err(ReadError::UnexpectedEnd {
                    at: input.as_ptr() as usize,
                    wanted: WIDTH,
                    available: input.len(),
                });
            }
            let value = u64::from_le_bytes([
                input[1], input[2], input[3], input[4], input[5], input[6], input[7], input[8],
            ]);
            Ok((value, WIDTH))
        }
        U128_MARKER => Err(ReadError::InvalidVarintMarker {
            marker: U128_MARKER,
            expected: "u64",
        }),
        RESERVED_MARKER => Err(ReadError::InvalidVarintMarker {
            marker: RESERVED_MARKER,
            expected: "u64",
        }),
    }
}

/// Encodes `value` using the bincode 2 varint scheme into `out`.
pub fn encode_u64(value: u64, out: &mut Vec<u8>) {
    if value <= SINGLE_BYTE_MAX as u64 {
        out.push(value as u8);
    } else if value <= u16::MAX as u64 {
        out.push(U16_BYTE);
        out.extend_from_slice(&(value as u16).to_le_bytes());
    } else if value <= u32::MAX as u64 {
        out.push(U32_BYTE);
        out.extend_from_slice(&(value as u32).to_le_bytes());
    } else {
        out.push(U64_BYTE);
        out.extend_from_slice(&value.to_le_bytes());
    }
}

/// Zigzag style signed mapping used by bincode 2 (`i64` -> `u64`).
pub fn decode_i64(zigzag: u64) -> i64 {
    let value = (zigzag >> 1) as i64;
    if zigzag & 1 == 1 {
        !value
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_byte_roundtrip() {
        for value in [0u64, 1, 64, 250] {
            let mut out = Vec::new();
            encode_u64(value, &mut out);
            assert_eq!(out.len(), 1);
            assert_eq!(decode_u64(&out).unwrap(), (value, 1));
        }
    }

    #[test]
    fn wider_roundtrip() {
        for value in [
            251u64,
            300,
            u16::MAX as u64,
            70_000,
            u32::MAX as u64,
            5_000_000_000,
            u64::MAX,
        ] {
            let mut out = Vec::new();
            encode_u64(value, &mut out);
            let (decoded, consumed) = decode_u64(&out).unwrap();
            assert_eq!(decoded, value);
            assert_eq!(consumed, out.len());
        }
    }

    #[test]
    fn truncated_encodings_fail_without_panic() {
        assert!(decode_u64(&[U16_BYTE]).is_err());
        assert!(decode_u64(&[U16_BYTE, 0]).is_err());
        assert!(decode_u64(&[U32_BYTE, 0, 0]).is_err());
        assert!(decode_u64(&[U64_BYTE, 0, 0, 0, 0]).is_err());
        assert!(decode_u64(&[]).is_err());
    }

    #[test]
    fn reserved_markers_are_rejected() {
        assert!(matches!(
            decode_u64(&[U128_MARKER, 0, 0, 0, 0, 0, 0, 0, 0]),
            Err(ReadError::InvalidVarintMarker { .. })
        ));
        assert!(matches!(
            decode_u64(&[RESERVED_MARKER]),
            Err(ReadError::InvalidVarintMarker { .. })
        ));
    }

    #[test]
    fn signed_mapping_matches_bincode2() {
        // bincode 2: negative values map via `!n * 2 + 1`, positives via `n * 2`.
        assert_eq!(decode_i64(0), 0);
        assert_eq!(decode_i64(2), 1);
        assert_eq!(decode_i64(1), -1);
        assert_eq!(decode_i64(3), -2);
    }
}
