//! receipt-guard
//!
//! 回单（receipt）批件的版本化二进制编解码与严格校验。
//!
//! 背景：上周上线的回单排布（schema）经历了三次演进
//! 1. 在记录中间新增了一个字段；
//! 2. 金额字段由 4 字节（u32）放宽为 8 字节（u64）；
//! 3. 动作枚举 [`Direction`] 的两个分支在源码里对调了位置。
//!
//! 这些改动对 JSON 没有影响，但 bincode 是按字段声明顺序、固定字节宽度和
//! 枚举判别值的位置进行编解码的，直接用今天的排布去读老回单会全部错位。
//! 本 crate 把每一代排布都留档（见 [`schema`]），写入时带显式版本信封，
//! 读取时按信封里的版本选择对应的老排布解码，并在归一化后做逐笔逐项的
//! 严格校验，任何对不上的地方都会报清楚是第几笔、第几项。

pub mod error;
pub mod model;
pub mod schema;
pub mod wire;

pub use error::{SchemaProblem, SchemaProblemKind, StrictDecodeError, ValidationError};
pub use model::{Direction, Receipt, ReceiptBatch};
pub use schema::{SchemaId, SchemaRegistry, SCHEMA_LATEST};
pub use wire::{
    archive_snapshot, decode_batch, decode_batch_strict, encode_batch, encode_batch_with,
    DecodedBatch, MAGIC,
};
