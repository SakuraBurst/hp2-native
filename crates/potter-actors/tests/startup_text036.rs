#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use hp2_potter_actors::effect_nodes::Store;
use hp2_potter_actors::initial_resource_call::{
    CharacterClasses, InitialResourceCall, MAX_SCAN_HALFWORDS, ResourceCallError, ResourceEntry,
    ResourceRecord, ResourceStore, ResourceStoreTarget, ResourceTable, TextSelectionReport,
};
use hp2_potter_actors::startup_text::{PARAMETERS_BASE, TEMPLATE_BASE, TextParameters};

fn source_word(pc: u32) -> u32 {
    let binary = hp2_test_data::us_gam().unwrap();
    let offset = (pc - 0xF800) as usize;
    u32::from_le_bytes(binary[offset..offset + 4].try_into().unwrap())
}

fn classes(continued: &[u8]) -> CharacterClasses {
    let mut bytes = [0u8; 256];
    for &byte in continued {
        bytes[usize::from(byte)] = 0x44;
    }
    CharacterClasses::new(&bytes).unwrap()
}

fn table_at(record_pointer: u32, tag: u16, halfwords: Vec<u16>) -> ResourceTable {
    ResourceTable::new(
        0x1000,
        vec![ResourceEntry {
            record_pointer,
            record: ResourceRecord::new(tag, halfwords).unwrap(),
        }],
    )
    .unwrap()
}

fn table(tag: u16, halfwords: Vec<u16>) -> ResourceTable {
    table_at(0x2000, tag, halfwords)
}

fn count_store(pc: u32, value: u32) -> ResourceStore {
    ResourceStore {
        pc,
        target: ResourceStoreTarget::ParserCount,
        width: 4,
        value,
    }
}

#[test]
fn reset_selection_and_caller_gates_match_immutable_source_words() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (pc, expected) in [
        (0x45A44, 0xAF82_0DF0),
        (0x45A4C, 0xAF82_0DF4),
        (0x45A54, 0xA382_0DF8),
        (0x45A58, 0xA382_0DF9),
        (0x45A5C, 0xA382_0DFA),
        (0x45A64, 0xA380_1754),
        (0x45A68, 0xA380_1755),
        (0x45A6C, 0xA380_1756),
        (0x45A70, 0xA382_1757),
        (0x45A74, 0xA780_1758),
        (0x45A78, 0xA780_175A),
        (0x45A90, 0x0004_2080),
        (0x45A9C, 0x0082_2021),
        (0x45AA0, 0x8C90_0000),
        (0x45AA8, 0x9603_0000),
        (0x45AB8, 0x2604_0002),
        (0x45ABC, 0x0C01_611E),
        (0x45AC0, 0x27A5_0010),
        (0x45AC4, 0x8FA2_0010),
        (0x45ACC, 0x0002_1040),
        (0x45AD0, 0x0202_8021),
        (0x45AD4, 0x9603_0000),
        (0x45ADC, 0x1462_0003),
        (0x45AE4, 0x2610_0008),
        (0x45AE8, 0x0200_1021),
        (0x45BCC, 0x0C01_16A1),
        (0x45BE4, 0x1060_0015),
        (0x45BEC, 0x0C00_65CB),
        (0x45C34, 0x0C00_695D),
        (0x45C3C, 0x0C01_1690),
    ] {
        assert_eq!(source_word(pc), expected, "source word at {pc:#010x}");
    }
}

