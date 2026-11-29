//! Card services on the retained sound/kernel clock; blocking source waits keep VBlank alive.
use super::*;
use crate::{
    effect_nodes::Store,
    memcard::{Card, Request},
};
impl NativeSound {
    fn format_card(&mut self) -> Result<u32, ActorError> {
        if self.card(|c| c.word(0x8B944))? != 0 {
            return Ok(u32::MAX);
        }
        //6D54C writes the fifteen directory frames, twenty bad-sector frames,
        //and frame zero last. Each request uses the same BIOS device and VBlank clock.
        for frame in (1..36).chain([0]) {
            let bytes = crate::memcard::format_frame(frame)?;
            self.card(|c| c.raw_write(frame, &bytes))?;
            self.card_wait_raw()?;
        }
        self.card(|c| c.raw_load())?;
        for _ in 0..8 {
            if self.card(|c| c.raw_loaded())? {
                return Ok(0);
            }
            self.services
                .advance_to_vblank(&mut self.table, self.inputs.io_budget)
                .map_err(|e| failure(e, None))?;
        }
        Err(failure("6D8B0 format directory reload timeout", None))
    }
    fn card<T>(
        &mut self,
        op: impl FnOnce(&mut Card) -> Result<T, ActorError>,
    ) -> Result<T, ActorError> {
        self.services
            .with_memcard(&mut self.table, op)
            .map_err(|e| failure(e, None))
    }
    fn card_wait_raw(&mut self) -> Result<Vec<u8>, ActorError> {
        for _ in 0..8 {
            if let Some(bytes) = self.card(|c| c.raw_result())? {
                return Ok(bytes);
            }
            self.services
                .advance_to_vblank(&mut self.table, self.inputs.io_budget)
                .map_err(|e| failure(e, None))?;
        }
        Err(failure("6D91C raw transfer timeout", None))
    }
    fn allocate_card_file(&mut self, name: &str, blocks: u32) -> Result<(), ActorError> {
        if blocks != 1 {
            return crate::unsupported("6D91C allocation other than one block");
        }
        self.card(|c| c.allocation_begin())?;
        let mut frames = Vec::new();
        for frame in 0..16 {
            self.card(|c| c.raw_read(frame))?;
            frames.push(self.card_wait_raw()?);
        }
        if frames.first().and_then(|f| f.get(..2)) != Some(b"MC") {
            return crate::unsupported("6D91C unformatted card");
        }
        //6DB54 traces allocated chains; the reached one-block allocator chooses
        //the first free A* entry and preserves all other directory sectors.
        let block = frames
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, f)| f.first().is_some_and(|v| v & 0xF0 == 0xA0))
            .map(|(i, _)| i)
            .ok_or_else(|| failure("6D91C full card", None))?;
        for f in frames.iter().skip(1) {
            if f.iter().fold(0, |a, b| a ^ b) != 0 {
                return crate::unsupported("6D91C corrupt directory");
            }
            if f.get(10..30)
                .is_some_and(|s| s.split(|b| *b == 0).next() == Some(name.as_bytes()))
            {
                return crate::unsupported("6D91C duplicate filename");
            }
        }
        let mut frame = [0u8; 128];
        *frame
            .first_mut()
            .ok_or_else(|| failure("directory", None))? = 0x51;
        frame
            .get_mut(4..8)
            .ok_or_else(|| failure("directory", None))?
            .copy_from_slice(&0x2000u32.to_le_bytes());
        frame
            .get_mut(8..10)
            .ok_or_else(|| failure("directory", None))?
            .fill(0xFF);
        if name.len() >= 20 {
            return crate::unsupported("6D91C filename length");
        }
        frame
            .get_mut(10..10 + name.len())
            .ok_or_else(|| failure("directory", None))?
            .copy_from_slice(name.as_bytes());
        let xor = frame.iter().fold(0, |a, b| a ^ b);
        *frame.last_mut().ok_or_else(|| failure("directory", None))? = xor;
        self.card(|c| c.raw_write(block as u32, &frame))?;
        self.card_wait_raw()?;
        self.card(|c| c.raw_load())?;
        for _ in 0..8 {
            if self.card(|c| c.raw_loaded())? {
                return Ok(());
            }
            self.services
                .advance_to_vblank(&mut self.table, self.inputs.io_budget)
                .map_err(|e| failure(e, None))?;
        }
        Err(failure("6DF58 directory reload timeout", None))
    }
    pub(crate) fn card_sync(
        &mut self,
        mode: u32,
        stores: &mut Vec<Store>,
    ) -> Result<u32, ActorError> {
        for _ in 0..1024 {
            let state = self.card(|c| {
                if mode == 0 && c.word(0x8B944)? != 0 && c.word(0x8B94C)? == 0 {
                    return Ok(None);
                }
                c.sync(mode, |s| stores.push(s)).map(Some)
            })?;
            stores.extend(self.card(|c| Ok(c.take_stores()))?);
            if let Some(state) = state {
                return Ok(state.0 as u32);
            }
            self.services
                .advance_to_vblank(&mut self.table, self.inputs.io_budget)
                .map_err(|e| failure(e, None))?;
        }
        Err(failure("65074 operation timeout", None))
    }
    pub(crate) fn card_operation(
        &mut self,
        request: Request,
        name: &str,
        payload: Option<Vec<u8>>,
        stores: &mut Vec<Store>,
    ) -> Result<u32, ActorError> {
        let result = match request {
            Request::Format => self.format_card(),
            Request::Word(address) => self.card(|c| c.word(address)),
            Request::Allocate { blocks, .. } => self.allocate_card_file(name, blocks).map(|()| 0),
            Request::State => self.card(|c| c.word(0x80208)),
            Request::GameState(value) => self.card(|c| {
                c.set_game_state(value);
                Ok(0)
            }),
            Request::Result => self.card(|c| c.word(0x8B938)),
            Request::Exist => self.card(|c| c.exist(0, |s| stores.push(s))),
            Request::Accept => self.card(|c| c.accept(0, |s| stores.push(s))),
            Request::Directory { destination, count } => {
                self.card(|c| c.directory(destination, count, |s| stores.push(s)))
            }
            Request::Open { mode, .. } => {
                self.card(|c| c.open_file(name, mode, |s| stores.push(s)))
            }
            Request::Close => self.card(|c| c.close_file(|s| stores.push(s))).map(|()| 0),
            Request::Transfer {
                buffer,
                offset,
                len,
                ..
            } => self.card(|c| c.transfer(buffer, offset, len, payload, |s| stores.push(s))),
            Request::Create { buffer, len, .. } => {
                if len != 0x2000 {
                    return crate::unsupported("64BE4 whole-file length");
                }
                self.card(|c| {
                    c.create_file(
                        name,
                        buffer,
                        payload.ok_or_else(|| failure("create payload", None))?,
                        |s| stores.push(s),
                    )
                })
            }
        };
        stores.extend(self.card(|c| Ok(c.take_stores()))?);
        result
    }
}
