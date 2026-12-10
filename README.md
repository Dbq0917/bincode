## Compatibility reader (bincode 1.x ↔ 2.x)

This workspace adds a safe dual-format journal reader for the bincode major
version upgrade. See [`docs/INVESTIGATION_AND_DESIGN.md`](docs/INVESTIGATION_AND_DESIGN.md)
for the root-cause analysis.

```rust
use compat_reader::{read_all, Event, FormatHint};

let bytes = std::fs::read("daily.journal").unwrap();
let journal = read_all::<Event>(&bytes, FormatHint::Auto).unwrap();
println!("{:?} {} records", journal.format, journal.len());
```

Run the checks:

```sh
cargo test
cargo run --release --features golden --example perf_check
```

---

This repo has migrated to [sourcehut](https://sr.ht/~stygianentity/bincode/) as its primary development hub.
Go there for any future code updates.

This decision was made for multiple reasons, but the primary one was
Github's rampant and inherently immoral integration of generative AI.
Bincode and its authors have never and will never support this. If
you have a problem with this we encourage you not to contact us about it.
If you feel generative AI is not a problem, do better.
