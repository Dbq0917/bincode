//! 批件线格式、版本信封与严格校验入口。

use bincode::config::{Configuration, Fixint, LittleEndian};
use bincode::{decode_from_slice, encode_to_vec};

use crate::error::{SchemaProblem, SchemaProblemKind, StrictDecodeError, ValidationError};
use crate::model::{Direction, Receipt, ReceiptBatch};
use crate::schema::{
    decode_record, Cursor, RawRecord, SchemaId, SchemaRegistry, SchemaSpec,
};

/// 信封魔数：ASCII `RCVB`（ReCeipt Batch），用于一眼识别本格式。
pub const MAGIC: [u8; 4] = *b"RCVB";

/// 全批统一使用 bincode v2 小端 + 固定整数宽度配置。
///
/// 固定宽度是关键：故障里“4 字节放宽到 8 字节”只有在定宽编码下才会表现为
/// 明确的宽度漂移；varint 会让边界变得模糊，不利于逐字节对账。
fn config() -> Configuration<LittleEndian, Fixint> {
    bincode::config::legacy()
}

/// 写在每批字节最前面的版本信封。
///
/// 线格式（定宽小端）：`MAGIC:4 字节 | version:u16`。
/// 老回单重灌时统一加封；读回单时先解信封再选留档排布，
/// 绝不拿今天的排布去盲解老字节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Envelope {
    /// 排布版本号。
    pub version: u16,
}

impl Envelope {
    /// 按排布标识构造信封。
    #[must_use]
    pub fn new(schema: SchemaId) -> Self {
        Self {
            version: schema.version(),
        }
    }

    fn encode(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(6);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&self.version.to_le_bytes());
        out
    }

    fn decode(buf: &[u8]) -> Result<(Self, usize), SchemaProblem> {
        if buf.len() < 6 || buf[0..4] != MAGIC {
            return Err(SchemaProblem {
                schema: SchemaId::V3,
                record_index: None,
                field_index: None,
                field_name: None,
                kind: SchemaProblemKind::BadEnvelope,
            });
        }
        let version = u16::from_le_bytes([buf[4], buf[5]]);
        if SchemaRegistry::get(version).is_none() {
            return Err(SchemaProblem {
                schema: SchemaId::V3,
                record_index: None,
                field_index: None,
                field_name: None,
                kind: SchemaProblemKind::BadEnvelope,
            });
        }
        Ok((Self { version }, 6))
    }
}

/// 解码结果：归一化后的批次 + 解码所用的留档排布 + 原始记录值（底档用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedBatch {
    /// 归一化到今天模型的批次。
    pub batch: ReceiptBatch,
    /// 实际使用的留档排布。
    pub spec: &'static SchemaSpec,
    /// 逐笔原始线值，顺序与字节一致，用于留底与对账。
    pub raw: Vec<RawRecord>,
    /// 这批字节的全部消费长度（严格模式下必须等于输入长度）。
    pub consumed: usize,
    /// 留档排布相对今天排布的已知结构漂移（少一项/多一项/宽度变了），
    /// 仅作对账信息，不构成解码失败——失败只由损坏字节或未知判别值触发。
    pub structural_drift: Vec<SchemaProblem>,
}

/// 按今天的排布编码一整批回单，并加版本信封。
///
/// 记录体手工按留档字段顺序写定宽小端字节，不依赖结构体定义顺序，
/// 这样将来源码里再挪字段也不会改变线格式。
#[must_use]
pub fn encode_batch(receipts: &[Receipt]) -> Vec<u8> {
    let spec = SchemaRegistry::latest();
    let mut out = Envelope::new(spec.id).encode();

    let count = u64::try_from(receipts.len()).expect("批次数不会超过 u64 范围");
    out.extend_from_slice(&count.to_le_bytes());

    out.reserve(receipts.len() * record_width(spec));
    for receipt in receipts {
        encode_record(&mut out, spec, receipt);
    }
    out
}

/// 按指定留档排布编码（重灌老回单、生成测试样本时使用）。
#[must_use]
pub fn encode_batch_with(schema: SchemaId, receipts: &[Receipt]) -> Vec<u8> {
    let spec = SchemaRegistry::get(schema.version())
        .expect("encode_batch_with 只接受已登记的排布版本");
    let mut out = Envelope::new(spec.id).encode();

    let count = u64::try_from(receipts.len()).expect("批次数不会超过 u64 范围");
    out.extend_from_slice(&count.to_le_bytes());

    out.reserve(receipts.len() * record_width(spec));
    for receipt in receipts {
        encode_record(&mut out, spec, receipt);
    }
    out
}

