//! Parser and lookup behaviour on hand-built inputs.

use std::ffi::{CStr, CString};

use hp2_potter_archive::{ArchiveIndex, HEADER_LEN, NAME_LEN, ParseError, RECORD_STRIDE, Record};

/// One record: raw name, raw `field_0C` bytes, data offset written little-endian.
fn record(name: &[u8; NAME_LEN], field_0c: [u8; 4], data_offset: u32) -> [u8; RECORD_STRIDE] {
    let mut raw = [0; RECORD_STRIDE];
    raw[..12].copy_from_slice(name);
    raw[12..16].copy_from_slice(&field_0c);
    raw[16..].copy_from_slice(&data_offset.to_le_bytes());
    raw
}

/// A 12-byte raw name: `key` followed by NUL bytes.
fn name(key: &[u8]) -> [u8; NAME_LEN] {
    let mut raw = [0; NAME_LEN];
    raw[..key.len()].copy_from_slice(key);
    raw
}

/// Header with an arbitrary count, then the given records.
fn index_bytes_with_count(record_count: u32, records: &[[u8; RECORD_STRIDE]]) -> Vec<u8> {
    let mut bytes = record_count.to_le_bytes().to_vec();
    for raw in records {
        bytes.extend_from_slice(raw);
    }
    bytes
}

/// A well-formed index holding the given records.
fn index_bytes(records: &[[u8; RECORD_STRIDE]]) -> Vec<u8> {
    index_bytes_with_count(u32::try_from(records.len()).unwrap(), records)
}

fn cstr(bytes: &[u8]) -> CString {
    CString::new(bytes).unwrap()
}

fn lookup_index(index: &ArchiveIndex<'_>, query: &CStr) -> Option<usize> {
    index.lookup(query).map(|record| record.index())
}

#[test]
fn input_shorter_than_header_is_an_error() {
    for len in 0..HEADER_LEN {
        let bytes = vec![0; len];
        assert_eq!(
            ArchiveIndex::parse(&bytes),
            Err(ParseError::MissingHeader { input_len: len })
        );
    }
}

#[test]
fn count_announcing_more_records_than_present_is_an_error() {
    let one = record(&name(b"A"), [0; 4], 0);
    let cases: [(Vec<u8>, ParseError); 4] = [
        (
            index_bytes_with_count(1, &[]),
            ParseError::TruncatedTable {
                record_count: 1,
                expected_len: 24,
                input_len: 4,
            },
        ),
        (
            index_bytes_with_count(2, &[one]),
            ParseError::TruncatedTable {
                record_count: 2,
                expected_len: 44,
                input_len: 24,
            },
        ),
        (
            index_bytes(&[one])[..23].to_vec(),
            ParseError::TruncatedTable {
                record_count: 1,
                expected_len: 24,
                input_len: 23,
            },
        ),
        (
            index_bytes_with_count(357, &[one; 356]),
            ParseError::TruncatedTable {
                record_count: 357,
                expected_len: 7144,
                input_len: 7124,
            },
        ),
    ];
    for (bytes, expected) in cases {
        assert_eq!(ArchiveIndex::parse(&bytes), Err(expected));
    }
}

#[test]
fn count_announcing_fewer_records_than_present_is_an_error() {
    let one = record(&name(b"A"), [0; 4], 0);
    let mut one_extra_byte = index_bytes(&[one]);
    one_extra_byte.push(0);
    let cases: [(Vec<u8>, ParseError); 4] = [
        (
            vec![0, 0, 0, 0, 0],
            ParseError::TrailingBytes {
                record_count: 0,
                expected_len: 4,
                input_len: 5,
            },
        ),
        (
            index_bytes_with_count(0, &[one]),
            ParseError::TrailingBytes {
                record_count: 0,
                expected_len: 4,
                input_len: 24,
            },
        ),
        (
            index_bytes_with_count(1, &[one, one]),
            ParseError::TrailingBytes {
                record_count: 1,
                expected_len: 24,
                input_len: 44,
            },
        ),
        (
            one_extra_byte,
            ParseError::TrailingBytes {
                record_count: 1,
                expected_len: 24,
                input_len: 25,
            },
        ),
    ];
    for (bytes, expected) in cases {
        assert_eq!(ArchiveIndex::parse(&bytes), Err(expected));
    }
}

