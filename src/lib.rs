//! Safe dual-format journal reader for the bincode 1 -> 2 upgrade.
//!
//! # What changed on disk
//!
//! bincode 1.x serializes every integer fixed-width little endian. bincode
//! 2.x's default `standard()` configuration switches to a varint scheme where
//! values up to 250 use one byte and larger values carry a width marker
//! (251/252/253) followed by a fixed-width little endian value. Files written
//! by the two versions therefore share no framing, even though record counts
//! can coincidentally line up.
//!
//! # Guarantees
//!
//! * Legacy bytes are never modified or rewritten.
//! * Each file is independently auto-detected, so a directory may contain a
//!   mix of old and new files.
//! * Every length field is checked against the remaining input before any
//!   allocation; the historical multi-petabyte allocation abort becomes a
//!   returned [`ReadError`].
//! * Every record must consume exactly its advertised frame size; any
//!   mismatch fails the whole read instead of silently splitting or merging
//!   records.
//! * Detection performs a full validation pass; a second pass decodes the
//!   already-identified format directly, keeping steady-state read cost close
//!   to a single-format reader.

#![forbid(unsafe_code)]

mod detect;
mod error;
mod record;
pub mod stream;
pub mod varint;
mod wire;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use detect::{detect_format, resolve_format, Detected, FormatHint};
pub use error::ReadError;
pub use record::{decode_record, DecodableRecord, Event};
pub use wire::{parse_frames, Frame, WireFormat};

/// A fully validated in-memory journal file.
#[derive(Debug, Clone)]
pub struct JournalFile<T> {
    /// File path when read from disk.
    pub path: Option<PathBuf>,
    /// Wire format that was detected or forced.
    pub format: WireFormat,
    /// Decoded records, in file order.
    pub records: Vec<T>,
}

impl<T> JournalFile<T> {
    /// Number of decoded records.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the file contained no records.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// Reads every record from bytes already in memory.
pub fn read_all<T: DecodableRecord>(
    input: &[u8],
    hint: FormatHint,
) -> Result<JournalFile<T>, ReadError> {
    let detected = resolve_format::<T>(input, hint)?;
    let prefetched = match detected.first_frame {
        Some(frame) => {
            let record = decode_record::<T>(input, frame, detected.format)?;
            Some(stream::PrefetchedFrame { frame, record })
        }
        None => None,
    };
    let records = stream::decode_all::<T>(input, detected.format, prefetched)?;
    Ok(JournalFile {
        path: None,
        format: detected.format,
        records,
    })
}

/// Reads every record from a file on disk.
pub fn read_file<T: DecodableRecord, P: AsRef<Path>>(
    path: P,
    hint: FormatHint,
) -> Result<JournalFile<T>, ReadError> {
    let path = path.as_ref();
    let bytes = fs::read(path).map_err(|source| ReadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut journal = read_all::<T>(&bytes, hint)?;
    journal.path = Some(path.to_path_buf());
    Ok(journal)
}

/// One file's result when reading a mixed directory.
pub struct DirEntry<T> {
    /// Path of the journal file.
    pub path: PathBuf,
    /// Parsed journal, or the error that prevented a full read.
    pub result: Result<JournalFile<T>, ReadError>,
}

/// Reads every file in a directory, independently detecting each file's
/// format. A single corrupt file is reported in its own entry and does not
/// stop the remaining files from being read.
pub fn read_dir_all<T: DecodableRecord, P: AsRef<Path>>(
    dir: P,
    hint: FormatHint,
) -> io::Result<Vec<DirEntry<T>>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths
        .into_iter()
        .map(|path| DirEntry {
            result: read_file::<T, _>(&path, hint),
            path,
        })
        .collect())
}

/// Iterator over frames without retaining all decoded records.
///
/// The format is resolved from the first frame before iteration starts; the
/// remaining records are then streamed in a single pass and any integrity
/// failure is returned from the iterator instead of being swallowed.
pub type FrameIter<'a, T> = stream::StreamIter<'a, T>;

/// Validates `input` and returns a lazy iterator over its records.
pub fn iter_records<T: DecodableRecord>(
    input: &[u8],
    hint: FormatHint,
) -> Result<FrameIter<'_, T>, ReadError> {
    let detected = resolve_format::<T>(input, hint)?;
    Ok(stream::stream_iter::<T>(input, detected.format))
}

/// Appends one event as a legacy (bincode 1 fixint) length-prefixed frame.
///
/// Provided primarily for tests and for tooling that must reproduce old
/// bytes exactly.
pub fn write_legacy_event(out: &mut Vec<u8>, event: &Event) {
    let mut payload = Vec::with_capacity(24 + event.name.len());
    payload.extend_from_slice(&event.id.to_le_bytes());
    payload.extend_from_slice(&event.count.to_le_bytes());
    payload.extend_from_slice(&(event.name.len() as u64).to_le_bytes());
    payload.extend_from_slice(event.name.as_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&payload);
}

/// Appends one event as a bincode 2 `standard()` varint length-prefixed frame.
pub fn write_varint_event(out: &mut Vec<u8>, event: &Event) {
    let mut payload = Vec::with_capacity(16 + event.name.len());
    varint::encode_u64(event.id, &mut payload);
    varint::encode_u64(event.count, &mut payload);
    varint::encode_u64(event.name.len() as u64, &mut payload);
    payload.extend_from_slice(event.name.as_bytes());
    varint::encode_u64(payload.len() as u64, out);
    out.extend_from_slice(&payload);
}

/// Serializes a whole journal in the requested format.
pub fn write_journal(events: &[Event], format: WireFormat) -> Vec<u8> {
    let mut out = Vec::new();
    for event in events {
        match format {
            WireFormat::Legacy => write_legacy_event(&mut out, event),
            WireFormat::Varint => write_varint_event(&mut out, event),
        }
    }
    out
}
