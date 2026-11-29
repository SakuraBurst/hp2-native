#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use hp2_potter_actors::initial_resource_call::{
    CharacterClasses, InitialResourceCall, OP206_HANDLER_PC, OP206_TABLE_ENTRY, OP209_HANDLER_PC,
    OP209_OTHER_OPERAND_CURSOR_PC, OP209_OTHER_RESULT_STORE_PC, OP209_PARSED_OPERAND_CURSOR_PC,
    OP209_PARSED_RESULT_STORE_PC, OP209_POP_OPERAND_CURSOR_PC, OP209_TABLE_ENTRY,
    ResourceCallError, ResourceCallOutcome, ResourceEntry, ResourceRecord, ResourceStore,
    ResourceStoreTarget, ResourceTable, ResourceVmState,
};

fn classes(continued: &[u8]) -> CharacterClasses {
    let mut bytes = [0u8; 256];
    for &byte in continued {
        bytes[usize::from(byte)] = 0x44;
    }
    CharacterClasses::new(&bytes).unwrap()
}

fn table(tag: u16, halfwords: Vec<u16>) -> ResourceTable {
    ResourceTable::new(
        0x1000,
        vec![ResourceEntry {
            record_pointer: 0x2000,
            record: ResourceRecord::new(tag, halfwords).unwrap(),
        }],
    )
    .unwrap()
}

fn count_store(pc: u32, value: u32) -> ResourceStore {
    ResourceStore {
        pc,
        target: ResourceStoreTarget::ParserCount,
        width: 4,
        value,
    }
}

fn owner_write_error(store: ResourceStore) -> ResourceCallError {
    ResourceCallError::OwnerWrite {
        pc: store.pc,
        target: store.target,
        reason: "injected parser-counter rejection".into(),
    }
}

#[test]
fn op209_dispatch_wrapper_and_parser_match_original_source_words() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let binary = hp2_test_data::us_gam().unwrap();
    let word = |pc: u32| {
        let offset = (pc - 0xF800) as usize;
        u32::from_le_bytes(binary[offset..offset + 4].try_into().unwrap())
    };
    assert_eq!(word(OP206_TABLE_ENTRY), OP206_HANDLER_PC);
    assert_eq!(word(OP209_TABLE_ENTRY), OP209_HANDLER_PC);
    let anchors = [
        (0x46044, 0x8E050004),
        (OP209_POP_OPERAND_CURSOR_PC, 0xAE020004),
        (0x46054, 0x8CA2FFFC),
        (0x4605C, 0x8C63DFEC),
        (0x46060, 0x00021303),
        (0x46064, 0x00021080),
        (0x46068, 0x00431021),
        (0x4606C, 0x8C44FFFC),
        (0x46074, 0x94830000),
        (0x46078, 0x24020023),
        (0x46088, 0x0C01611E),
        (OP209_PARSED_RESULT_STORE_PC, 0xAC620000),
        (OP209_PARSED_OPERAND_CURSOR_PC, 0xAE030004),
        (OP209_OTHER_RESULT_STORE_PC, 0xACA2FFFC),
        (OP209_OTHER_OPERAND_CURSOR_PC, 0xAE050004),
        (0x58480, 0xACA20000),
        (0x58490, 0x84830000),
        (0x58498, 0xACA20000),
        (0x5849C, 0x306200FF),
        (0x584A4, 0x90420000),
        (0x584AC, 0x30420044),
        (0x584B4, 0x2C62003A),
        (0x584BC, 0x00063100),
        (0x584C0, 0x2462FFC9),
        (0x584CC, 0x2462FFD0),
        (0x584C8, 0x00C23025),
        (0x584D4, 0x00C23025),
        (0x584E4, 0x24840002),
    ];
    for (pc, expected) in anchors {
        assert_eq!(word(pc), expected, "source word at {pc:#010x}");
    }
}

