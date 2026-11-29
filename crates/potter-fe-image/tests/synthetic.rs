//! Hand-built fixtures for every branch of the loader model: lengths and rectangle widths per
//! format (with the 16-bit sign extension of `a2`/`a3`), the `0x8000 -> 0` rewrite and its mode-3
//! exception, the mode-3 block geometry, mode 4, and the errors.

use hp2_potter_fe_image::{Depth, LoadError, LoaderCall};

fn call(a1: u32, a2: u32, a3: u32, mode: u32) -> LoaderCall {
    LoaderCall {
        a1,
        a2,
        a3,
        image_x: 0x300,
        image_y: 0x10,
        clut_x: 0x200,
        clut_y: 0x1f0,
        mode,
    }
}

fn le(words: &[u16]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[test]
fn formats_lengths_and_widths() {
    let c8 = call(0x100, 16, 3, 0);
    assert_eq!(c8.depth(), Depth::Clut8);
    assert_eq!(c8.clut_read_len(), Some(0x200));
    assert_eq!(c8.image_read_len(), Ok(48));
    let c4 = call(0x10, 16, 3, 0);
    assert_eq!(c4.depth(), Depth::Clut4);
    assert_eq!(c4.clut_read_len(), Some(0x20));
    assert_eq!(c4.image_read_len(), Ok(24));
    let d = call(0x20, 16, 3, 0);
    assert_eq!(d.depth(), Depth::Direct16);
    assert_eq!(d.clut_read_len(), None);
    assert_eq!(d.image_read_len(), Ok(96));

    let l8 = c8.load(Some(&[0; 0x200]), &[7; 48]).expect("8-bit");
    assert_eq!((l8.image[0].w, l8.image[0].h), (8, 3), "8-bit: w / 2 words");
    let l4 = c4.load(Some(&[0; 0x20]), &[7; 24]).expect("4-bit");
    assert_eq!((l4.image[0].w, l4.image[0].h), (4, 3), "4-bit: w / 4 words");
    assert_eq!(
        (
            l4.clut.as_ref().expect("clut").transfer.w,
            l4.clut.expect("clut").transfer.h
        ),
        (0x10, 1)
    );
    let ld = d.load(None, &[7; 96]).expect("direct");
    assert!(ld.clut.is_none());
    assert_eq!(
        (ld.image[0].x, ld.image[0].y, ld.image[0].w, ld.image[0].h),
        (0x300, 0x10, 16, 3)
    );
    assert_eq!(ld.image[0].source, 0..96);
}

#[test]
fn width_and_height_are_the_low_16_bits_sign_extended() {
    // Only the low halfword counts: 0x1_0010 is 16.
    assert_eq!(call(0x100, 0x1_0010, 3, 0).image_read_len(), Ok(48));
    // A negative width or height is no valid read length.
    assert_eq!(
        call(0x100, 0xffff, 3, 0).image_read_len(),
        Err(LoadError::Unsupported("negative size"))
    );
    assert!(call(0x100, 16, 0x8000, 0).image_read_len().is_err());
}

#[test]
fn only_0x8000_is_rewritten_and_not_in_mode_3() {
    let mut clut = vec![0x1234u16; 256];
    clut[0] = 0x8000;
    clut[9] = 0x8000;
    clut[10] = 0x8001;
    clut[11] = 0x0000;
    clut[12] = 0xffff;
    let loaded = call(0x100, 2, 1, 0)
        .load(Some(&le(&clut)), &[0, 9])
        .expect("load");
    let c = loaded.clut.expect("clut");
    assert_eq!(c.zeroed, [0, 9]);
    assert_eq!(c.read, clut);
    let mut want = clut.clone();
    want[0] = 0;
    want[9] = 0;
    assert_eq!(c.transfer.words, want);
    assert_eq!(
        (c.transfer.x, c.transfer.y, c.transfer.w, c.transfer.h),
        (0x200, 0x1f0, 0x100, 1)
    );
    assert_eq!(c.transfer.source, 0..0x200);

    let image = vec![0u8; 0x80 * 0x180];
    let m3 = call(0x100, 0x80, 0x180, 3)
        .load(Some(&le(&clut)), &image)
        .expect("mode 3");
    let c3 = m3.clut.expect("clut");
    assert!(c3.zeroed.is_empty());
    assert_eq!(c3.transfer.words, clut, "mode 3 keeps 0x8000 entries");
}

#[test]
fn mode_3_uploads_six_blocks_four_times() {
    // 128 x 384 8-bit pixels = six 64-row blocks of 64 words; block k filled with k.
    let image: Vec<u8> = (0..6u8)
        .flat_map(|k| std::iter::repeat_n(k, 0x80 * 0x40))
        .collect();
    let c = LoaderCall {
        a1: 0x100,
        a2: 0x80,
        a3: 0x180,
        image_x: 0x200,
        image_y: 0x100,
        clut_x: 0x200,
        clut_y: 0x1fe,
        mode: 3,
    };
    let loaded = c.load(Some(&[0; 0x200]), &image).expect("load");
    assert_eq!(loaded.image.len(), 24);
    let mut n = 0;
    for column in 0..2u16 {
        for row in 0..3u16 {
            let block = column * 3 + row;
            for (dx, dy) in [(1, 1), (0, 1), (1, 0), (0, 0)] {
                let t = &loaded.image[n];
                n += 1;
                assert_eq!(
                    (t.x, t.y, t.w, t.h),
                    (0x200 + 0x80 * column + dx, 0x100 + 0x44 * row + dy, 64, 64)
                );
                let b = usize::from(block) * 0x2000;
                assert_eq!(t.source, b..b + 0x2000);
                assert!(
                    t.words
                        .iter()
                        .all(|&w| w == u16::from_le_bytes([block as u8, block as u8]))
                );
            }
        }
    }
    // Any other size is not six 64-row blocks.
    let bad = LoaderCall { a3: 0x100, ..c };
    assert_eq!(
        bad.load(Some(&[0; 0x200]), &vec![0; 0x80 * 0x100]),
        Err(LoadError::Unsupported(
            "mode 3 image that is not six 64-row blocks"
        ))
    );
}

#[test]
fn mode_4_uploads_no_image_and_mode_5_is_not_covered() {
    let m4 = call(0x100, 2, 2, 4)
        .load(Some(&[0; 0x200]), &[1; 4])
        .expect("mode 4");
    assert!(m4.image.is_empty());
    assert!(m4.clut.is_some());
    assert_eq!(
        call(0x100, 2, 2, 5).load(Some(&[0; 0x200]), &[1; 4]),
        Err(LoadError::Unsupported("mode 5 (double-buffer table)"))
    );
}

#[test]
fn read_lengths_are_checked() {
    let c = call(0x100, 4, 2, 0);
    assert_eq!(
        c.load(Some(&[0; 10]), &[0; 8]),
        Err(LoadError::ReadLength {
            read: "CLUT",
            expected: 0x200,
            got: 10
        })
    );
    assert_eq!(
        c.load(None, &[0; 8]),
        Err(LoadError::ReadLength {
            read: "CLUT",
            expected: 0x200,
            got: 0
        })
    );
    assert_eq!(
        c.load(Some(&[0; 0x200]), &[0; 7]),
        Err(LoadError::ReadLength {
            read: "image",
            expected: 8,
            got: 7
        })
    );
    assert_eq!(
        call(0x20, 4, 2, 0).load(Some(&[0; 4]), &[0; 16]),
        Err(LoadError::ReadLength {
            read: "CLUT",
            expected: 0,
            got: 4
        })
    );
}

#[test]
fn free_pointer_follows_both_mode_three_columns() {
    let mut call = LoaderCall {
        a1: 0x100,
        a2: 128,
        a3: 384,
        image_x: 0,
        image_y: 0,
        clut_x: 0,
        clut_y: 0,
        mode: 3,
    };
    assert_eq!(call.free_pointer(0x1000).unwrap(), 0xD000);
    assert_eq!(call.free_pointer(0xFFFFF000).unwrap(), 0xB000);
    for mode in [0, 4, 5] {
        call.mode = mode;
        assert_eq!(call.free_pointer(0x1000).unwrap(), 0x1000);
    }
    call.mode = 3;
    call.a2 = u32::MAX;
    assert!(call.free_pointer(0).is_err());
}