/// `4 + 20 * count` overflows `usize` only where `usize` is narrower than 64 bits. On this 64-bit
/// host every `u32` count gives a representable expected length, so huge counts end as
/// `TruncatedTable`; on a 32-bit target (wasm32) the same inputs end as `RecordCountOverflow`.
#[test]
fn huge_record_counts_are_errors_without_panic() {
    for record_count in [214_748_364, 214_748_365, 0x8000_0000, u32::MAX] {
        let bytes = index_bytes_with_count(record_count, &[]);
        let result = ArchiveIndex::parse(&bytes);
        let expected_len = u64::from(record_count) * 20 + 4;
        match usize::try_from(expected_len) {
            Ok(expected_len) => assert_eq!(
                result,
                Err(ParseError::TruncatedTable {
                    record_count,
                    expected_len,
                    input_len: 4,
                })
            ),
            Err(_) => assert_eq!(
                result,
                Err(ParseError::RecordCountOverflow { record_count })
            ),
        }
    }
}

#[cfg(target_pointer_width = "64")]
#[test]
fn huge_record_count_on_64_bit_reports_the_exact_expected_len() {
    assert_eq!(
        ArchiveIndex::parse(&u32::MAX.to_le_bytes()),
        Err(ParseError::TruncatedTable {
            record_count: u32::MAX,
            expected_len: 85_899_345_904,
            input_len: 4,
        })
    );
}

#[test]
fn errors_display_their_fields() {
    let message = ParseError::TrailingBytes {
        record_count: 1,
        expected_len: 24,
        input_len: 25,
    }
    .to_string();
    assert!(message.contains("1 records"), "{message}");
    assert!(message.contains("24 bytes"), "{message}");
    assert!(message.contains("25 bytes"), "{message}");
    let error: Box<dyn std::error::Error> = Box::new(ParseError::MissingHeader { input_len: 3 });
    assert!(error.to_string().contains("3 bytes"));
}

#[test]
fn empty_index_is_valid() {
    let index = ArchiveIndex::parse(&[0, 0, 0, 0]).unwrap();
    assert_eq!(index.record_count(), 0);
    assert_eq!(index.records().len(), 0);
    assert_eq!(index.records().next(), None);
    assert_eq!(index.get(0), None);
    assert_eq!(index.lookup(c"LEGAL.IMG"), None);
    assert_eq!(index.lookup(c""), None);
}

