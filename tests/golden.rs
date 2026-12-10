//! Cross-validation against the real bincode 1.3.3 and bincode 2.0.1 crates.
//!
//! The golden files are produced by the upstream libraries themselves; the
//! compatibility reader must then read them back byte-for-byte correctly.

use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

use compat_reader::{detect_format, read_all, varint, Event, FormatHint, ReadError, WireFormat};

#[derive(Serialize, Deserialize, Encode, Decode, Debug, Clone, PartialEq)]
struct GoldenEvent {
    id: u64,
    count: u64,
    name: String,
}

impl From<&GoldenEvent> for Event {
    fn from(value: &GoldenEvent) -> Self {
        Event {
            id: value.id,
            count: value.count,
            name: value.name.clone(),
        }
    }
}

fn sample_events() -> Vec<GoldenEvent> {
    vec![
        GoldenEvent {
            id: 64,
            count: 66,
            name: "\0\x01\x02 control chars and 名字".to_owned(),
        },
        GoldenEvent {
            id: 0,
            count: 0,
            name: String::new(),
        },
        GoldenEvent {
            id: u64::MAX,
            count: 70_001,
            name: "page_view_home_feed".repeat(3),
        },
        GoldenEvent {
            id: 250,
            count: 251,
            name: "boundary".to_owned(),
        },
    ]
}

/// Writes exactly what the pre-upgrade pipeline wrote: 8-byte LE frame length
/// plus a bincode 1 payload.
fn golden_legacy_file(events: &[GoldenEvent]) -> Vec<u8> {
    let mut file = Vec::new();
    for event in events {
        let payload = bincode1::serialize(event).expect("bincode1 serialize");
        file.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        file.extend_from_slice(&payload);
    }
    file
}

/// Writes exactly what the upgraded pipeline writes: bincode 2 varint frame
/// length plus a bincode 2 standard payload.
fn golden_varint_file(events: &[GoldenEvent]) -> Vec<u8> {
    let mut file = Vec::new();
    for event in events {
        let payload =
            bincode::encode_to_vec(event, bincode::config::standard()).expect("bincode2 encode");
        let mut lenbuf = [0u8; 9];
        let written = bincode::encode_into_slice(
            payload.len() as u64,
            &mut lenbuf,
            bincode::config::standard(),
        )
        .expect("length encode");
        file.extend_from_slice(&lenbuf[..written]);
        file.extend_from_slice(&payload);
    }
    file
}

#[test]
fn reads_untouched_legacy_file_written_by_bincode_one() {
    let events = sample_events();
    let bytes = golden_legacy_file(&events);

    let detected = detect_format::<Event>(&bytes).expect("legacy detection");
    assert_eq!(detected.format, WireFormat::Legacy);

    let journal = read_all::<Event>(&bytes, FormatHint::Auto).expect("legacy read");
    assert_eq!(journal.format, WireFormat::Legacy);
    assert_eq!(journal.len(), events.len());
    for (got, want) in journal.records.iter().zip(events.iter()) {
        assert_eq!(got, &want.into());
    }
}

#[test]
fn reads_varint_file_written_by_bincode_two() {
    let events = sample_events();
    let bytes = golden_varint_file(&events);

    let detected = detect_format::<Event>(&bytes).expect("varint detection");
    assert_eq!(detected.format, WireFormat::Varint);

    let journal = read_all::<Event>(&bytes, FormatHint::Auto).expect("varint read");
    assert_eq!(journal.format, WireFormat::Varint);
    for (got, want) in journal.records.iter().zip(events.iter()) {
        assert_eq!(got, &want.into());
    }
}

#[test]
fn varint_file_is_smaller_but_has_same_record_count() {
    let events = sample_events();
    let legacy = golden_legacy_file(&events);
    let varint = golden_varint_file(&events);
    assert!(varint.len() < legacy.len());
    assert_eq!(
        read_all::<Event>(&legacy, FormatHint::Auto).unwrap().len(),
        read_all::<Event>(&varint, FormatHint::Auto).unwrap().len()
    );
}

