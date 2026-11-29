use super::*;

fn word(fixture: &Fixture, pc: u32) -> u32 {
    u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap())
}

fn check(fixture: &Fixture, table: u32, target: u32, instructions: &[(u32, u32)]) {
    assert_eq!(word(fixture, table), target, "dispatch at {table:#x}");
    for (pc, expected) in instructions {
        assert_eq!(word(fixture, *pc), *expected, "raw instruction at {pc:#x}");
    }
}

#[test]
fn graphics197_198_source_words() {
    let fixture = fixture();
    check(
        &fixture,
        0x0007_05C4,
        0x0005_5098,
        &[
            (0x0005_50B0, 0x9464_FFFC),
            (0x0005_49A4, 0xA784_115A),
            (0x0005_49A8, 0xA780_115C),
        ],
    );
    check(
        &fixture,
        0x0007_05C8,
        0x0005_50CC,
        &[
            (0x0005_50E4, 0x9464_FFFC),
            (0x0005_49B4, 0x9783_115A),
            (0x0005_49CC, 0xA782_115C),
            (0x0005_49D0, 0xA784_115A),
            (0x0005_49DC, 0xA782_115C),
        ],
    );
}

#[test]
fn graphics193_source_words() {
    let fixture = fixture();
    check(
        &fixture,
        0x0007_05B4,
        0x0005_4F20,
        &[
            (0x0005_4F34, 0xAC82_0004),
            (0x0005_4F40, 0xAC82_0004),
            (0x0005_4F50, 0x8064_FFF4),
            (0x0005_47F8, 0xA384_114C),
            (0x0005_47FC, 0xA385_114D),
            (0x0005_4800, 0xA386_114E),
            (0x0005_4824, 0xAF82_116C),
            (0x0005_483C, 0xAF82_116C),
        ],
    );
}

#[test]
fn graphics1a1_1a2_source_words() {
    let fixture = fixture();
    check(
        &fixture,
        0x0007_05EC,
        0x0005_52D4,
        &[
            (0x0005_52EC, 0x8C64_FFFC),
            (0x0005_4AAC, 0xA382_1159),
            (0x0005_4AB0, 0xA384_1158),
            (0x0005_4ABC, 0xA382_1159),
        ],
    );
    check(
        &fixture,
        0x0007_05F0,
        0x0005_5334,
        &[(0x0005_534C, 0x8C64_FFFC), (0x0005_4AD4, 0xAF82_116C)],
    );
}

#[test]
fn graphics1c3_source_words() {
    let fixture = fixture();
    check(
        &fixture,
        0x0007_0674,
        0x0004_688C,
        &[
            (0x0004_6898, 0xAC82_0004),
            (0x0004_68A4, 0xAC82_0004),
            (0x0004_68C0, 0xAC62_0000),
        ],
    );
}

#[test]
fn graphics1bd_1be_source_words() {
    let fixture = fixture();
    check(
        &fixture,
        0x0007_065C,
        0x0005_4CE8,
        &[
            (0x0005_4CF8, 0x9462_FFFC),
            (0x0005_4D14, 0x9462_FFFC),
            (0x0005_4D30, 0x9463_FFFC),
            (0x0005_4D00, 0xA782_1138),
            (0x0005_4D1C, 0xA782_1136),
            (0x0005_4D3C, 0xA780_113A),
            (0x0005_4D40, 0xA780_113C),
            (0x0005_4D44, 0xA780_113E),
            (0x0005_4D4C, 0xA783_1134),
            (0x0005_4D50, 0xAF82_116C),
        ],
    );
    check(
        &fixture,
        0x0007_0660,
        0x0005_4D5C,
        &[
            (0x0005_4D6C, 0x9466_FFFC),
            (0x0005_4D78, 0x9465_FFF8),
            (0x0005_4D84, 0x8784_1134),
            (0x0005_4D88, 0x8462_FFF4),
            (0x0005_4D8C, 0x9463_FFF4),
            (0x0005_4DA0, 0xA782_113A),
            (0x0005_4DA4, 0xA783_1134),
            (0x0005_4DB4, 0xA782_113A),
            (0x0005_4DD4, 0xA782_113C),
            (0x0005_4DD8, 0xA785_1136),
            (0x0005_4DE8, 0xA782_113C),
            (0x0005_4E08, 0xA782_113E),
            (0x0005_4E0C, 0xA786_1138),
            (0x0005_4E1C, 0xA782_113E),
            (0x0005_4E4C, 0xAF82_116C),
            (0x0005_4E64, 0xAF82_116C),
        ],
    );
}
