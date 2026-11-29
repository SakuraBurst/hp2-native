//! The background of state 8: `fn_00012654` and its two emitters `fn_0001208C` (strips of flat
//! textured quads) and `fn_00011D7C` (strips of sprites with their DR_MODE packets).
//!
//! [`background_frame`] with an [`Effect`] runs every branch of `fn_00012654` that state 8 reaches
//! (task 011): the second timer and its sound request, the lightning countdown with its sound
//! request, the lightning sprite and the new countdown/position from `rand()`, and the brightness
//! steps of the flash. Without an [`Effect`] (the single frame of task 010) those branches are
//! reported as [`FrameError::Unsupported`].

use hp2_psx_gpu_subset::{Gp0, PolyVertex, Polygon, Rectangle};

use crate::FrameError;
use crate::ot::{Element, OrderingTable};
use crate::rng::{Rand, RandSite};
use crate::usgam::Tables;

/// The globals `fn_00012654` reads and writes, with their addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackgroundState {
    /// `[0x0007DBB8]` state index.
    pub state_index: u32,
    /// `[0x0007DB58]` (non-zero: a callback is pending and the effect block is skipped).
    pub g_7db58: u32,
    /// `[0x0007E468]` countdown of the second timer.
    pub g_7e468: i32,
    /// `[0x0007F424]` (byte) state of the brightness effect: 0 idle, 1..0xFE running, 0xFF ending.
    pub flash_state: u8,
    /// `[0x0007E464]` countdown of the effect.
    pub flash_countdown: i32,
    /// `[0x0007DFBC]` controller bits.
    pub pad_bits: u32,
    /// `[0x0007E520]` (halfword) scroll counter.
    pub scroll: u16,
}

/// What `fn_00012654` draws with: the color byte it passes to the emitters (`$fp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackgroundResult {
    /// The color byte (0x80 when no effect is running).
    pub color: u8,
    /// Whether the lightning sprite was drawn.
    pub lightning: bool,
}

/// The effect state and services the branches with random numbers need (task 011).
#[derive(Debug)]
pub struct Effect<'a> {
    /// `rand()`.
    pub rand: &'a mut Rand,
    /// The US.GAM tables (the brightness shifts at `0x000738F8`).
    pub tables: &'a Tables,
    /// `[0x0007F6DC]`, `[0x0007F6E0]`: the lightning position.
    pub lightning: &'a mut (i32, i32),
    /// The values the effect writes to `[0x0007E460]` (0x1000..0x5000), in order; a script
    /// interpreter outside the port reads the word and stores 0 in the same frame (`0x00043FE4`).
    pub sound_writes: &'a mut Vec<u32>,
}

/// The sound request written at `0x00012700` when the second timer reaches zero, from
/// `rand() & 0x3F` (`0x000126D8..0x000126F8`).
fn timer_sound(r: u32) -> u32 {
    let r = r & 0x3f;
    if r >= 0x2b {
        0x1000
    } else if r < 0x16 {
        0x3000
    } else {
        0x2000
    }
}

/// `GetClut(x, y)` (`0x00062BAC`): `(y << 6) | ((x >> 4) & 0x3F)`.
pub fn get_clut(x: i32, y: i32) -> u16 {
    (((y << 6) | ((x >> 4) & 0x3f)) & 0xffff) as u16
}

/// `GetTPage(tp, abr, x, y)` (`0x000655BC`).
pub fn get_tpage(tp: i32, abr: i32, x: i32, y: i32) -> u16 {
    let v = ((tp & 3) << 7)
        | ((abr & 3) << 5)
        | ((y & 0x100) >> 4)
        | ((x & 0x3ff) >> 6)
        | ((y & 0x200) << 2);
    (v & 0xffff) as u16
}

/// `SetDrawMode(p, dfe = 0, dtd = 1, tpage, NULL)` (`0x00062A9C`): `E1 | 0x200 | (tpage & 0x9FF)`
/// and a zero second word.
pub fn draw_mode(tpage: u16) -> Vec<Gp0> {
    vec![
        Gp0::TexPage(0x200 | (u32::from(tpage) & 0x9ff)),
        Gp0::Nop(0),
    ]
}

