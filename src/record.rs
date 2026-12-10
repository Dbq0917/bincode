//! Record types decoded from length-prefixed frames.

use crate::error::ReadError;
use crate::wire::{Cursor, Frame, WireFormat};

/// A single analytics event from the daily journal.
///
/// Field order is the wire order and must not be reordered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Stable event identifier.
    pub id: u64,
    /// Monotonic per-event counter.
    pub count: u64,
    /// Human readable event name.
    pub name: String,
}

/// A type that knows how to decode itself from a frame in either wire format.
///
/// Implementations must consume the frame exactly;
/// [`Cursor::expect_fully_consumed`] is enforced by
/// [`decode_record`] so a mismatched schema can never silently desynchronize
/// the stream.
pub trait DecodableRecord: Sized {
    /// Decodes one record from `cursor`.
    fn decode(cursor: &mut Cursor<'_>) -> Result<Self, ReadError>;
}

impl DecodableRecord for Event {
    fn decode(cursor: &mut Cursor<'_>) -> Result<Self, ReadError> {
        let id = cursor.read_u64()?;
        let count = cursor.read_u64()?;
        let name = cursor.read_string("name")?;
        Ok(Event { id, count, name })
    }
}

/// Decodes the payload of a single located frame with strict boundary checks.
pub fn decode_record<T: DecodableRecord>(
    input: &[u8],
    frame: Frame,
    format: WireFormat,
) -> Result<T, ReadError> {
    let payload = input
        .get(frame.payload_at..frame.payload_at + frame.length)
        .ok_or(ReadError::UnexpectedEnd {
            at: frame.payload_at,
            wanted: frame.length,
            available: input.len().saturating_sub(frame.payload_at),
        })?;
    let mut cursor = Cursor::new(payload, format);
    let record = T::decode(&mut cursor)?;
    cursor.expect_fully_consumed(frame)?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_size_mismatch_is_rejected() {
        // A complete valid record followed by one trailing byte inside the
        // frame: the cursor under-consumes, which must be reported.
        let payload = {
            let mut bytes = 1u64.to_le_bytes().to_vec();
            bytes.extend_from_slice(&2u64.to_le_bytes());
            bytes.extend_from_slice(&0u64.to_le_bytes());
            bytes.push(0);
            bytes
        };
        let frame = Frame {
            prefix_at: 0,
            payload_at: 0,
            length: payload.len(),
        };
        let err = decode_record::<Event>(&payload, frame, WireFormat::Legacy).unwrap_err();
        assert!(matches!(err, ReadError::FrameSizeMismatch { .. }));
    }
}
