//! Triangle edge walker of the PCSX-Redux 176ab981 soft renderer (`src/gpu/soft/polys.cc`:
//! `setupSections3`, `leftSection3`, `rightSection3`, `nextRow3`, the span seed of
//! `drawPoly3Raster`), for textured triangles, flat and gouraud.
//!
//! Positions are 16.16 fixed point; integer arithmetic follows the C++ source: `/` truncates
//! toward zero, `>>` on signed values is arithmetic, the per-row recompute uses 64-bit products.
//! Sums that the C++ code computes in 32-bit `int` use wrapping 32-bit arithmetic here.

/// One triangle vertex as the renderer receives it (after the drawing offset).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TriVertex {
    pub x: i16,
    pub y: i16,
    pub u: i16,
    pub v: i16,
    /// 24-bit command color (gouraud) or 0.
    pub rgb: i32,
}

#[derive(Clone, Copy, Debug, Default)]
struct SoftVertex {
    x: i32,
    y: i32,
    u: i32,
    v: i32,
    r: i32,
    g: i32,
    b: i32,
}

/// Walker state for one triangle; `HAS_RGB` selects the gouraud channels.
#[derive(Debug, Default)]
pub(crate) struct Walker {
    vtx: [SoftVertex; 3],
    left: [usize; 3],
    right: [usize; 3],
    left_section: i32,
    right_section: i32,
    left_h: i32,
    left_full_h: i32,
    right_h: i32,
    right_full_h: i32,
    pub left_x: i32,
    left_start_x: i32,
    left_diff_x: i32,
    pub left_u: i32,
    left_start_u: i32,
    left_diff_u: i32,
    pub left_v: i32,
    left_start_v: i32,
    left_diff_v: i32,
    pub left_r: i32,
    left_start_r: i32,
    left_diff_r: i32,
    pub left_g: i32,
    left_start_g: i32,
    left_diff_g: i32,
    pub left_b: i32,
    left_start_b: i32,
    left_diff_b: i32,
    pub right_x: i32,
    right_start_x: i32,
    right_diff_x: i32,
    pub delta_u: i32,
    pub delta_v: i32,
    pub delta_r: i32,
    pub delta_g: i32,
    pub delta_b: i32,
    pub y_min: i32,
    pub y_max: i32,
    has_rgb: bool,
}

fn shl10idiv(x: i32, y: i32) -> i32 {
    // `int64_t bi = x; bi <<= 10; return bi / y;` truncated back to int.
    let q = (i64::from(x) << 10) / i64::from(y);
    q as i32
}

fn row_value(start: i32, diff: i32, row: i32, full: i32) -> i32 {
    // start + (int64_t)diff * row / full, assigned to int.
    let v = i64::from(start) + i64::from(diff) * i64::from(row) / i64::from(full);
    v as i32
}

impl Walker {
    fn vertex(&self, i: usize) -> SoftVertex {
        self.vtx.get(i).copied().unwrap_or_default()
    }

    fn left_vertex(&self, section: i32) -> SoftVertex {
        let i = usize::try_from(section)
            .ok()
            .and_then(|s| self.left.get(s).copied())
            .unwrap_or(0);
        self.vertex(i)
    }

    fn right_vertex(&self, section: i32) -> SoftVertex {
        let i = usize::try_from(section)
            .ok()
            .and_then(|s| self.right.get(s).copied())
            .unwrap_or(0);
        self.vertex(i)
    }

    fn right_section3(&mut self) -> i32 {
        let v1 = self.right_vertex(self.right_section);
        let v2 = self.right_vertex(self.right_section - 1);
        let height = v2.y - v1.y;
        if height == 0 {
            return 0;
        }
        self.right_start_x = v1.x;
        self.right_diff_x = v2.x.wrapping_sub(v1.x);
        self.right_x = v1.x;
        self.right_full_h = height;
        self.right_h = height;
        height
    }

    fn left_section3(&mut self) -> i32 {
        let v1 = self.left_vertex(self.left_section);
        let v2 = self.left_vertex(self.left_section - 1);
        let height = v2.y - v1.y;
        if height == 0 {
            return 0;
        }
        self.left_start_x = v1.x;
        self.left_diff_x = v2.x.wrapping_sub(v1.x);
        self.left_x = v1.x;
        self.left_start_u = v1.u;
        self.left_diff_u = v2.u.wrapping_sub(v1.u);
        self.left_u = v1.u;
        self.left_start_v = v1.v;
        self.left_diff_v = v2.v.wrapping_sub(v1.v);
        self.left_v = v1.v;
        if self.has_rgb {
            self.left_start_r = v1.r;
            self.left_diff_r = v2.r.wrapping_sub(v1.r);
            self.left_r = v1.r;
            self.left_start_g = v1.g;
            self.left_diff_g = v2.g.wrapping_sub(v1.g);
            self.left_g = v1.g;
            self.left_start_b = v1.b;
            self.left_diff_b = v2.b.wrapping_sub(v1.b);
            self.left_b = v1.b;
        }
        self.left_full_h = height;
        self.left_h = height;
        height
    }

