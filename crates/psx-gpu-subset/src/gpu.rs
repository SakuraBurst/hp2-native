//! Command execution: drawing state and the pixel paths of the PCSX-Redux 176ab981 soft renderer
//! that the subset needs (`src/gpu/soft/gpu.cc` exec/dispatch, `soft.cc` fillArea/drawSprite/
//! texturePage, `polys.cc` drawPoly3Raster and the dither writers, `pixel-writer.h`,
//! `raster-state.h` samplers).
//! Reached copies and Gouraud page draws propagate unknown halfwords into destination validity;
//! presentation must use [`Vram::read_rect_checked`] so visible unknown pixels remain errors.

use crate::GpuError;
use crate::command::{Gp0, Polygon, Rectangle};
use crate::raster::{TriVertex, Walker};
use crate::vram::{ReadPurpose, Vram};
mod line;

/// The soft renderer's dithering setting (`Emulator::SettingDither`, default 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum DitherSetting {
    /// 0: never dither.
    Off,
    /// 1: dither when GP0(E1h) bit 9 asks for it (PCSX-Redux default).
    GameDependent,
    /// 2: always dither gouraud polygons.
    Always,
}

/// How the 16-bit CLUT field of a textured command addresses VRAM (task 012).
///
/// The PCSX-Redux 176ab981 soft renderer takes Y from bits 6..15 (`c_ClutYFieldMask =
/// c_Coord10Mask`, `src/core/gpu.h`) and samples `vram16[(clY << 10) + clX + idx]`; with the retail
/// 1 MiB VRAM fitted (the default `Setting2MBVRAM = false`) rows 512..1023 of that buffer are the
/// unfitted upper bank and read `0xFFFF`. PSX-SPX documents Y as bits 6..14 on the v0 GPU of
/// retail consoles (1 MiB VRAM), bit 15 unused. `T1L2M001.WAD` has CLUT fields with bit 15 set, so
/// the two rules draw those texels differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ClutRule {
    /// Bits 6..15, rows 512..1023 read `0xFFFF` (the emulator build of the oracle; default).
    Emulator2MiBView,
    /// Bits 6..14 (PSX-SPX, v0 GPU with 1 MiB VRAM).
    Retail9Bit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
enum TexDepth {
    Clut4,
    Clut8,
    Direct15,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
enum Abr {
    Half,
    Add,
    Subtract,
    AddQuarter,
}

/// Signed 4x4 dither offsets (`s_dithertable`, `polys.cc`), indexed by `(y & 3) * 4 + (x & 3)`.
const DITHER: [i32; 16] = [-4, 0, -3, 1, 2, -2, 3, -1, -3, 1, -4, 0, 3, -1, 2, -2];

/// The GPU model: VRAM plus the drawing state the subset uses. Interlaced (480i) row skipping, the
/// mask bit, texture windows other than zero and lines are not modelled; polygon and blend
/// variants outside the supported paths return [`GpuError::Unsupported`].
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct Gpu {
    vram: Vram,
    dither_setting: DitherSetting,
    clut_rule: ClutRule,
    // texturePage() globals.
    text_addr_x: i32,
    text_addr_y: i32,
    text_depth: TexDepth,
    abr: Abr,
    dither_mode: bool,
    // impl::texturePageStatus(): GPUSTAT dither flag and bits 0..10.
    status_dither: bool,
    status_tpage: u32,
    // GP0(E1) DFE is distinct from GPUSTAT.10, which polygon tpages can overwrite.
    draw_to_display: bool,
    display_mode: u8,
    draw_x: i32,
    draw_y: i32,
    draw_w: i32,
    draw_h: i32,
    offset_x: i16,
    offset_y: i16,
    texture_window: u32,
    /// Diagnostics: the owner tag of the command being executed; per VRAM word, the tag of the
    /// last command that drew it (0 = not drawn by any tagged command) and the mask of the tags
    /// whose commands read it as a texel or CLUT entry (bit `tag`).
    owner: u16,
    owners: Option<Vec<u16>>,
    readers: Option<Vec<u32>>,
}

impl Gpu {
    /// A GPU in the soft renderer's reset state (`resetRenderer`) over the given VRAM.
    pub fn new(vram: Vram, dither_setting: DitherSetting) -> Self {
        Self {
            vram,
            dither_setting,
            clut_rule: ClutRule::Emulator2MiBView,
            text_addr_x: 0,
            text_addr_y: 0,
            text_depth: TexDepth::Clut4,
            abr: Abr::Half,
            dither_mode: false,
            status_dither: false,
            status_tpage: 0,
            draw_to_display: false,
            display_mode: 0,
            draw_x: 0,
            draw_y: 0,
            draw_w: 0,
            draw_h: 0,
            offset_x: 0,
            offset_y: 0,
            texture_window: 0,
            owner: 0,
            owners: None,
            readers: None,
        }
    }

    /// Selects how CLUT fields address VRAM ([`ClutRule::Emulator2MiBView`] by default).
    pub fn set_clut_rule(&mut self, rule: ClutRule) {
        self.clut_rule = rule;
    }

    /// Starts recording which tagged command last drew each VRAM word and which tags read each
    /// word as a texel or CLUT entry.
    pub fn track_owners(&mut self) {
        self.owners = Some(vec![0; 1024 * 512]);
        self.readers = Some(vec![0; 1024 * 512]);
    }

    /// The per-word owner tags recorded since [`Gpu::track_owners`].
    pub fn owners(&self) -> Option<&[u16]> {
        self.owners.as_deref()
    }

    /// Per VRAM word, the mask of the tags (bit `tag`) whose commands sampled it since
    /// [`Gpu::track_owners`].
    pub fn texture_readers(&self) -> Option<&[u32]> {
        self.readers.as_deref()
    }

