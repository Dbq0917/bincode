# receipt-guard

回单批件的版本化二进制编解码与严格校验。针对 bincode v2 排布（schema）演进导致
的三类老回单误读问题，提供“逐代留档 + 版本信封 + 严格对账”的兼容读法。

## 故障与对策

| 线上改动 | 老字节被新排布误读的现象 | 本项目对策 |
| --- | --- | --- |
| 记录中间新增字段 | 后续全部错位，读到第四笔报欠 76 字节，值只在 1/10/0 打转 | 每代排布冻结留档，信封选版本，按老字段顺序逐笔解码 |
| 金额 u32 放宽为 u64 | 老读法字节不够；新排布读出空壳，18 字节只啃 3 个 | 留档宽度读取，u32 → u64 无损拓宽，数额一分不差 |
| 枚举两个分支对调 | 加 42 读成减 42，数目对、方向反 | 判别值语义留档（0=Credit 加，1=Debit 减），未知判别值直接拒绝 |

## 线格式

全批使用 bincode 2.0.1 的小端 + 固定整数宽度配置：

```text
魔数 "RCVB" (4B) | 版本号 u16 (2B) | 笔数 u64 (8B) | 记录体（逐字段定宽小端拼接）
```

三代留档排布（字段顺序即线格式顺序）：

- `v1-4field-u32`：`id:u64 | account:u64 | direction:u32 | amount:u32`，单笔 24 字节
- `v2-5field-u32`：`id:u64 | account:u64 | counterparty:u64 | direction:u32 | amount:u32`，单笔 32 字节
- `v3-5field-u64`：`id:u64 | account:u64 | counterparty:u64 | direction:u32 | amount:u64`，单笔 36 字节（今天）

## 严格校验承诺

- 一笔都不许错：坏信封、缺字节、尾部多余字节、未知枚举判别值一律拒绝整批。
- 当场讲清位置：所有结构问题都带排布版本、第几笔（1 起算）、第几项（1 起算）和字段名。
- 少一项/多一项/宽度变了：由 `SchemaRegistry::diff_against_latest` 全量列出，
  已登记的历史漂移作为 `structural_drift` 随解码结果返回并写入底档，不阻断老回单读取。
- 方向不许读反：只认留档判别值，绝不按当前枚举源码位置猜方向。
- 底档：`archive_snapshot` 保留原始字节、信封、排布和结构差异清单。

## 使用

```bash
cargo test                       # 三类客诉场景的回归测试
cargo run --release -- bench    # 吞吐自测（门槛 8 万条/秒、2 秒内往返）
cargo run --release -- demo out # 生成三代排布样例批件与底档
cargo run --release -- inspect out/receipts-v1-4field-u32.bin
```

库入口：

```rust
use receipt_guard::{encode_batch, decode_batch_strict};

let bytes = encode_batch(&receipts);
let decoded = decode_batch_strict(&bytes)?; // 老回单按信封里的版本选留档排布
```
