//! Performance gate for the migration read path.
//!
//! Both arms use the exact same single-pass streaming decoder. The only
//! difference is that the migration arm first runs constant-cost first-frame
//! format detection. The requirement is that auto mode stays within 1.2x of
//! the known-format baseline.

use std::hint::black_box;
use std::time::Instant;

use compat_reader::{read_all, stream, Event, FormatHint, WireFormat};

fn make_events(count: usize) -> Vec<Event> {
    (0..count)
        .map(|index| Event {
            id: (index as u64) * 63 + 7,
            count: 100_000 + index as u64,
            name: format!("event_name_sample_{index}_with_some_payload"),
        })
        .collect()
}

fn one_pass<F: Fn() -> usize>(f: &F) -> f64 {
    let start = Instant::now();
    let count = f();
    let elapsed = start.elapsed().as_secs_f64();
    black_box(count);
    elapsed
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[values.len() / 2]
}

fn main() {
    let events = make_events(200_000);
    let legacy = compat_reader::write_journal(&events, WireFormat::Legacy);
    let varint = compat_reader::write_journal(&events, WireFormat::Varint);
    println!(
        "legacy {:.1} MB, varint {:.1} MB, {} records",
        legacy.len() as f64 / 1e6,
        varint.len() as f64 / 1e6,
        events.len()
    );

    let baseline_v1 = || {
        stream::decode_all::<Event>(&legacy, WireFormat::Legacy, None)
            .unwrap()
            .len()
    };
    let baseline_v2 = || {
        stream::decode_all::<Event>(&varint, WireFormat::Varint, None)
            .unwrap()
            .len()
    };
    let auto_v1 = || read_all::<Event>(&legacy, FormatHint::Auto).unwrap().len();
    let auto_v2 = || read_all::<Event>(&varint, FormatHint::Auto).unwrap().len();

    // Warm up both code paths.
    for _ in 0..10 {
        black_box(baseline_v1());
        black_box(auto_v1());
        black_box(baseline_v2());
        black_box(auto_v2());
    }

    // Pair each baseline run immediately with its auto run so that global
    // scheduling jitter affects both equally; take the per-pair ratio, then
    // report the robust median across many pairs.
    let rounds = 60;
    let mut ratios_legacy = Vec::with_capacity(rounds);
    let mut ratios_varint = Vec::with_capacity(rounds);
    let mut base_legacy_total = 0.0;
    let mut auto_legacy_total = 0.0;
    let mut base_varint_total = 0.0;
    let mut auto_varint_total = 0.0;

    for _ in 0..rounds {
        let base = one_pass(&baseline_v1);
        let auto = one_pass(&auto_v1);
        base_legacy_total += base;
        auto_legacy_total += auto;
        ratios_legacy.push(auto / base);

        let base = one_pass(&baseline_v2);
        let auto = one_pass(&auto_v2);
        base_varint_total += base;
        auto_varint_total += auto;
        ratios_varint.push(auto / base);
    }

    let ratio_legacy = median(ratios_legacy);
    let ratio_varint = median(ratios_varint);
    println!(
        "legacy  baseline {:.3} ms/iter, auto {:.3} ms/iter, median overhead {ratio_legacy:.3}x",
        base_legacy_total * 1000.0 / rounds as f64,
        auto_legacy_total * 1000.0 / rounds as f64
    );
    println!(
        "varint  baseline {:.3} ms/iter, auto {:.3} ms/iter, median overhead {ratio_varint:.3}x",
        base_varint_total * 1000.0 / rounds as f64,
        auto_varint_total * 1000.0 / rounds as f64
    );

    assert!(
        ratio_legacy <= 1.2,
        "legacy median read overhead exceeds 1.2x: {ratio_legacy}"
    );
    assert!(
        ratio_varint <= 1.2,
        "varint median read overhead exceeds 1.2x: {ratio_varint}"
    );
    println!("1.2x performance gate passed (median of {rounds} paired runs)");
}