fn record_width(spec: &SchemaSpec) -> usize {
    spec.fields.iter().map(|field| field.fixed_width()).sum()
}

fn encode_record(out: &mut Vec<u8>, spec: &SchemaSpec, receipt: &Receipt) {
    for field in spec.fields {
        match field.name {
            "id" => out.extend_from_slice(&receipt.id.to_le_bytes()),
            "account" => out.extend_from_slice(&receipt.account.to_le_bytes()),
            "counterparty" => {
                let value = receipt.counterparty;
                out.extend_from_slice(&value.to_le_bytes());
            }
            "direction" => {
                let discriminant = receipt.direction.discriminant();
                out.extend_from_slice(&discriminant.to_le_bytes());
            }
            "amount" => match field.kind {
                crate::schema::FieldKind::Uint(4) => {
                    let narrowed = u32::try_from(receipt.amount)
                        .expect("写老排布时金额必须能无损放回 u32");
                    out.extend_from_slice(&narrowed.to_le_bytes());
                }
                crate::schema::FieldKind::Uint(8) => {
                    out.extend_from_slice(&receipt.amount.to_le_bytes());
                }
                crate::schema::FieldKind::Uint(other) => {
                    panic!("留档排布里金额只可能是 4 或 8 字节，实际 {other}");
                }
                crate::schema::FieldKind::Direction => unreachable!("amount 不是枚举字段"),
            },
            other => panic!("留档排布里出现未登记字段 {other}"),
        }
    }
}

/// 解码一批回单：按信封选择留档排布，逐笔逐字段读取并归一化。
///
/// 任何字段缺字节、未知判别值都会带笔号/项号返回；
/// 输入尾部若有多余字节也会作为“多一项”类问题上报。
pub fn decode_batch(input: &[u8]) -> Result<DecodedBatch, SchemaProblem> {
    let (envelope, header_len) = Envelope::decode(input)?;
    let spec = SchemaRegistry::get(envelope.version)
        .expect("信封解码阶段已保证版本已登记");

    let body = &input[header_len..];
    let mut cursor = Cursor::new(body);

    let count = cursor.read_uint(8).map_err(|kind| SchemaProblem {
        schema: spec.id,
        record_index: None,
        field_index: None,
        field_name: Some("record_count"),
        kind,
    })?;
    let count = usize::try_from(count).expect("本机 usize 至少 64 位");

    let mut raw = Vec::with_capacity(count);
    let mut receipts = Vec::with_capacity(count);
    for record_index in 0..count {
        let record = decode_record(spec, &mut cursor, record_index)?;
        receipts.push(normalize(spec, record_index, &record)?);
        raw.push(record);
    }

    if cursor.remaining() != 0 {
        return Err(SchemaProblem {
            schema: spec.id,
            record_index: None,
            field_index: None,
            field_name: Some("trailing_bytes"),
            kind: SchemaProblemKind::UnexpectedField,
        });
    }

    let structural_drift = SchemaRegistry::diff_against_latest(spec);

    Ok(DecodedBatch {
        batch: ReceiptBatch {
            schema: spec.id,
            receipts,
        },
        spec,
        raw,
        consumed: header_len + cursor.position(),
        structural_drift,
    })
}

/// 严格解码：在 [`decode_batch`] 之上再做两道防线。
///
/// 1. 字节防线：坏信封、缺字节、未知枚举判别值、尾部多余字节一律拒绝；
/// 2. 语义防线：方向必须按留档判别值解析，数额归一化前后必须一致。
///
/// 任一不过都拒绝整批，避免“方向读反、数额变零”的脏数据流出。
/// 已登记排布与今天排布之间的历史漂移会作为 `structural_drift` 附在结果里
/// 供底档对账（见 [`archive_snapshot`]），但不会让老回单解码失败。
pub fn decode_batch_strict(input: &[u8]) -> Result<DecodedBatch, StrictDecodeError> {
    let decoded = match decode_batch(input) {
        Ok(decoded) => decoded,
        Err(problem) => {
            return Err(StrictDecodeError {
                structural: vec![problem],
                semantic: Vec::new(),
            })
        }
    };

    let mut structural = Vec::new();

    for (index, raw) in decoded.raw.iter().enumerate() {
        if Direction::from_discriminant(raw.direction_discriminant).is_none() {
            structural.push(SchemaProblem {
                schema: decoded.spec.id,
                record_index: Some(index),
                field_index: decoded.spec.index_of("direction"),
                field_name: Some("direction"),
                kind: SchemaProblemKind::UnknownEnumDiscriminant(raw.direction_discriminant),
            });
        }
    }

    let semantic = match validate(&decoded) {
        Ok(()) => Vec::new(),
        Err(error) => vec![error],
    };

    if !structural.is_empty() || !semantic.is_empty() {
        return Err(StrictDecodeError {
            structural,
            semantic,
        });
    }

    Ok(decoded)
}

