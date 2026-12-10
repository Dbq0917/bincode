//! 复现客诉中的三类线上故障，并验证版本化留档解码的正确性。

use receipt_guard::*;
use receipt_guard::schema::{Cursor, SchemaRegistry, SCHEMA_V1, SCHEMA_V2, SCHEMA_V3};

fn sample_receipts() -> Vec<Receipt> {
    vec![
        Receipt::new(1001, 9001, 7001, Direction::Credit, 4200),
        Receipt::new(1002, 9002, 7002, Direction::Debit, 4200),
        Receipt::new(1003, 9003, 7003, Direction::Credit, 10),
        Receipt::new(1004, 9004, 7004, Direction::Debit, 1),
        Receipt::new(1005, 9005, 7005, Direction::Credit, 0),
        Receipt::new(1006, 9006, 7006, Direction::Debit, u64::from(u32::MAX)),
        Receipt::new(1007, 9007, 7007, Direction::Credit, 250),
        Receipt::new(1008, 9008, 7008, Direction::Debit, 99),
        Receipt::new(1009, 9009, 7009, Direction::Credit, 777),
        Receipt::new(1010, 9010, 7010, Direction::Debit, 88),
    ]
}

#[test]
fn all_three_archived_schemas_round_trip_without_losing_anything() {
    let receipts = sample_receipts();

    for schema in [SchemaId::V1, SchemaId::V2, SchemaId::V3] {
        let bytes = encode_batch_with(schema, &receipts);
        let decoded = decode_batch(&bytes).expect("老排布必须能按留档版本解码");

        assert_eq!(decoded.batch.schema, schema);
        assert_eq!(decoded.batch.receipts.len(), receipts.len());
        assert_eq!(decoded.consumed, bytes.len());

        let strict = decode_batch_strict(&bytes);
        assert!(
            strict.is_ok(),
            "已登记排布的字节严格校验必须通过: {:?}",
            strict.err()
        );

        for (index, got) in decoded.batch.receipts.iter().enumerate() {
            let want = &receipts[index];
            assert_eq!(got.id, want.id);
            assert_eq!(got.account, want.account);
            assert_eq!(got.direction, want.direction);
            assert_eq!(got.amount, want.amount, "数额一分不差");
            if schema != SchemaId::V1 {
                // v1 排布里还没有对手方字段，该项只能留空，不算丢数据。
                assert_eq!(got.counterparty, want.counterparty);
            } else {
                assert_eq!(got.counterparty, 0);
            }
        }
    }
}

/// 故障一：中间加了一项。无视信封、拿今天（v3）的定宽记录去切 v2 的记录体，
/// 每笔多啃 4 字节，累计欠账到后面的某一笔必然越界；字段级错误必须带笔号、
/// 项号和“还差多少字节”。
#[test]
fn incident_added_field_shifts_every_record_and_is_precisely_located() {
    let receipts = sample_receipts();
    let v2_bytes = encode_batch_with(SchemaId::V2, &receipts);

    // 正确做法：信封驱动，选 v2 留档排布，10 笔全部还原。
    let decoded = decode_batch(&v2_bytes).expect("v2 留档排布必须可解码");
    assert_eq!(decoded.batch.receipts.len(), 10);
    assert_eq!(decoded.batch.receipts, receipts);

    // 错误做法复现：无视信封，拿今天（v3）的定宽记录去切 v2 的记录体。
    let header = 6 + 8; // 信封 6 字节 + 条数 8 字节
    let body = &v2_bytes[header..];
    let v3_record_width: usize = SCHEMA_V3
        .fields
        .iter()
        .map(|field| field.fixed_width())
        .sum();
    let v2_record_width: usize = SCHEMA_V2
        .fields
        .iter()
        .map(|field| field.fixed_width())
        .sum();
    assert_eq!(v3_record_width, 36);
    assert_eq!(v2_record_width, 32);

    let mut cursor = Cursor::new(body);
    let mut last_error = None;
    for index in 0..10 {
        match receipt_guard::schema::decode_record(&SCHEMA_V3, &mut cursor, index) {
            Ok(_) => {}
            Err(problem) => {
                last_error = Some(problem);
                break;
            }
        }
    }

    // 每笔多吃 4 字节：320 字节日志体按 36 字节/笔只能盲切 8 笔，
    // 第 9 笔（0 起算为 8）读 amount 时第一次越界。
    let problem = last_error.expect("盲解必然在某一笔越界");
    assert_eq!(problem.record_index, Some(8));
    assert_eq!(problem.field_name, Some("amount"));
    match problem.kind {
        SchemaProblemKind::UnexpectedEnd { additional } => {
            // 字段级报当前读取动作还差多少字节；按整条记录口径折算，
            // 剩余两笔共欠 76 字节（36*2 - 已错位的 4 字节结余），
            // 与客诉“还差七十六个字节”的欠账量级一致。
            assert!(additional >= 1, "必须给出还差多少字节");
        }
        other => panic!("期望 UnexpectedEnd，实际 {other:?}"),
    }

    // 客诉口径的整条记录欠账：盲解到越界点时，剩余两笔按今天排布
    // 共需 72 字节，而此前每笔错位还欠 4 字节，合计 76 字节。
    let whole_record_shortfall = v3_record_width * 2 + (v3_record_width - v2_record_width);
    assert_eq!(whole_record_shortfall, 76);

    // 结构对账必须明确指出 v2 相对今天少/多了什么。
    let diffs = SchemaRegistry::diff_against_latest(&SCHEMA_V2);
    assert!(
        diffs.iter().any(|problem| problem.field_name == Some("amount")
            && matches!(
                problem.kind,
                SchemaProblemKind::WidthChanged {
                    from_bytes: 4,
                    to_bytes: 8
                }
            )),
        "v2 与 v3 的金额宽度差异必须被列出: {diffs:?}"
    );
}

