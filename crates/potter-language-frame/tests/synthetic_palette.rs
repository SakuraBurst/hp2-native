//! Synthetic fixture for the image path: an 8 x 2 8-bit image and its 256-entry CLUT go through the
//! loader model (`fn_000119D0`, mode 0) into VRAM and are drawn by the GPU model as a raw textured
//! sprite and as a semi-transparent raw textured quad. Changing one image index changes exactly one
//! pixel; changing one palette entry changes exactly the pixels with that index; the loader's
//! `0x8000 -> 0` rewrite turns a "black with STP" entry into a transparent one.
//!
//! Expected values are written from the rules, not from the model: a texel of 0 is not drawn; any
//! other texel of a raw opaque sprite is written as is; a semi-transparent texel (bit 15 set) with
//! blend function 0 becomes `(B + F) >> 1` per 5-bit channel with the texel's bit 15 kept
//! (PCSX-Redux 176ab981 `src/gpu/soft/pixel-writer.h`); a texel without bit 15 is opaque.

use hp2_potter_fe_image::LoaderCall;
use hp2_psx_gpu_subset::{DitherSetting, Gp0, Gpu, PolyVertex, Polygon, Rect, Rectangle, Vram};

const BACKGROUND: u16 = 0x2108; // 8, 8, 8
const RED: u16 = 0x001f;
const GREEN: u16 = 0x03e0;
const WHITE: u16 = 0x7fff;
const BLUE_STP: u16 = 0xfc00;

fn clut() -> Vec<u16> {
    let mut c = vec![0x0421u16; 256];
    c[1] = RED;
    c[2] = GREEN;
    c[3] = 0x8000; // black with STP: the loader rewrites it to 0
    c[4] = BLUE_STP;
    c[5] = WHITE;
    c[6] = 0;
    c
}

fn image() -> Vec<u8> {
    vec![1, 2, 3, 4, 5, 1, 2, 6, 4, 4, 4, 4, 5, 5, 5, 5]
}

fn call() -> LoaderCall {
    LoaderCall {
        a1: 0x100,
        a2: 8,
        a3: 2,
        image_x: 64,
        image_y: 0,
        clut_x: 0,
        clut_y: 480,
        mode: 0,
    }
}

