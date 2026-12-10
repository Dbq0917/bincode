//! 与具体排布版本无关的领域模型。

use bincode::{Decode, Encode};

/// 一笔回单上的资金动作。
///
/// 线上故障里“加/减对调”的根因就是这个枚举的两个判别值位置被交换。
/// 这里给出显式判别值并在 [`crate::schema`] 的每一代排布里原样留档，
/// 保证无论源码里分支顺序怎么挪，线格式上的方向永远是：
/// `Credit = 0`（加）、`Debit = 1`（减）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
pub enum Direction {
    /// 加：入账。线格式判别值恒为 0。
    Credit = 0,
    /// 减：出账。线格式判别值恒为 1。
    Debit = 1,
}

impl Direction {
    /// 按留档的线格式判别值解析方向，未知值返回 `None` 而不是乱猜。
    #[must_use]
    pub fn from_discriminant(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Credit),
            1 => Some(Self::Debit),
            _ => None,
        }
    }

    /// 留档的线格式判别值。
    #[must_use]
    pub fn discriminant(self) -> u32 {
        match self {
            Self::Credit => 0,
            Self::Debit => 1,
        }
    }
}

/// 今天排布下的一笔回单。
///
/// 金额统一为 8 字节 `u64`；从老排布（4 字节 `u32`）读出的值做无损拓宽，
/// 客户看到的数额一分不差。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    /// 回单号。
    pub id: u64,
    /// 账户号。
    pub account: u64,
    /// 对手方账户号（v2 起新增，位于记录中间）。
    pub counterparty: u64,
    /// 资金动作，方向不允许读反。
    pub direction: Direction,
    /// 金额，最小货币单位（如分），恒为非负数。
    pub amount: u64,
}

impl Receipt {
    /// 按今天的字段顺序构造一笔回单。
    #[must_use]
    pub fn new(id: u64, account: u64, counterparty: u64, direction: Direction, amount: u64) -> Self {
        Self {
            id,
            account,
            counterparty,
            direction,
            amount,
        }
    }
}

/// 一批回单及其归档元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptBatch {
    /// 写入这批字节时使用的排布版本。
    pub schema: SchemaId,
    /// 逐笔回单，顺序与线上字节顺序一致。
    pub receipts: Vec<Receipt>,
}

pub use crate::schema::SchemaId;
