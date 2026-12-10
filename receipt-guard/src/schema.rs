//! 每一代回单排布的留档。
//!
//! bincode 的线格式完全由类型的字段声明顺序、整数宽度和枚举判别值位置决定，
//! 源码里挪动字段、放宽整数或交换枚举分支都会让老字节在新排布下错位。
//! 因此每一代排布都在这里以“字段描述符 + 手工解码器”的形式冻结留档：
//! 只要老字节还在，对应的老排布就永远不会被改动。

use crate::error::{SchemaProblem, SchemaProblemKind};
use crate::model::Direction;

/// 排布版本标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaId {
    /// 第一代：4 字段，金额为 4 字节 `u32`，枚举顺序 Credit/Debit。
    V1,
    /// 第二代：在中间插入对手方账户字段，共 5 字段，金额仍为 `u32`。
    V2,
    /// 第三代：金额放宽为 8 字节 `u64`，共 5 字段；即今天的排布。
    V3,
}

impl SchemaId {
    /// 信封里使用的稳定版本号，一旦分配永不复用。
    #[must_use]
    pub fn version(self) -> u16 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
            Self::V3 => 3,
        }
    }

    /// 短标签，用于报错和底档命名。
    #[must_use]
    pub fn tag(self) -> &'static str {
        match self {
            Self::V1 => "v1-4field-u32",
            Self::V2 => "v2-5field-u32",
            Self::V3 => "v3-5field-u64",
        }
    }

    /// 按信封版本号反查排布；未知版本返回 `None`。
    #[must_use]
    pub fn from_version(version: u16) -> Option<Self> {
        match version {
            1 => Some(Self::V1),
            2 => Some(Self::V2),
            3 => Some(Self::V3),
            _ => None,
        }
    }
}

/// 字段的线格式种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// 无符号整数，括号内为固定字节宽度。
    Uint(usize),
    /// 资金动作枚举：判别值宽度 + 留档的判别值语义。
    Direction,
}

/// 一个冻结的字段描述符。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldSpec {
    /// 领域字段名。
    pub name: &'static str,
    /// 线格式种类。
    pub kind: FieldKind,
}

impl FieldSpec {
    const fn uint(name: &'static str, width: usize) -> Self {
        Self {
            name,
            kind: FieldKind::Uint(width),
        }
    }

    const fn direction(name: &'static str) -> Self {
        Self {
            name,
            kind: FieldKind::Direction,
        }
    }

    /// 该字段在固定整数编码下占用的字节数（枚举判别值固定 4 字节）。
    #[must_use]
    pub fn fixed_width(self) -> usize {
        match self.kind {
            FieldKind::Uint(width) => width,
            FieldKind::Direction => 4,
        }
    }
}

/// 一代排布的完整留档。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaSpec {
    /// 版本标识。
    pub id: SchemaId,
    /// 按线格式顺序冻结的字段列表。
    pub fields: &'static [FieldSpec],
}

impl SchemaSpec {
    /// 按字段名查它在这代排布里的序号；不存在返回 `None`（即“少一项”）。
    #[must_use]
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| field.name == name)
    }
}

/// 第一代排布（故障发生前的老回单）。
///
/// 线格式（小端、固定宽度）：
/// `id:u64 | account:u64 | direction:u32 | amount:u32`
pub static SCHEMA_V1: SchemaSpec = SchemaSpec {
    id: SchemaId::V1,
    fields: &[
        FieldSpec::uint("id", 8),
        FieldSpec::uint("account", 8),
        FieldSpec::direction("direction"),
        FieldSpec::uint("amount", 4),
    ],
};

/// 第二代排布：在 `account` 与 `direction` 之间插入 `counterparty`。
///
/// 线格式：
/// `id:u64 | account:u64 | counterparty:u64 | direction:u32 | amount:u32`
pub static SCHEMA_V2: SchemaSpec = SchemaSpec {
    id: SchemaId::V2,
    fields: &[
        FieldSpec::uint("id", 8),
        FieldSpec::uint("account", 8),
        FieldSpec::uint("counterparty", 8),
        FieldSpec::direction("direction"),
        FieldSpec::uint("amount", 4),
    ],
};

/// 第三代排布（今天）：金额由 `u32` 放宽为 `u64`。
///
/// 线格式：
/// `id:u64 | account:u64 | counterparty:u64 | direction:u32 | amount:u64`
pub static SCHEMA_V3: SchemaSpec = SchemaSpec {
    id: SchemaId::V3,
    fields: &[
        FieldSpec::uint("id", 8),
        FieldSpec::uint("account", 8),
        FieldSpec::uint("counterparty", 8),
        FieldSpec::direction("direction"),
        FieldSpec::uint("amount", 8),
    ],
};

/// 今天写入时使用的排布。
pub static SCHEMA_LATEST: SchemaSpec = SCHEMA_V3;

/// 全部留档排布，按版本号升序。
pub static ALL_SCHEMAS: [SchemaSpec; 3] = [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3];

/// 留档排布注册表：按版本号取排布，并提供跨排布对账能力。
#[derive(Debug, Default)]
pub struct SchemaRegistry;