#[test]
fn single_record_fields() {
    let bytes = index_bytes(&[record(
        b"HOGWARTS.IMG",
        [0x00, 0x00, 0x04, 0x00],
        0x0053_B800,
    )]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(index.record_count(), 1);
    let record = index.get(0).unwrap();
    assert_eq!(record.index(), 0);
    assert_eq!(record.raw_bytes()[..], bytes[4..]);
    assert_eq!(record.raw_name(), b"HOGWARTS.IMG");
    assert_eq!(record.name_key(), b"HOGWARTS.IMG");
    assert_eq!(record.raw_field_0c(), [0x00, 0x00, 0x04, 0x00]);
    assert_eq!(record.data_offset(), 0x0053_B800);
    assert_eq!(index.get(1), None);
    assert_eq!(index.get(usize::MAX), None);
}

#[test]
fn several_records_keep_input_order() {
    let raws = [
        record(&name(b"ZED.BIN"), [1, 0, 0, 0], 0),
        record(&name(b"ALPHA.WAD"), [2, 0, 0, 0], 0x800),
        record(&name(b"MIDDLE.IMG"), [3, 0, 0, 0], 0x1000),
    ];
    let bytes = index_bytes(&raws);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(index.record_count(), 3);

    let mut records = index.records();
    assert_eq!(records.len(), 3);
    for (position, raw) in raws.iter().enumerate() {
        let record = records.next().unwrap();
        assert_eq!(record.index(), position);
        assert_eq!(record.raw_bytes(), raw);
        assert_eq!(index.get(position), Some(record));
        assert_eq!(records.len(), 2 - position);
    }
    assert_eq!(records.next(), None);
    assert_eq!(records.next(), None);

    let backwards: Vec<usize> = index.records().rev().map(|record| record.index()).collect();
    assert_eq!(backwards, [2, 1, 0]);
    let keys: Vec<&[u8]> = index.records().map(|record| record.name_key()).collect();
    assert_eq!(keys, [&b"ZED.BIN"[..], b"ALPHA.WAD", b"MIDDLE.IMG"]);
}

#[test]
fn data_offset_is_little_endian_and_field_0c_bytes_are_kept_as_stored() {
    let mut bytes = index_bytes(&[record(&name(b"A.WAD"), [0x01, 0x02, 0x03, 0x84], 0)]);
    bytes[20..24].copy_from_slice(&[0x00, 0x48, 0xDA, 0x05]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    let record = index.get(0).unwrap();
    assert_eq!(record.data_offset(), 0x05DA_4800);
    assert_eq!(record.raw_field_0c(), [0x01, 0x02, 0x03, 0x84]);
    assert_eq!(record.field_0c_u32_le(), 0x8403_0201);
    assert_eq!(record.raw_bytes()[12..16], [0x01, 0x02, 0x03, 0x84]);
}

#[test]
fn name_key_stops_at_first_nul_and_raw_name_keeps_the_bytes_after_it() {
    let raw_name = *b"AB\0CDEFGHIJK";
    let bytes = index_bytes(&[record(&raw_name, [0; 4], 0)]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    let record = index.get(0).unwrap();
    assert_eq!(record.name_key(), b"AB");
    assert_eq!(record.raw_name(), &raw_name);
    assert_eq!(lookup_index(&index, c"AB"), Some(0));
    assert_eq!(lookup_index(&index, c"ABC"), None);
    assert_eq!(lookup_index(&index, c"A"), None);
}

#[test]
fn name_key_at_position_zero_is_empty() {
    let raw_name = *b"\0BCDEFGHIJKL";
    let bytes = index_bytes(&[record(&name(b"X"), [0; 4], 0), record(&raw_name, [0; 4], 0)]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(index.get(1).unwrap().name_key(), b"");
    // strncmp("", name) is 0 exactly when the name starts with NUL.
    assert_eq!(lookup_index(&index, c""), Some(1));
    assert_eq!(lookup_index(&index, c"cdrom:\\"), Some(1));
}

#[test]
fn twelve_byte_name_without_nul_is_the_whole_key() {
    let bytes = index_bytes(&[record(b"T1L1M002.WAD", [0; 4], 0)]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    let record = index.get(0).unwrap();
    assert_eq!(record.name_key(), b"T1L1M002.WAD");
    assert_eq!(record.name_key().len(), NAME_LEN);
}

#[test]
fn non_ascii_name_bytes_are_kept_without_decoding() {
    // Not valid UTF-8; 0xE9/0xC9 are Latin-1 lower/upper case E-acute.
    let raw_name = [
        0xC3, 0x28, 0xFF, 0x80, 0xE9, b'.', b'B', b'I', b'N', 0, 0x9C, 0x01,
    ];
    let bytes = index_bytes(&[record(&raw_name, [0; 4], 0)]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    let record = index.get(0).unwrap();
    assert_eq!(record.raw_name(), &raw_name);
    assert_eq!(record.name_key(), &raw_name[..9]);
    assert!(std::str::from_utf8(record.name_key()).is_err());
    assert_eq!(lookup_index(&index, &cstr(&raw_name[..9])), Some(0));
    let mut other_case = raw_name;
    other_case[4] = 0xC9;
    assert_eq!(lookup_index(&index, &cstr(&other_case[..9])), None);
}

#[test]
fn lookup_uses_the_part_after_the_last_backslash() {
    let bytes = index_bytes(&[
        record(&name(b"US.GAM"), [0; 4], 0),
        record(&name(b"LEGAL.IMG"), [0; 4], 0x800),
    ]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(lookup_index(&index, c"LEGAL.IMG"), Some(1));
    assert_eq!(lookup_index(&index, c"\\LEGAL.IMG"), Some(1));
    assert_eq!(lookup_index(&index, c"cdrom:\\LEGAL.IMG"), Some(1));
    assert_eq!(lookup_index(&index, c"US.GAM\\LEGAL.IMG"), Some(1));
    assert_eq!(lookup_index(&index, c"a\\b\\\\LEGAL.IMG"), Some(1));
    assert_eq!(lookup_index(&index, c"LEGAL.IMG\\US.GAM"), Some(0));
    // Only 0x5C separates: '/' and ':' stay in the query.
    assert_eq!(lookup_index(&index, c"cdrom:/LEGAL.IMG"), None);
    assert_eq!(lookup_index(&index, c"cdrom:LEGAL.IMG"), None);
    // Nothing after the last backslash: the empty query matches no non-empty name.
    assert_eq!(lookup_index(&index, c"LEGAL.IMG\\"), None);
    // ISO version suffixes are not removed.
    assert_eq!(lookup_index(&index, c"LEGAL.IMG;1"), None);
}

#[test]
fn lookup_is_case_sensitive() {
    let bytes = index_bytes(&[record(&name(b"LEGAL.IMG"), [0; 4], 0)]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(lookup_index(&index, c"LEGAL.IMG"), Some(0));
    assert_eq!(lookup_index(&index, c"legal.img"), None);
    assert_eq!(lookup_index(&index, c"Legal.IMG"), None);
    assert_eq!(lookup_index(&index, c"LEGAL.IMg"), None);
}

#[test]
fn lookup_follows_strncmp_12_for_shorter_equal_and_longer_queries() {
    let bytes = index_bytes(&[
        record(&name(b"LEGAL.IMG"), [0; 4], 0),
        record(b"HOGWARTS.IMG", [0; 4], 0x800),
    ]);
    let index = ArchiveIndex::parse(&bytes).unwrap();

    // Name with a NUL inside the 12 bytes: only the exact key matches.
    assert_eq!(lookup_index(&index, c"LEGAL.IM"), None);
    assert_eq!(lookup_index(&index, c"LEGAL.IMG"), Some(0));
    assert_eq!(lookup_index(&index, c"LEGAL.IMGX"), None);
    assert_eq!(lookup_index(&index, c"LEGAL.IMG;1"), None);

    // Name filling all 12 bytes: queries that start with those 12 bytes match.
    assert_eq!(lookup_index(&index, c"HOGWARTS.IM"), None);
    assert_eq!(lookup_index(&index, c"HOGWARTS.IMx"), None);
    assert_eq!(lookup_index(&index, c"HOGWARTS.IMG"), Some(1));
    assert_eq!(lookup_index(&index, c"HOGWARTS.IMG;1"), Some(1));
    assert_eq!(lookup_index(&index, c"HOGWARTS.IMGANYTHING"), Some(1));
    assert_eq!(lookup_index(&index, c"X\\HOGWARTS.IMG;1"), Some(1));
}

#[test]
fn duplicate_key_returns_the_first_record() {
    let bytes = index_bytes(&[
        record(&name(b"A.WAD"), [0; 4], 0),
        record(&name(b"B.WAD"), [0; 4], 0x800),
        record(&name(b"A.WAD"), [9; 4], 0x1000),
        record(&name(b"B.WAD"), [9; 4], 0x1800),
    ]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(lookup_index(&index, c"A.WAD"), Some(0));
    assert_eq!(lookup_index(&index, c"B.WAD"), Some(1));
    // Same key, different padding after the NUL: still the first record.
    let bytes = index_bytes(&[
        record(b"K.IMG\0\0\0\0\0\0\x01", [0; 4], 0),
        record(&name(b"K.IMG"), [0; 4], 0x800),
    ]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(lookup_index(&index, c"K.IMG"), Some(0));
    // Two equal 12-byte names: a longer query that starts with them resolves to the first.
    let bytes = index_bytes(&[
        record(b"ABCDEFGHIJKL", [0; 4], 0),
        record(b"ABCDEFGHIJKL", [0; 4], 0x800),
    ]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(lookup_index(&index, c"ABCDEFGHIJKLM"), Some(0));
}

#[test]
fn missing_key_returns_none() {
    let bytes = index_bytes(&[
        record(&name(b"A.WAD"), [0; 4], 0),
        record(&name(b"B.WAD"), [0; 4], 0x800),
    ]);
    let index = ArchiveIndex::parse(&bytes).unwrap();
    assert_eq!(lookup_index(&index, c"C.WAD"), None);
    assert_eq!(lookup_index(&index, c""), None);
    assert_eq!(lookup_index(&index, c"\\"), None);
    assert_eq!(lookup_index(&index, c"A.WA"), None);
}

/// Deterministic xorshift64* generator, so the "arbitrary" inputs are the same in every run.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next_u64() % u64::try_from(bound).unwrap()).unwrap()
    }

    fn byte(&mut self) -> u8 {
        self.next_u64().to_le_bytes()[7]
    }

    /// Bytes from a small alphabet so that names collide, contain NULs and backslashes.
    fn name_byte(&mut self) -> u8 {
        const ALPHABET: &[u8] = b"\0\0AAB.\\a\xFF\x80";
        ALPHABET[self.below(ALPHABET.len())]
    }
}

/// Independent statement of the lookup rule: the key part of the query equals a name key that is
/// shorter than 12 bytes, or starts with a 12-byte name.
fn reference_matches(query: &[u8], raw_name: &[u8; NAME_LEN]) -> bool {
    let key = match query.iter().rposition(|&byte| byte == b'\\') {
        Some(separator) => &query[separator + 1..],
        None => query,
    };
    match raw_name.iter().position(|&byte| byte == 0) {
        Some(nul) => key == &raw_name[..nul],
        None => key.len() >= NAME_LEN && key[..NAME_LEN] == raw_name[..],
    }
}

fn check_record_accessors(record: Record<'_>, bytes: &[u8]) {
    let start = HEADER_LEN + RECORD_STRIDE * record.index();
    let raw = &bytes[start..start + RECORD_STRIDE];
    assert_eq!(record.raw_bytes()[..], *raw);
    assert_eq!(record.raw_name()[..], raw[..12]);
    assert_eq!(record.raw_field_0c()[..], raw[12..16]);
    assert_eq!(
        record.field_0c_u32_le(),
        u32::from_le_bytes(raw[12..16].try_into().unwrap())
    );
    assert_eq!(
        record.data_offset(),
        u32::from_le_bytes(raw[16..20].try_into().unwrap())
    );
    let key = record.name_key();
    assert!(key.len() <= NAME_LEN);
    assert!(!key.contains(&0));
    assert_eq!(key, &raw[..key.len()]);
    if key.len() < NAME_LEN {
        assert_eq!(raw[key.len()], 0);
    }
}

#[test]
fn deterministic_arbitrary_byte_slices_do_not_panic() {
    let mut rng = Rng(0x5EED_0004_D1AC_0001);
    let mut ok = 0;
    let mut err = 0;
    for _ in 0..20_000 {
        let bytes: Vec<u8> = match rng.below(3) {
            // Any bytes, any length below 130.
            0 => (0..rng.below(130)).map(|_| rng.byte()).collect(),
            // A count that agrees with the length, or misses it by a few bytes either way.
            _ => {
                let count = rng.below(7);
                let len = (4 + 20 * count + rng.below(7)).saturating_sub(3);
                let mut bytes: Vec<u8> = (0..len.max(4)).map(|_| rng.byte()).collect();
                bytes[..4].copy_from_slice(&u32::try_from(count).unwrap().to_le_bytes());
                bytes.truncate(len);
                bytes
            }
        };
        let expected_ok = bytes.len() >= 4 && {
            let count = u32::from_le_bytes(bytes[..4].try_into().unwrap());
            u64::try_from(bytes.len()).unwrap() == u64::from(count) * 20 + 4
        };
        match ArchiveIndex::parse(&bytes) {
            Ok(index) => {
                assert!(expected_ok, "{bytes:02X?}");
                ok += 1;
                assert_eq!(
                    usize::try_from(index.record_count()).unwrap(),
                    index.records().len()
                );
                for record in index.records() {
                    check_record_accessors(record, &bytes);
                }
                let _ = index.lookup(c"cdrom:\\LEGAL.IMG");
            }
            Err(error) => {
                assert!(!expected_ok, "{error}");
                err += 1;
                let _ = error.to_string();
            }
        }
    }
    assert!(ok > 1_000 && err > 1_000, "ok={ok} err={err}");
}

#[test]
fn deterministic_arbitrary_indexes_and_queries_follow_the_lookup_rule() {
    let mut rng = Rng(0x0BAD_5EED_0000_0004);
    let mut hits = 0;
    let mut misses = 0;
    for _ in 0..2_000 {
        let count = rng.below(9);
        let raws: Vec<[u8; RECORD_STRIDE]> = (0..count)
            .map(|_| {
                let mut raw = [0; RECORD_STRIDE];
                for byte in &mut raw[..NAME_LEN] {
                    *byte = rng.name_byte();
                }
                for byte in &mut raw[NAME_LEN..] {
                    *byte = rng.byte();
                }
                raw
            })
            .collect();
        let bytes = index_bytes(&raws);
        let index = ArchiveIndex::parse(&bytes).unwrap();
        for record in index.records() {
            check_record_accessors(record, &bytes);
        }

        for _ in 0..16 {
            let mut query: Vec<u8> = if count > 0 && rng.below(2) == 0 {
                // Start from a stored name so that hits are frequent.
                let raw = &raws[rng.below(count)];
                let end = rng.below(NAME_LEN + 1);
                raw[..end]
                    .iter()
                    .copied()
                    .take_while(|&byte| byte != 0)
                    .collect()
            } else {
                (0..rng.below(16)).map(|_| rng.name_byte()).collect()
            };
            query.retain(|&byte| byte != 0);
            if rng.below(3) == 0 {
                let mut prefixed = b"cdrom:\\".to_vec();
                prefixed.extend_from_slice(&query);
                query = prefixed;
            }
            if rng.below(4) == 0 {
                query.extend((0..rng.below(4)).map(|_| b'X'));
            }

            let expected = raws
                .iter()
                .position(|raw| reference_matches(&query, raw[..NAME_LEN].try_into().unwrap()));
            let actual = lookup_index(&index, &cstr(&query));
            assert_eq!(actual, expected, "query {query:02X?} in {raws:02X?}");
            if actual.is_some() {
                hits += 1;
            } else {
                misses += 1;
            }
        }
    }
    assert!(
        hits > 1_000 && misses > 1_000,
        "hits={hits} misses={misses}"
    );
}