    /// Executes one command and records `tag` as the owner of every word it draws and as a
    /// reader of every texel and CLUT word it samples. Tags above 31 are not recorded as readers.
    pub fn execute_tagged(&mut self, cmd: &Gp0, tag: u16) -> Result<(), GpuError> {
        self.owner = tag;
        let result = self.execute(cmd);
        self.owner = 0;
        result
    }

    fn note_read(&mut self, index: i64) {
        if let Some(readers) = self.readers.as_mut()
            && self.owner < 32
            && let Some(slot) = usize::try_from(index).ok().and_then(|i| readers.get_mut(i))
        {
            *slot |= 1 << self.owner;
        }
    }

    fn draw(&mut self, index: i64, value: u16) -> Result<(), GpuError> {
        self.vram.write_linear(index, value)?;
        if let Some(owners) = self.owners.as_mut()
            && let Some(slot) = usize::try_from(index).ok().and_then(|i| owners.get_mut(i))
        {
            *slot = self.owner;
        }
        Ok(())
    }

    /// GP0(80h) copy that moves pixels: BlitVramVram::processWrite's effective size masks, then
    /// impl::exec's unmasked in-bounds fast paths. Odd widths copy halfword by halfword; even
    /// widths read and write each 32-bit pair together, which matters for overlapping copies.
    /// Copies needing wrapping/clipping are outside the model. Copying an unknown halfword
    /// invalidates the destination; unused framebuffer padding need not become known pixels.
    fn copy_vram(
        &mut self,
        src_x: i16,
        src_y: i16,
        dst_x: i16,
        dst_y: i16,
        w: u16,
        h: u16,
    ) -> Result<(), GpuError> {
        let w = i64::from((u32::from(w).wrapping_sub(1) & 0x3ff) + 1);
        let h = i64::from((u32::from(h).wrapping_sub(1) & 0x1ff) + 1);
        let (sx, sy, dx, dy) = (
            i64::from(src_x),
            i64::from(src_y),
            i64::from(dst_x),
            i64::from(dst_y),
        );
        let inside = |x: i64, y: i64| x >= 0 && y >= 0 && x + w <= 1024 && y + h <= 512;
        if !inside(sx, sy) || !inside(dx, dy) {
            return Err(GpuError::Unsupported {
                what: "VRAM-to-VRAM copy needing the wrap or clip path",
                value: 0x8000_0000,
            });
        }
        let linear = |x: i64, y: i64| y * 1024 + x;
        for j in 0..h {
            if w & 1 != 0 {
                for i in 0..w {
                    let value = self
                        .vram
                        .read_linear(linear(sx + i, sy + j), ReadPurpose::Copy)
                        .map(Some)
                        .or_else(copy_unknown)?;
                    self.note_read(linear(sx + i, sy + j));
                    self.copy_pixel(dx + i, dy + j, value)?;
                }
            } else {
                for i in (0..w).step_by(2) {
                    let low = self
                        .vram
                        .read_linear(linear(sx + i, sy + j), ReadPurpose::Copy)
                        .map(Some)
                        .or_else(copy_unknown)?;
                    let high = self
                        .vram
                        .read_linear(linear(sx + i + 1, sy + j), ReadPurpose::Copy)
                        .map(Some)
                        .or_else(copy_unknown)?;
                    self.note_read(linear(sx + i, sy + j));
                    self.note_read(linear(sx + i + 1, sy + j));
                    self.copy_pixel(dx + i, dy + j, low)?;
                    self.copy_pixel(dx + i + 1, dy + j, high)?;
                }
            }
        }
        Ok(())
    }

    fn copy_pixel(&mut self, x: i64, y: i64, value: Option<u16>) -> Result<(), GpuError> {
        if let Some(value) = value {
            self.draw(y * 1024 + x, value)
        } else {
            self.vram.write_rect_with_unknown(
                crate::Rect {
                    x: x as u16,
                    y: y as u16,
                    w: 1,
                    h: 1,
                },
                &[None],
            )
        }
    }

    /// The VRAM.
    pub fn vram(&self) -> &Vram {
        &self.vram
    }

    /// Takes the VRAM out of the model.
    pub fn into_vram(self) -> Vram {
        self.vram
    }

    /// A completed `LoadImage` between commands, whose source is known only in part (see
    /// [`Vram::write_rect_with_unknown`]).
    pub fn load_image(&mut self, rect: crate::Rect, data: &[Option<u16>]) -> Result<(), GpuError> {
        self.vram.write_transfer(rect, data)
    }

    /// GPUSTAT bits 0..10 as the soft renderer reports them after the last texture-page update.
    pub fn status_tpage_bits(&self) -> u32 {
        self.status_tpage
    }

    pub(crate) fn set_display_mode(&mut self, mode: u8) {
        self.display_mode = mode;
    }

    fn check_drawing_rows(&self) -> Result<(), GpuError> {
        // Pinned updateSkipParity, evaluated at draw dispatch, not at the E1 command.
        if !self.draw_to_display && self.display_mode & 0x2C == 0x24 {
            return Err(GpuError::Unsupported {
                what: "NTSC 480i row skipping with draw-to-display disabled",
                value: u32::from(self.display_mode),
            });
        }
        Ok(())
    }