/// A halfword coordinate as the GPU reads it (low 11 bits, sign-extended).
pub fn coord(v: i32) -> i16 {
    let low = v & 0x7ff;
    (if low & 0x400 != 0 { low - 0x800 } else { low }) as i16
}

fn rgb(c: u8) -> u32 {
    let c = u32::from(c);
    c | (c << 8) | (c << 16)
}

/// The arguments of `fn_0001208C` in call order (`a0..a3`, then `sp+0x10..sp+0x3C`).
#[derive(Clone, Copy, Debug)]
pub struct QuadStrips {
    /// `a0`: 8 (8-bit CLUT page), 0x10 (15-bit) or other (4-bit).
    pub depth: i32,
    /// `a1`: ordering-table entry.
    pub ot_index: usize,
    /// `a2`: total width in texels.
    pub width: i32,
    /// `a3`: height in rows.
    pub height: i32,
    /// Texture X in VRAM words.
    pub tex_x: i32,
    /// Texture Y.
    pub tex_y: i32,
    /// Screen X.
    pub screen_x: i32,
    /// Screen Y.
    pub screen_y: i32,
    /// U offset in texels.
    pub u_offset: i32,
    /// CLUT X.
    pub clut_x: i32,
    /// CLUT Y.
    pub clut_y: i32,
    /// 0 opaque, else blend function + 1.
    pub semi: i32,
    /// Color byte.
    pub color: u8,
    /// Horizontal scale, 0x100 = 1.
    pub x_scale: i32,
    /// Vertical scale.
    pub y_scale: i32,
    /// Non-zero: vertical flip.
    pub flip: i32,
}

/// `fn_0001208C`.
pub fn quad_strips(
    ot: &mut OrderingTable,
    a: QuadStrips,
    state_index: u32,
    element: Element,
) -> Result<(), FrameError> {
    let height = (a.height * a.y_scale) >> 8;
    let abr = if a.semi != 0 { a.semi - 1 } else { 0 };
    let (tp, clut, strip_max, tex_offset, mut u_base) = match a.depth {
        0x10 => (2, 0u16, 0x40, a.u_offset, a.tex_x),
        8 => (1, get_clut(a.clut_x, a.clut_y), 0x80, a.u_offset >> 1, 0),
        _ => (
            0,
            get_clut(a.clut_x, a.clut_y),
            0x100,
            a.u_offset >> 2,
            a.tex_x,
        ),
    };
    if state_index == 9 {
        return Err(FrameError::Unsupported("fn_0001208C clipping of state 9"));
    }
    let mut remaining = a.width;
    let mut screen_x = a.screen_x;
    let mut tex_x = a.tex_x;
    let y_top = a.screen_y;
    let y_bottom = a.screen_y + height - 1;
    let v_top = (a.tex_y & 0xff) as u8;
    let v_bottom = ((a.tex_y + height - 1) & 0xff) as u8;
    while remaining > 0 {
        let strip = remaining.min(strip_max);
        let strip_screen = (strip * a.x_scale) >> 8;
        let tpage = ((tp << 7)
            | ((abr & 3) << 5)
            | ((a.tex_y & 0x100) >> 4)
            | (((tex_x + tex_offset) & 0x3ff) >> 6)
            | ((a.tex_y & 0x200) << 2)) as u16;
        let mut u0 = ((u_base + a.u_offset) & 0xff) as u8;
        while i32::from(u0) >= strip_max {
            u0 = u0.wrapping_sub((strip_max & 0xff) as u8);
        }
        let u1 = u0.wrapping_add((strip & 0xff) as u8);
        let (ya, yb) = if a.flip != 0 {
            (y_bottom, y_top)
        } else {
            (y_top, y_bottom)
        };
        let color = rgb(a.color);
        let vertex = |x: i32, y: i32, u: u8, v: u8| PolyVertex {
            color,
            x: coord(x),
            y: coord(y),
            u,
            v,
        };
        let opcode = if a.semi != 0 { 0x2e } else { 0x2c };
        let poly = Polygon {
            opcode,
            vertices: vec![
                vertex(screen_x, ya, u0, v_top),
                vertex(screen_x + strip_screen, ya, u1, v_top),
                vertex(screen_x, yb, u0, v_bottom),
                vertex(screen_x + strip_screen, yb, u1, v_bottom),
            ],
            clut,
            tpage: tpage & 0x09ff,
        };
        ot.add_prim(a.ot_index, element, vec![Gp0::Polygon(poly)])?;
        screen_x += strip_screen;
        u_base += strip_max;
        tex_x += 0x40;
        remaining -= strip_max;
    }
    Ok(())
}

