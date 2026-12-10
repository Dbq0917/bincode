//! Errors returned by the compatibility reader.
//!
//! Every failure mode is represented as a returned `Result::Err`. The reader
//! never aborts the process and never performs an allocation derived directly
//! from untrusted length bytes without first checking the remaining input.

use core::fmt;
use std::path::PathBuf;

/// Byte offset alias used in error messages.
pub type Offset = usize;

#[derive(Debug)]
#[non_exhaustive]
pub enum ReadError {
    /// The input ended before the advertised number of bytes was consumed.
    UnexpectedEnd {
        /// Offset where the read started.
        at: Offset,
        /// Number of bytes the record claimed to need.
        wanted: usize,
        /// Number of bytes actually available from `at`.
        available: usize,
    },
    /// A length field pointed past the end of the buffer. This is the guard
    /// that turns bincode 1 style multi-terabyte allocation attempts into
    /// ordinary errors.
    LengthExceedsInput {
        /// Offset of the offending length field.
        at: Offset,
        /// Claimed length in bytes.
        claimed: u64,
        /// Bytes left in the input from the payload start.
        remaining: usize,
    },
    /// A decoded record did not consume exactly its advertised frame size.
    FrameSizeMismatch {
        /// Offset of the frame inside the file.
        at: Offset,
        /// Length advertised by the frame prefix.
        advertised: usize,
        /// Bytes actually consumed while decoding the payload.
        consumed: usize,
    },
    /// Invalid bincode 2 varint discriminant byte.
    InvalidVarintMarker {
        /// The offending byte.
        marker: u8,
        /// Integer width that was being decoded.
        expected: &'static str,
    },
    /// A length prefix for a `String`/`Vec` inside a record was invalid.
    InvalidInnerLength {
        /// Field that carried the bad length.
        field: &'static str,
        /// Offset within the frame payload.
        at: Offset,
        /// Claimed element/byte count.
        claimed: u64,
        /// Bytes remaining in the frame payload.
        remaining: usize,
    },
    /// A `String` payload was not valid UTF-8.
    InvalidUtf8 {
        /// Field that failed validation.
        field: &'static str,
        /// Offset within the frame payload.
        at: Offset,
    },
    /// Neither the legacy (bincode 1) nor the varint (bincode 2) hypothesis
    /// could fully decode the file.
    NoFormatMatched {
        /// Failure observed while parsing as bincode 1 fixint.
        legacy: String,
        /// Failure observed while parsing as bincode 2 varint.
        varint: String,
    },
    /// Both hypotheses decoded the whole file structurally. Callers with
    /// external knowledge can force a format via [`crate::FormatHint`].
    AmbiguousFormat,
    /// An explicit format hint was given but the data does not match it.
    HintMismatch {
        /// Format the caller forced.
        hinted: crate::wire::WireFormat,
        /// Underlying decode error.
        source: String,
    },
    /// Underlying filesystem failure.
    Io {
        /// Path being read.
        path: PathBuf,
        /// Original I/O error.
        source: std::io::Error,
    },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::UnexpectedEnd { at, wanted, available } => write!(
                f,
                "unexpected end of input at offset {at}: wanted {wanted} bytes, {available} available"
            ),
            ReadError::LengthExceedsInput { at, claimed, remaining } => write!(
                f,
                "length field at offset {at} claims {claimed} bytes but only {remaining} remain"
            ),
            ReadError::FrameSizeMismatch { at, advertised, consumed } => write!(
                f,
                "frame at offset {at} advertised {advertised} bytes but decode consumed {consumed}"
            ),
            ReadError::InvalidVarintMarker { marker, expected } => {
                write!(f, "invalid varint marker {marker} while decoding {expected}")
            }
            ReadError::InvalidInnerLength { field, at, claimed, remaining } => write!(
                f,
                "field `{field}` at offset {at} claims length {claimed} with {remaining} bytes left"
            ),
            ReadError::InvalidUtf8 { field, at } => {
                write!(f, "field `{field}` at offset {at} is not valid UTF-8")
            }
            ReadError::NoFormatMatched { legacy, varint } => {
                write!(f, "no wire format matched; legacy error: {legacy}; varint error: {varint}")
            }
            ReadError::AmbiguousFormat => {
                f.write_str("file is structurally valid under both wire formats; supply an explicit hint")
            }
            ReadError::HintMismatch { hinted, source } => {
                write!(f, "data does not match forced format {hinted:?}: {source}")
            }
            ReadError::Io { path, source } => {
                write!(f, "I/O error reading {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for ReadError {}
