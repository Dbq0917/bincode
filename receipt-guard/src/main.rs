//! 回单批件演示与对账 CLI。
//!
//! 子命令：
//! - `demo <目录>`：写出三代排布的样例批件与底档；
//! - `inspect <文件>`：按信封选留档排布解码，逐笔打印并报告结构漂移；
//! - `bench [条数]`：吞吐自测，验证 2 秒内可交付完整批次。

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use receipt_guard::{
    archive_snapshot, decode_batch, decode_batch_strict, encode_batch, encode_batch_with,
    Direction, Receipt, SchemaId,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("demo") => demo(args.get(2).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))),
        Some("inspect") => match args.get(2) {
            Some(path) => inspect(PathBuf::from(path)),
            None => usage("inspect 需要一个文件参数"),
        },
        Some("bench") => bench(args.get(2).and_then(|value| value.parse::<usize>().ok())),
        _ => usage("用法：receipt-guard <demo|inspect|bench> [参数]"),
    }
}

fn usage(message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::from(2)
}

fn sample(count: usize) -> Vec<Receipt> {
    (0..count)
        .map(|index| {
            let direction = if index % 2 == 0 {
                Direction::Credit
            } else {
                Direction::Debit
            };
            Receipt::new(
                1000 + index as u64,
                9000 + index as u64,
                7000 + index as u64,
                direction,
                ((index as u64 + 1) * 137) % 5000,
            )
        })
        .collect()
}

fn demo(dir: PathBuf) -> ExitCode {
    if let Err(error) = fs::create_dir_all(&dir) {
        eprintln!("创建目录失败：{error}");
        return ExitCode::FAILURE;
    }
    let receipts = sample(10);

    for schema in [SchemaId::V1, SchemaId::V2, SchemaId::V3] {
        let bytes = encode_batch_with(schema, &receipts);
        let path = dir.join(format!("receipts-{}.bin", schema.tag()));
        if let Err(error) = fs::write(&path, &bytes) {
            eprintln!("写文件失败 {path:?}：{error}");
            return ExitCode::FAILURE;
        }

        let snapshot = archive_snapshot(&bytes);
        let archive_path = dir.join(format!("receipts-{}.archive.txt", schema.tag()));
        let mut archive = fs::File::create(&archive_path).expect("创建底档文件");
        writeln!(archive, "排布版本：{}", schema.tag()).expect("写底档");
        writeln!(archive, "原始字节数：{}", bytes.len()).expect("写底档");
        if let Some(diffs) = snapshot.structural_diffs {
            if diffs.is_empty() {
                writeln!(archive, "结构漂移：无（即今天的排布）").expect("写底档");
            } else {
                writeln!(archive, "结构漂移：").expect("写底档");
                for problem in diffs {
                    writeln!(archive, "  - {problem}").expect("写底档");
                }
            }
        }
        println!("已写出 {path:?}（{} 字节）+ 底档", bytes.len());
    }
    ExitCode::SUCCESS
}

fn inspect(path: PathBuf) -> ExitCode {
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("读取文件失败 {path:?}：{error}");
            return ExitCode::FAILURE;
        }
    };

    match decode_batch_strict(&bytes) {
        Ok(decoded) => {
            println!(
                "排布：{}（信封版本 {}），共 {} 笔，消费 {} 字节",
                decoded.spec.id.tag(),
                decoded.spec.id.version(),
                decoded.batch.receipts.len(),
                decoded.consumed
            );
            if decoded.structural_drift.is_empty() {
                println!("结构漂移：无");
            } else {
                println!("结构漂移（已按留档排布兼容，仅作对账）：");
                for problem in &decoded.structural_drift {
                    println!("  - {problem}");
                }
            }
            for (index, receipt) in decoded.batch.receipts.iter().enumerate() {
                let action = match receipt.direction {
                    Direction::Credit => "加",
                    Direction::Debit => "减",
                };
                println!(
                    "第 {} 笔：id={} 账户={} 对手方={} 动作={} 数额={}",
                    index + 1,
                    receipt.id,
                    receipt.account,
                    receipt.counterparty,
                    action,
                    receipt.amount
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprint!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn bench(count: Option<usize>) -> ExitCode {
    let count = count.unwrap_or(200_000);
    let receipts = sample(count);

    let start = Instant::now();
    let bytes = encode_batch(&receipts);
    let encode_elapsed = start.elapsed();

    let start = Instant::now();
    let decoded = decode_batch(&bytes).expect("自测批次必须可解码");
    let decode_elapsed = start.elapsed();
    assert_eq!(decoded.batch.receipts.len(), count);

    let encode_rate = count as f64 / encode_elapsed.as_secs_f64();
    let decode_rate = count as f64 / decode_elapsed.as_secs_f64();
    let total = encode_elapsed + decode_elapsed;

    println!("条数：{count}，字节数：{}", bytes.len());
    println!(
        "写入：{:.3}s，{:.0} 条/秒（要求 >= 80000）",
        encode_elapsed.as_secs_f64(),
        encode_rate
    );
    println!(
        "读取：{:.3}s，{:.0} 条/秒（要求 >= 80000）",
        decode_elapsed.as_secs_f64(),
        decode_rate
    );
    println!("完整往返：{:.3}s（要求 < 2s）", total.as_secs_f64());

    if encode_rate >= 80_000.0 && decode_rate >= 80_000.0 && total.as_secs_f64() < 2.0 {
        ExitCode::SUCCESS
    } else {
        eprintln!("性能门槛未达标");
        ExitCode::FAILURE
    }
}
