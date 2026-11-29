//! Task 011 additions to the subset, on hand-built fixtures: untextured rectangles (opaque, and
//! semi-transparent with blend function 2), semi-transparent textured rectangles with blend
//! function 1, and transfers with unknown words. The pixel rules follow `drawRect`, `drawSprite`
//! and `PixelWriter` of the soft renderer of the exact emulator build; the frames of the live
//! scene are checked against the emulator in task 011's evidence.

use hp2_psx_gpu_subset::{
    DitherSetting, Gp0, Gpu, GpuError, Provenance, ReadPurpose, Rect, Rectangle, Vram,
};

fn canvas(word: u16) -> Vram {
    let mut v = Vram::new();
    v.write_rect(
        Rect {
            x: 0,
            y: 0,
            w: 32,
            h: 8,
        },
        &[word; 256],
    )
    .expect("canvas");
    v
}

fn gpu(v: Vram, area_end_x: u32, area_end_y: u32) -> Gpu {
    let mut g = Gpu::new(v, DitherSetting::GameDependent);
    for c in [
        Gp0::DrawAreaStart(0),
        Gp0::DrawAreaEnd((area_end_y << 10) | area_end_x),
        Gp0::DrawOffset(0),
    ] {
        g.execute(&c).expect("environment");
    }
    g
}

fn tile(opcode: u8, color: u32, x: i16, y: i16, w: u16, h: u16) -> Gp0 {
    Gp0::Rectangle(Rectangle {
        opcode,
        color,
        x,
        y,
        u: 0,
        v: 0,
        clut: 0,
        w,
        h,
    })
}

fn rows(g: &Gpu, w: u16, h: u16) -> Vec<u16> {
    g.vram().read_rect(Rect { x: 0, y: 0, w, h }).expect("rows")
}

#[test]
fn opaque_tile_stores_the_converted_color_inside_the_drawing_area() {
    // Drawing area x 0..=4, y 0..=1; the tile asks for 6 x 3 from (1, 0).
    let mut g = gpu(canvas(0x8421), 4, 1);
    g.execute(&tile(0x60, 0x00ff_0080, 1, 0, 6, 3))
        .expect("tile");
    let want = (0x1f << 10) | 0x10;
    let got = rows(&g, 8, 3);
    assert_eq!(
        got[..8],
        [0x8421, want, want, want, want, 0x8421, 0x8421, 0x8421],
        "x 1..=4 drawn, the old mask bit is replaced"
    );
    assert_eq!(got[8..16], got[..8]);
    assert_eq!(got[16..], [0x8421; 8], "row 2 is outside the area");
    // A zero width or height draws nothing.
    let mut g = gpu(canvas(0x0421), 31, 7);
    g.execute(&tile(0x60, 0xff_ffff, 0, 0, 0x400, 2))
        .expect("width 1024 masks to 0");
    assert_eq!(rows(&g, 32, 2), vec![0x0421; 64]);
}

#[test]
fn subtract_tile_clamps_each_channel_and_clears_the_mask_bit() {
    let mut v = canvas(0x0421);
    // (r, g, b) = (2, 0, 31) with the mask bit, and (31, 31, 31).
    v.write_rect(
        Rect {
            x: 0,
            y: 0,
            w: 2,
            h: 1,
        },
        &[0x8000 | (31 << 10) | 2, 0x7fff],
    )
    .expect("pixels");
    let mut g = gpu(v, 31, 7);
    // GP0(E1h) with blend function 2 (bits 5-6), as SetDrawMode(…, 0x148) of the fade overlay
    // sends it (0x200 | 0x148).
    g.execute(&Gp0::TexPage(0x348)).expect("page");
    // Command color 0x080808 -> 5-bit (1, 1, 1).
    g.execute(&tile(0x62, 0x08_0808, 0, 0, 3, 1)).expect("tile");
    let got = rows(&g, 4, 1);
    assert_eq!(
        got[0],
        (30 << 10) | 1,
        "(2, 0, 31) - 1 = (1, 0, 30), mask cleared"
    );
    assert_eq!(got[1], (30 << 10) | (30 << 5) | 30);
    assert_eq!(got[2], 0, "(1, 1, 1) - 1 = 0");
    assert_eq!(got[3], 0x0421, "outside the tile");
    // Level 0 changes no channel but still clears the mask bit.
    let mut g = gpu(canvas(0x8421), 31, 7);
    g.execute(&Gp0::TexPage(0x348)).expect("page");
    g.execute(&tile(0x62, 0, 0, 0, 2, 1)).expect("tile");
    assert_eq!(rows(&g, 3, 1), [0x0421, 0x0421, 0x8421]);
}

