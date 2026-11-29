//! Pinned PCSX-Redux176ab981 lines.cc, walker.h and untextured PixelWriter scalar.
//! Axis edges are inclusive; octant/zero-length clips use exclusive far bounds, as in that build.
use super::*;
use crate::Line;

impl Gpu {
    pub(super) fn flat_line(&mut self, line: &Line) -> Result<(), GpuError> {
        if ![0x40, 0x42].contains(&line.opcode) {
            return Err(GpuError::Unsupported {
                what: "simple flat line opcode",
                value: u32::from(line.opcode),
            });
        }
        self.check_drawing_rows()?;
        let [[x0, y0], [x1, y1]] = line
            .vertices
            .map(|[x, y]| [x.wrapping_add(self.offset_x), y.wrapping_add(self.offset_y)]);
        let [x0, y0, x1, y1] = [x0, y0, x1, y1].map(i32::from);
        if (x1 - x0).abs() >= 1024 || (y1 - y0).abs() >= 512 {
            return Ok(());
        }
        // The pinned dispatch draws the original coordinates before each eligible +2048 wrap.
        for (dx, dy, enabled) in [
            (0, 0, true),
            (2048, 0, x0.min(x1) < -1024),
            (0, 2048, y0.min(y1) < -1024),
            (2048, 2048, x0.min(x1) < -1024 && y0.min(y1) < -1024),
        ] {
            if enabled {
                self.line_segment(
                    [x0 + dx, y0 + dy, x1 + dx, y1 + dy],
                    line.color,
                    line.opcode == 0x42,
                )?;
            }
        }
        Ok(())
    }

    fn line_segment(
        &mut self,
        [mut x0, mut y0, mut x1, mut y1]: [i32; 4],
        rgb: u32,
        semi: bool,
    ) -> Result<(), GpuError> {
        if (x0 > self.draw_w && x1 > self.draw_w)
            || (y0 > self.draw_h && y1 > self.draw_h)
            || (x0 < self.draw_x && x1 < self.draw_x)
            || (y0 < self.draw_y && y1 < self.draw_y)
            || self.draw_y >= self.draw_h
            || self.draw_x >= self.draw_w
        {
            return Ok(());
        }
        let color = (((rgb >> 3) & 31) | ((rgb >> 6) & 0x3e0) | ((rgb >> 9) & 0x7c00)) as u16;
        if x0 == x1 && y0 == y1 {
            if x0 >= self.draw_x && x0 < self.draw_w && y0 >= self.draw_y && y0 < self.draw_h {
                self.untextured_pixel(x0, y0, color, semi)?;
            }
        } else if x0 == x1 {
            for y in y0.min(y1).max(self.draw_y)..=y0.max(y1).min(self.draw_h) {
                self.untextured_pixel(x0, y, color, semi)?;
            }
        } else if y0 == y1 {
            for x in x0.min(x1).max(self.draw_x)..=x0.max(x1).min(self.draw_w) {
                self.untextured_pixel(x, y0, color, semi)?;
            }
        } else {
            if x0 > x1 {
                std::mem::swap(&mut x0, &mut x1);
                std::mem::swap(&mut y0, &mut y1);
            }
            let dx = x1 - x0;
            let dy = (y1 - y0).abs();
            let sign = if y1 > y0 { 1 } else { -1 };
            let steep = dy > dx;
            let (mut d, major, diagonal, steps) = if steep {
                (2 * dx - dy, 2 * dx, 2 * (dx - dy), dy)
            } else {
                (3 * dy - dx, 2 * dy, 2 * (dy - dx), dx)
            };
            for step in 0..=steps {
                if x0 >= self.draw_x && x0 < self.draw_w && y0 >= self.draw_y && y0 < self.draw_h {
                    self.untextured_pixel(x0, y0, color, semi)?;
                }
                if step == steps {
                    break;
                }
                if d <= 0 {
                    d += major;
                } else {
                    d += diagonal;
                    if steep {
                        x0 += 1;
                    } else {
                        y0 += sign;
                    }
                }
                if steep {
                    y0 += sign;
                } else {
                    x0 += 1;
                }
            }
        }
        Ok(())
    }

    pub(super) fn untextured_pixel(
        &mut self,
        x: i32,
        y: i32,
        color: u16,
        semi: bool,
    ) -> Result<(), GpuError> {
        let output = if semi {
            let background = self.vram.read_linear(linear(x, y), ReadPurpose::Blend)?;
            let mut output = 0;
            for shift in [0, 5, 10] {
                let b = (background >> shift) & 31;
                let f = (color >> shift) & 31;
                let c = match self.abr {
                    Abr::Half => (b + f) >> 1,
                    Abr::Add => (b + f).min(31),
                    Abr::Subtract => b.saturating_sub(f),
                    Abr::AddQuarter => (b + (f >> 2)).min(31),
                };
                output |= c << shift;
            }
            output
        } else {
            color
        };
        self.draw(linear(x, y), output)
    }
}
