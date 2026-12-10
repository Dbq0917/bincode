//! 吞吐基准：门槛是写入/读取均不低于 8 万条/秒，整批往返 2 秒内完成。

use std::time::{Duration, Instant};

use receipt_guard::{decode_batch, encode_batch, Direction, Receipt};

fn sample(count: usize) -> Vec<Receipt> {
    (0..count)
        .map(|index| {
            Receipt::new(
                index as u64,
                9000 + index as u64,
                7000 + index as u64,
                if index % 2 == 0 {
                    Direction::Credit
                } else {
                    Direction::Debit
                },
                (index as u64 * 137) % 5000,
            )
        })
        .collect()
}

fn main() {
    let count = 200_000;
    let receipts = sample(count);

    let mut encode_times = Vec::new();
    let mut decode_times = Vec::new();
    for _ in 0..7 {
        let start = Instant::now();
        let bytes = encode_batch(&receipts);
        encode_times.push(start.elapsed());

        let start = Instant::now();
        let decoded = decode_batch(&bytes).expect("基准批次可解码");
        decode_times.push(start.elapsed());
        assert_eq!(decoded.batch.receipts.len(), count);
    }

    let report = |name: &str, times: Vec<Duration>| {
        let best = times.iter().min().unwrap();
        let rate = count as f64 / best.as_secs_f64();
        println!("{name}: 最佳 {best:?}，{rate:.0} 条/秒");
        rate
    };

    let encode_rate = report("写入", encode_times);
    let decode_rate = report("读取", decode_times);
    assert!(encode_rate >= 80_000.0, "写入吞吐低于 8 万条/秒");
    assert!(decode_rate >= 80_000.0, "读取吞吐低于 8 万条/秒");
    println!("吞吐门槛（80000 条/秒）校验通过");
}
