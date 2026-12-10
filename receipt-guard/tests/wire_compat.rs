//! 与官方 bincode 2.0.1（legacy：小端 + 固定整数宽度）的线格式交叉验证。
//!
//! 用官方 derive 出的三代结构体直接编码，再交给本项目的留档解码器；
//! 反向用本项目编码、官方解码器读取，字节必须完全一致。

use bincode::{Decode, Encode};
use receipt_guard::*;

#[derive(Encode, Decode, PartialEq, Debug)]
struct OfficialV1 {
    id: u64,
    account: u64,
    direction: u32,
    amount: u32,
}

#[derive(Encode, Decode, PartialEq, Debug)]
struct OfficialV2 {
    id: u64,
    account: u64,
    counterparty: u64,
    direction: u32,
    amount: u32,
}

#[derive(Encode, Decode, PartialEq, Debug)]
struct OfficialV3 {
    id: u64,
    account: u64,
    counterparty: u64,
    direction: u32,
    amount: u64,
}

fn legacy() -> bincode::config::Configuration<bincode::config::LittleEndian, bincode::config::Fixint> {
    bincode::config::legacy()
}

#[test]
fn official_bincode_bytes_are_decoded_by_archived_schemas() {
    let cfg = legacy();

    let v1 = vec![
        OfficialV1 {
            id: 1,
            account: 2,
            direction: 0,
            amount: 4200,
        },
        OfficialV1 {
            id: 2,
            account: 3,
            direction: 1,
            amount: 7,
        },
    ];
    let official_v1 = bincode::encode_to_vec(&v1, cfg).unwrap();
    let ours_v1 = encode_batch_with(
        SchemaId::V1,
        &[
            Receipt::new(1, 2, 0, Direction::Credit, 4200),
            Receipt::new(2, 3, 0, Direction::Debit, 7),
        ],
    );
    assert_eq!(&ours_v1[14..], &official_v1[8..], "v1 记录体逐字节一致");

    let v2 = vec![OfficialV2 {
        id: 1,
        account: 2,
        counterparty: 9,
        direction: 1,
        amount: 4200,
    }];
    let official_v2 = bincode::encode_to_vec(&v2, cfg).unwrap();
    let ours_v2 = encode_batch_with(
        SchemaId::V2,
        &[Receipt::new(1, 2, 9, Direction::Debit, 4200)],
    );
    assert_eq!(&ours_v2[14..], &official_v2[8..], "v2 记录体逐字节一致");

    let v3 = vec![OfficialV3 {
        id: 1,
        account: 2,
        counterparty: 9,
        direction: 0,
        amount: u64::from(u32::MAX) + 1,
    }];
    let official_v3 = bincode::encode_to_vec(&v3, cfg).unwrap();
    let ours_v3 = encode_batch(&[Receipt::new(
        1,
        2,
        9,
        Direction::Credit,
        u64::from(u32::MAX) + 1,
    )]);
    assert_eq!(&ours_v3[14..], &official_v3[8..], "v3 记录体逐字节一致");

    // 反向：官方 bincode 必须能读本项目写出的记录体。
    let prefixed = [&(1u64.to_le_bytes())[..], &ours_v3[14..]].concat();
    let (decoded_v3, len): (Vec<OfficialV3>, usize) =
        bincode::decode_from_slice(&prefixed, cfg).unwrap();
    assert_eq!(decoded_v3, v3);
    assert_eq!(len, prefixed.len());

    // 端到端：官方 bincode 写出的整批字节，加封后由本项目留档解码器读取。
    let mut enveloped_official = Vec::new();
    enveloped_official.extend_from_slice(&MAGIC);
    enveloped_official.extend_from_slice(&3u16.to_le_bytes());
    enveloped_official.extend_from_slice(&official_v3);
    let decoded = decode_batch_strict(&enveloped_official).expect("官方字节可被留档解码");
    assert_eq!(decoded.batch.receipts.len(), 1);
    assert_eq!(decoded.batch.receipts[0].amount, u64::from(u32::MAX) + 1);
    assert_eq!(decoded.batch.receipts[0].direction, Direction::Credit);

    // 端到端：三代字节经信封解码后，数额与方向全部保持。
    for bytes in [ours_v1, ours_v2, ours_v3] {
        let decoded = decode_batch_strict(&bytes).expect("严格解码通过");
        assert_eq!(decoded.batch.receipts[0].amount, decoded.raw[0].amount);
        assert!(matches!(
            decoded.batch.receipts[0].direction,
            Direction::Credit | Direction::Debit
        ));
    }
}

#[test]
fn direction_discriminants_match_archived_semantics() {
    assert_eq!(Direction::Credit.discriminant(), 0);
    assert_eq!(Direction::Debit.discriminant(), 1);
    assert_eq!(
        Direction::from_discriminant(0),
        Some(Direction::Credit),
        "0 永远是加，不随源码枚举位置变化"
    );
    assert_eq!(Direction::from_discriminant(1), Some(Direction::Debit));
    assert_eq!(Direction::from_discriminant(2), None);
}

#[test]
fn bincode_derive_on_direction_uses_archived_discriminants() {
    let cfg = legacy();
    let credit_bytes = bincode::encode_to_vec(Direction::Credit, cfg).unwrap();
    let debit_bytes = bincode::encode_to_vec(Direction::Debit, cfg).unwrap();
    assert_eq!(credit_bytes, 0u32.to_le_bytes());
    assert_eq!(debit_bytes, 1u32.to_le_bytes());

    let (decoded, _): (Direction, usize) =
        bincode::decode_from_slice(&1u32.to_le_bytes(), cfg).unwrap();
    assert_eq!(decoded, Direction::Debit);
}