/// 语义校验：方向与数额一处都不许变。
pub fn validate(decoded: &DecodedBatch) -> Result<(), ValidationError> {
    for (index, raw) in decoded.raw.iter().enumerate() {
        let expected = match Direction::from_discriminant(raw.direction_discriminant) {
            Some(direction) => direction,
            None => {
                return Err(ValidationError::DirectionFlipped {
                    record_index: index,
                    found_discriminant: raw.direction_discriminant,
                    expected: None,
                });
            }
        };
        let actual = decoded.batch.receipts[index].direction;
        if actual != expected {
            return Err(ValidationError::DirectionFlipped {
                record_index: index,
                found_discriminant: raw.direction_discriminant,
                expected: Some(expected),
            });
        }
        if decoded.batch.receipts[index].amount != raw.amount {
            return Err(ValidationError::AmountMismatch {
                record_index: index,
                archived: raw.amount,
                normalized: decoded.batch.receipts[index].amount,
            });
        }
    }
    Ok(())
}

/// 把留档原始值归一化到今天的模型。
fn normalize(
    spec: &SchemaSpec,
    record_index: usize,
    raw: &RawRecord,
) -> Result<Receipt, SchemaProblem> {
    let direction = Direction::from_discriminant(raw.direction_discriminant).ok_or(
        SchemaProblem {
            schema: spec.id,
            record_index: Some(record_index),
            field_index: spec.index_of("direction"),
            field_name: Some("direction"),
            kind: SchemaProblemKind::UnknownEnumDiscriminant(raw.direction_discriminant),
        },
    )?;

    Ok(Receipt {
        id: raw.id,
        account: raw.account,
        counterparty: raw.counterparty.unwrap_or_default(),
        direction,
        amount: raw.amount,
    })
}

/// 生成底档快照：原始字节 + 信封版本 + 逐笔线值 + 结构对账结果。
///
/// 宁可多留一份底档：后续任何对账纠纷都能用它复盘当时的排布与字节。
#[must_use]
pub fn archive_snapshot(input: &[u8]) -> ArchiveSnapshot<'_> {
    let envelope = Envelope::decode(input);
    let spec = envelope
        .as_ref()
        .ok()
        .and_then(|(env, _)| SchemaRegistry::get(env.version));
    let structural_diffs = spec.map(SchemaRegistry::diff_against_latest);
    ArchiveSnapshot {
        raw_bytes: input,
        envelope: envelope.ok().map(|(env, _)| env),
        spec,
        structural_diffs,
    }
}

/// 一批字节的留底快照。
#[derive(Debug)]
pub struct ArchiveSnapshot<'a> {
    /// 原始字节，原样保存不重写。
    pub raw_bytes: &'a [u8],
    /// 解析出的信封；字节损坏时为 `None`。
    pub envelope: Option<Envelope>,
    /// 对应的留档排布。
    pub spec: Option<&'static SchemaSpec>,
    /// 与今天排布的结构差异清单。
    pub structural_diffs: Option<Vec<SchemaProblem>>,
}

/// 内部自检：确认信封本身也能用 bincode 定宽配置独立解码，
/// 与全项目的 bincode 2.0.1 线格式保持一致。
#[doc(hidden)]
pub fn bincode_roundtrip_check(value: u64) -> Result<u64, String> {
    let encoded = encode_to_vec(value, config()).map_err(|err| err.to_string())?;
    let (decoded, _len): (u64, usize) =
        decode_from_slice(&encoded, config()).map_err(|err| err.to_string())?;
    Ok(decoded)
}