#[test]
fn mixed_files_in_one_directory_each_get_their_own_format() {
    let events = sample_events();
    let dir = std::env::temp_dir().join(format!("compat-reader-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let legacy_path = dir.join("2026-12-07.log");
    let varint_path = dir.join("2026-12-08.log");
    std::fs::write(&legacy_path, golden_legacy_file(&events)).unwrap();
    std::fs::write(&varint_path, golden_varint_file(&events)).unwrap();

    let entries = compat_reader::read_dir_all::<Event, _>(&dir, FormatHint::Auto).unwrap();
    assert_eq!(entries.len(), 2);
    let mut formats = entries
        .iter()
        .map(|entry| entry.result.as_ref().unwrap().format)
        .collect::<Vec<_>>();
    formats.sort_by_key(|format| *format as u8);
    assert_eq!(formats, vec![WireFormat::Legacy, WireFormat::Varint]);

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn legacy_reader_crash_scenario_is_now_a_bounded_error() {
    let events = sample_events();
    let varint = golden_varint_file(&events);

    // The first 8 bytes interpreted as a bincode 1 length would request
    // petabytes; detection must reject the legacy hypothesis safely.
    let fake_length = u64::from_le_bytes(varint[..8].try_into().unwrap());
    assert!(fake_length > 1_000_000_000_000);

    let err = read_all::<Event>(&varint, FormatHint::Legacy).unwrap_err();
    assert!(matches!(err, ReadError::HintMismatch { .. }));

    // Auto mode still reads the file correctly via the varint hypothesis.
    let journal = read_all::<Event>(&varint, FormatHint::Auto).unwrap();
    assert_eq!(journal.format, WireFormat::Varint);
    assert_eq!(journal.records.len(), events.len());
}

#[test]
fn truncated_frame_is_detected_not_silently_split() {
    let events = sample_events();
    let mut bytes = golden_varint_file(&events);
    let original_len = bytes.len();
    bytes.truncate(original_len - 2);

    // First-frame probing still identifies the format, but the mandatory
    // full single-format decode must catch the truncated tail as a bounded
    // error instead of silently splitting records.
    let err = read_all::<Event>(&bytes, FormatHint::Auto).unwrap_err();
    assert!(
        matches!(
            err,
            ReadError::LengthExceedsInput { .. } | ReadError::UnexpectedEnd { .. }
        ),
        "got {err:?}"
    );
}

#[test]
fn corrupt_payload_length_is_rejected_before_allocation() {
    let events = sample_events();
    let mut bytes = golden_legacy_file(&events);
    // Smash the first frame length to a 649 PB claim.
    bytes[..8].copy_from_slice(&649_151_630_679_212_032u64.to_le_bytes());
    let err = read_all::<Event>(&bytes, FormatHint::Auto).unwrap_err();
    assert!(matches!(err, ReadError::NoFormatMatched { .. }));
}

#[test]
fn payload_that_overconsumes_or_underconsumes_fails_frame_audit() {
    let events = sample_events();
    let mut bytes = golden_legacy_file(&events);

    // Inflate the advertised frame length by one without adding a payload byte.
    let first_length = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    bytes[..8].copy_from_slice(&(first_length + 1).to_le_bytes());

    let err = detect_format::<Event>(&bytes).unwrap_err();
    assert!(matches!(err, ReadError::NoFormatMatched { .. }));
}

#[test]
fn own_writers_are_byte_compatible_with_upstream_libraries() {
    let events = sample_events();
    let compat_legacy = compat_reader::write_journal(
        &events.iter().map(Event::from).collect::<Vec<_>>(),
        WireFormat::Legacy,
    );
    let compat_varint = compat_reader::write_journal(
        &events.iter().map(Event::from).collect::<Vec<_>>(),
        WireFormat::Varint,
    );

    assert_eq!(compat_legacy, golden_legacy_file(&events));
    assert_eq!(compat_varint, golden_varint_file(&events));

    // And the upstream libraries can decode our payloads directly.
    let legacy_payload_len = u64::from_le_bytes(compat_legacy[..8].try_into().unwrap()) as usize;
    let decoded: GoldenEvent =
        bincode1::deserialize(&compat_legacy[8..8 + legacy_payload_len]).unwrap();
    assert_eq!(decoded, events[0]);

    let (first_frame_len, prefix_size) = varint::decode_u64(&compat_varint).unwrap();
    let payload = &compat_varint[prefix_size..prefix_size + first_frame_len as usize];
    let (decoded, consumed): (GoldenEvent, usize) =
        bincode::decode_from_slice(payload, bincode::config::standard()).unwrap();
    assert_eq!(decoded, events[0]);
    assert_eq!(consumed, first_frame_len as usize);
}

#[test]
fn varint_markers_match_upstream_constants() {
    assert_eq!(varint::U16_BYTE, 251);
    assert_eq!(varint::U32_BYTE, 252);
    assert_eq!(varint::U64_BYTE, 253);
}

#[test]
fn lazy_iterator_returns_every_record() {
    let events = sample_events();
    let bytes = golden_varint_file(&events);
    let records: Vec<Event> = compat_reader::iter_records(&bytes, FormatHint::Auto)
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(records.len(), events.len());
    for (got, want) in records.iter().zip(events.iter()) {
        assert_eq!(got, &want.into());
    }
}