#[test]
fn numeric_decode_uses_wrapping_index_and_journals_only_parser_counts() {
    let table = table(0x23, vec![0x31, 0x41, 0x46, 0]);
    let classes = classes(b"1AF");
    let mut owner = InitialResourceCall::new();
    let mut observed = Vec::new();
    let report = owner
        .decode_record_observed(Some(&table), 0x4000_0000, &classes, |store| {
            observed.push(store);
            Ok(())
        })
        .unwrap();
    assert_eq!(report.inline, 0x4000_0000);
    assert_eq!(report.entry_address, 0x1000);
    assert_eq!(report.record_pointer, 0x2000);
    assert_eq!(report.result, 0x1AF);
    assert_eq!(report.outcome, ResourceCallOutcome::Parsed { halfwords: 4 });
    let expected = vec![
        count_store(0x58480, 1),
        count_store(0x58498, 2),
        count_store(0x58498, 3),
        count_store(0x58498, 4),
        count_store(0x58498, 5),
    ];
    assert_eq!(observed, expected);
    assert_eq!(owner.stores(), expected);
    assert_eq!(owner.reports(), std::slice::from_ref(&report));
    assert!(owner.terminal().is_none());
}

#[test]
fn non_numeric_decode_returns_minus_one_without_parser_effects() {
    let table = table(0x24, vec![0xFFFF]);
    let mut owner = InitialResourceCall::new();
    let mut attempts = 0;
    let report = owner
        .decode_record_observed(Some(&table), 0, &classes(&[]), |_store| {
            attempts += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(report.inline, 0);
    assert_eq!(report.result, u32::MAX);
    assert_eq!(
        report.outcome,
        ResourceCallOutcome::NonNumericTag { tag: 0x24 }
    );
    assert_eq!(attempts, 0);
    assert!(owner.stores().is_empty());
    assert_eq!(owner.reports(), std::slice::from_ref(&report));
}

#[test]
fn op206_retains_shared_decode_result_and_original_store_sequence() {
    let table = table(0x23, vec![0x31, 0]);
    let classes = classes(b"1");
    let mut decoder = InitialResourceCall::new();
    let decoded = decoder
        .decode_record_observed(Some(&table), 0, &classes, |_| Ok(()))
        .unwrap();

    let mut owner = InitialResourceCall::new();
    let mut state = ResourceVmState::new(0x1A1A00, 0x3000, 0x188638, vec![7, 8]).unwrap();
    let report = owner
        .execute(&mut state, Some(&table), Some(0), &classes)
        .unwrap();
    assert_eq!(report, decoded);
    assert_eq!(state.script_pc, 0x3004);
    assert_eq!(state.operand_sp, 0x18863C);
    assert_eq!(state.operands, vec![7, 8, 1]);
    let expected = vec![
        ResourceStore {
            pc: 0x3E488,
            target: ResourceStoreTarget::Guest(0x1A1A00),
            width: 4,
            value: 0x3004,
        },
        count_store(0x58480, 1),
        count_store(0x58498, 2),
        count_store(0x58498, 3),
        ResourceStore {
            pc: 0x3E4C0,
            target: ResourceStoreTarget::Guest(0x188638),
            width: 4,
            value: 1,
        },
        ResourceStore {
            pc: 0x3E4CC,
            target: ResourceStoreTarget::Guest(0x1A1A04),
            width: 4,
            value: 0x18863C,
        },
    ];
    assert_eq!(owner.stores(), expected);
}

fn assert_selection_error(
    selected: Option<&ResourceTable>,
    index: u32,
    expected: ResourceCallError,
) {
    let classes = classes(b"1");
    let mut owner = InitialResourceCall::new();
    let mut attempts = 0;
    let result = owner.decode_record_observed(selected, index, &classes, |_store| {
        attempts += 1;
        Ok(())
    });
    assert_eq!(result, Err(expected.clone()));
    assert_eq!(attempts, 0);
    assert!(owner.stores().is_empty());
    assert!(owner.reports().is_empty());
    assert_eq!(owner.terminal(), Some(&expected));

    let valid = table(0x24, Vec::new());
    let retry = owner.decode_record_observed(Some(&valid), 0, &classes, |_store| {
        attempts += 1;
        Ok(())
    });
    assert_eq!(retry, Err(expected));
    assert_eq!(attempts, 0);
    assert!(owner.stores().is_empty());
    assert!(owner.reports().is_empty());
}

#[test]
fn missing_table_null_record_and_out_of_range_are_terminal_without_stores() {
    assert_selection_error(None, 0, ResourceCallError::MissingResourceTable);
    let null = ResourceTable::new(
        0x1000,
        vec![ResourceEntry {
            record_pointer: 0,
            record: ResourceRecord::new(0x23, vec![0x31, 0]).unwrap(),
        }],
    )
    .unwrap();
    assert_selection_error(
        Some(&null),
        0,
        ResourceCallError::NullRecordPointer { inline: 0 },
    );
    let valid = table(0x24, Vec::new());
    assert_selection_error(
        Some(&valid),
        1,
        ResourceCallError::ResourceIndexOutOfRange {
            inline: 1,
            entry_address: 0x1004,
        },
    );
}

#[test]
fn truncated_numeric_record_retains_exact_partial_parser_counts() {
    let table = table(0x23, vec![0x31, 0x32]);
    let classes = classes(b"12");
    let mut owner = InitialResourceCall::new();
    let mut observed = Vec::new();
    let error = owner
        .decode_record_observed(Some(&table), 0, &classes, |store| {
            observed.push(store);
            Ok(())
        })
        .unwrap_err();
    assert_eq!(
        error,
        ResourceCallError::RecordExhausted {
            inline: 0,
            halfwords_read: 2,
        }
    );
    let expected = vec![
        count_store(0x58480, 1),
        count_store(0x58498, 2),
        count_store(0x58498, 3),
    ];
    assert_eq!(observed, expected);
    assert_eq!(owner.stores(), expected);
    assert!(owner.reports().is_empty());
    assert_eq!(owner.terminal(), Some(&error));
}

#[test]
fn low_byte_classification_and_negative_signed_units_keep_parser_arithmetic() {
    let low_byte = table(0x23, vec![0xFF31, 0]);
    let mut owner = InitialResourceCall::new();
    let report = owner
        .decode_record_observed(Some(&low_byte), 0, &classes(b"1"), |_| Ok(()))
        .unwrap();
    assert_eq!(report.result, 0xFFFF_FEFA);

    let negative = table(0x23, vec![0xFFFF, 0]);
    let mut owner = InitialResourceCall::new();
    let report = owner
        .decode_record_observed(Some(&negative), 0, &classes(&[0xFF]), |_| Ok(()))
        .unwrap();
    assert_eq!(report.result, 0xFFFF_FFC8);
    assert_eq!(
        owner.stores(),
        [
            count_store(0x58480, 1),
            count_store(0x58498, 2),
            count_store(0x58498, 3),
        ]
    );
}

#[test]
fn every_rejected_counter_store_preserves_only_the_completed_prefix() {
    let table = table(0x23, vec![0x31, 0x41, 0]);
    let classes = classes(b"1A");
    let baseline = [
        count_store(0x58480, 1),
        count_store(0x58498, 2),
        count_store(0x58498, 3),
        count_store(0x58498, 4),
    ];
    for fail_at in 0..baseline.len() {
        let rejected = baseline[fail_at];
        let expected = owner_write_error(rejected);
        let mut owner = InitialResourceCall::new();
        let mut attempts = Vec::new();
        let result = owner.decode_record_observed(Some(&table), 0, &classes, |store| {
            attempts.push(store);
            if attempts.len() == fail_at + 1 {
                Err(expected.clone())
            } else {
                Ok(())
            }
        });
        assert_eq!(result, Err(expected.clone()), "failure index {fail_at}");
        assert_eq!(attempts, baseline[..=fail_at]);
        assert_eq!(owner.stores(), &baseline[..fail_at]);
        assert!(owner.reports().is_empty());
        assert_eq!(owner.terminal(), Some(&expected));

        let mut retry_attempts = 0;
        let retry = owner.decode_record_observed(Some(&table), 0, &classes, |_store| {
            retry_attempts += 1;
            Ok(())
        });
        assert_eq!(retry, Err(expected));
        assert_eq!(retry_attempts, 0);
        assert_eq!(owner.stores(), &baseline[..fail_at]);
        assert!(owner.reports().is_empty());
    }
}

#[test]
fn decode_and_op206_share_terminal_failure_without_new_effects() {
    let table = table(0x24, Vec::new());
    let classes = classes(&[]);
    let mut owner = InitialResourceCall::new();
    let error = owner
        .decode_record_observed(None, 0, &classes, |_| Ok(()))
        .unwrap_err();
    let mut state = ResourceVmState::new(0x1A1A00, 0x3000, 0x188638, vec![7, 8]).unwrap();
    let before = state.clone();
    assert_eq!(
        owner.execute(&mut state, Some(&table), Some(0), &classes),
        Err(error)
    );
    assert_eq!(state, before);
    assert!(owner.stores().is_empty());
    assert!(owner.reports().is_empty());

    let mut owner = InitialResourceCall::new();
    let error = owner
        .execute(&mut state, None, Some(0), &classes)
        .unwrap_err();
    let mut attempts = 0;
    assert_eq!(
        owner.decode_record_observed(Some(&table), 0, &classes, |_store| {
            attempts += 1;
            Ok(())
        }),
        Err(error)
    );
    assert_eq!(attempts, 0);
    assert!(owner.stores().is_empty());
    assert!(owner.reports().is_empty());
}

#[test]
fn speaker055_prefix_decimal_signed_units_and_truncation() {
    let classes = classes(b"0123456789ABCDEF");
    for (text, expected) in [
        ("#2#$002hello", 2u32 << 12),
        ("$123hello", 123 << 12),
        ("#F#hello", 0),
        ("hello", 0),
        ("$0A1", 171 << 12),
    ] {
        let mut units = text.encode_utf16();
        let table = table(units.next().unwrap(), units.collect());
        let mut owner = InitialResourceCall::new();
        let mut stores = Vec::new();
        let report = owner
            .speaker_number_observed(Some(&table), 0, &classes, |s| {
                stores.push(s);
                Ok(())
            })
            .unwrap();
        assert_eq!(report.result, expected, "{text}");
        let expected_stores = if text.starts_with('#') {
            vec![
                count_store(0x58480, 1),
                count_store(0x58498, 2),
                count_store(0x58498, 3),
            ]
        } else {
            vec![]
        };
        assert_eq!(stores, expected_stores);
    }
    let signed = table(0x24, vec![0xFFFF, 0x30, 0x30]);
    assert_eq!(
        InitialResourceCall::new()
            .speaker_number_observed(Some(&signed), 0, &classes, |_| Ok(()))
            .unwrap()
            .result,
        (-4900i32).wrapping_shl(12) as u32
    );
    for tail in [vec![], vec![0x30], vec![0x30, 0x31]] {
        let truncated = table(0x23, [vec![0x32, 0x23, 0x24], tail].concat());
        let mut owner = InitialResourceCall::new();
        let mut stores = Vec::new();
        let error = owner
            .speaker_number_observed(Some(&truncated), 0, &classes, |s| {
                stores.push(s);
                Ok(())
            })
            .unwrap_err();
        assert!(matches!(error, ResourceCallError::RecordExhausted { .. }));
        assert_eq!(stores.len(), 3);
        assert_eq!(
            owner.speaker_number_observed(None, 0, &classes, |_| panic!("terminal retry")),
            Err(error)
        );
    }
}