    /// Executes one command.
    pub fn execute(&mut self, cmd: &Gp0) -> Result<(), GpuError> {
        match cmd {
            Gp0::Line(line) => self.flat_line(line),
            Gp0::Nop(_) | Gp0::ClearCache => Ok(()),
            Gp0::TexPage(v) => {
                self.draw_to_display = v & 0x400 != 0;
                self.texture_page_status(*v);
                self.texture_page(*v);
                Ok(())
            }
            Gp0::TexWindow(v) => {
                if v & 0xf_ffff != 0 {
                    return Err(GpuError::Unsupported {
                        what: "non-zero texture window",
                        value: *v,
                    });
                }
                self.texture_window = *v;
                Ok(())
            }
            Gp0::DrawAreaStart(v) => {
                self.draw_x = i32::try_from(v & 0x3ff).unwrap_or(0);
                self.draw_y = i32::try_from((v >> 10) & 0x3ff).unwrap_or(0);
                Ok(())
            }
            Gp0::DrawAreaEnd(v) => {
                self.draw_w = i32::try_from(v & 0x3ff).unwrap_or(0);
                self.draw_h = i32::try_from((v >> 10) & 0x3ff).unwrap_or(0);
                Ok(())
            }
            Gp0::DrawOffset(v) => {
                self.offset_x = sign11(v & 0x7ff);
                self.offset_y = sign11((v >> 11) & 0x7ff);
                Ok(())
            }
            Gp0::MaskBit(v) => {
                if v & 3 != 0 {
                    return Err(GpuError::Unsupported {
                        what: "mask bit setting",
                        value: *v,
                    });
                }
                Ok(())
            }
            Gp0::Fill { color, x, y, w, h } => self.fill(*color, *x, *y, *w, *h),
            Gp0::Polygon(p) => self.polygon(p),
            Gp0::Rectangle(r) => self.rectangle(r),
            Gp0::CopyVram {
                src_x,
                src_y,
                dst_x,
                dst_y,
                w,
                h,
            } => {
                // impl::exec(BlitVramVram): "An in-place copy still rewrites every pixel, so it is
                // only a no-op without set-mask." The mask setting is always off in this model.
                if src_x == dst_x && src_y == dst_y && *w != 0 && *h != 0 {
                    Ok(())
                } else {
                    self.copy_vram(*src_x, *src_y, *dst_x, *dst_y, *w, *h)
                }
            }
        }
    }

    fn texture_page_status(&mut self, raw: u32) {
        let dither = raw & 0x200 != 0;
        self.status_dither = match self.dither_setting {
            DitherSetting::Always => true,
            DitherSetting::Off => false,
            DitherSetting::GameDependent => dither,
        };
        self.status_tpage = raw & 0x7ff;
    }

    fn texture_page(&mut self, raw: u32) {
        self.text_addr_x = i32::try_from(raw & 0x0f).unwrap_or(0) << 6;
        self.text_addr_y = i32::try_from((raw >> 4) & 1).unwrap_or(0) << 8;
        let dither = raw & 0x200 != 0;
        self.dither_mode = match self.dither_setting {
            DitherSetting::Always => true,
            DitherSetting::Off => false,
            DitherSetting::GameDependent => dither,
        };
        self.text_depth = match (raw >> 7) & 3 {
            0 => TexDepth::Clut4,
            1 => TexDepth::Clut8,
            _ => TexDepth::Direct15,
        };
        self.abr = match (raw >> 5) & 3 {
            0 => Abr::Half,
            1 => Abr::Add,
            2 => Abr::Subtract,
            _ => Abr::AddQuarter,
        };
    }

    // ---------------------------------------------------------------------------------------
    // GP0(02h): impl::exec(FastFill) after FastFill::processWrite masking, then fillArea().

