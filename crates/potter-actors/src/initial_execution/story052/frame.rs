//! `14EBC..153F4`: page progression and source grid deformation.
use super::*;
impl Book<'_> {
    pub(super) fn advance(&mut self) -> Result<(), ActorError> {
        if self.r(0x14EC0, 0x7E154, 1)? != 0 {
            let backward = self.r(0x14F00, 0x7E157, 1)? != 0;
            if backward && self.r(0x14F7C, 0x7E14C, 2)? == 2048 {
                self.load(2, 0)?;
                self.w(0x14F98, 0x7E155, 1, 0)?;
            }
            let p = self.r(0x14F28, 0x7E14C, 2)? as i16 as i32;
            let next = if self.r(0x14F14, 0x7E156, 1)? != 0 {
                if backward {
                    p.wrapping_sub(64)
                } else {
                    p.wrapping_add(64)
                }
            } else if backward {
                p.wrapping_sub(4).wrapping_sub(p / 10)
            } else {
                p.wrapping_add(4).wrapping_add(p / 10)
            };
            self.w(
                if backward {
                    0x15004
                } else if self.r(0x14F14, 0x7E156, 1)? != 0 {
                    0x14F38
                } else {
                    0x15004
                },
                0x7E14C,
                2,
                next as u32,
            )?;
        }
        if self.r(0x1500C, 0x7E157, 1)? == 0 {
            if self.r(0x15014, 0x7E14C, 2)? != 0 && (self.r(0x1502C, 0x7E14E, 2)? as i16) < 224 {
                let v = self.r(0x15034, 0x7E14E, 2)?.wrapping_add(28);
                self.w(0x15048, 0x7E14E, 2, v)?;
            }
            if (self.r(0x15050, 0x7E14C, 2)? as i16) > 1536 && self.r(0x15068, 0x7E150, 2)? != 0 {
                self.w(0x1507C, 0x7E152, 2, 224)?;
            }
            if (self.r(0x15084, 0x7E14C, 2)? as i16) > 2048 {
                let copy = self.r(0x1509C, 0x7E155, 1)? == 1;
                self.w(0x150A4, 0x7E14C, 2, 2048)?;
                self.w(0x150B0, 0x7E156, 1, 0)?;
                if copy {
                    self.vm
                        .execute_graphics(self.world, Operation::DrawSync(0))?;
                    self.vm.execute_graphics(
                        self.world,
                        Operation::MoveImage {
                            rectangle: Rectangle::Local([768, 256, 256, 256]),
                            x: 768,
                            y: 0,
                        },
                    )?;
                    self.vm
                        .execute_graphics(self.world, Operation::DrawSync(0))?;
                    self.w(0x150D0, 0x7E155, 1, 0)?;
                    if self.r(0x150C8, 0x7E150, 2)? != 0 {
                        self.w(0x150E0, 0x7E152, 2, 224)?;
                    }
                    self.w(0x150EC, 0x7E150, 2, 224)?;
                    self.w(0x150F4, 0x7E14C, 2, 0)?;
                    self.w(0x150FC, 0x7E154, 1, 0)?;
                }
            }
        }
        if self.r(0x15104, 0x7E157, 1)? == 1 {
            if self.r(0x15118, 0x7E156, 1)? != 0
                && (self.r(0x1512C, 0x7E14C, 2)? as i16) < 800
                && self.r(0x15144, 0x7E14E, 2)? != 0
            {
                let n = (self.r(0x1514C, 0x7E14E, 2)? as i16).wrapping_sub(20);
                self.w(0x1515C, 0x7E14E, 2, n as u32)?;
                if n < 0 {
                    self.w(0x15170, 0x7E14E, 2, 0)?;
                }
            }
            if (self.r(0x15178, 0x7E14C, 2)? as i16) < 0 {
                let finish = self.r(0x1518C, 0x7E156, 1)? != 0;
                self.w(0x15194, 0x7E14C, 2, 0)?;
                self.w(0x1519C, 0x7E154, 1, 0)?;
                self.w(0x151A4, 0x7E155, 1, 0)?;
                if finish {
                    self.initialize(1)?;
                    self.w(0x151BC, 0x7E158, 1, 0)?;
                    self.w(0x151C4, 0x7E159, 1, 0)?;
                }
            }
        }
        let base = self.r(0x14ED0, 0x7E4BC, 4)?;
        let angle = self.r(0x151D4, 0x7E14C, 2)? as i16 as i32;
        let special = self.r(0x151CC, 0x7E156, 1)? != 0;
        for row in 0..13u32 {
            let (mut a, mut b, mut x, mut y) = (angle, angle, 0i32, 0i32);
            for col in 0..33u32 {
                let p = base.wrapping_add((row * 33 + col) * 8);
                if col > 16 {
                    if special {
                        let n = col as i32 - 16;
                        x = (self.world.tables.cos(angle) >> 5).wrapping_mul(n);
                        y = (self.world.tables.sin(angle) >> 6).wrapping_mul(n);
                    } else {
                        let sine = self.world.tables.sin(a);
                        a = a.wrapping_add(angle);
                        x = x.wrapping_add(self.world.tables.cos(b) >> 5);
                        b = b.wrapping_add(angle);
                        // Signed division by104 from the source multiply-high sequence.
                        y = y.wrapping_add((sine / 104) as i16 as i32).max(0);
                        b = b.min(2048);
                        a = a.min(2500);
                    }
                    self.w(if special { 0x15234 } else { 0x15338 }, p, 2, x as u32)?;
                    self.w(if special { 0x15250 } else { 0x1533C }, p + 2, 2, y as u32)?;
                    if !special {
                        let amount = self.r(0x15350, 0x7E150, 2)? as i16 as i32;
                        let minimum = self.curve(x as i16 as i32)?.wrapping_mul(amount) >> 12;
                        if (y as i16 as i32) < minimum {
                            self.w(0x15378, p + 2, 2, minimum as u32)?;
                        }
                    }
                } else if !special {
                    let x = self.r(0x1537C, p, 2)? as i16 as i32;
                    let amount = self.r(0x1538C, 0x7E152, 2)? as i16 as i32;
                    let y = self.curve(x)?.wrapping_mul(amount) >> 12;
                    self.w(0x153A0, p + 2, 2, y as u32)?;
                }
            }
        }
        Ok(())
    }
}
