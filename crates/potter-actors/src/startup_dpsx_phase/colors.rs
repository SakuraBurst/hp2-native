use super::*;
impl<O: Owner> Walk<'_, O> {
    pub(super) fn colors(&mut self) -> Result<(), ActorError> {
        self.w(0x18B20, 0x7DFF4, 100)?;
        let lights = self.r(0x18B24, self.cursor)?;
        let flags = self.r(0x18B28, 0x7DFC4)?;
        self.cursor = add(self.cursor, 4);
        self.w(0x18B34, 0x802B8, self.cursor)?;
        self.cursor = add(self.cursor, mul(lights, 32));
        self.w(0x18B48, 0x7F3DC, lights)?;
        if flags & 0x8000 == 0 {
            return Ok(());
        }
        self.w(0x18B5C, add(self.world, 0x54), self.cursor)?;
        let entries = if flags & 0x10000000 != 0 {
            let extras = self.h(0x18B60, add(self.world, 0x1A))?;
            add(extras, self.r(0x18B64, self.world)?)
        } else {
            self.r(0x18B70, self.world)?
        };
        self.cursor = add(self.cursor, mul(entries, 4));
        let mut elements = self.r(0x18B80, self.world)?;
        let mut index = 0;
        if elements != 0 {
            let meshes = self.r(0x18B94, 0x7F1D0)?;
            while index < elements {
                let table = self.r(0x18B98, add(self.world, 0x54))?;
                let address = add(table, mul(index, 4));
                let count = self.r(0x18BA4, address)?;
                if count != 0 {
                    self.w(0x18BB4, address, self.cursor)?;
                    let indices = self.r(0x18BB8, add(self.world, 0x4C))?;
                    let mesh = self.r(0x18BC4, add(indices, mul(index, 4)))?;
                    let vertices = self.r(0x18BE4, add(add(meshes, mul(mesh, 0x68)), 0x48))?;
                    self.cursor = add(self.cursor, mul(vertices, mul(count, 4)));
                }
                elements = self.r(0x18BF8, self.world)?;
                index = add(index, 1);
            }
        }
        if self.r(0x18C0C, 0x7DFC4)? & 0x10000000 == 0 {
            return Ok(());
        }
        let mut extras = self.h(0x18C20, add(self.world, 0x1A))?;
        if extras == 0 {
            return Ok(());
        }
        let meshes = self.r(0x18C34, 0x7F1D0)?;
        let mut extra = 0;
        while extra < extras {
            let table = self.r(0x18C3C, add(self.world, 0x54))?;
            let address = add(table, mul(index, 4));
            let count = self.r(0x18C48, address)?;
            if count != 0 {
                self.w(0x18C58, address, self.cursor)?;
                let records = self.r(0x18C5C, add(self.world, 0x50))?;
                let mesh = self.r(0x18C68, add(add(records, mul(extra, 24)), 0x10))?;
                let vertices = self.r(0x18C88, add(add(meshes, mul(mesh, 0x68)), 0x48))?;
                self.cursor = add(self.cursor, mul(vertices, mul(count, 4)));
            }
            index = add(index, 1);
            extras = self.h(0x18CA0, add(self.world, 0x1A))?;
            extra = add(extra, 1);
        }
        Ok(())
    }
}
