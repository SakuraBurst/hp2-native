//! Hand-built fixtures for the model's command decoding and the rules that are easy to state
//! without the oracle: canonical encoding, fill alignment and color conversion, 4-bit texel order,
//! transparency of texel 0, clipping to the drawing area, the errors for anything outside the
//! subset, provenance, and the diagnostic owner/reader tracking; for task 012 the two CLUT rules,
//! 15-bit texel addressing and flat untextured polygons. Pixel rules of the frame's polygons are
//! checked against the emulator in `oracle_replay.rs` and `task012_world_frames.rs`.

use hp2_psx_gpu_subset::{
    ClutRule, DitherSetting, Gp0, Gpu, GpuError, Provenance, ReadPurpose, Rect, Rectangle, Vram,
    command_len, decode, decode_all,
};

fn canvas() -> Vram {
    let mut v = Vram::new();
    v.write_rect(
        Rect {
            x: 0,
            y: 0,
            w: 32,
            h: 8,
        },
        &[0x0421; 256],
    )
    .expect("canvas");
    v
}

fn gpu(v: Vram) -> Gpu {
    let mut g = Gpu::new(v, DitherSetting::GameDependent);
    for c in [
        Gp0::DrawAreaStart(0),
        Gp0::DrawAreaEnd((7 << 10) | 31),
        Gp0::DrawOffset(0),
    ] {
        g.execute(&c).expect("environment");
    }
    g
}

#[test]
fn decode_clears_ignored_bits_and_encode_round_trips() {
    // Flat textured quad with garbage in the ignored bits of XY, the third/fourth UV words and the
    // texture page.
    let raw = [
        0x2c80_8080,
        0xf800_0005,
        0x7fa0_0201,
        0x0000_0015,
        0xf098_0211,
        0x0010_0005,
        0xabcd_0221,
        0x0010_0015,
        0x1234_0231,
    ];
    assert_eq!(command_len(raw[0]), Ok(9));
    let (cmd, len) = decode(&raw).expect("decode");
    assert_eq!(len, 9);
    let Gp0::Polygon(p) = &cmd else {
        panic!("polygon")
    };
    assert_eq!(
        (p.vertices[0].x, p.vertices[0].y),
        (5, 0),
        "upper XY bits ignored"
    );
    assert_eq!(p.tpage, 0x098 & 0x9ff);
    assert_eq!(p.clut, 0x7fa0);
    let canonical = cmd.encode();
    assert_eq!(
        canonical,
        [
            0x2c80_8080,
            0x0000_0005,
            0x7fa0_0201,
            0x0000_0015,
            0x0098_0211,
            0x0010_0005,
            0x0000_0221,
            0x0010_0015,
            0x0000_0231
        ]
    );
    assert_eq!(decode_all(&canonical).expect("decode"), vec![cmd]);
    // Environment and terminator words.
    let env = [
        0xe100_0298,
        0xe300_0000,
        0xe403_bdff,
        0xe500_0000,
        0xe600_0000,
        0x0000_0000,
        0x8000_0000,
        0,
        0,
        0x0001_0002,
    ];
    let cmds = decode_all(&env).expect("decode");
    assert_eq!(cmds.len(), 7);
    assert_eq!(cmds.iter().flat_map(Gp0::encode).collect::<Vec<_>>(), env);
}

#[test]
fn fill_aligns_x_and_width_to_16_and_converts_the_color() {
    let mut g = gpu(canvas());
    g.track_owners();
    g.execute_tagged(
        &Gp0::Fill {
            color: 0x00ff_0000 | 0x80,
            x: 5,
            y: 1,
            w: 17,
            h: 2,
        },
        7,
    )
    .expect("fill");
    let v = g.vram();
    // x 5 -> 0, width 17 -> 32; 24-bit 0xFF0080 -> red 0x10, blue 0x1F.
    let want = (0x1f << 10) | 0x10;
    for y in 0..8u32 {
        for x in 0..32u32 {
            let inside = (1..3).contains(&y);
            assert_eq!(
                v.word(x, y),
                Some(if inside { want } else { 0x0421 }),
                "({x}, {y})"
            );
            assert_eq!(
                v.provenance(x, y),
                Some(if inside {
                    Provenance::Drawn
                } else {
                    Provenance::Transfer
                })
            );
        }
    }
    let owners = g.owners().expect("owners");
    assert_eq!(owners[1024 + 31], 7);
    assert_eq!(owners[3 * 1024], 0);
}