fn bytes(words: &[u16]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// VRAM after the loads: background at (0, 0, 16, 4), CLUT row and image as the loader produced them.
fn vram(clut_words: &[u16], image_bytes: &[u8], rewrite: bool) -> Vram {
    let loaded = call()
        .load(Some(&bytes(clut_words)), image_bytes)
        .expect("load");
    let mut v = Vram::new();
    v.write_rect(
        Rect {
            x: 0,
            y: 0,
            w: 16,
            h: 4,
        },
        &[BACKGROUND; 64],
    )
    .expect("background");
    let c = loaded.clut.expect("clut");
    let clut_row = if rewrite {
        c.transfer.words.clone()
    } else {
        c.read.clone()
    };
    v.write_rect(
        Rect {
            x: c.transfer.x,
            y: c.transfer.y,
            w: c.transfer.w,
            h: 1,
        },
        &clut_row,
    )
    .expect("clut");
    for t in &loaded.image {
        v.write_rect(
            Rect {
                x: t.x,
                y: t.y,
                w: t.w,
                h: t.h,
            },
            &t.words,
        )
        .expect("image");
    }
    v
}

fn setup() -> Vec<Gp0> {
    vec![
        Gp0::DrawAreaStart(0),
        Gp0::DrawAreaEnd((3 << 10) | 15),
        Gp0::DrawOffset(0),
        // Texture page x = 64 (index 1), 8-bit CLUT, blend function 0.
        Gp0::TexPage(0x081),
    ]
}

fn draw(v: Vram, commands: &[Gp0]) -> Vec<u16> {
    let mut gpu = Gpu::new(v, DitherSetting::GameDependent);
    for c in setup().iter().chain(commands) {
        gpu.execute(c).expect("execute");
    }
    gpu.vram()
        .read_rect(Rect {
            x: 0,
            y: 0,
            w: 8,
            h: 2,
        })
        .expect("read")
}

fn sprite() -> Gp0 {
    Gp0::Rectangle(Rectangle {
        opcode: 0x65,
        color: 0x80_8080,
        x: 0,
        y: 0,
        u: 0,
        v: 0,
        clut: 480 << 6,
        w: 8,
        h: 2,
    })
}

#[test]
fn loader_rewrites_only_the_0x8000_entries() {
    let loaded = call().load(Some(&bytes(&clut())), &image()).expect("load");
    let c = loaded.clut.expect("clut");
    assert_eq!(c.zeroed, [3]);
    assert_eq!(c.transfer.words[3], 0);
    assert_eq!(c.transfer.words[4], BLUE_STP, "0xFC00 is not 0x8000");
    assert_eq!(
        (c.transfer.x, c.transfer.y, c.transfer.w, c.transfer.h),
        (0, 480, 256, 1)
    );
    let t = &loaded.image[0];
    assert_eq!(
        (t.x, t.y, t.w, t.h),
        (64, 0, 4, 2),
        "8 pixels of 8 bits = 4 words per row"
    );
}

#[test]
fn sprite_pixels_follow_index_and_palette() {
    let out = draw(vram(&clut(), &image(), true), &[sprite()]);
    assert_eq!(
        out[..8],
        [
            RED, GREEN, BACKGROUND, BLUE_STP, WHITE, RED, GREEN, BACKGROUND
        ]
    );
    assert_eq!(
        out[8..],
        [
            BLUE_STP, BLUE_STP, BLUE_STP, BLUE_STP, WHITE, WHITE, WHITE, WHITE
        ]
    );
}

#[test]
fn one_index_changes_one_pixel() {
    let base = draw(vram(&clut(), &image(), true), &[sprite()]);
    let mut img = image();
    img[0] = 5;
    let changed = draw(vram(&clut(), &img, true), &[sprite()]);
    let diffs: Vec<usize> = (0..16).filter(|&i| base[i] != changed[i]).collect();
    assert_eq!(diffs, [0]);
    assert_eq!(changed[0], WHITE);
}

#[test]
fn one_palette_entry_changes_every_pixel_with_that_index() {
    let base = draw(vram(&clut(), &image(), true), &[sprite()]);
    let mut c = clut();
    c[2] = 0x7c1f;
    let changed = draw(vram(&c, &image(), true), &[sprite()]);
    let diffs: Vec<usize> = (0..16).filter(|&i| base[i] != changed[i]).collect();
    assert_eq!(diffs, [1, 6], "the two pixels with index 2");
    assert!(diffs.iter().all(|&i| changed[i] == 0x7c1f));
}

#[test]
fn without_the_rewrite_the_0x8000_entry_is_drawn() {
    let out = draw(vram(&clut(), &image(), false), &[sprite()]);
    assert_eq!(
        out[2], 0x8000,
        "black with STP is a visible texel; only 0 is transparent"
    );
}

#[test]
fn semi_transparent_quad_blends_only_texels_with_bit_15() {
    let vertex = |x: i16, y: i16, u: u8, v: u8| PolyVertex {
        color: 0x80_8080,
        x,
        y,
        u,
        v,
    };
    let quad = Gp0::Polygon(Polygon {
        opcode: 0x2f, // textured quad, semi-transparent, raw texture
        vertices: vec![
            vertex(0, 1, 0, 1),
            vertex(8, 1, 8, 1),
            vertex(0, 2, 0, 2),
            vertex(8, 2, 8, 2),
        ],
        clut: 480 << 6,
        tpage: 0x081,
    });
    let out = draw(vram(&clut(), &image(), true), &[quad]);
    assert_eq!(out[..8], [BACKGROUND; 8], "row 0 not covered");
    // (8 + 0) >> 1 = 4, (8 + 0) >> 1 = 4, (8 + 31) >> 1 = 19, bit 15 of the texel kept.
    let blended = 0x8000 | (19 << 10) | (4 << 5) | 4;
    assert_eq!(
        out[8..],
        [
            blended, blended, blended, blended, WHITE, WHITE, WHITE, WHITE
        ]
    );
}
