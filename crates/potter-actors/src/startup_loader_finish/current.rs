use super::*;
impl<O: Owner> Walk<'_, O> {
    fn excluded_previous(&mut self) -> Result<bool, ActorError> {
        if self.r(0x24D98, 0x844C0, 4)? & 0xFF_FF00 != 0x3_0100 {
            return Ok(false);
        }
        let level = self.r(0x24DB4, 0x844C4, 2)?;
        for i in 0..6 {
            if self.r(0x24DBC, 0x7CE4C + i, 1)? == level {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(super) fn save_previous(&mut self) -> Result<(), ActorError> {
        if self.r(0x27960, 0x844C0, 4)? & 0xFF_FF00 == 0x100 || self.excluded_previous()? {
            return Ok(());
        }
        let a = self.r(0x27988, 0x844C1, 1)?;
        let b = self.r(0x2798C, 0x844C2, 1)?;
        let c = self.r(0x27990, 0x844C4, 1)?;
        let d = self.r(0x27994, 0x844C3, 1)?;
        self.w(0x27998, 0x844CA, 1, a)?;
        self.w(0x2799C, 0x844CB, 1, b)?;
        self.w(0x279A0, 0x844CC, 1, c)?;
        self.w(0x279A4, 0x844CD, 1, d)
    }
    fn same_level(&mut self, a: u32, b: u32) -> Result<bool, ActorError> {
        if a == 0 {
            return Ok(true);
        }
        if self.r(0x17568, 0x7E4C4, 4)? != a {
            return Ok(false);
        }
        Ok(self.r(0x1757C, 0x80350, 4)? == b)
    }
    pub(super) fn save_level(&mut self, a: u32, b: u32) -> Result<(), ActorError> {
        if self.r(0x1759C, 0x7E4C4, 4)? == 0 {
            return Ok(());
        }
        if self.r(0x175B8, 0x844CC, 4)? & 0xFFFF_0000 == 0x0101_0000
            && self.r(0x175D0, 0x844D0, 1)? == 9
            && self.same_level(a, b)?
            && self.r(0x175F0, 0x844D1, 1)? == 0
        {
            return Ok(());
        }
        let a = self.r(0x17604, 0x7E4D0, 1)?;
        let b = self.r(0x1760C, 0x7E4C4, 1)?;
        let c = self.r(0x17614, 0x80350, 1)?;
        let d = self.r(0x1761C, 0x7F480, 1)?;
        self.w(0x17624, 0x844CE, 1, a)?;
        self.w(0x17628, 0x844CF, 1, b)?;
        self.w(0x1762C, 0x844D0, 1, c)?;
        self.w(0x17630, 0x844D1, 1, d)
    }
}