#[test]
fn subtract_tile_needs_a_written_destination() {
    let mut g = gpu(Vram::new(), 31, 7);
    g.execute(&Gp0::TexPage(0x348)).expect("page");
    assert_eq!(
        g.execute(&tile(0x62, 0, 0, 0, 1, 1)),
        Err(GpuError::UnwrittenRead {
            x: 0,
            y: 0,
            purpose: ReadPurpose::Blend
        })
    );
}

#[test]
fn untextured_blends_are_supported_and_unreached_textured_variants_still_fail() {
    for page in [0x000, 0x020, 0x060] {
        let mut g = gpu(canvas(0x0421), 31, 7);
        g.execute(&Gp0::TexPage(page)).expect("page");
        g.execute(&tile(0x62, 0, 0, 0, 1, 1))
            .expect("native untextured blend");
        assert_eq!(rows(&g, 1, 1), [if page == 0 { 0 } else { 0x0421 }]);
    }
    for page in [0x041, 0x061] {
        let mut g = gpu(canvas(0x0421), 31, 7);
        g.execute(&Gp0::TexPage(page)).expect("page");
        let sprite = Gp0::Rectangle(Rectangle {
            opcode: 0x66,
            color: 0x80_8080,
            x: 0,
            y: 0,
            u: 0,
            v: 0,
            clut: 0x10 << 6,
            w: 1,
            h: 1,
        });
        assert!(
            matches!(g.execute(&sprite), Err(GpuError::Unsupported { .. })),
            "textured semi-transparent with page {page:#x}"
        );
    }
}

/// 4-bit page at x 64 with texels 1, 2, 3, 0 and a CLUT at row 0x10 whose entry 1 has the
/// semi-transparency bit.
fn texture() -> Vram {
    let mut v = canvas((4 << 10) | (4 << 5) | 4);
    v.write_rect(
        Rect {
            x: 64,
            y: 0,
            w: 1,
            h: 1,
        },
        &[0x0321],
    )
    .expect("texels");
    let mut clut = [0u16; 16];
    clut[1] = 0x8000 | (1 << 10) | (2 << 5) | 3;
    clut[2] = (10 << 10) | (10 << 5) | 10;
    clut[3] = 0x8000 | (31 << 10) | (31 << 5) | 31;
    v.write_rect(
        Rect {
            x: 0,
            y: 0x10,
            w: 16,
            h: 1,
        },
        &clut,
    )
    .expect("clut");
    v
}

#[test]
fn semi_transparent_sprite_adds_texels_with_the_semi_transparency_bit() {
    let mut g = gpu(texture(), 31, 7);
    // 4-bit page at x 64 with blend function 1.
    g.execute(&Gp0::TexPage(0x021)).expect("page");
    let sprite = |color: u32| {
        Gp0::Rectangle(Rectangle {
            opcode: 0x66,
            color,
            x: 0,
            y: 0,
            u: 0,
            v: 0,
            clut: 0x10 << 6,
            w: 4,
            h: 1,
        })
    };
    g.execute(&sprite(0x80_8080)).expect("sprite");
    let got = rows(&g, 5, 1);
    let dest = 4;
    assert_eq!(
        got[0],
        0x8000 | ((dest + 1) << 10) | ((dest + 2) << 5) | (dest + 3),
        "B + F with the source mask bit kept"
    );
    assert_eq!(got[1], (10 << 10) | (10 << 5) | 10, "no bit 15: opaque");
    assert_eq!(got[2], 0x8000 | 0x7fff, "B + F saturates at 31");
    assert_eq!(
        got[3],
        (dest << 10) | (dest << 5) | dest,
        "texel 0 -> entry 0 = 0: kept"
    );
    assert_eq!(got[4], got[3], "outside the sprite");
    // Modulation by the command color applies to F before the addition: 0x40 halves it.
    let mut g = gpu(texture(), 31, 7);
    g.execute(&Gp0::TexPage(0x021)).expect("page");
    g.execute(&sprite(0x40_4040)).expect("sprite");
    let got = rows(&g, 2, 1);
    assert_eq!(
        got[0],
        0x8000 | (4 << 10) | (5 << 5) | 5,
        "(1, 2, 3) * 0x40 >> 7 = (0, 1, 1)"
    );
    assert_eq!(got[1], (5 << 10) | (5 << 5) | 5);
}

