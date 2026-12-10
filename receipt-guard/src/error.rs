//! 解码与严格校验阶段的错误类型。

use crate::model::Direction;
use crate::schema::SchemaId;

/// 三类排布漂移，与客诉一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaProblemKind {
    /// 少一项：当前排布期望的字段，字节里读不出来。
    MissingField,
    /// 多一项：字节里还带着当前排布已经没有的字段。
    UnexpectedField,
    /// 宽度变了：同一字段两代排布的字节宽度不一致（如 u32 -> u64）。
    WidthChanged {
        /// 老排布里的字节宽度。
        from_bytes: usize,
        /// 今天排布里的字节宽度。
        to_bytes: usize,
    },
    /// 枚举判别值在当前排布里不存在（方向被对调后常见的连带错误）。
    UnknownEnumDiscriminant(u32),
    /// 字节提前耗尽，给出当前这一步还差多少字节。
    UnexpectedEnd {
        /// 当前读取动作还需要的字节数。
        additional: usize,
    },
    /// 信封无法识别，不能安全地选择排布。
    BadEnvelope,
}

/// 一次排布对不上的完整定位信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaProblem {
    /// 字节声称自己使用的排布版本。
    pub schema: SchemaId,
    /// 第几笔回单（0 起算）；信封/批级别问题为 `None`。
    pub record_index: Option<usize>,
    /// 第几项字段（0 起算，按该版本排布的字段顺序）；非字段问题为 `None`。
    pub field_index: Option<usize>,
    /// 字段名（排布里登记的名字），便于人工对账。
    pub field_name: Option<&'static str>,
    /// 具体不匹配类型。
    pub kind: SchemaProblemKind,
}

impl std::fmt::Display for SchemaProblemKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingField => f.write_str("少一项：当前排布要求的字段在字节中不存在"),
            Self::UnexpectedField => f.write_str("多一项：字节中带有当前排布未登记的字段"),
            Self::WidthChanged {
                from_bytes,
                to_bytes,
            } => write!(
                f,
                "宽度变了：字段宽度由 {from_bytes} 字节变为 {to_bytes} 字节"
            ),
            Self::UnknownEnumDiscriminant(value) => {
                write!(f, "枚举判别值 {value} 未登记，无法确定资金方向")
            }
            Self::UnexpectedEnd { additional } => {
                write!(f, "字节提前耗尽，当前读取还需要 {additional} 个字节")
            }
            Self::BadEnvelope => f.write_str("信封无法识别：魔数或版本号不合法"),
        }
    }
}

impl std::fmt::Display for SchemaProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[排布 {}] ", self.schema.tag())?;
        match (self.record_index, self.field_index) {
            (Some(record), Some(field)) => write!(
                f,
                "第 {} 笔第 {} 项（{}）：{}",
                record + 1,
                field + 1,
                self.field_name.unwrap_or("未命名字段"),
                self.kind
            )?,
            (Some(record), None) => write!(f, "第 {} 笔：{}", record + 1, self.kind)?,
            (None, _) => write!(f, "批级别：{}", self.kind)?,
        }
        Ok(())
    }
}

impl std::error::Error for SchemaProblem {}

/// 严格校验中发现的语义问题：方向读反或数额不一致。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// 方向被读反或无法识别：线格式判别值与留档枚举对不上。
    DirectionFlipped {
        /// 第几笔（0 起算）。
        record_index: usize,
        /// 线格式上读到的判别值。
        found_discriminant: u32,
        /// 按留档枚举本应解析出的方向；判别值未知时为 `None`。
        expected: Option<Direction>,
    },
    /// 同一笔回单在归一化前后数额对不上（理论上不会发生，出现即拒绝整批）。
    AmountMismatch {
        /// 第几笔（0 起算）。
        record_index: usize,
        /// 留档排布读出的数额。
        archived: u64,
        /// 归一化后的数额。
        normalized: u64,
    },
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DirectionFlipped {
                record_index,
                found_discriminant,
                expected,
            } => write!(
                f,
                "第 {} 笔方向异常：线上判别值 {} 应解析为 {}，禁止按当前枚举位置反向解读",
                record_index + 1,
                found_discriminant,
                expected
                    .map(|direction| format!("{direction:?}"))
                    .unwrap_or_else(|| "已登记的方向".to_string())
            ),
            Self::AmountMismatch {
                record_index,
                archived,
                normalized,
            } => write!(
                f,
                "第 {} 笔数额不一致：留档值 {archived}，归一化值 {normalized}",
                record_index + 1
            ),
        }
    }
}

impl std::error::Error for ValidationError {}

/// 严格解码的聚合错误：结构问题与语义问题可能同时存在，全部收集后一次性抛出。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrictDecodeError {
    /// 排布级/字段级结构问题（少一项、多一项、宽度变了、坏信封等）。
    pub structural: Vec<SchemaProblem>,
    /// 语义级问题（方向读反、数额不一致）。
    pub semantic: Vec<ValidationError>,
}

impl std::fmt::Display for StrictDecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "严格校验未通过：")?;
        for problem in &self.structural {
            writeln!(f, "  - {problem}")?;
        }
        for error in &self.semantic {
            writeln!(f, "  - {error}")?;
        }
        Ok(())
    }
}

impl std::error::Error for StrictDecodeError {}