/// The arguments of `fn_00011D7C` in call order.
#[derive(Clone, Copy, Debug)]
pub struct SpriteStrips {
    /// `a0`: depth selector as in [`QuadStrips::depth`].
    pub depth: i32,
    /// `a1`: ordering-table entry.
    pub ot_index: usize,
    /// `a2`: total width.
    pub width: i32,
    /// `a3`: height (the sprite height field is `height - 1`).
    pub height: i32,
    /// Texture X.
    pub tex_x: i32,
    /// Texture Y.
    pub tex_y: i32,
    /// Screen X.
    pub screen_x: i32,
    /// Screen Y.
    pub screen_y: i32,
    /// U offset.
    pub u_offset: i32,
    /// CLUT X.
    pub clut_x: i32,
    /// CLUT Y.
    pub clut_y: i32,
    /// 0 opaque, else blend function + 1.
    pub semi: i32,
    /// Color byte.
    pub color: u8,
}

/// `fn_00011D7C`: for each strip, a SPRT then its DR_MODE, both added to the same entry.
pub fn sprite_strips(ot: &mut OrderingTable, a: SpriteStrips) -> Result<(), FrameError> {
    sprite_strips_as(ot, a, Element::BackgroundOverlay)
}

/// [`sprite_strips`] with the packets attributed to `element`.
pub fn sprite_strips_as(
    ot: &mut OrderingTable,
    a: SpriteStrips,
    element: Element,
) -> Result<(), FrameError> {
    let abr = if a.semi != 0 { a.semi - 1 } else { 0 };
    let (tp, clut, strip_max, tex_offset, mut u_base) = match a.depth {
        0x10 => (2, 0u16, 0x40, a.u_offset, a.tex_x),
        8 => (1, get_clut(a.clut_x, a.clut_y), 0x80, a.u_offset >> 1, 0),
        _ => (
            0,
            get_clut(a.clut_x, a.clut_y),
            0x100,
            a.u_offset >> 2,
            a.tex_x,
        ),
    };
    let mut remaining = a.width;
    let mut screen_x = a.screen_x;
    let mut tex_x = a.tex_x;
    while remaining > 0 {
        let strip = remaining.min(strip_max);
        let mut u = ((u_base + a.u_offset) & 0xff) as u8;
        while i32::from(u) >= strip_max {
            u = u.wrapping_sub((strip_max & 0xff) as u8);
        }
        let opcode = if a.semi != 0 { 0x66 } else { 0x64 };
        let sprite = Rectangle {
            opcode,
            color: rgb(a.color),
            x: coord(screen_x),
            y: coord(a.screen_y),
            u,
            v: (a.tex_y & 0xff) as u8,
            clut,
            w: (strip & 0xffff) as u16,
            h: ((a.height - 1) & 0xffff) as u16,
        };
        let tpage_x = ((tex_x + tex_offset) & 0x3ff) >> 6;
        tex_x += 0x40;
        ot.add_prim(a.ot_index, element, vec![Gp0::Rectangle(sprite)])?;
        let tpage = ((tp << 7)
            | ((abr & 3) << 5)
            | ((a.tex_y & 0x100) >> 4)
            | tpage_x
            | ((a.tex_y & 0x200) << 2)) as u16;
        screen_x += strip_max;
        remaining -= strip_max;
        ot.add_prim(a.ot_index, element, draw_mode(tpage))?;
        u_base += strip_max;
    }
    Ok(())
}