#[test]
fn transfers_with_unknown_words_forget_what_was_there() {
    let mut v = canvas(0x1234);
    v.write_rect_with_unknown(
        Rect {
            x: 0,
            y: 0,
            w: 2,
            h: 1,
        },
        &[Some(0x0042), None],
    )
    .expect("transfer");
    assert_eq!(v.word(0, 0), Some(0x0042));
    assert_eq!(v.provenance(0, 0), Some(Provenance::Transfer));
    assert_eq!(v.word(1, 0), Some(0));
    assert_eq!(v.provenance(1, 0), Some(Provenance::Unwritten));
    assert_eq!(v.provenance(2, 0), Some(Provenance::Transfer));
    assert!(matches!(
        v.write_rect_with_unknown(
            Rect {
                x: 1020,
                y: 0,
                w: 8,
                h: 1
            },
            &[None; 8]
        ),
        Err(GpuError::RectOutsideVram { .. })
    ));
    // Reading the forgotten word as a texel is an error.
    v.write_rect(
        Rect {
            x: 0,
            y: 0x10,
            w: 16,
            h: 1,
        },
        &[0x7fff; 16],
    )
    .expect("clut");
    let mut g = gpu(v, 31, 7);
    g.execute(&Gp0::TexPage(0x000)).expect("page x 0, 4-bit");
    let sprite = Gp0::Rectangle(Rectangle {
        opcode: 0x64,
        color: 0x80_8080,
        x: 8,
        y: 1,
        u: 4,
        v: 0,
        clut: 0x10 << 6,
        w: 1,
        h: 1,
    });
    assert_eq!(
        g.execute(&sprite),
        Err(GpuError::UnwrittenRead {
            x: 1,
            y: 0,
            purpose: ReadPurpose::Texel
        })
    );
}

#[test]
fn direct15_opaque_sprite_uses_texels_without_clut_and_preserves_transparency() {
    for opcode in [0x64, 0x65] {
        let mut v = canvas(0x0421);
        v.write_rect(
            Rect {
                x: 512,
                y: 256,
                w: 4,
                h: 1,
            },
            &[0x001F, 0, 0x8000, 0x7FFF],
        )
        .unwrap();
        let mut g = gpu(v, 31, 7);
        g.execute(&Gp0::TexPage(0x118)).unwrap();
        g.execute(&tile(
            opcode,
            if opcode == 0x64 { 0x808080 } else { 0 },
            0,
            0,
            4,
            1,
        ))
        .unwrap();
        assert_eq!(rows(&g, 4, 1), [0x001F, 0x0421, 0x8000, 0x7FFF]);
    }
}
#[test]
fn direct15_sprite_clipping_advances_u_and_wraps_at_256_texels() {
    let mut v = canvas(0x0421);
    v.write_rect(
        Rect {
            x: 512,
            y: 256,
            w: 2,
            h: 1,
        },
        &[0x001F, 0x03E0],
    )
    .unwrap();
    let mut g = gpu(v, 31, 7);
    g.execute(&Gp0::TexPage(0x118)).unwrap();
    let Gp0::Rectangle(mut r) = tile(0x64, 0x808080, -1, 0, 3, 1) else {
        unreachable!()
    };
    r.u = 255;
    g.execute(&Gp0::Rectangle(r)).unwrap();
    assert_eq!(rows(&g, 3, 1), [0x001F, 0x03E0, 0x0421]);
}
#[test]
fn direct15_sprite_unknown_texel_preserves_completed_pixel_prefix() {
    let mut v = canvas(0x0421);
    v.write_rect(
        Rect {
            x: 512,
            y: 256,
            w: 1,
            h: 1,
        },
        &[0x001F],
    )
    .unwrap();
    let mut g = gpu(v, 31, 7);
    g.execute(&Gp0::TexPage(0x118)).unwrap();
    assert!(matches!(
        g.execute(&tile(0x64, 0x808080, 0, 0, 2, 1)),
        Err(GpuError::UnwrittenRead { .. })
    ));
    assert_eq!(rows(&g, 2, 1), [0x001F, 0x0421]);
}
