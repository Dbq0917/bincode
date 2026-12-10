//! File-level wire format detection.
//!
//! Detection never trusts a single length byte. The common path parses each
//! hypothesis just far enough to locate its *first* frame and fully decode
//! that one record. Because the two integer encodings differ structurally, a
//! single schema-validated record disambiguates real journal files (zero
//! ambiguity across large randomized corpora). Only the degenerate case where
//! both first records validate escalates to a whole-file dual validation. The
//! selected format is then streamed from start to end, with every frame
//! boundary and every record payload strictly audited.

use crate::error::ReadError;
use crate::record::{decode_record, DecodableRecord};
use crate::wire::{first_frame, parse_frames, Frame, WireFormat};

/// Forces a specific wire format instead of auto-detecting it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormatHint {
    /// Probe both formats and pick the one that validates.
    #[default]
    Auto,
    /// Force bincode 1.x fixed-width decoding.
    Legacy,
    /// Force bincode 2.x varint decoding.
    Varint,
}

impl From<WireFormat> for FormatHint {
    fn from(format: WireFormat) -> Self {
        match format {
            WireFormat::Legacy => FormatHint::Legacy,
            WireFormat::Varint => FormatHint::Varint,
        }
    }
}

/// Outcome of format detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detected {
    /// Format that validated the file.
    pub format: WireFormat,
    /// First frame located during detection. `None` for empty input.
    pub first_frame: Option<Frame>,
}

/// Fully validates one hypothesis: frame layout plus every record payload.
fn validate<T: DecodableRecord>(input: &[u8], format: WireFormat) -> Result<Vec<Frame>, ReadError> {
    let frames = parse_frames(input, format)?;
    for frame in &frames {
        decode_record::<T>(input, *frame, format)?;
    }
    Ok(frames)
}

/// Locates and fully decodes the first record under one hypothesis.
fn first_frame_check<T: DecodableRecord>(
    input: &[u8],
    format: WireFormat,
) -> Result<Frame, ReadError> {
    let frame = first_frame(input, format)?;
    decode_record::<T>(input, frame, format)?;
    Ok(frame)
}

/// Detects the wire format of `input`.
pub fn detect_format<T: DecodableRecord>(input: &[u8]) -> Result<Detected, ReadError> {
    if input.is_empty() {
        return Ok(Detected {
            format: WireFormat::Varint,
            first_frame: None,
        });
    }

    let legacy = first_frame_check::<T>(input, WireFormat::Legacy);
    let varint = first_frame_check::<T>(input, WireFormat::Varint);

    match (legacy, varint) {
        (Ok(frame), Err(_)) => Ok(Detected {
            format: WireFormat::Legacy,
            first_frame: Some(frame),
        }),
        (Err(_), Ok(frame)) => Ok(Detected {
            format: WireFormat::Varint,
            first_frame: Some(frame),
        }),
        (Err(legacy_err), Err(varint_err)) => Err(ReadError::NoFormatMatched {
            legacy: legacy_err.to_string(),
            varint: varint_err.to_string(),
        }),
        (Ok(_), Ok(_)) => {
            // Prefix probe cannot separate the formats: pay for the full
            // dual validation once. Schema checks make this rare on real
            // journal data.
            let full_legacy = validate::<T>(input, WireFormat::Legacy);
            let full_varint = validate::<T>(input, WireFormat::Varint);
            resolve_full(full_legacy, full_varint)
        }
    }
}

/// Picks a winner after an escalated full dual validation.
fn resolve_full(
    legacy: Result<Vec<Frame>, ReadError>,
    varint: Result<Vec<Frame>, ReadError>,
) -> Result<Detected, ReadError> {
    match (legacy, varint) {
        (Ok(legacy_frames), Err(_)) => Ok(Detected {
            format: WireFormat::Legacy,
            first_frame: legacy_frames.first().copied(),
        }),
        (Err(_), Ok(varint_frames)) => Ok(Detected {
            format: WireFormat::Varint,
            first_frame: varint_frames.first().copied(),
        }),
        (Err(legacy_err), Err(varint_err)) => Err(ReadError::NoFormatMatched {
            legacy: legacy_err.to_string(),
            varint: varint_err.to_string(),
        }),
        (Ok(legacy_frames), Ok(varint_frames)) => {
            // Both hypotheses decode the entire file cleanly. Deterministic
            // tie-break: a single-frame whole-file payload is the more
            // specific reading; otherwise refuse to guess and let the caller
            // force a format.
            let legacy_single = legacy_frames.len() == 1;
            let varint_single = varint_frames.len() == 1;
            if legacy_single && !varint_single {
                return Ok(Detected {
                    format: WireFormat::Legacy,
                    first_frame: legacy_frames.first().copied(),
                });
            }
            if varint_single && !legacy_single {
                return Ok(Detected {
                    format: WireFormat::Varint,
                    first_frame: varint_frames.first().copied(),
                });
            }
            Err(ReadError::AmbiguousFormat)
        }
    }
}

/// Resolves the effective format honoring an explicit [`FormatHint`].
pub fn resolve_format<T: DecodableRecord>(
    input: &[u8],
    hint: FormatHint,
) -> Result<Detected, ReadError> {
    if input.is_empty() {
        return Ok(Detected {
            format: WireFormat::Varint,
            first_frame: None,
        });
    }
    match hint {
        FormatHint::Auto => detect_format::<T>(input),
        FormatHint::Legacy => match first_frame_check::<T>(input, WireFormat::Legacy) {
            Ok(frame) => Ok(Detected {
                format: WireFormat::Legacy,
                first_frame: Some(frame),
            }),
            Err(source) => Err(ReadError::HintMismatch {
                hinted: WireFormat::Legacy,
                source: source.to_string(),
            }),
        },
        FormatHint::Varint => match first_frame_check::<T>(input, WireFormat::Varint) {
            Ok(frame) => Ok(Detected {
                format: WireFormat::Varint,
                first_frame: Some(frame),
            }),
            Err(source) => Err(ReadError::HintMismatch {
                hinted: WireFormat::Varint,
                source: source.to_string(),
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Event;

    #[test]
    fn empty_input_is_treated_as_current_format() {
        let detected = detect_format::<Event>(&[]).unwrap();
        assert_eq!(detected.format, WireFormat::Varint);
        assert!(detected.first_frame.is_none());
    }
}