    /// Advances one row; true when the triangle is finished.
    pub(crate) fn next_row(&mut self) -> bool {
        self.left_h -= 1;
        if self.left_h <= 0 {
            self.left_section -= 1;
            if self.left_section <= 0 {
                return true;
            }
            if self.left_section3() <= 0 {
                return true;
            }
        } else {
            let row = self.left_full_h - self.left_h;
            let full = self.left_full_h;
            self.left_x = row_value(self.left_start_x, self.left_diff_x, row, full);
            // Truncated per-row step for U/V: start + row * (diff / height).
            self.left_u = (i64::from(self.left_start_u)
                + i64::from(row) * i64::from(self.left_diff_u / full))
                as i32;
            self.left_v = (i64::from(self.left_start_v)
                + i64::from(row) * i64::from(self.left_diff_v / full))
                as i32;
            if self.has_rgb {
                self.left_r = row_value(self.left_start_r, self.left_diff_r, row, full);
                self.left_g = row_value(self.left_start_g, self.left_diff_g, row, full);
                self.left_b = row_value(self.left_start_b, self.left_diff_b, row, full);
            }
        }
        self.right_h -= 1;
        if self.right_h <= 0 {
            self.right_section -= 1;
            if self.right_section <= 0 {
                return true;
            }
            if self.right_section3() <= 0 {
                return true;
            }
        } else {
            let row = self.right_full_h - self.right_h;
            self.right_x = row_value(
                self.right_start_x,
                self.right_diff_x,
                row,
                self.right_full_h,
            );
        }
        false
    }

    /// `setupSections3<true, HAS_RGB>`; `None` when the triangle draws nothing.
    pub(crate) fn setup(input: [TriVertex; 3], has_rgb: bool, draw_h: i32) -> Option<Self> {
        let mut w = Walker {
            has_rgb,
            ..Walker::default()
        };
        for (slot, iv) in w.vtx.iter_mut().zip(input.iter()) {
            let rgb = iv.rgb;
            *slot = SoftVertex {
                x: i32::from(iv.x) << 16,
                y: i32::from(iv.y),
                u: i32::from(iv.u) << 16,
                v: i32::from(iv.v) << 16,
                r: if has_rgb { rgb & 0x00ff_0000 } else { 0 },
                g: if has_rgb { (rgb << 8) & 0x00ff_0000 } else { 0 },
                b: if has_rgb {
                    (rgb << 16) & 0x00ff_0000
                } else {
                    0
                },
            };
        }
        // Sort the three vertex indices by y exactly as the C++ swaps do.
        let (mut i1, mut i2, mut i3) = (0usize, 1usize, 2usize);
        if w.vertex(i1).y > w.vertex(i2).y {
            std::mem::swap(&mut i1, &mut i2);
        }
        if w.vertex(i1).y > w.vertex(i3).y {
            std::mem::swap(&mut i1, &mut i3);
        }
        if w.vertex(i2).y > w.vertex(i3).y {
            std::mem::swap(&mut i2, &mut i3);
        }
        let (v1, v2, v3) = (w.vertex(i1), w.vertex(i2), w.vertex(i3));
        let height = v3.y - v1.y;
        if height == 0 {
            return None;
        }
        let temp = ((v2.y - v1.y) << 16) / height;
        let mut longest = temp
            .wrapping_mul((v3.x - v1.x) >> 16)
            .wrapping_add(v1.x.wrapping_sub(v2.x));
        if longest == 0 {
            return None;
        }
        if longest < 0 {
            w.right = [i3, i2, i1];
            w.right_section = 2;
            w.left = [i3, i1, 0];
            w.left_section = 1;
            if w.left_section3() <= 0 {
                return None;
            }
            if w.right_section3() <= 0 {
                w.right_section -= 1;
                if w.right_section3() <= 0 {
                    return None;
                }
            }
            if longest > -0x1000 {
                longest = -0x1000;
            }
        } else {
            w.left = [i3, i2, i1];
            w.left_section = 2;
            w.right = [i3, i1, 0];
            w.right_section = 1;
            if w.right_section3() <= 0 {
                return None;
            }
            if w.left_section3() <= 0 {
                w.left_section -= 1;
                if w.left_section3() <= 0 {
                    return None;
                }
            }
            if longest < 0x1000 {
                longest = 0x1000;
            }
        }
        w.y_min = v1.y;
        w.y_max = (v3.y - 1).min(draw_h);
        let delta = |a3: i32, a1: i32, a2: i32| -> i32 {
            shl10idiv(
                temp.wrapping_mul(a3.wrapping_sub(a1) >> 10)
                    .wrapping_add(a1.wrapping_sub(a2) << 6),
                longest,
            )
        };
        if has_rgb {
            w.delta_r = delta(v3.r, v1.r, v2.r);
            w.delta_g = delta(v3.g, v1.g, v2.g);
            w.delta_b = delta(v3.b, v1.b, v2.b);
        }
        w.delta_u = delta(v3.u, v1.u, v2.u);
        w.delta_v = delta(v3.v, v1.v, v2.v);
        Some(w)
    }

    /// The span seed of `drawPoly3Raster`: the channel at the row's left edge stepped to the first
    /// integer pixel, plus the 0x8000 half-LSB rounding bias.
    pub(crate) fn seed(&self, left_value: i32, dif: i32, xmin: i32) -> i32 {
        let step = ((i64::from(xmin << 16) - i64::from(self.left_x)) * i64::from(dif)) >> 16;
        left_value.wrapping_add(step as i32).wrapping_add(0x8000)
    }
}