    fn fill(&mut self, color: u32, x: u16, y: u16, w: u16, h: u16) -> Result<(), GpuError> {
        self.check_drawing_rows()?;
        let x = i32::from(x & 0x3f0);
        let y = i32::from(y);
        let w = (i32::from(w & 0x3ff) + 0xf) & !0xf;
        let h = i32::from(h & 0x1ff);
        if w == 0 || h == 0 {
            return Ok(());
        }
        if x + w > 1024 || y + h > 512 {
            return Err(GpuError::Unsupported {
                what: "fill rectangle needing the core clip",
                value: color,
            });
        }
        // exec(FastFill): sW = (sW + 15) & ~15; values >= 1023 become 1024; then fillArea.
        let mut sw = (w + 15) & !15;
        let mut sh = h;
        if sh >= 1023 {
            sh = 1024;
        }
        if sw >= 1023 {
            sw = 1024;
        }
        let (x1, y1) = ((x + sw).min(1024), (y + sh).min(512));
        let col = from_command_color(color);
        for row in y..y1 {
            for col_x in x..x1 {
                self.draw(linear(col_x, row), col)?;
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------------------
    // Polygons: impl::dispatchPoly + impl::exec(Poly) + drawPoly3T / drawPoly4TG.

    fn polygon(&mut self, p: &Polygon) -> Result<(), GpuError> {
        if !p.textured() {
            self.check_drawing_rows()?;
            return self.untextured_polygon(p);
        }
        let n = p.vertices.len();
        let vert = |i: usize| {
            p.vertices
                .get(i)
                .copied()
                .ok_or(GpuError::Internal("polygon vertex"))
        };
        // dispatchPoly: the cull test on the raw coordinates, then the forced dither bit and the
        // texture-page status update for a polygon that is not culled.
        let mut tpage = u32::from(p.tpage);
        let raw_xy: Vec<(i16, i16)> = p.vertices.iter().map(|v| (v.x, v.y)).collect();
        if !culled(&raw_xy) {
            if self.status_dither {
                tpage |= 0x200;
            }
            self.texture_page_status(tpage);
        }
        self.check_drawing_rows()?;
        // exec: offset, per-edge limit check, then (no pixel wrap is needed for the subset) draw.
        let xy: Vec<(i16, i16)> = raw_xy
            .iter()
            .map(|&(x, y)| (offset(x, self.offset_x), offset(y, self.offset_y)))
            .collect();
        if culled(&xy) {
            return Ok(());
        }
        if xy.iter().any(|&(x, y)| x < -1024 || y < -1024) {
            return Err(GpuError::Unsupported {
                what: "polygon needing the mod-2048 pixel wrap",
                value: 0,
            });
        }
        let semi = p.semi();
        let (m1, m2, m3) = if p.raw_texture() {
            (128, 128, 128)
        } else {
            let c = vert(0)?.color;
            (
                i32::try_from(c & 0xff).unwrap_or(0),
                i32::try_from((c >> 8) & 0xff).unwrap_or(0),
                i32::try_from((c >> 16) & 0xff).unwrap_or(0),
            )
        };
        self.texture_page(tpage);
        let clut = clut_base(p.clut, self.clut_rule);
        let tri = |i: usize| -> Result<TriVertex, GpuError> {
            let v = vert(i)?;
            let (x, y) = xy.get(i).copied().ok_or(GpuError::Internal("polygon xy"))?;
            Ok(TriVertex {
                x,
                y,
                u: i16::from(v.u),
                v: i16::from(v.v),
                rgb: i32::try_from(v.color).unwrap_or(0),
            })
        };
        let flat = !p.gouraud();
        let ctx = PolyContext {
            semi,
            m: (m1, m2, m3),
            clut,
        };
        if n == 4 {
            // Flat: drawPoly3T(1,3,2) then (0,1,2). Gouraud: drawPoly4TG(0,1,3,2) -> tris (1,3,2)
            // with colors (1,3,2), then (0,1,2) with colors (0,1,2).
            self.triangle([tri(1)?, tri(3)?, tri(2)?], !flat, ctx)?;
            self.triangle([tri(0)?, tri(1)?, tri(2)?], !flat, ctx)?;
        } else {
            self.triangle([tri(0)?, tri(1)?, tri(2)?], !flat, ctx)?;
        }
        Ok(())
    }

    /// Flat untextured polygon (task 012): impl::exec(Poly<Flat, …, Textured::No, …>) ->
    /// drawPoly3F, i.e. drawPoly3Raster<false, Flat> with `fromCommandColor(rgb)`; a quad is the
    /// triangles (1,3,2) then (0,1,2). No texture-page status update (dispatchPoly does that for
    /// textured polygons only). Opaque pixels store the color (the packed solid pair is two
    /// scalar stores); semi-transparent pixels use the same four-mode PixelWriter<false, Flat,
    /// Default> as flat lines and rectangles. Task039 adds the Gouraud variant with the source8-bit dither/blend order.
    fn untextured_polygon(&mut self, p: &Polygon) -> Result<(), GpuError> {
        let semi = p.semi();
        let xy: Vec<(i16, i16)> = p
            .vertices
            .iter()
            .map(|v| (offset(v.x, self.offset_x), offset(v.y, self.offset_y)))
            .collect();
        if culled(&xy) {
            return Ok(());
        }
        if xy.iter().any(|&(x, y)| x < -1024 || y < -1024) {
            return Err(GpuError::Unsupported {
                what: "polygon needing the mod-2048 pixel wrap",
                value: 0,
            });
        }
        let color = from_command_color(
            p.vertices
                .first()
                .ok_or(GpuError::Internal("polygon vertex"))?
                .color,
        );
        let tri = |i: usize| -> Result<TriVertex, GpuError> {
            let (x, y) = xy.get(i).copied().ok_or(GpuError::Internal("polygon xy"))?;
            Ok(TriVertex {
                x,
                y,
                u: 0,
                v: 0,
                rgb: p
                    .vertices
                    .get(i)
                    .ok_or(GpuError::Internal("polygon color"))?
                    .color as i32,
            })
        };
        if xy.len() == 4 {
            self.untextured_triangle([tri(1)?, tri(3)?, tri(2)?], color, semi, p.gouraud())?;
            self.untextured_triangle([tri(0)?, tri(1)?, tri(2)?], color, semi, p.gouraud())?;
        } else {
            self.untextured_triangle([tri(0)?, tri(1)?, tri(2)?], color, semi, p.gouraud())?;
        }
        Ok(())
    }

    fn untextured_triangle(
        &mut self,
        t: [TriVertex; 3],
        color: u16,
        semi: bool,
        gouraud: bool,
    ) -> Result<(), GpuError> {
        if self.outside_draw_area(&t) {
            return Ok(());
        }
        let Some(mut w) = Walker::setup(t, gouraud, self.draw_h) else {
            return Ok(());
        };
        let ymax = w.y_max;
        let mut ymin = w.y_min;
        while ymin < self.draw_y {
            if w.next_row() {
                return Ok(());
            }
            ymin += 1;
        }
        let mut i = ymin;
        while i <= ymax {
            let mut xmin = (w.left_x + 0xffff) >> 16;
            let mut xmax = (w.right_x - 1) >> 16;
            if self.draw_w < xmax {
                xmax = self.draw_w;
            }
            let mut r = w.seed(w.left_r, w.delta_r, xmin);
            let mut g = w.seed(w.left_g, w.delta_g, xmin);
            let mut b = w.seed(w.left_b, w.delta_b, xmin);
            if xmin < self.draw_x {
                let skip = self.draw_x - xmin;
                r = r.wrapping_add(skip.wrapping_mul(w.delta_r));
                g = g.wrapping_add(skip.wrapping_mul(w.delta_g));
                b = b.wrapping_add(skip.wrapping_mul(w.delta_b));
                xmin = self.draw_x;
            }
            let mut j = xmin;
            while j <= xmax {
                // Channel555::fromHighAlignedRGB: high-aligned B,G,R accumulators truncate
                // directly to5-bit lanes. Nondithered semi uses the same flat pixel writer.
                let color = if gouraud {
                    (((b >> 19) & 31) | ((g >> 14) & 0x3E0) | ((r >> 9) & 0x7C00)) as u16
                } else {
                    color
                };
                if gouraud && self.dither_mode {
                    self.write_shade_dither(j, i, [b >> 16, g >> 16, r >> 16], semi, 0)?;
                } else {
                    self.untextured_pixel(j, i, color, semi)?;
                }
                r = r.wrapping_add(w.delta_r);
                g = g.wrapping_add(w.delta_g);
                b = b.wrapping_add(w.delta_b);
                j += 1;
            }
            if w.next_row() {
                return Ok(());
            }
            i += 1;
        }
        Ok(())
    }

    fn outside_draw_area(&self, t: &[TriVertex; 3]) -> bool {
        if self.draw_y >= self.draw_h || self.draw_x >= self.draw_w {
            return true;
        }
        let all_r = t.iter().all(|v| i32::from(v.x) > self.draw_w);
        let all_d = t.iter().all(|v| i32::from(v.y) > self.draw_h);
        let all_l = t.iter().all(|v| i32::from(v.x) < self.draw_x);
        let all_a = t.iter().all(|v| i32::from(v.y) < self.draw_y);
        all_r || all_d || all_l || all_a
    }

    /// drawPoly3Raster<HasUV=true, Flat|Gouraud, Clut4|Clut8>.
    fn triangle(
        &mut self,
        t: [TriVertex; 3],
        gouraud: bool,
        ctx: PolyContext,
    ) -> Result<(), GpuError> {
        if self.outside_draw_area(&t) {
            return Ok(());
        }
        let Some(mut w) = Walker::setup(t, gouraud, self.draw_h) else {
            return Ok(());
        };
        let ymax = w.y_max;
        let mut ymin = w.y_min;
        while ymin < self.draw_y {
            if w.next_row() {
                return Ok(());
            }
            ymin += 1;
        }
        let (dif_x, dif_y) = (w.delta_u, w.delta_v);
        let (dif_r, dif_g, dif_b) = (w.delta_r, w.delta_g, w.delta_b);
        let fast = !ctx.semi && (!gouraud || !self.dither_mode);
        if gouraud && !self.dither_mode {
            // The non-dithered gouraud paths (packed modulation of pixel pairs) are not part of
            // the subset.
            return Err(GpuError::Unsupported {
                what: "gouraud textured polygon without dithering",
                value: 0,
            });
        }
        let mut i = ymin;
        while i <= ymax {
            let mut xmin = (w.left_x + 0xffff) >> 16;
            let mut xmax = (w.right_x - 1) >> 16;
            if self.draw_w < xmax {
                xmax = self.draw_w;
            }
            if xmax >= xmin {
                let mut pos_x = w.seed(w.left_u, dif_x, xmin);
                let mut pos_y = w.seed(w.left_v, dif_y, xmin);
                let (mut c_r, mut c_g, mut c_b) = (0, 0, 0);
                if gouraud {
                    c_r = w.seed(w.left_r, dif_r, xmin);
                    c_g = w.seed(w.left_g, dif_g, xmin);
                    c_b = w.seed(w.left_b, dif_b, xmin);
                }
                if xmin < self.draw_x {
                    let j = self.draw_x - xmin;
                    xmin = self.draw_x;
                    pos_x = pos_x.wrapping_add(j.wrapping_mul(dif_x));
                    pos_y = pos_y.wrapping_add(j.wrapping_mul(dif_y));
                    if gouraud {
                        c_r = c_r.wrapping_add(j.wrapping_mul(dif_r));
                        c_g = c_g.wrapping_add(j.wrapping_mul(dif_g));
                        c_b = c_b.wrapping_add(j.wrapping_mul(dif_b));
                    }
                }
                if !gouraud {
                    // Flat: pixel pairs for j < xmax, then the last pixel; the packed writers are
                    // equivalent to two scalar writes for these paths (see the crate notes).
                    let mut j = xmin;
                    while j < xmax {
                        let c1 = self.sample(pos_x, pos_y, ctx.clut)?;
                        let c2 = self.sample(
                            pos_x.wrapping_add(dif_x),
                            pos_y.wrapping_add(dif_y),
                            ctx.clut,
                        )?;
                        self.write_flat_pair_lane(j, i, c1, ctx, fast)?;
                        self.write_flat_pair_lane(j + 1, i, c2, ctx, fast)?;
                        pos_x = pos_x.wrapping_add(dif_x.wrapping_mul(2));
                        pos_y = pos_y.wrapping_add(dif_y.wrapping_mul(2));
                        j += 2;
                    }
                    if j == xmax {
                        let c = self.sample(pos_x, pos_y, ctx.clut)?;
                        self.write_flat(j, i, c, ctx, fast)?;
                    }
                } else {
                    let mut j = xmin;
                    while j <= xmax {
                        // An uninitialized page below an opaque page is physically sampled
                        // before it is overdrawn. Carry its validity until a real pixel read,
                        // rather than treating this discarded intermediate as a black texel.
                        let c = self
                            .sample(pos_x, pos_y, ctx.clut)
                            .map(Some)
                            .or_else(copy_unknown)?;
                        if let Some(c) = c {
                            self.write_gouraud_dither(
                                j,
                                i,
                                c,
                                c_b >> 16,
                                c_g >> 16,
                                c_r >> 16,
                                ctx.semi,
                            )?;
                        } else {
                            self.copy_pixel(i64::from(j), i64::from(i), None)?;
                        }
                        pos_x = pos_x.wrapping_add(dif_x);
                        pos_y = pos_y.wrapping_add(dif_y);
                        c_r = c_r.wrapping_add(dif_r);
                        c_g = c_g.wrapping_add(dif_g);
                        c_b = c_b.wrapping_add(dif_b);
                        j += 1;
                    }
                }
            }
            if w.next_row() {
                return Ok(());
            }
            i += 1;
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------------------
    // Rectangles: impl::exec(Rect) + drawSprite<Clut4|Clut8|Direct15> / drawRect.

    fn rectangle(&mut self, r: &Rectangle) -> Result<(), GpuError> {
        self.check_drawing_rows()?;
        if !r.textured() {
            return self.flat_rectangle(r);
        }
        // Semi-transparent sprites: drawSprite's blended path through PixelWriter<true, Flat,
        // Default>. Blend function0 is reached by the Select status trophies; function1 by task011.
        // Both use the existing scalar writer below.
        if r.semi() && !matches!(self.abr, Abr::Half | Abr::Add) {
            return Err(GpuError::Unsupported {
                what: "semi-transparent textured rectangle with a blend function other than 0 or 1",
                value: u32::from(r.opcode),
            });
        }
        let (w, h) = match r.size_selector() {
            0 => (i32::from(r.w & 0x3ff), i32::from(r.h & 0x1ff)),
            1 => (1, 1),
            2 => (8, 8),
            _ => (16, 16),
        };
        if w == 0 || h == 0 {
            return Ok(());
        }
        let (m1, m2, m3) = if r.raw_texture() {
            (128, 128, 128)
        } else {
            (
                i32::try_from(r.color & 0xff).unwrap_or(0),
                i32::try_from((r.color >> 8) & 0xff).unwrap_or(0),
                i32::try_from((r.color >> 16) & 0xff).unwrap_or(0),
            )
        };
        let x0 = i32::from(offset(r.x, self.offset_x));
        let y0 = i32::from(offset(r.y, self.offset_y));
        if x0 < -1024 || y0 < -1024 {
            return Err(GpuError::Unsupported {
                what: "rectangle needing the mod-2048 pixel wrap",
                value: 0,
            });
        }
        // The pinned drawSprite<Direct15> shares this clipping/writer loop; its sampler
        // is already used by polygons. Task050 reaches the opaque Game Over background.
        if self.text_depth == TexDepth::Direct15 && r.semi() {
            return Err(GpuError::Unsupported {
                what: "semi-transparent 15-bit textured rectangle",
                value: 0,
            });
        }
        let ctx = PolyContext {
            semi: r.semi(),
            m: (m1, m2, m3),
            clut: clut_base(r.clut, self.clut_rule),
        };
        let solid = !r.semi();
        // drawSprite: clip to the draw area, step U/V by whole texels.
        let (mut sx0, mut sy0) = (x0, y0);
        let (mut sx1, mut sy1) = (x0 + w, y0 + h);
        let mut u_start = i32::from(r.u);
        let mut v_start = i32::from(r.v);
        if sx0 < self.draw_x {
            u_start += self.draw_x - sx0;
            sx0 = self.draw_x;
        }
        if sy0 < self.draw_y {
            v_start += self.draw_y - sy0;
            sy0 = self.draw_y;
        }
        if sx1 > self.draw_w + 1 {
            sx1 = self.draw_w + 1;
        }
        if sy1 > self.draw_h + 1 {
            sy1 = self.draw_h + 1;
        }
        if sx0 >= sx1 || sy0 >= sy1 {
            return Ok(());
        }
        for row in sy0..sy1 {
            let pos_y = (v_start + (row - sy0)) << 16;
            let mut pos_x = u_start << 16;
            for col in sx0..sx1 {
                let c = self.sample(pos_x, pos_y, ctx.clut)?;
                self.write_flat(col, row, c, ctx, solid)?;
                pos_x += 0x10000;
            }
        }
        Ok(())
    }

    /// Untextured rectangle: impl::exec(Rect<…, Textured::No, …>) then SoftRenderer::drawRect with
    /// `BGR24to16(color)`. The opaque path stores the color; the semi-transparent path is
    /// PixelWriter<false, Flat, Default> (its packed pair equals two scalar writes for blend
    /// function 2), of which only blend function 2 (B - F, each channel clamped at 0, the mask
    /// bit of the result cleared) is covered: the one the task-011 trace shows.
    fn flat_rectangle(&mut self, r: &Rectangle) -> Result<(), GpuError> {
        let (w, h) = match r.size_selector() {
            0 => (i32::from(r.w & 0x3ff), i32::from(r.h & 0x1ff)),
            1 => (1, 1),
            2 => (8, 8),
            _ => (16, 16),
        };
        if w == 0 || h == 0 {
            return Ok(());
        }
        let x0 = i32::from(offset(r.x, self.offset_x));
        let y0 = i32::from(offset(r.y, self.offset_y));
        if x0 < -1024 || y0 < -1024 {
            return Err(GpuError::Unsupported {
                what: "rectangle needing the mod-2048 pixel wrap",
                value: 0,
            });
        }
        let (mut x0, mut y0, mut x1, mut y1) = (x0, y0, x0 + w, y0 + h);
        if y0 > y1
            || x0 > x1
            || x1 < self.draw_x
            || y1 < self.draw_y
            || x0 > self.draw_w
            || y0 > self.draw_h
        {
            return Ok(());
        }
        x1 = x1.min(self.draw_w + 1);
        y1 = y1.min(self.draw_h + 1);
        x0 = x0.max(self.draw_x);
        y0 = y0.max(self.draw_y);
        if y0 >= 512 || x0 >= 1024 {
            return Ok(());
        }
        x1 = x1.min(1024);
        y1 = y1.min(512);
        if x1 - x0 == 1 && y1 - y0 == 1 && x0 == 1020 && y0 == 511 {
            return Err(GpuError::Unsupported {
                what: "drawRect interlace hack pixel (1020, 511)",
                value: 0,
            });
        }
        let col = from_command_color(r.color);
        for row in y0..y1 {
            for x in x0..x1 {
                self.untextured_pixel(x, row, col, r.semi())?;
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------------------
    // Samplers (raster-state.h Sampler<Clut4|Clut8>::scalar) with a zero texture window: the
    // keep-mask 0xff wraps the texel coordinate mod 256, the offsets are 0.

    fn sample(&mut self, pos_x: i32, pos_y: i32, clut: i64) -> Result<u16, GpuError> {
        if self.texture_window != 0 {
            return Err(GpuError::Unsupported {
                what: "texture window",
                value: self.texture_window,
            });
        }
        let fx = i64::from((pos_x >> 16) & 0xff);
        let fy = i64::from((pos_y >> 16) & 0xff);
        let y_adj = (i64::from(self.text_addr_y) << 11) + (i64::from(self.text_addr_x) << 1);
        let idx = match self.text_depth {
            TexDepth::Clut8 => {
                let byte = (fy << 11) + y_adj + fx;
                let raw = self.vram.read_byte(byte, ReadPurpose::Texel)?;
                self.note_read(byte.div_euclid(2));
                i64::from(raw)
            }
            TexDepth::Clut4 => {
                let byte = (fy << 11) + y_adj + (fx >> 1);
                let raw = self.vram.read_byte(byte, ReadPurpose::Texel)?;
                self.note_read(byte.div_euclid(2));
                i64::from((raw >> ((fx & 1) << 2)) & 0xf)
            }
            TexDepth::Direct15 => {
                // Sampler<Direct15>::scalar: vram16[(fx + texBaseX) + ((fy + texBaseY) << 10)].
                let index =
                    (fx + i64::from(self.text_addr_x)) + ((fy + i64::from(self.text_addr_y)) << 10);
                let value = self.vram.read_linear(index, ReadPurpose::Texel)?;
                self.note_read(index);
                return Ok(value);
            }
        };
        if clut + idx >= UPPER_BANK && self.clut_rule == ClutRule::Emulator2MiBView {
            // vram16 rows 512..1023: the unfitted upper bank of the emulator's 2 MiB buffer.
            return Ok(0xFFFF);
        }
        let value = self.vram.read_linear(clut + idx, ReadPurpose::Clut)?;
        self.note_read(clut + idx);
        Ok(value)
    }

    // ---------------------------------------------------------------------------------------
    // Pixel writers.

    /// PixelWriter<true, Flat, Solid|Default>::scalar.
    fn write_flat(
        &mut self,
        x: i32,
        y: i32,
        color: u16,
        ctx: PolyContext,
        solid: bool,
    ) -> Result<(), GpuError> {
        if color == 0 {
            return Ok(());
        }
        let (m1, m2, m3) = ctx.m;
        let c = i32::from(color);
        let l = color & 0x8000;
        let (r, b, g) = if !solid && ctx.semi && color & 0x8000 != 0 {
            let dest = i32::from(self.vram.read_linear(linear(x, y), ReadPurpose::Blend)?);
            match self.abr {
                Abr::Half => {
                    let br = dest & 0x1f;
                    let bb = (dest >> 5) & 0x1f;
                    let bg = (dest >> 10) & 0x1f;
                    let fr = ((c & 0x1f) * m1) >> 7;
                    let fb = (((c >> 5) & 0x1f) * m2) >> 7;
                    let fg = (((c >> 10) & 0x1f) * m3) >> 7;
                    (
                        (br + fr) >> 1,
                        ((bb + fb) >> 1) << 5,
                        ((bg + fg) >> 1) << 10,
                    )
                }
                Abr::Add => (
                    (dest & 0x1f) + (((c & 0x1f) * m1) >> 7),
                    (dest & 0x3e0) + (((c & 0x3e0) * m2) >> 7),
                    (dest & 0x7c00) + (((c & 0x7c00) * m3) >> 7),
                ),
                // Scalar tail retains native-position fractions. The paired path below uses
                // right-aligned channels before subtraction, as the pinned source does.
                Abr::Subtract => (
                    ((dest & 0x1f) - (((c & 0x1f) * m1) >> 7)).max(0),
                    ((dest & 0x3e0) - (((c & 0x3e0) * m2) >> 7)).max(0),
                    ((dest & 0x7c00) - (((c & 0x7c00) * m3) >> 7)).max(0),
                ),
                Abr::AddQuarter => (
                    (dest & 0x1f) + ((((c & 0x1f) >> 2) * m1) >> 7),
                    (dest & 0x3e0) + ((((c & 0x3e0) >> 2) * m2) >> 7),
                    (dest & 0x7c00) + ((((c & 0x7c00) >> 2) * m3) >> 7),
                ),
            }
        } else {
            (
                ((c & 0x1f) * m1) >> 7,
                ((c & 0x3e0) * m2) >> 7,
                ((c & 0x7c00) * m3) >> 7,
            )
        };
        let r = if r & 0x7fff_ffe0 != 0 { 0x1f } else { r };
        let b = if b & 0x7fff_fc00 != 0 { 0x3e0 } else { b };
        let g = if g & 0x7fff_8000 != 0 { 0x7c00 } else { g };
        let out = u16::try_from((g & 0x7c00) | (b & 0x3e0) | (r & 0x1f)).unwrap_or(0) | l;
        self.draw(linear(x, y), out)
    }

    // Each lane of PixelWriter<true,Flat,Default>::packed for ABR2/3. Modulation
    // truncates right-aligned channels before subtraction; the scalar tail instead retains
    // native-position fractions. Keeping the two entry points is necessary at odd span ends.
    fn write_flat_pair_lane(
        &mut self,
        x: i32,
        y: i32,
        color: u16,
        ctx: PolyContext,
        solid: bool,
    ) -> Result<(), GpuError> {
        if !solid
            && ctx.semi
            && color & 0x8000 != 0
            && matches!(self.abr, Abr::Subtract | Abr::AddQuarter)
        {
            let dest = self.vram.read_linear(linear(x, y), ReadPurpose::Blend)?;
            let mut out = color & 0x8000;
            for (shift, factor) in [(0, ctx.m.0), (5, ctx.m.1), (10, ctx.m.2)] {
                let back = i32::from((dest >> shift) & 31);
                let front = i32::from((color >> shift) & 31);
                let channel = if self.abr == Abr::Subtract {
                    (back - ((front * factor) >> 7)).max(0)
                } else {
                    back + (((front >> 2) * factor) >> 7)
                };
                out |= (channel.min(31) as u16) << shift;
            }
            self.draw(linear(x, y), out)
        } else {
            self.write_flat(x, y, color, ctx, solid)
        }
    }

    /// getTextureTransColShadeDither + applyShadeDither + applyDither (uncached).
    #[allow(clippy::too_many_arguments)]
    fn write_gouraud_dither(
        &mut self,
        x: i32,
        y: i32,
        color: u16,
        m1: i32,
        m2: i32,
        m3: i32,
        semi: bool,
    ) -> Result<(), GpuError> {
        if color == 0 {
            return Ok(());
        }
        let c = i32::from(color);
        let m1 = ((c & 0x1f) * m1) >> 4;
        let m2 = (((c >> 5) & 0x1f) * m2) >> 4;
        let m3 = (((c >> 10) & 0x1f) * m3) >> 4;
        self.write_shade_dither(
            x,
            y,
            [m1, m2, m3],
            semi && color & 0x8000 != 0,
            color & 0x8000,
        )
    }

    // Shared applyShadeDither: textured input is modulated first; untextured input uses
    // the interpolated8-bit channels directly, including zero and subtractive blending.
    fn write_shade_dither(
        &mut self,
        x: i32,
        y: i32,
        channels: [i32; 3],
        semi: bool,
        sm: u16,
    ) -> Result<(), GpuError> {
        let [m1, m2, m3] = channels;
        let (mut r, mut b, mut g);
        if semi {
            let dest = i32::from(self.vram.read_linear(linear(x, y), ReadPurpose::Blend)?);
            r = (dest & 0x1f) << 3;
            b = ((dest >> 5) & 0x1f) << 3;
            g = ((dest >> 10) & 0x1f) << 3;
            match self.abr {
                Abr::Half => {
                    r = (r + m1) >> 1;
                    b = (b + m2) >> 1;
                    g = (g + m3) >> 1;
                }
                Abr::Add => {
                    r += m1;
                    b += m2;
                    g += m3;
                }
                Abr::Subtract => {
                    r = (r - m1).max(0);
                    b = (b - m2).max(0);
                    g = (g - m3).max(0);
                }
                Abr::AddQuarter => {
                    r += m1 >> 2;
                    b += m2 >> 2;
                    g += m3 >> 2;
                }
            }
        } else {
            r = m1;
            b = m2;
            g = m3;
        }
        if r & 0x7fff_ff00 != 0 {
            r = 0xff;
        }
        if b & 0x7fff_ff00 != 0 {
            b = 0xff;
        }
        if g & 0x7fff_ff00 != 0 {
            g = 0xff;
        }
        let index = usize::try_from(((y & 3) * 4) + (x & 3))
            .map_err(|_| GpuError::Internal("dither index"))?;
        let off = *DITHER
            .get(index)
            .ok_or(GpuError::Internal("dither table"))?;
        let r5 = (r + off).clamp(0, 0xff) >> 3;
        let b5 = (b + off).clamp(0, 0xff) >> 3;
        let g5 = (g + off).clamp(0, 0xff) >> 3;
        let out = u16::try_from((g5 << 10) | (b5 << 5) | r5).unwrap_or(0) | sm;
        self.draw(linear(x, y), out)
    }
}

#[derive(Clone, Copy, Debug)]
struct PolyContext {
    semi: bool,
    m: (i32, i32, i32),
    clut: i64,
}

fn sign11(v: u32) -> i16 {
    let low = i32::try_from(v & 0x7ff).unwrap_or(0);
    i16::try_from(if low & 0x400 != 0 { low - 0x800 } else { low }).unwrap_or(0)
}

/// SoftRenderer::offsetCoord: the sum is not wrapped.
fn offset(v: i16, off: i16) -> i16 {
    v.wrapping_add(off)
}

fn linear(x: i32, y: i32) -> i64 {
    (i64::from(y) << 10) + i64::from(x)
}

/// Linear index of row 512, the first row of the upper bank.
const UPPER_BANK: i64 = 512 << 10;

/// (clutY << 10) + clutX of a CLUT field under `rule`.
fn clut_base(field: u16, rule: ClutRule) -> i64 {
    let x = i64::from(field & 0x3f) * 16;
    let mask = match rule {
        ClutRule::Emulator2MiBView => 0x3ff,
        ClutRule::Retail9Bit => 0x1ff,
    };
    let y = i64::from((field >> 6) & mask);
    (y << 10) + x
}

/// Channel555::fromCommandColor.
fn from_command_color(rgb: u32) -> u16 {
    u16::try_from(
        ((rgb & 0x00f8_0000) >> 9) | ((rgb & 0x0000_f800) >> 6) | ((rgb & 0x0000_00f8) >> 3),
    )
    .unwrap_or(0)
}

/// checkCoord3/4: an edge longer than 1023 horizontally or 511 vertically drops the polygon; for a
/// quad the compared edges are 0-1, 1-3, 3-2, 2-0 and the diagonal 1-2.
fn culled(xy: &[(i16, i16)]) -> bool {
    let over = |a: usize, b: usize| -> bool {
        match (xy.get(a), xy.get(b)) {
            (Some(&(x0, y0)), Some(&(x1, y1))) => {
                (i32::from(x1) - i32::from(x0)).abs() >= 1024
                    || (i32::from(y1) - i32::from(y0)).abs() >= 512
            }
            _ => true,
        }
    };
    if xy.len() == 4 {
        over(0, 1) || over(1, 3) || over(3, 2) || over(2, 0) || over(1, 2)
    } else {
        over(0, 1) || over(1, 2) || over(2, 0)
    }
}

fn copy_unknown(error: GpuError) -> Result<Option<u16>, GpuError> {
    match error {
        GpuError::UnwrittenRead { .. } => Ok(None),
        error => Err(error),
    }
}