impl SchemaRegistry {
    /// 按信封版本号取留档排布。
    #[must_use]
    pub fn get(version: u16) -> Option<&'static SchemaSpec> {
        let id = SchemaId::from_version(version)?;
        ALL_SCHEMAS.iter().find(|spec| spec.id == id)
    }

    /// 今天的排布。
    #[must_use]
    pub fn latest() -> &'static SchemaSpec {
        &SCHEMA_LATEST
    }

    /// 比较两代排布里同名字段的宽度。
    ///
    /// 返回 `(老宽度, 新宽度)`；字段在某一代不存在时由调用方按
    /// 少一项/多一项处理。
    #[must_use]
    pub fn field_width(spec: &SchemaSpec, field_index: usize) -> Option<usize> {
        spec.fields.get(field_index).map(|field| field.fixed_width())
    }

    /// 逐字段对账老排布与今天的排布，返回全部结构性差异
    /// （少一项、多一项、宽度变了），字段定位精确到项。
    #[must_use]
    pub fn diff_against_latest(archived: &SchemaSpec) -> Vec<SchemaProblem> {
        let latest = Self::latest();
        let mut problems = Vec::new();

        for (index, field) in archived.fields.iter().enumerate() {
            match latest.index_of(field.name) {
                None => problems.push(SchemaProblem {
                    schema: archived.id,
                    record_index: None,
                    field_index: Some(index),
                    field_name: Some(field.name),
                    kind: SchemaProblemKind::UnexpectedField,
                }),
                Some(latest_index) => {
                    let old_width = field.fixed_width();
                    let new_width = latest.fields[latest_index].fixed_width();
                    if old_width != new_width {
                        problems.push(SchemaProblem {
                            schema: archived.id,
                            record_index: None,
                            field_index: Some(latest_index),
                            field_name: Some(field.name),
                            kind: SchemaProblemKind::WidthChanged {
                                from_bytes: old_width,
                                to_bytes: new_width,
                            },
                        });
                    }
                }
            }
        }

        for (index, field) in latest.fields.iter().enumerate() {
            if archived.index_of(field.name).is_none() {
                problems.push(SchemaProblem {
                    schema: archived.id,
                    record_index: None,
                    field_index: Some(index),
                    field_name: Some(field.name),
                    kind: SchemaProblemKind::MissingField,
                });
            }
        }

        problems
    }
}

/// 留档排布解码出的单笔原始值，方向保留线上判别值，不做任何位置猜测。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRecord {
    /// 回单号。
    pub id: u64,
    /// 账户号。
    pub account: u64,
    /// 对手方账户号；v1 无此字段，补 `None`。
    pub counterparty: Option<u64>,
    /// 线上读到的动作判别值（v1/v2/v3 均为 0=Credit、1=Debit）。
    pub direction_discriminant: u32,
    /// 金额，按留档宽度读出后统一归一为 `u64`。
    pub amount: u64,
}

impl RawRecord {
    /// 按留档的枚举语义解析方向；未知判别值返回 `None`。
    #[must_use]
    pub fn direction(&self) -> Option<Direction> {
        Direction::from_discriminant(self.direction_discriminant)
    }
}

/// 游标式字节读取器：小端、固定宽度，任何一步缺字节都带“还差多少”。
pub struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    /// 基于整批记录体构造游标。
    #[must_use]
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    /// 当前已消费的字节数。
    #[must_use]
    pub fn position(&self) -> usize {
        self.pos
    }

    /// 剩余未消费字节数。
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], SchemaProblemKind> {
        if self.remaining() < n {
            return Err(SchemaProblemKind::UnexpectedEnd {
                additional: n - self.remaining(),
            });
        }
        let chunk = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(chunk)
    }

    /// 读取小端无符号整数，宽度 1/2/4/8。
    pub fn read_uint(&mut self, width: usize) -> Result<u64, SchemaProblemKind> {
        let chunk = self.take(width)?;
        let mut value = 0u64;
        for (offset, byte) in chunk.iter().enumerate() {
            value |= u64::from(*byte) << (8 * offset);
        }
        Ok(value)
    }

    /// 读取枚举判别值（固定 4 字节小端）。
    pub fn read_discriminant(&mut self) -> Result<u32, SchemaProblemKind> {
        Ok(u32::try_from(self.read_uint(4)?).expect("u32 宽度读取结果必然落在 u32 内"))
    }
}

/// 用指定的留档排布解码单笔记录，字段级错误带笔号与项号。
///
/// `record_index` 为该笔在批次中的 0 起算序号。
pub fn decode_record(
    spec: &SchemaSpec,
    cursor: &mut Cursor<'_>,
    record_index: usize,
) -> Result<RawRecord, SchemaProblem> {
    let mut record = RawRecord {
        id: 0,
        account: 0,
        counterparty: None,
        direction_discriminant: 0,
        amount: 0,
    };

    for (field_index, field) in spec.fields.iter().enumerate() {
        let read_result: Result<u64, SchemaProblemKind> = match field.kind {
            FieldKind::Uint(width) => cursor.read_uint(width),
            FieldKind::Direction => cursor.read_discriminant().map(u64::from),
        };
        let value = read_result.map_err(|kind| SchemaProblem {
            schema: spec.id,
            record_index: Some(record_index),
            field_index: Some(field_index),
            field_name: Some(field.name),
            kind,
        })?;

        match field.name {
            "id" => record.id = value,
            "account" => record.account = value,
            "counterparty" => record.counterparty = Some(value),
            "amount" => record.amount = value,
            "direction" => {
                record.direction_discriminant =
                    u32::try_from(value).expect("判别值按 u32 宽度读取");
            }
            other => {
                return Err(SchemaProblem {
                    schema: spec.id,
                    record_index: Some(record_index),
                    field_index: Some(field_index),
                    field_name: Some(other),
                    kind: SchemaProblemKind::UnexpectedField,
                });
            }
        }
    }

    Ok(record)
}
