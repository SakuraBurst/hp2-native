use super::*;

impl<O: Owner> Walk<'_, O> {
    pub(super) fn world(&mut self) -> Result<(), ActorError> {
        let flags = self.r(0x18618, 0x7DFC4)?;
        self.w(0x18620, 0x7DFF4, 84)?;
        let units = if flags & 4 != 0 {
            self.take(0x18630)?
        } else {
            8
        };
        self.w(0x18638, 0x7DFC0, units)?;
        let flags = self.r(0x1863C, 0x7DFC4)?;
        let records = if flags & 0x10 != 0 {
            self.take(0x18650)?
        } else {
            200
        };
        self.w(0x18658, 0x7DFF0, records)?;
        let units = self.r(0x1865C, 0x7DFC0)?;
        self.w(0x18668, 0x7DFC0, units.wrapping_shl(10))?;
        if self.take(0x1866C)? == 0 {
            return Ok(());
        }
        let words = self.r(0x1867C, self.cursor)?;
        let table = add(self.cursor, 4);
        self.world = add(table, mul(words, 4));
        let cells = self.r(0x1868C, add(self.world, 0xC))?;
        self.cursor = add(self.world, 0x98);
        self.w(0x18694, add(self.world, 0x28), table)?;
        self.w(0x18698, add(self.world, 0x40), self.cursor)?;
        self.cursor = add(self.cursor, mul(cells, 4));
        let stamps = self.alloc(0x186A4, mul(cells, 2))?;
        let mut cells = self.r(0x186AC, add(self.world, 0xC))?;
        self.w(0x186B4, 0x80354, stamps)?;
        let mut index = 0;
        while index < cells {
            self.sh(0x186C4, add(stamps, mul(index, 2)), 0)?;
            cells = self.r(0x186C8, add(self.world, 0xC))?;
            index = add(index, 1);
        }
        let elements = self.r(0x186DC, self.world)?;
        let mut cells = self.r(0x186E0, add(self.world, 0xC))?;
        self.sh(0x186EC, 0x7DC54, 0)?;
        self.w(0x186F0, add(self.world, 0x44), self.cursor)?;
        self.cursor = add(self.cursor, mul(elements, 8));
        let mut index = 0;
        while index < cells {
            let table = self.r(0x18704, add(self.world, 0x40))?;
            let address = add(table, mul(index, 4));
            let offset = self.r(0x18710, address)?;
            if offset == u32::MAX {
                self.w(0x18724, address, 0)?;
            } else {
                let nodes = self.r(0x18728, add(self.world, 0x44))?;
                self.w(0x18734, address, add(offset, nodes))?;
            }
            cells = self.r(0x18738, add(self.world, 0xC))?;
            index = add(index, 1);
        }
        let mut elements = self.r(0x1874C, self.world)?;
        let mut index = 0;
        while index < elements {
            let nodes = self.r(0x18760, add(self.world, 0x44))?;
            let address = add(add(nodes, mul(index, 8)), 4);
            let offset = self.r(0x1876C, address)?;
            self.w(
                if offset == u32::MAX { 0x18780 } else { 0x18784 },
                address,
                if offset == u32::MAX {
                    0
                } else {
                    add(offset, nodes)
                },
            )?;
            elements = self.r(0x18788, self.world)?;
            index = add(index, 1);
        }
        let flags = self.r(0x1879C, 0x7DFC4)?;
        if flags & 0x1000 != 0 {
            self.w(0x187B0, 0x7DFFC, self.cursor)?;
            self.cursor = add(self.cursor, 0x100);
            let words = self.take(0x187B8)?;
            self.w(0x187C0, add(self.world, 0x48), self.cursor)?;
            self.cursor = add(self.cursor, mul(words, 4));
        } else {
            let elements = self.r(0x187CC, self.world)?;
            self.w(0x187D0, add(self.world, 0x48), self.cursor)?;
            self.cursor = add(self.cursor, mul(elements, 8));
        }
        if self.r(0x187E0, self.cursor)? == 0x777666 {
            let width = self.r(0x187F0, add(self.world, 0x10))?;
            let height = self.r(0x187F4, add(self.world, 0x14))?;
            self.cursor = add(self.cursor, 4);
            self.w(0x18804, 0x7DFDC, self.cursor)?;
            self.cursor = add(self.cursor, mul(mul(width, height) >> 1, 4));
        } else {
            self.w(0x1881C, 0x7DFDC, 0)?;
        }
        let elements = self.r(0x18820, self.world)?;
        let mut environment_count = self.h(0x18824, add(self.world, 0x18))?;
        self.w(0x1882C, add(self.world, 0x3C), self.cursor)?;
        self.cursor = add(self.cursor, mul(elements, 24));
        self.w(0x18844, add(self.world, 0x4C), self.cursor)?;
        self.cursor = add(self.cursor, mul(elements, 4));
        self.w(0x18860, add(self.world, 0x1C), self.cursor)?;
        self.cursor = add(self.cursor, mul(environment_count, 84));
        if environment_count != 0 {
            let base = self.r(0x18870, 0x7E0FC)?;
            let mut index = 0;
            while index < environment_count {
                let table = self.r(0x18878, add(self.world, 0x1C))?;
                let address = add(table, mul(index, 84));
                if self.h(0x18884, add(address, 0x1E))? & 8 != 0 {
                    self.w(0x1889C, 0x7E0F8, address)?;
                }
                let table = self.r(0x188A0, add(self.world, 0x1C))?;
                let address = add(add(table, mul(index, 84)), 0x24);
                let script = self.r(0x188AC, address)?;
                if script != 0 {
                    self.w(0x188BC, address, add(script, base))?;
                }
                environment_count = self.h(0x188C0, add(self.world, 0x18))?;
                index = add(index, 1);
            }
        }
        self.c(0x188D4, Operation::Environment(0))?;
        let paths = self.r(0x188DC, add(self.world, 0x20))?;
        self.w(0x188E0, add(self.world, 0x24), self.cursor)?;
        let objects = self.h(0x188F0, add(self.world, 4))?;
        self.cursor = add(self.cursor, mul(paths, 36));
        self.w(0x188F8, add(self.world, 0x30), self.cursor)?;
        self.cursor = add(self.cursor, mul(objects, 64));
        let flags = self.r(0x18904, 0x7DFC4)?;
        if flags & 0x800000 == 0 {
            let elements = self.r(0x18918, self.world)?;
            self.cursor = add(self.cursor, mul(elements, 64));
        }
        if flags & 0x10000 != 0 {
            let mut extras = self.h(0x1893C, add(self.world, 0x1A))?;
            let table = self.cursor;
            self.w(0x18944, add(self.world, 0x50), self.cursor)?;
            self.cursor = add(self.cursor, mul(extras, 24));
            let mut index = 0;
            while index < extras {
                let address = add(add(table, mul(index, 24)), 0x14);
                let offset = self.r(0x18960, address)?;
                let meshes = self.r(0x18964, add(self.world, 0x4C))?;
                self.w(0x18970, address, add(offset, meshes))?;
                extras = self.h(0x18974, add(self.world, 0x1A))?;
                index = add(index, 1);
            }
            self.c(0x18988, Operation::ElementWords(self.world))?;
        }
        self.object_records()?;
        self.path_records()
    }
    fn object_records(&mut self) -> Result<(), ActorError> {
        let mut objects = self.h(0x18990, add(self.world, 4))?;
        if objects == 0 {
            return Ok(());
        }
        let base = self.r(0x189A4, 0x7E0FC)?;
        let mut index = 0;
        while index < objects {
            let table = self.r(0x189B0, add(self.world, 0x30))?;
            let address = add(add(table, mul(index, 64)), 0x18);
            let offset = self.r(0x189BC, address)?;
            self.w(0x189C8, address, add(offset, base))?;
            let table = self.r(0x189CC, add(self.world, 0x30))?;
            let address = add(add(table, mul(index, 64)), 0x34);
            let offset = self.r(0x189D8, address)?;
            if offset == u32::MAX {
                self.w(0x189EC, address, 0)?;
            } else {
                let nodes = self.r(0x189F0, add(self.world, 0x24))?;
                self.w(0x189FC, address, add(offset, nodes))?;
            }
            let table = self.r(0x18A00, add(self.world, 0x30))?;
            let address = add(add(table, mul(index, 64)), 0x20);
            let offset = self.r(0x18A0C, address)?;
            if offset == u32::MAX {
                self.w(0x18A20, address, 0)?;
            } else {
                let words = self.r(0x18A24, add(self.world, 0x28))?;
                self.w(0x18A30, address, add(offset, words))?;
            }
            objects = self.h(0x18A34, add(self.world, 4))?;
            index = add(index, 1);
        }
        Ok(())
    }
    fn path_records(&mut self) -> Result<(), ActorError> {
        let mut count = self.r(0x18A48, add(self.world, 0x20))?;
        let table = self.r(0x18A4C, add(self.world, 0x24))?;
        let mut index = 0;
        while index < count {
            let address = add(table, mul(index, 36));
            if self.chain != 0 {
                self.w(0x18A70, add(address, 4), self.chain)?;
            }
            if self.r(0x18A74, address)? != 0 {
                self.w(0x18A84, address, add(table, mul(add(index, 1), 36)))?;
                self.chain = address;
            } else {
                self.chain = 0;
            }
            count = self.r(0x18A98, add(self.world, 0x20))?;
            index = add(index, 1);
        }
        let mut objects = self.h(0x18AAC, add(self.world, 4))?;
        let mut index = 0;
        while index < objects {
            let table = self.r(0x18AC0, add(self.world, 0x30))?;
            let address = add(add(table, mul(index, 64)), 0x34);
            if self.r(0x18ACC, address)? != 0 {
                let mut link = address;
                loop {
                    link = self.r(0x18AE0, link)?;
                    if self.r(0x18AE8, link)? == 0 {
                        break;
                    }
                }
                let table = self.r(0x18AF8, add(self.world, 0x30))?;
                self.w(0x18B04, add(add(table, mul(index, 64)), 0x38), link)?;
            }
            objects = self.h(0x18B08, add(self.world, 4))?;
            index = add(index, 1);
        }
        Ok(())
    }
}