/// `fn_00012654` for the branches without random numbers: the state-8 frame with no effect
/// starting, running or drawing its bolt. Returns the color byte and updates `state` as the
/// function does (`[0x0007E464]` decrement, `[0x0007E520] += 2`).
pub fn draw_background(
    ot: &mut OrderingTable,
    state: &mut BackgroundState,
) -> Result<BackgroundResult, FrameError> {
    background_frame(ot, state, None)
}

/// `fn_00012654` (`0x00012654..0x00012C87`). With `effect`, every branch state 8 reaches; without
/// it, the branches that need `rand()`, the brightness table or the lightning sprite are
/// [`FrameError::Unsupported`] (the task-010 single frame).
pub fn background_frame(
    ot: &mut OrderingTable,
    state: &mut BackgroundState,
    mut effect: Option<Effect<'_>>,
) -> Result<BackgroundResult, FrameError> {
    let mut color: u8 = 0x80;
    let mut lightning = false;
    if state.g_7db58 == 0 {
        if state.state_index == 1 || state.state_index == 8 {
            // 0x000126AC: the second timer.
            if state.g_7e468 != 0 {
                state.g_7e468 -= 1;
                if state.g_7e468 == 0 {
                    let e = effect
                        .as_mut()
                        .ok_or(FrameError::Unsupported("fn_00012654 timer reload (rand)"))?;
                    let value = timer_sound(e.rand.call(RandSite::TimerSound));
                    e.sound_writes.push(value);
                }
            }
            match state.flash_state {
                0 => {
                    // 0x00012740: the countdown.
                    if state.flash_countdown != 0 {
                        state.flash_countdown -= 1;
                    }
                    if state.state_index != 8
                        && state.pad_bits & 0x4050 == 0
                        && state.pad_bits != 0
                        && state.flash_countdown < 0x96
                        && state.flash_countdown > 5
                    {
                        state.flash_countdown = 5;
                    }
                    if matches!(state.flash_countdown, 0 | 2 | 3) {
                        let e = effect.as_mut().ok_or(FrameError::Unsupported(
                            "fn_00012654 effect step 0/2/3 (rand, bolt sprite)",
                        ))?;
                        if state.flash_countdown == 3 {
                            // 0x000127D0..0x00012808.
                            let value = if e.rand.call(RandSite::LightningSound) & 0x3f < 0x20 {
                                0x5000
                            } else {
                                0x4000
                            };
                            e.sound_writes.push(value);
                            state.g_7e468 =
                                i32::try_from(e.rand.call(RandSite::LightningTimer) & 0x3f)
                                    .map_err(|_| FrameError::Internal("timer"))?
                                    + 0x1e;
                        }
                        if state.flash_countdown == 2 || state.flash_countdown == 3 {
                            // 0x00012828..0x000128C4: fn_00011D7C with FE5_TTL3.
                            let (bx, by) = *e.lightning;
                            sprite_strips_as(
                                ot,
                                SpriteStrips {
                                    depth: 8,
                                    ot_index: 0x3fe,
                                    width: 0xda,
                                    height: 0x80,
                                    tex_x: 0x240,
                                    tex_y: if state.state_index == 8 { 0x7a } else { 0x17a },
                                    screen_x: bx,
                                    screen_y: by,
                                    u_offset: 0,
                                    clut_x: 0x200,
                                    clut_y: 0xff,
                                    semi: 2,
                                    color: 0x80,
                                },
                                Element::Lightning,
                            )?;
                            lightning = true;
                        }
                        if state.flash_countdown == 0 {
                            // 0x000128D8..0x00012928.
                            state.flash_state = 1;
                            let next = |e: &mut Effect<'_>, site, mask: u32, add: i32| {
                                i32::try_from(e.rand.call(site) & mask)
                                    .map(|v| v + add)
                                    .map_err(|_| FrameError::Internal("rand"))
                            };
                            state.flash_countdown = next(e, RandSite::FlashCountdown, 0x3f, 0xfa)?;
                            let x = next(e, RandSite::LightningX, 0xff, 0x80)?;
                            let y = next(e, RandSite::LightningY, 0x7f, 0x40)?;
                            *e.lightning = (x, y);
                        }
                    }
                }
                0xff => state.flash_state = 0,
                _ => {
                    // 0x00012944..0x00012994: the next brightness step.
                    let e = effect.as_mut().ok_or(FrameError::Unsupported(
                        "fn_00012654 running effect (brightness table)",
                    ))?;
                    let next = state.flash_state.wrapping_add(1);
                    state.flash_state = next;
                    match e.tables.flash_level(next) {
                        Some(_) => {}
                        None if usize::from(next) == e.tables.flash_levels.len() + 1 => {
                            state.flash_state = 0xff;
                        }
                        None => {
                            return Err(FrameError::Unsupported(
                                "flash state past the brightness table",
                            ));
                        }
                    }
                }
            }
        }
        // 0x00012998..0x00012A20: the color of a running flash.
        if state.flash_state != 0 && state.flash_state != 0xff {
            let e = effect
                .as_ref()
                .ok_or(FrameError::Unsupported("fn_00012654 effect brightness"))?;
            let level = e
                .tables
                .flash_level(state.flash_state)
                .ok_or(FrameError::Unsupported(
                    "flash state past the brightness table",
                ))?;
            color = if level == 0xff {
                0x80
            } else {
                u8::try_from((0x7f_i32 >> (i32::from(level) & 31)) + 0x80)
                    .map_err(|_| FrameError::Internal("flash color"))?
            };
        }
    }
    let scroll = i32::from(state.scroll);
    let animated = state.state_index != 5 && state.state_index != 11;
    if animated {
        let u = (scroll >> 3) & 0x1ff;
        let base = QuadStrips {
            depth: 8,
            ot_index: 0x3ff,
            width: 0x200 - u,
            height: 0x44,
            tex_x: 0x300,
            tex_y: 0xac,
            screen_x: u,
            screen_y: 0xac,
            u_offset: 0,
            clut_x: 0x200,
            clut_y: 0xfa,
            semi: 2,
            color,
            x_scale: 0x100,
            y_scale: 0x100,
            flip: 0,
        };
        quad_strips(ot, base, state.state_index, Element::BackgroundFog)?;
        quad_strips(
            ot,
            QuadStrips {
                width: u,
                screen_x: 0,
                u_offset: 0x200 - u,
                ..base
            },
            state.state_index,
            Element::BackgroundFog,
        )?;
    }
    let sprites = SpriteStrips {
        depth: 8,
        ot_index: 0x3ff,
        width: 0x200,
        height: 0xf0,
        tex_x: 0x300,
        tex_y: 0x100,
        screen_x: 0,
        screen_y: 0,
        u_offset: 0,
        clut_x: 0x200,
        clut_y: 0xfb,
        semi: 0,
        color,
    };
    sprite_strips(ot, sprites)?;
    sprite_strips(
        ot,
        SpriteStrips {
            width: 0,
            u_offset: 0x200,
            ..sprites
        },
    )?;
    let u2 = if animated { (scroll >> 1) & 0x1ff } else { 0 };
    let top = QuadStrips {
        depth: 8,
        ot_index: 0x3ff,
        width: 0x200 - u2,
        height: 0xac,
        tex_x: 0x300,
        tex_y: 0,
        screen_x: u2,
        screen_y: 0,
        u_offset: 0,
        clut_x: 0x200,
        clut_y: 0xfa,
        semi: 0,
        color,
        x_scale: 0x100,
        y_scale: 0x100,
        flip: 0,
    };
    quad_strips(ot, top, state.state_index, Element::BackgroundTop)?;
    quad_strips(
        ot,
        QuadStrips {
            width: u2,
            screen_x: 0,
            u_offset: 0x200 - u2,
            ..top
        },
        state.state_index,
        Element::BackgroundTop,
    )?;
    state.scroll = state.scroll.wrapping_add(2);
    Ok(BackgroundResult { color, lightning })
}