#[test]
fn unknown_default_reset_order_and_unwritten_rgb_neighbor_are_exact() {
    let mut parameters = TextParameters::default();
    for address in [
        PARAMETERS_BASE,
        PARAMETERS_BASE + 4,
        PARAMETERS_BASE + 8,
        TEMPLATE_BASE,
        TEMPLATE_BASE + 4,
    ] {
        assert!(parameters.read_word(address).is_err(), "{address:#010x}");
    }
    parameters
        .store(0x100, PARAMETERS_BASE + 11, 1, 0xAA)
        .unwrap();
    let mut stores = Vec::new();
    parameters
        .reset_observed(|store| stores.push(store))
        .unwrap();
    let expected = [
        (0x45A44, PARAMETERS_BASE, 4, 0x100),
        (0x45A4C, PARAMETERS_BASE + 4, 4, 0x78),
        (0x45A54, PARAMETERS_BASE + 8, 1, 0x80),
        (0x45A58, PARAMETERS_BASE + 9, 1, 0x80),
        (0x45A5C, PARAMETERS_BASE + 10, 1, 0x80),
        (0x45A64, TEMPLATE_BASE, 1, 0),
        (0x45A68, TEMPLATE_BASE + 1, 1, 0),
        (0x45A6C, TEMPLATE_BASE + 2, 1, 0),
        (0x45A70, TEMPLATE_BASE + 3, 1, 1),
        (0x45A74, TEMPLATE_BASE + 4, 2, 0),
        (0x45A78, TEMPLATE_BASE + 6, 2, 0),
    ];
    assert_eq!(
        stores,
        expected
            .into_iter()
            .map(|(pc, address, width, value)| Store {
                pc,
                address,
                width,
                value,
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(parameters.read_word(PARAMETERS_BASE).unwrap(), 0x100);
    assert_eq!(parameters.read_word(PARAMETERS_BASE + 4).unwrap(), 0x78);
    assert_eq!(
        parameters.read_word(PARAMETERS_BASE + 8).unwrap(),
        0xAA80_8080
    );
    assert_eq!(parameters.read_word(TEMPLATE_BASE).unwrap(), 0x0100_0000);
    assert_eq!(parameters.read_word(TEMPLATE_BASE + 4).unwrap(), 0);
    assert_eq!(parameters.read_half(TEMPLATE_BASE + 4).unwrap(), 0);
    assert_eq!(parameters.read_half(TEMPLATE_BASE + 6).unwrap(), 0);

    let mut fresh = TextParameters::default();
    fresh.reset_observed(|_| {}).unwrap();
    assert_eq!(fresh.read_byte(PARAMETERS_BASE + 8).unwrap(), 0x80);
    assert!(fresh.read_byte(PARAMETERS_BASE + 11).is_err());
    assert!(fresh.read_word(PARAMETERS_BASE + 8).is_err());
}

#[test]
fn partial_stores_define_only_actual_lanes_and_checked_ranges_do_not_mutate() {
    let mut parameters = TextParameters::unknown();
    assert_eq!(
        parameters
            .store(0x200, PARAMETERS_BASE + 8, 1, 0x1122_3311)
            .unwrap(),
        Store {
            pc: 0x200,
            address: PARAMETERS_BASE + 8,
            width: 1,
            value: 0x11,
        }
    );
    assert_eq!(parameters.read_byte(PARAMETERS_BASE + 8).unwrap(), 0x11);
    assert!(parameters.read_half(PARAMETERS_BASE + 8).is_err());
    parameters
        .store(0x204, PARAMETERS_BASE + 9, 1, 0x22)
        .unwrap();
    assert_eq!(parameters.read_half(PARAMETERS_BASE + 8).unwrap(), 0x2211);
    assert!(parameters.read_word(PARAMETERS_BASE + 8).is_err());
    parameters
        .store(0x208, PARAMETERS_BASE + 10, 2, 0xAABB_4433)
        .unwrap();
    assert_eq!(
        parameters.read_word(PARAMETERS_BASE + 8).unwrap(),
        0x4433_2211
    );

    let before = parameters.clone();
    for (address, width) in [
        (PARAMETERS_BASE + 12, 1),
        (PARAMETERS_BASE + 9, 2),
        (PARAMETERS_BASE + 10, 4),
        (TEMPLATE_BASE + 6, 4),
        (TEMPLATE_BASE + 8, 1),
        (u32::MAX, 4),
        (PARAMETERS_BASE, 3),
    ] {
        assert!(
            parameters
                .store(0x300, address, width, 0xFFFF_FFFF)
                .is_err()
        );
        assert_eq!(parameters, before, "{address:#010x}/{width}");
    }
    assert!(parameters.read_half(PARAMETERS_BASE + 9).is_err());
    assert!(parameters.read_word(TEMPLATE_BASE + 2).is_err());
    assert_eq!(parameters, before);
}

#[test]
fn plain_records_return_original_or_skip_eight_without_parser_stores() {
    let text = table(0x24, Vec::new());
    let mut owner = InitialResourceCall::new();
    let mut attempts = 0;
    let report = owner
        .select_text_observed(Some(&text), 0, &classes(&[]), |_| {
            attempts += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        report,
        TextSelectionReport {
            entry_address: 0x1000,
            record_pointer: 0x2000,
            selected_pointer: 0x2008,
            tag_offset: 0,
            selected_offset: 8,
            tag: 0x24,
            count: None,
        }
    );
    assert_eq!(attempts, 0);
    assert!(owner.stores().is_empty());
    assert!(owner.terminal().is_none());

    let plain = table(0xFFFF, Vec::new());
    let mut owner = InitialResourceCall::new();
    let report = owner
        .select_text_observed(Some(&plain), 0, &classes(&[]), |_| Ok(()))
        .unwrap();
    assert_eq!(report.selected_pointer, 0x2000);
    assert_eq!(report.selected_offset, 0);
    assert_eq!(report.tag, 0xFFFF);
    assert_eq!(report.count, None);
}

#[test]
fn selected_text_reads_actual_record_bytes_and_rejects_foreign_or_misaligned_spans() {
    for (tag, body, expected) in [
        (0x36, vec![0x41, 0], vec![0x36, 0x41, 0]),
        (0x24, vec![0x31, 0x32, 0x33, 0x36, 0], vec![0x36, 0]),
        (0x24, vec![0x31, 0x32, 0x33], vec![]),
    ] {
        let table = table(tag, body);
        let report = InitialResourceCall::new()
            .select_text_observed(Some(&table), 0, &classes(&[]), |_| Ok(()))
            .unwrap();
        assert_eq!(table.selected_units(&report).unwrap(), expected);
        for field in 0..4 {
            let mut damaged = report.clone();
            match field {
                0 => damaged.entry_address = damaged.entry_address.wrapping_add(1),
                1 => damaged.record_pointer = damaged.record_pointer.wrapping_add(4),
                2 => damaged.selected_pointer = damaged.selected_pointer.wrapping_add(2),
                _ => {
                    damaged.selected_offset = 0x1000;
                    damaged.selected_pointer = damaged.record_pointer.wrapping_add(0x1000);
                }
            }
            assert!(matches!(
                table.selected_units(&damaged),
                Err(ResourceCallError::InvalidTextSelection { .. })
            ));
        }
    }
    let text = table(0x24, vec![]);
    let selected = InitialResourceCall::new()
        .select_text_observed(Some(&text), 0, &classes(&[]), |_| Ok(()))
        .unwrap();
    assert!(matches!(
        text.selected_units(&selected),
        Err(ResourceCallError::InvalidTextSelection { .. })
    ));
}

#[test]
fn number_to_text_uses_original_record_plus_count_times_two() {
    let selected = table(0x23, vec![0x31, 0x41, 0, 0x24]);
    let mut owner = InitialResourceCall::new();
    let mut observed = Vec::new();
    let report = owner
        .select_text_observed(Some(&selected), 0, &classes(b"1A"), |store| {
            observed.push(store);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        report,
        TextSelectionReport {
            entry_address: 0x1000,
            record_pointer: 0x2000,
            selected_pointer: 0x2010,
            tag_offset: 8,
            selected_offset: 16,
            tag: 0x24,
            count: Some(4),
        }
    );
    let expected = [
        count_store(0x58480, 1),
        count_store(0x58498, 2),
        count_store(0x58498, 3),
        count_store(0x58498, 4),
    ];
    assert_eq!(observed, expected);
    assert_eq!(owner.stores(), expected);

    let empty = table_at(0xFFFF_FFFC, 0x23, vec![0, 0x24]);
    let mut owner = InitialResourceCall::new();
    let report = owner
        .select_text_observed(Some(&empty), 0, &classes(&[]), |_| Ok(()))
        .unwrap();
    assert_eq!(report.count, Some(2));
    assert_eq!(report.tag_offset, 4);
    assert_eq!(report.tag, 0x24);
    assert_eq!(report.selected_offset, 12);
    assert_eq!(report.selected_pointer, 8);
}

#[test]
fn number_to_plain_record_reads_actual_tag_and_does_not_force_skip() {
    let selected = table(0x23, vec![0x32, 0, 0xFFFF]);
    let mut owner = InitialResourceCall::new();
    let report = owner
        .select_text_observed(Some(&selected), 0, &classes(b"2"), |_| Ok(()))
        .unwrap();
    assert_eq!(report.count, Some(3));
    assert_eq!(report.tag_offset, 6);
    assert_eq!(report.selected_offset, 6);
    assert_eq!(report.tag, 0xFFFF);
    assert_eq!(report.selected_pointer, 0x2006);
}

#[test]
fn wrapping_table_index_aliases_the_same_selected_record() {
    let selected = table(0x25, Vec::new());
    let mut owner = InitialResourceCall::new();
    let report = owner
        .select_text_observed(Some(&selected), 0x4000_0000, &classes(&[]), |_| Ok(()))
        .unwrap();
    assert_eq!(report.entry_address, 0x1000);
    assert_eq!(report.record_pointer, 0x2000);
    assert_eq!(report.selected_pointer, 0x2000);
}

fn assert_terminal_retry(
    owner: &mut InitialResourceCall,
    table: &ResourceTable,
    classes: &CharacterClasses,
    expected: &ResourceCallError,
) {
    let before = owner.stores().to_vec();
    let mut attempts = 0;
    let retry = owner.select_text_observed(Some(table), 0, classes, |_| {
        attempts += 1;
        Ok(())
    });
    assert_eq!(retry, Err(expected.clone()));
    assert_eq!(attempts, 0);
    assert_eq!(owner.stores(), before);
    assert_eq!(owner.terminal(), Some(expected));
}

#[test]
fn parser_exhaustion_retains_partial_counts_and_blocks_retry() {
    let selected = table(0x23, vec![0x31]);
    let classes = classes(b"1");
    let mut owner = InitialResourceCall::new();
    let error = owner
        .select_text_observed(Some(&selected), 0, &classes, |_| Ok(()))
        .unwrap_err();
    assert_eq!(
        error,
        ResourceCallError::RecordExhausted {
            inline: 0,
            halfwords_read: 1,
        }
    );
    assert_eq!(
        owner.stores(),
        [count_store(0x58480, 1), count_store(0x58498, 2)]
    );
    assert_terminal_retry(&mut owner, &selected, &classes, &error);
}

#[test]
fn missing_selected_tag_is_a_real_read_failure_after_parser_success() {
    let selected = table(0x23, vec![0x31, 0]);
    let classes = classes(b"1");
    let mut owner = InitialResourceCall::new();
    let error = owner
        .select_text_observed(Some(&selected), 0, &classes, |_| Ok(()))
        .unwrap_err();
    assert_eq!(
        error,
        ResourceCallError::MissingSelectedTag {
            inline: 0,
            selected_pointer: 0x2006,
        }
    );
    assert_eq!(
        owner.stores(),
        [
            count_store(0x58480, 1),
            count_store(0x58498, 2),
            count_store(0x58498, 3),
        ]
    );
    assert_terminal_retry(&mut owner, &selected, &classes, &error);
}

#[test]
fn scan_limit_is_terminal_and_does_not_invent_a_following_tag() {
    let selected = table(0x23, vec![0x31; MAX_SCAN_HALFWORDS]);
    let classes = classes(b"1");
    let mut owner = InitialResourceCall::new();
    let error = owner
        .select_text_observed(Some(&selected), 0, &classes, |_| Ok(()))
        .unwrap_err();
    assert_eq!(
        error,
        ResourceCallError::ScanLimit {
            inline: 0,
            limit: MAX_SCAN_HALFWORDS,
        }
    );
    assert_eq!(owner.stores().len(), MAX_SCAN_HALFWORDS + 1);
    assert_terminal_retry(&mut owner, &selected, &classes, &error);
}

#[test]
fn every_rejected_parser_store_preserves_only_completed_prefix_and_blocks_retry() {
    let selected = table(0x23, vec![0x31, 0, 0x24]);
    let classes = classes(b"1");
    let baseline = [
        count_store(0x58480, 1),
        count_store(0x58498, 2),
        count_store(0x58498, 3),
    ];
    for fail_at in 0..baseline.len() {
        let rejected = baseline[fail_at];
        let expected = ResourceCallError::OwnerWrite {
            pc: rejected.pc,
            target: rejected.target,
            reason: "injected text parser rejection".into(),
        };
        let mut owner = InitialResourceCall::new();
        let mut attempts = Vec::new();
        let result = owner.select_text_observed(Some(&selected), 0, &classes, |store| {
            attempts.push(store);
            if attempts.len() == fail_at + 1 {
                Err(expected.clone())
            } else {
                Ok(())
            }
        });
        assert_eq!(result, Err(expected.clone()));
        assert_eq!(attempts, baseline[..=fail_at]);
        assert_eq!(owner.stores(), &baseline[..fail_at]);
        assert_terminal_retry(&mut owner, &selected, &classes, &expected);
    }
}

#[test]
fn selection_input_failures_share_the_existing_terminal_guard() {
    let classes = classes(&[]);
    let valid = table(0x24, Vec::new());
    let mut owner = InitialResourceCall::new();
    let error = owner
        .select_text_observed(None, 0, &classes, |_| Ok(()))
        .unwrap_err();
    assert_eq!(error, ResourceCallError::MissingResourceTable);
    assert_terminal_retry(&mut owner, &valid, &classes, &error);

    let null = table_at(0, 0x24, Vec::new());
    let mut owner = InitialResourceCall::new();
    let error = owner
        .select_text_observed(Some(&null), 0, &classes, |_| Ok(()))
        .unwrap_err();
    assert_eq!(error, ResourceCallError::NullRecordPointer { inline: 0 });
    assert_terminal_retry(&mut owner, &valid, &classes, &error);

    let mut owner = InitialResourceCall::new();
    let error = owner
        .select_text_observed(Some(&valid), 1, &classes, |_| Ok(()))
        .unwrap_err();
    assert_eq!(
        error,
        ResourceCallError::ResourceIndexOutOfRange {
            inline: 1,
            entry_address: 0x1004,
        }
    );
    assert_terminal_retry(&mut owner, &valid, &classes, &error);
}

#[test]
fn reset_y_uses_the_actual_addiu_immediate_not_its_decimal_spelling() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let instruction = source_word(0x45A48);
    assert_eq!(instruction, 0x2402_0078);
    let actual_immediate = (instruction as u16 as i16) as u32;
    let mut parameters = TextParameters::unknown();
    parameters.reset_observed(|_| {}).unwrap();
    assert_eq!(
        parameters.read_word(PARAMETERS_BASE + 4).unwrap(),
        actual_immediate
    );
}