fn sprite_4bit(x: i16, y: i16, w: u16, h: u16, u: u8) -> Gp0 {
    Gp0::Rectangle(Rectangle {
        opcode: 0x65,
        color: 0x80_8080,
        x,
        y,
        u,
        v: 0,
        clut: 0x10 << 6,
        w,
        h,
    })
}

fn texture_4bit() -> Vram {
    let mut v = canvas();
    // 4-bit page at x = 64: one row of 8 texels = 2 words; bytes 0x21 0x03 0x54 0x76 -> indices
    // 1 2 3 0 4 5 6 7 (low nibble first).
    v.write_rect(
        Rect {
            x: 64,
            y: 0,
            w: 2,
            h: 1,
        },
        &[0x0321, 0x7654],
    )
    .expect("texture");
    let mut clut = [0u16; 16];
    for (i, c) in clut.iter_mut().enumerate() {
        *c = 0x100 + i as u16;
    }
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
fn four_bit_texels_are_low_nibble_first_and_index_0_entry_0_is_transparent() {
    let mut g = gpu(texture_4bit());
    g.execute(&Gp0::TexPage(0x001)).expect("page x 64, 4-bit");
    g.execute(&sprite_4bit(0, 0, 8, 1, 0)).expect("sprite");
    let row = g
        .vram()
        .read_rect(Rect {
            x: 0,
            y: 0,
            w: 8,
            h: 1,
        })
        .expect("row");
    // Index 0 maps to CLUT entry 0x100 here (non-zero), so every texel is drawn.
    assert_eq!(
        row,
        [0x101, 0x102, 0x103, 0x100, 0x104, 0x105, 0x106, 0x107]
    );
    // With CLUT entry 3 = 0 that texel is not drawn.
    let mut v = texture_4bit();
    v.write_rect(
        Rect {
            x: 3,
            y: 0x10,
            w: 1,
            h: 1,
        },
        &[0],
    )
    .expect("entry 3");
    let mut g = gpu(v);
    g.execute(&Gp0::TexPage(0x001)).expect("page");
    g.execute(&sprite_4bit(0, 0, 8, 1, 0)).expect("sprite");
    let row = g
        .vram()
        .read_rect(Rect {
            x: 0,
            y: 0,
            w: 8,
            h: 1,
        })
        .expect("row");
    assert_eq!(row[2], 0x0421, "zero texel keeps the destination");
}

#[test]
fn sprites_are_clipped_to_the_drawing_area_with_the_texture_offset() {
    let mut g = gpu(texture_4bit());
    g.execute(&Gp0::DrawAreaStart(2))
        .expect("area starts at x 2");
    g.execute(&Gp0::DrawAreaEnd(4))
        .expect("area ends at x 4, y 0");
    g.execute(&Gp0::TexPage(0x001)).expect("page");
    g.execute(&sprite_4bit(0, 0, 8, 2, 0)).expect("sprite");
    let v = g.vram();
    let row = v
        .read_rect(Rect {
            x: 0,
            y: 0,
            w: 8,
            h: 2,
        })
        .expect("rows");
    assert_eq!(
        row[..8],
        [0x0421, 0x0421, 0x103, 0x100, 0x104, 0x0421, 0x0421, 0x0421]
    );
    assert_eq!(row[8..], [0x0421; 8], "row 1 is outside the area");
}

#[test]
fn reader_tracking_names_the_texel_and_clut_words() {
    let mut g = gpu(texture_4bit());
    g.track_owners();
    g.execute(&Gp0::TexPage(0x001)).expect("page");
    g.execute_tagged(&sprite_4bit(0, 0, 2, 1, 0), 3)
        .expect("sprite");
    let readers = g.texture_readers().expect("readers");
    assert_eq!(readers[64], 1 << 3, "texel word of texels 0 and 1");
    assert_eq!(readers[65], 0);
    assert_eq!(readers[0x10 * 1024 + 1], 1 << 3, "CLUT entry 1");
    assert_eq!(readers[0x10 * 1024 + 2], 1 << 3, "CLUT entry 2");
    assert_eq!(readers[0x10 * 1024 + 3], 0);
    assert_eq!(g.owners().expect("owners")[..3], [3, 3, 0]);
}

#[test]
fn reading_unwritten_vram_is_an_error() {
    let mut g = gpu(canvas());
    g.execute(&Gp0::TexPage(0x001)).expect("page");
    assert_eq!(
        g.execute(&sprite_4bit(0, 0, 1, 1, 0)),
        Err(GpuError::UnwrittenRead {
            x: 64,
            y: 0,
            purpose: ReadPurpose::Texel
        })
    );
}

#[test]
fn commands_outside_the_subset_are_reported() {
    let mut g = gpu(texture_4bit());
    g.execute(&Gp0::TexPage(0x40))
        .expect("unsupported sprite blend 2");
    let semi = Gp0::Rectangle(Rectangle {
        opcode: 0x67,
        color: 0,
        x: 0,
        y: 0,
        u: 0,
        v: 0,
        clut: 0x10 << 6,
        w: 2,
        h: 2,
    });
    assert!(matches!(
        g.execute(&semi),
        Err(GpuError::Unsupported { .. })
    ));
    assert!(matches!(
        g.execute(&Gp0::TexWindow(0x0001)),
        Err(GpuError::Unsupported {
            what: "non-zero texture window",
            ..
        })
    ));
    let mut g = gpu(texture_4bit());
    g.execute(&Gp0::TexPage(0x101)).expect("15-bit page");
    assert!(matches!(
        g.execute(&semi),
        Err(GpuError::Unsupported { .. })
    ));
    // Task 038 models in-bounds moving copies; one crossing the right edge needs the wrap path.
    let edge_copy = decode_all(&[0x8000_0000, 0, 0x0000_03FF, 0x0001_0002]).expect("copy");
    assert!(matches!(
        g.execute(&edge_copy[0]),
        Err(GpuError::Unsupported { .. })
    ));
}

#[test]
fn vram_copy_moves_known_words_and_preserves_unknown_sources() {
    let mut v = Vram::new();
    v.write_rect(
        Rect {
            x: 0,
            y: 0,
            w: 3,
            h: 1,
        },
        &[0x1111, 0x2222, 0x3333],
    )
    .expect("source");
    let mut g = Gpu::new(v, DitherSetting::GameDependent);
    // Odd width: halfword order; destination words become drawn output.
    let copy = decode_all(&[0x8000_0000, 0, 0x0005_0010, 0x0001_0003]).expect("copy");
    g.execute(&copy[0]).expect("moving copy");
    assert_eq!(
        g.vram()
            .read_rect(Rect {
                x: 16,
                y: 5,
                w: 3,
                h: 1
            })
            .expect("dst"),
        [0x1111, 0x2222, 0x3333]
    );
    assert_eq!(g.vram().provenance(16, 5), Some(Provenance::Drawn));
    // Even width overlapping by one word: each pair is read before it is written.
    let overlap = decode_all(&[0x8000_0000, 0, 0x0000_0001, 0x0001_0002]).expect("copy");
    g.execute(&overlap[0]).expect("overlap copy");
    assert_eq!(
        g.vram()
            .read_rect(Rect {
                x: 0,
                y: 0,
                w: 3,
                h: 1
            })
            .expect("row"),
        [0x1111, 0x1111, 0x2222]
    );
    // Raw zero sizes are masked to the full 1024 x 512 copy, which is not in bounds here.
    let zero = decode_all(&[0x8000_0000, 0, 0x0000_0010, 0]).expect("copy");
    assert!(matches!(
        g.execute(&zero[0]),
        Err(GpuError::Unsupported { .. })
    ));
    // A physical copy also copies unknown validity. Visible/texture reads must still fail.
    let unknown = decode_all(&[0x8000_0000, 0x0010_0000, 0x0020_0000, 0x0001_0001]).expect("copy");
    g.execute(&unknown[0]).expect("unknown source copy");
    assert_eq!(g.vram().provenance(0, 32), Some(Provenance::Unwritten));
    assert!(matches!(
        g.vram().read_rect_checked(Rect {
            x: 0,
            y: 32,
            w: 1,
            h: 1
        }),
        Err(GpuError::UnwrittenRead { .. })
    ));
}

fn row(g: &Gpu, y: u16, w: u16) -> Vec<u16> {
    g.vram().read_rect(Rect { x: 0, y, w, h: 1 }).expect("row")
}

#[test]
fn clut_bit_15_selects_the_upper_bank_only_under_the_emulator_rule() {
    // CLUT field 0x8000 | (0x10 << 6): Y 0x10 with bit 15 set.
    let sprite = Gp0::Rectangle(Rectangle {
        clut: 0x8000 | (0x10 << 6),
        ..match sprite_4bit(0, 0, 4, 1, 0) {
            Gp0::Rectangle(r) => r,
            _ => unreachable!(),
        }
    });
    let mut g = gpu(texture_4bit());
    g.set_clut_rule(ClutRule::Retail9Bit);
    g.execute(&Gp0::TexPage(0x001)).expect("page");
    g.execute(&sprite).expect("sprite");
    assert_eq!(
        row(&g, 0, 4),
        [0x101, 0x102, 0x103, 0x100],
        "Y = bits 6..14 = 0x10"
    );
    let mut g = gpu(texture_4bit());
    g.execute(&Gp0::TexPage(0x001)).expect("page");
    g.execute(&sprite).expect("sprite");
    assert_eq!(
        row(&g, 0, 4),
        [0xFFFF; 4],
        "default rule: Y = 0x210, a row of the unfitted upper bank"
    );
}

#[test]
fn fifteen_bit_texels_are_read_from_the_page_without_a_clut() {
    let mut v = canvas();
    v.write_rect(
        Rect {
            x: 64,
            y: 0,
            w: 3,
            h: 1,
        },
        &[0x7C1F, 0x8001, 0x0000],
    )
    .expect("texels");
    let mut g = gpu(v);
    // Flat textured raw quad (0x2D), UV 0..3 x 0..1, texture page x 64 with depth 2 (15-bit).
    let words = [
        0x2D80_8080,
        0x0000_0000,
        0x0000_0000,
        0x0000_0003,
        0x0101_0003,
        0x0001_0000,
        0x0000_0100,
        0x0001_0003,
        0x0000_0103,
    ];
    let (cmd, _) = decode(&words).expect("decode");
    g.execute(&cmd).expect("15-bit quad");
    assert_eq!(
        row(&g, 0, 4),
        [0x7C1F, 0x8001, 0x0421, 0x0421],
        "texel 0 keeps the destination; bit 15 is kept; x 3 is outside the quad"
    );
    // Task050 reaches opaque direct15 rectangles through the Game Over background.
    let sprite = Gp0::Rectangle(Rectangle {
        clut: 0,
        ..match sprite_4bit(4, 0, 3, 1, 0) {
            Gp0::Rectangle(r) => r,
            _ => unreachable!(),
        }
    });
    g.execute(&Gp0::TexPage(0x101)).expect("page");
    g.execute(&sprite).expect("opaque15-bit rectangle");
    assert_eq!(
        row(&g, 0, 7).get(4..).expect("sprite pixels"),
        &[0x7C1F, 0x8001, 0x0421]
    );
}

#[test]
fn flat_untextured_polygons_opaque_and_subtractive() {
    let quad = |opcode: u32, color: u32| {
        let w = [
            (opcode << 24) | color,
            0x0000_0000,
            0x0000_0004,
            0x0002_0000,
            0x0002_0004,
        ];
        decode(&w).expect("decode").0
    };
    let mut g = gpu(canvas());
    g.execute(&quad(0x28, 0x0000_00FF)).expect("opaque quad");
    assert_eq!(row(&g, 0, 5), [0x001F, 0x001F, 0x001F, 0x001F, 0x0421]);
    assert_eq!(row(&g, 1, 5), [0x001F, 0x001F, 0x001F, 0x001F, 0x0421]);
    assert_eq!(row(&g, 2, 1), [0x0421], "y 2 is outside the quad");
    // Blend function 2 (B - F, per channel, clamped at 0): 0x0421 - red 1 = 0x0420.
    let mut g = gpu(canvas());
    g.execute(&Gp0::TexPage(0x040)).expect("blend function 2");
    g.execute(&quad(0x2A, 0x0000_0008))
        .expect("subtractive quad");
    assert_eq!(row(&g, 0, 5), [0x0420, 0x0420, 0x0420, 0x0420, 0x0421]);
    // Task039: uniform Gouraud must agree with the same flat color.
    let mut g = gpu(canvas());
    let gouraud = decode(&[
        0x3800_00FF,
        0,
        0x0000_00FF,
        4,
        0x0000_00FF,
        0x0002_0000,
        0x0000_00FF,
        0x0002_0004,
    ])
    .expect("decode")
    .0;
    g.execute(&gouraud).expect("gouraud quad");
    assert_eq!(row(&g, 0, 5), [0x001F, 0x001F, 0x001F, 0x001F, 0x0421]);
}

#[test]
fn flat_polygons_and_rectangles_share_all_four_source_blends() {
    // PixelWriter<false,Flat,Default> in the pinned176ab981 source: half preserves the
    // low-bit carry; addition saturates each channel; quarter shifts the foreground first.
    let rgb5 = |r: u16, g: u16, b: u16| r | (g << 5) | (b << 10);
    for (background, color, expected) in [
        (
            rgb5(1, 1, 1),
            0x080808,
            [rgb5(1, 1, 1), rgb5(2, 2, 2), 0, rgb5(1, 1, 1)],
        ),
        (
            rgb5(31, 0, 16),
            0x18F8F8,
            [
                rgb5(31, 15, 9),
                rgb5(31, 31, 19),
                rgb5(0, 0, 13),
                rgb5(31, 7, 16),
            ],
        ),
    ] {
        for (abr, expected) in expected.into_iter().enumerate() {
            for quad in [false, true] {
                let mut vram = canvas();
                vram.write_rect(
                    Rect {
                        x: 0,
                        y: 0,
                        w: 2,
                        h: 2,
                    },
                    &[background; 4],
                )
                .expect("background");
                let mut g = gpu(vram);
                g.execute(&Gp0::TexPage((abr as u32) << 5))
                    .expect("blend selection");
                let words = if quad {
                    vec![0x2A00_0000 | color, 0, 2, 2 << 16, (2 << 16) | 2]
                } else {
                    vec![0x6200_0000 | color, 0, (2 << 16) | 2]
                };
                g.execute(&decode(&words).expect("decode").0)
                    .expect("flat primitive");
                assert_eq!(
                    row(&g, 0, 3),
                    [expected, expected, 0x0421],
                    "abr{abr} quad{quad}"
                );
                assert_eq!(row(&g, 1, 2), [expected, expected]);
            }
        }
    }
}

#[test]
fn textured_subtractive_and_quarter_spans_keep_pair_and_scalar_tail_precision() {
    // Pinned PixelWriter native-position scalar vs right-aligned packed channels.
    // At m2=100, B=8 and F=9: paired8-floor(9*100/128)=1; scalar
    // (8*32-floor(9*32*100/128))&0x3e0=0. Quarter has the inverse rounding case.
    for (page, front, expected) in [
        (0x148, 0x8120, [0x8020, 0x8020, 0x8000]),
        (0x168, 0x80E0, [0x8100, 0x8100, 0x8120]),
    ] {
        let mut v = canvas();
        v.write_rect(
            Rect {
                x: 0,
                y: 0,
                w: 3,
                h: 2,
            },
            &[0x0100; 6],
        )
        .expect("background");
        v.write_rect(
            Rect {
                x: 512,
                y: 0,
                w: 4,
                h: 1,
            },
            &[front; 4],
        )
        .expect("texture");
        let mut g = gpu(v);
        let p = decode(&[
            0x2E806480,
            0,
            0,
            3,
            page << 16,
            2 << 16,
            0,
            (2 << 16) | 3,
            0,
        ])
        .expect("quad")
        .0;
        g.execute(&p).expect("modulated ABR2/3");
        assert_eq!(row(&g, 0, 3), expected);
    }
}

#[test]
fn black_gouraud_is_a_real_dithered_blend_and_never_a_transparent_texel() {
    let mut v = canvas();
    v.write_rect(
        Rect {
            x: 0,
            y: 0,
            w: 4,
            h: 2,
        },
        &[0x4210; 8],
    )
    .expect("background");
    let mut g = gpu(v);
    g.execute(&Gp0::TexPage(0x240))
        .expect("subtractive dither mode");
    let p = decode(&[0x3A000000, 0, 0, 4, 0, 2 << 16, 0, (2 << 16) | 4])
        .expect("G4")
        .0;
    g.execute(&p).expect("black Gouraud");
    assert_eq!(row(&g, 0, 4), [0x3DEF, 0x4210, 0x3DEF, 0x4210]);
}

#[test]
fn unknown_copy_padding_stays_unknown_and_known_picture_is_copied() {
    let mut g = gpu(canvas());
    let command = decode(&[0x8000_0000, 0, 0x0100_0000, 0x0010_0020])
        .expect("copy")
        .0;
    g.execute(&command)
        .expect("copy including unwritten padding");
    assert_eq!(
        g.vram()
            .read_rect(Rect {
                x: 0,
                y: 256,
                w: 32,
                h: 8
            })
            .expect("picture"),
        vec![0x0421; 256]
    );
    assert!(matches!(
        g.vram().read_rect_checked(Rect {
            x: 0,
            y: 264,
            w: 1,
            h: 1
        }),
        Err(GpuError::UnwrittenRead { .. })
    ));
}
#[test]
fn unknown_page_texels_require_overdraw_before_visible_read() {
    let mut g = gpu(canvas());
    g.execute(&Gp0::TexPage(0x200)).expect("dithering");
    let page = decode(&[
        0x3C80_8080,
        0,
        0,
        0x0080_8080,
        4,
        0x0301_0000,
        0x0080_8080,
        0x0002_0000,
        0,
        0x0080_8080,
        0x0002_0004,
        0,
    ])
    .expect("page")
    .0;
    g.execute(&page).expect("retain unknown page pixels");
    assert!(matches!(
        g.vram().read_rect_checked(Rect {
            x: 0,
            y: 0,
            w: 1,
            h: 1
        }),
        Err(GpuError::UnwrittenRead { .. })
    ));
    let cover = decode(&[0x2800_00FF, 0, 4, 0x0002_0000, 0x0002_0004])
        .expect("cover")
        .0;
    g.execute(&cover).expect("opaque cover");
    assert_eq!(
        g.vram()
            .read_rect(Rect {
                x: 0,
                y: 0,
                w: 4,
                h: 2
            })
            .expect("visible image"),
        vec![0x1F; 8]
    );
}
