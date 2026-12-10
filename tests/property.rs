//! Deterministic randomized cross-format property tests.

use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

use compat_reader::{read_all, write_journal, Event, FormatHint, ReadError, WireFormat};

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

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn golden_legacy(events: &[GoldenEvent]) -> Vec<u8> {
    let mut file = Vec::new();
    for event in events {
        let payload = bincode1::serialize(event).unwrap();
        file.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        file.extend_from_slice(&payload);
    }
    file
}

fn golden_varint(events: &[GoldenEvent]) -> Vec<u8> {
    let mut file = Vec::new();
    for event in events {
        let payload = bincode::encode_to_vec(event, bincode::config::standard()).unwrap();
        let mut lenbuf = [0u8; 9];
        let written = bincode::encode_into_slice(
            payload.len() as u64,
            &mut lenbuf,
            bincode::config::standard(),
        )
        .unwrap();
        file.extend_from_slice(&lenbuf[..written]);
        file.extend_from_slice(&payload);
    }
    file
}

#[test]
fn randomized_records_round_trip_through_both_formats() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let name_pool: Vec<String> = vec![
        String::new(),
        "a".into(),
        "click".into(),
        "login_button_press".into(),
        "page_view_home_feed_with_a_longer_name".into(),
        "名字_含_unicode_🎉".into(),
        "\0\x01\x02\x03".into(),
        "x".repeat(300),
    ];

    let iterations = 2_000;
    for _ in 0..iterations {
        let count = 1 + (rng.next() % 8) as usize;
        let events: Vec<GoldenEvent> = (0..count)
            .map(|_| GoldenEvent {
                id: rng.next(),
                count: rng.next(),
                name: name_pool[(rng.next() as usize) % name_pool.len()].clone(),
            })
            .collect();

        for (format, golden) in [
            (WireFormat::Legacy, golden_legacy(&events)),
            (WireFormat::Varint, golden_varint(&events)),
        ] {
            let journal = read_all::<Event>(&golden, FormatHint::Auto)
                .unwrap_or_else(|err| panic!("format {format:?} failed: {err}"));
            assert_eq!(journal.format, format);
            assert_eq!(journal.records.len(), events.len());
            for (got, want) in journal.records.iter().zip(events.iter()) {
                assert_eq!(got, &want.into());
            }

            // Our own writer must reproduce the upstream bytes exactly.
            let compat_events: Vec<Event> = events.iter().map(Event::from).collect();
            assert_eq!(write_journal(&compat_events, format), golden);
        }
    }
}

#[test]
fn adversarial_lengths_never_cause_unbounded_allocations() {
    let huge_lengths = [
        0u64,
        1,
        250,
        251,
        252,
        253,
        u16::MAX as u64,
        u32::MAX as u64,
        12u64 * 1024 * 1024 * 1024 * 1024,
        649_151_630_679_212_032,
        u64::MAX,
    ];

    for length in huge_lengths {
        // Legacy prefix claiming an impossible payload.
        let mut file = length.to_le_bytes().to_vec();
        file.extend_from_slice(b"small tail");
        let err = read_all::<Event>(&file, FormatHint::Auto).unwrap_err();
        assert!(
            matches!(
                err,
                ReadError::NoFormatMatched { .. }
                    | ReadError::LengthExceedsInput { .. }
                    | ReadError::HintMismatch { .. }
            ),
            "length {length} produced {err:?}"
        );

        // Varint marker 253 with the same huge length.
        let mut varint_file = vec![compat_reader::varint::U64_BYTE];
        varint_file.extend_from_slice(&length.to_le_bytes());
        varint_file.extend_from_slice(b"small tail");
        let err = read_all::<Event>(&varint_file, FormatHint::Auto).unwrap_err();
        assert!(
            matches!(
                err,
                ReadError::NoFormatMatched { .. } | ReadError::LengthExceedsInput { .. }
            ),
            "varint length {length} produced {err:?}"
        );
    }
}

#[test]
fn exact_incident_allocation_number_is_a_bounded_error() {
    // The exact number from the incident report. No allocation of this size
    // may be attempted; this must return an error instead of aborting.
    let incident = 649_151_630_679_212_032u64;
    let mut file = incident.to_le_bytes().to_vec();
    file.extend_from_slice(b"rest of a mixed journal file");

    let result = std::panic::catch_unwind(|| read_all::<Event>(&file, FormatHint::Auto));
    let inner = result.expect("reader must not panic on hostile length");
    assert!(inner.is_err(), "hostile length must be rejected");

    // Same claim expressed as a bincode 2 varint u64 prefix.
    let mut varint_file = vec![compat_reader::varint::U64_BYTE];
    varint_file.extend_from_slice(&incident.to_le_bytes());
    varint_file.extend_from_slice(b"rest of a mixed journal file");
    assert!(read_all::<Event>(&varint_file, FormatHint::Auto).is_err());
}

#[test]
fn every_byte_truncation_of_a_journal_is_detected_or_fully_read() {
    let events = vec![
        GoldenEvent {
            id: 64,
            count: 66,
            name: "click_login".into(),
        },
        GoldenEvent {
            id: 1024,
            count: 7,
            name: "page_view".into(),
        },
    ];
    let file = golden_varint(&events);

    for cut in 0..file.len() {
        let prefix = &file[..cut];
        match read_all::<Event>(prefix, FormatHint::Auto) {
            Ok(journal) => {
                // A successful read must be a true prefix ending on a frame
                // boundary, never a partially consumed record.
                let rebuilt = write_journal(&journal.records, journal.format);
                assert_eq!(rebuilt.len(), cut);
                assert_eq!(&rebuilt, prefix);
            }
            Err(_) => {
                // Corruption rejected: that is the required behavior.
            }
        }
    }
}
