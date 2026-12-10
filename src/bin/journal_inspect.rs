//! Small inspection CLI: detects format and prints records without modifying
//! any file.

use std::path::PathBuf;
use std::process::ExitCode;

use compat_reader::{read_file, Event, FormatHint, ReadError};

fn main() -> ExitCode {
    let mut paths = Vec::new();
    let mut force = FormatHint::Auto;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--legacy" => force = FormatHint::Legacy,
            "--varint" => force = FormatHint::Varint,
            "--help" | "-h" => {
                eprintln!("usage: journal-inspect [--legacy|--varint] <file>...");
                return ExitCode::SUCCESS;
            }
            other => paths.push(PathBuf::from(other)),
        }
    }
    if paths.is_empty() {
        eprintln!("usage: journal-inspect [--legacy|--varint] <file>...");
        return ExitCode::FAILURE;
    }

    let mut failed = false;
    for path in paths {
        match read_file::<Event, _>(&path, force) {
            Ok(journal) => {
                println!(
                    "{}: format={:?} records={}",
                    path.display(),
                    journal.format,
                    journal.len()
                );
                for (index, event) in journal.records.iter().enumerate() {
                    println!(
                        "  [{index}] id={} count={} name={:?}",
                        event.id, event.count, event.name
                    );
                }
            }
            Err(ReadError::Io { path, source }) => {
                eprintln!("{}: io error: {source}", path.display());
                failed = true;
            }
            Err(other) => {
                eprintln!("{}: {other}", path.display());
                failed = true;
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