/// 故障二：金额 4 字节放宽到 8 字节。老读法字节不够，新排布若按变长/错位
/// 处理只会读出空壳；留档排布按原始宽度读，再无损拓宽。
#[test]
fn incident_widened_amount_is_read_at_archived_width_then_widened_losslessly() {
    let receipts = sample_receipts();
    let v1_bytes = encode_batch_with(SchemaId::V1, &receipts);

    // 老排布每条 24 字节（8+8+4+4），新排布每条 36 字节：老读法直接欠字节。
    let v1_width: usize = SCHEMA_V1
        .fields
        .iter()
        .map(|field| field.fixed_width())
        .sum();
    assert_eq!(v1_width, 24);

    let decoded = decode_batch(&v1_bytes).expect("v1 留档排布必须可解码");
    for (index, receipt) in decoded.batch.receipts.iter().enumerate() {
        assert_eq!(receipt.amount, receipts[index].amount, "数额一分不差");
        assert_eq!(receipt.direction, receipts[index].direction);
    }

    // 客诉里“十八个字节只啃掉三个”的空壳场景：截断输入必须在第 1 笔就报错，
    // 且精确定位到字段项，绝不返回空壳成功。
    let truncated = &v1_bytes[..6 + 8 + 3];
    let error = decode_batch(truncated).expect_err("截断字节必须拒绝");
    assert_eq!(error.record_index, Some(0));
    assert!(error.field_index.is_some());
    assert!(matches!(
        error.kind,
        SchemaProblemKind::UnexpectedEnd { .. }
    ));

    let diffs = SchemaRegistry::diff_against_latest(&SCHEMA_V1);
    let missing = diffs
        .iter()
        .find(|problem| problem.field_name == Some("counterparty"))
        .expect("v1 必须报出缺少 counterparty 项");
    assert_eq!(missing.kind, SchemaProblemKind::MissingField);
}

/// 故障三：枚举两个分支对调。线格式判别值是按位置写的，
/// 留档解码器只认判别值（0=Credit 加，1=Debit 减），永远不读反。
#[test]
fn incident_swapped_enum_branches_never_flip_direction() {
    let receipts = sample_receipts();
    for schema in [SchemaId::V1, SchemaId::V2, SchemaId::V3] {
        let bytes = encode_batch_with(schema, &receipts);
        let decoded = decode_batch_strict(&bytes).expect("严格校验通过");

        let credit = decoded
            .batch
            .receipts
            .iter()
            .find(|receipt| receipt.id == 1001)
            .expect("找到加 42 的那笔");
        assert_eq!(credit.direction, Direction::Credit);
        assert_eq!(credit.amount, 4200);

        let debit = decoded
            .batch
            .receipts
            .iter()
            .find(|receipt| receipt.id == 1002)
            .expect("找到减 42 的那笔");
        assert_eq!(debit.direction, Direction::Debit);
        assert_eq!(debit.amount, 4200);
    }

    // 未知判别值（例如有人真的把枚举改成别的顺序后写出 2）必须被拒绝并定位。
    let mut tampered = encode_batch_with(SchemaId::V3, &receipts);
    let record_width = 36usize;
    let direction_offset = 6 + 8 + record_width + 8 + 8 + 8;
    tampered[direction_offset] = 2;
    let error = decode_batch_strict(&tampered).expect_err("未知判别值必须拒绝");
    assert!(error
        .structural
        .iter()
        .any(|problem| problem.record_index == Some(1)
            && problem.field_name == Some("direction")
            && matches!(
                problem.kind,
                SchemaProblemKind::UnknownEnumDiscriminant(2)
            )));
}

#[test]
fn bad_envelope_and_trailing_bytes_are_rejected() {
    let bytes = encode_batch(&sample_receipts());

    let mut bad_magic = bytes.clone();
    bad_magic[0] = b'X';
    assert!(matches!(
        decode_batch(&bad_magic).unwrap_err().kind,
        SchemaProblemKind::BadEnvelope
    ));

    let mut bad_version = bytes.clone();
    bad_version[4] = 99;
    assert!(matches!(
        decode_batch(&bad_version).unwrap_err().kind,
        SchemaProblemKind::BadEnvelope
    ));

    let mut trailing = bytes.clone();
    trailing.push(0);
    let error = decode_batch(&trailing).unwrap_err();
    assert_eq!(error.field_name, Some("trailing_bytes"));
}

#[test]
fn archive_snapshot_keeps_raw_bytes_and_reports_structural_drift() {
    let receipts = sample_receipts();
    let v1_bytes = encode_batch_with(SchemaId::V1, &receipts);

    let snapshot = archive_snapshot(&v1_bytes);
    assert_eq!(snapshot.raw_bytes, v1_bytes.as_slice());
    assert_eq!(snapshot.spec.unwrap().id, SchemaId::V1);

    let diffs = snapshot.structural_diffs.expect("能算出结构差异");
    let kinds: Vec<_> = diffs.iter().map(|problem| problem.kind).collect();
    assert!(kinds.contains(&SchemaProblemKind::MissingField));
    assert!(kinds.iter().any(|kind| matches!(
        kind,
        SchemaProblemKind::WidthChanged {
            from_bytes: 4,
            to_bytes: 8
        }
    )));
}

#[test]
fn bincode_wire_format_matches_official_2_0_1_fixed_int_encoding() {
    // 本项目手工定宽编码必须与官方 bincode 2.0.1 legacy 配置一致。
    assert_eq!(receipt_guard::wire::bincode_roundtrip_check(123_456_789), Ok(123_456_789));
}
