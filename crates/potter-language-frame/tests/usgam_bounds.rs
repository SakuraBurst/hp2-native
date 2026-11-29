//! R010-01 (task 011): the public US.GAM readers reject ranges and counts whose arithmetic would
//! overflow, instead of panicking, and still read normal ranges. A synthetic PlayStation executable with the
//! header fields `UsGam::parse` checks stands in for the executable.

use hp2_potter_language_frame::FrameError;
use hp2_potter_language_frame::usgam::{ENTRY_PC, HEADER_SIZE, LOAD_ADDRESS, PAYLOAD_SIZE, UsGam};

fn synthetic() -> Vec<u8> {
    let mut b = vec![0u8; HEADER_SIZE + PAYLOAD_SIZE as usize];
    b[..8].copy_from_slice(b"PS-X EXE");
    b[0x10..0x14].copy_from_slice(&ENTRY_PC.to_le_bytes());
    b[0x18..0x1C].copy_from_slice(&LOAD_ADDRESS.to_le_bytes());
    b[0x1C..0x20].copy_from_slice(&PAYLOAD_SIZE.to_le_bytes());
    // Recognisable payload bytes: the first and the last 8 bytes.
    for k in 0..8 {
        b[HEADER_SIZE + k] = 0x10 + k as u8;
        b[HEADER_SIZE + PAYLOAD_SIZE as usize - 8 + k] = 0xA0 + k as u8;
    }
    b
}

fn outside() -> FrameError {
    FrameError::UsGam("address range outside the payload")
}

#[test]
fn reviewer_probe_values_are_errors_not_panics() {
    let bytes = synthetic();
    let exe = UsGam::parse(&bytes).expect("synthetic header");
    assert_eq!(
        exe.halfwords(LOAD_ADDRESS, usize::MAX / 2 + 1),
        Err(FrameError::UsGam("halfword count too large"))
    );
    assert_eq!(exe.bytes_at(LOAD_ADDRESS + 1, usize::MAX), Err(outside()));
    assert_eq!(
        exe.words(LOAD_ADDRESS, usize::MAX / 4 + 1),
        Err(FrameError::UsGam("word count too large"))
    );
}

#[test]
fn limits_of_the_payload() {
    let bytes = synthetic();
    let exe = UsGam::parse(&bytes).expect("synthetic header");
    let end = LOAD_ADDRESS + PAYLOAD_SIZE;
    // Below the payload.
    assert_eq!(
        exe.bytes_at(LOAD_ADDRESS - 1, 1),
        Err(FrameError::UsGam("address below the payload"))
    );
    assert_eq!(
        exe.bytes_at(0, 0),
        Err(FrameError::UsGam("address below the payload"))
    );
    // The last bytes, an empty range at the end, one byte past it, far past it.
    assert_eq!(exe.bytes_at(end - 4, 4), Ok(&[0xA4, 0xA5, 0xA6, 0xA7][..]));
    assert_eq!(exe.bytes_at(end, 0), Ok(&[][..]));
    assert_eq!(exe.bytes_at(end - 4, 5), Err(outside()));
    assert_eq!(exe.bytes_at(end, 1), Err(outside()));
    assert_eq!(exe.bytes_at(u32::MAX, 1), Err(outside()));
    assert_eq!(exe.bytes_at(u32::MAX, usize::MAX), Err(outside()));
    // Counts at and just past the end.
    assert_eq!(exe.halfwords(end - 2, 1), Ok(vec![0xA7A6]));
    assert_eq!(exe.halfwords(end - 2, 2), Err(outside()));
    assert_eq!(exe.words(end - 4, 1), Ok(vec![0xA7A6_A5A4]));
    assert_eq!(exe.words(end - 4, 2), Err(outside()));
    assert_eq!(
        exe.halfwords(LOAD_ADDRESS, PAYLOAD_SIZE as usize / 2)
            .map(|v| v.len()),
        Ok(PAYLOAD_SIZE as usize / 2)
    );
    assert_eq!(
        exe.halfwords(LOAD_ADDRESS, PAYLOAD_SIZE as usize / 2 + 1),
        Err(outside())
    );
}

#[test]
fn normal_reads_are_unchanged() {
    let bytes = synthetic();
    let exe = UsGam::parse(&bytes).expect("synthetic header");
    assert_eq!(
        exe.bytes_at(LOAD_ADDRESS, 8),
        Ok(&[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17][..])
    );
    assert_eq!(exe.halfwords(LOAD_ADDRESS, 2), Ok(vec![0x1110, 0x1312]));
    assert_eq!(exe.words(LOAD_ADDRESS + 4, 1), Ok(vec![0x1716_1514]));
    // A file one byte shorter than header + payload is rejected by the header check.
    let short = &bytes[..bytes.len() - 1];
    assert!(UsGam::parse(short).is_err());
}
