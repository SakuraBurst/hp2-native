//! Source-proven card-present libmcrd tasks, including nested 6CB40 contexts.
use super::*;
use crate::memcard_device::{Class, Device};
#[derive(Default)]
pub(super) struct External {
    pub(super) device: Device,
    pub(super) active: bool,
    payload: Vec<u8>,
    read_target: Option<u32>,
    raw: Vec<u8>,
    pub(super) stores: Vec<Store>,
}
impl hp2_checkpoint::Snapshot for External {
    fn encode(&self, e: &mut hp2_checkpoint::Encoder) -> Result<(), hp2_checkpoint::Error> {
        if self.active
            || self.read_target.is_some()
            || !self.stores.is_empty()
            || !self.raw.is_empty()
        {
            return Err(hp2_checkpoint::Error::new("libmcrd operation in flight"));
        }
        self.device.encode(e)
    }
    fn decode(_: &mut hp2_checkpoint::Decoder<'_>) -> Result<Self, hp2_checkpoint::Error> {
        Ok(Self::default())
    }
}
impl Card {
    /// Drains completed guest writes from BIOS reads and game callbacks.
    pub fn take_stores(&mut self) -> Vec<Store> {
        std::mem::take(&mut self.external.stores)
    }
    /// Updates the source game-owned callback state without changing any other driver word.
    pub fn set_game_state(&mut self, value: u32) {
        self.words.insert(0x80208, value);
    }
    /// Actual slot-one device; inserting a card does not restore any guest memory.
    pub fn device(&self) -> &Device {
        &self.external.device
    }
    /// Inserts an external card file after startup preparation or reset.
    pub fn attach_file(&mut self, path: &std::path::Path) -> Result<(), ActorError> {
        if self.word(B)? != 0 {
            return crate::unsupported("attach during libmcrd operation");
        }
        self.external.device.attach_file(path)
    }
    /// Delivers BIOS completions before the source VBlank task sweep.
    pub fn deliver_device(&mut self, mut emit: impl FnMut(Store)) -> Result<(), ActorError> {
        if let Some(event) = self.external.device.vblank()? {
            let (base, pc) = match event.class {
                Class::Software => (0x8BCE0, 0x6CC48),
                Class::Hardware => (0x8BCF0, 0x6CC98),
            };
            let i = match event.spec {
                4 => 0,
                0x8000 => 1,
                0x100 => 2,
                0x2000 => 3,
                _ => return crate::unsupported("card BIOS event"),
            };
            self.put(pc + i * 20, base + i * 4, 1, &mut emit);
            if !event.bytes.is_empty() {
                if let Some(target) = self.external.read_target.take() {
                    for (i, b) in event.bytes.into_iter().enumerate() {
                        let store = Store {
                            pc: 0x6D27C,
                            address: target + i as u32,
                            width: 1,
                            value: u32::from(b),
                        };
                        self.external.stores.push(store);
                        emit(store);
                    }
                } else {
                    self.external.raw = event.bytes;
                }
            }
        }
        Ok(())
    }
    fn push_task(&mut self, task: u32, emit: &mut impl FnMut(Store)) -> Result<(), ActorError> {
        let depth = self.word(0x79C6C)?.wrapping_add(1);
        if depth >= 4 {
            return crate::unsupported("libmcrd task stack overflow");
        }
        self.put(0x6CB8C, 0x79C6C, depth, emit);
        self.put(0x6CB98, 0x8BCB0 + depth * 4, task, emit);
        for i in 0..4 {
            self.put(0x6CB9C, 0x8BC7C + depth * 16 - i * 4, 0, emit);
        }
        self.external.active = true;
        Ok(())
    }
    fn start_task(
        &mut self,
        command: u32,
        task: u32,
        pc: u32,
        emit: &mut impl FnMut(Store),
    ) -> Result<u32, ActorError> {
        if self.word(B)? as i32 > 0 {
            return Ok(0);
        }
        self.put(pc, B, command, emit);
        self.put(pc + 4, B + 4, 0, emit);
        self.put(pc + 8, B + 8, 0, emit);
        self.push_task(task, emit)?;
        Ok(1)
    }
    /// Source6423C: schedule MemCardAccept for slot one.
    pub fn accept(&mut self, channel: u32, mut emit: impl FnMut(Store)) -> Result<u32, ActorError> {
        if channel != 0 {
            return crate::unsupported("MemCardAccept channel");
        }
        let r = self.start_task(2, 0x642A4, 0x64268, &mut emit)?;
        if r != 0 {
            self.put(0x64278, B + 0x10, channel, &mut emit);
        }
        Ok(r)
    }
    fn consume_flags(
        &mut self,
        hardware: bool,
        emit: &mut impl FnMut(Store),
    ) -> Result<Option<u32>, ActorError> {
        let base = if hardware { 0x8BCF0 } else { 0x8BCE0 };
        let mut flags = 0;
        for i in 0..4 {
            flags |= u32::from(self.word(base + i * 4)? != 0) << i;
        }
        if flags == 0 {
            return Ok(None);
        }
        //6CFC4/6D09C reset only their selected class.
        let pcs = if hardware {
            [0x6D160, 0x6D14C, 0x6D13C, 0x6D12C]
        } else {
            [0x6D088, 0x6D074, 0x6D064, 0x6D054]
        };
        for i in (0..4).rev() {
            self.put(
                pcs.get(i).copied().unwrap_or(0),
                base + i as u32 * 4,
                0,
                emit,
            );
        }
        Ok(Some(flags >> 1))
    }
    fn result(code: u32) -> u32 {
        match code {
            0 => 0,
            1 => 2,
            2 => 1,
            4 => 3,
            x => x | 0x8000,
        }
    }
    fn test_write(&mut self, emit: &mut impl FnMut(Store)) -> Result<(), ActorError> {
        self.clear_events(emit);
        self.external.device.new_card();
        self.external
            .device
            .write_frame(0, 63, &crate::memcard_device::bios_test_frame())
    }
    fn exist_task(
        &mut self,
        ctx: u32,
        step: u32,
        emit: &mut impl FnMut(Store),
    ) -> Result<bool, ActorError> {
        match step {
            0 | 10 => {
                if step == 0 {
                    self.put(0x63F88, 0x8B918, 0, emit);
                    self.put(0x63F90, 0x8B914, 0, emit);
                    if let Some(v) = self.words.get(&(B + 0x50)).copied() {
                        self.put(0x63FB8, 0x754F4, v, emit);
                    }
                    self.put(0x63FB0, B + 0x50, 0, emit);
                }
                self.clear_events(emit);
                self.external.device.info(0)?;
                self.info_calls = self.info_calls.wrapping_add(1);
                self.put(0x63FE4, ctx, 11, emit);
            }
            11 => {
                if let Some(code) = self.consume_flags(false, emit)? {
                    self.put(0x64018, 0x8B918, code, emit);
                    let counter = self.word(B + 0x48)?;
                    self.put(0x64034, 0x754F8, counter, emit);
                    match code {
                        0 => {
                            if self.word(B + 0xC)? & 1 == 0 {
                                self.put(0x64100, 0x8B918, 4, emit);
                            }
                            self.put(0x64110, B + 0x48, 0, emit);
                            self.put(0x64154, B + 4, Self::result(self.word(0x8B918)?), emit);
                            return Ok(true);
                        }
                        4 => {
                            if counter == 0 && self.words.get(&0x754F4).is_some_and(|v| *v < 128) {
                                self.test_write(emit)?;
                                self.put(0x640A4, ctx, 21, emit);
                            } else {
                                self.put(0x640D0, B + 0x48, 1, emit);
                                self.put(0x640E4, B + 4, 3, emit);
                                return Ok(true);
                            }
                        }
                        _ => return crate::unsupported(format!("63F20 present result {code:#x}")),
                    }
                }
            }
            21 => {
                if self.consume_flags(true, emit)?.is_some() {
                    self.put(0x6420C, ctx, 0, emit);
                }
            }
            _ => return crate::unsupported(format!("63F20 present step {step:#x}")),
        }
        Ok(false)
    }
    fn accept_task(
        &mut self,
        ctx: u32,
        step: u32,
        emit: &mut impl FnMut(Store),
    ) -> Result<bool, ActorError> {
        match step {
            0 => {
                for (pc, a) in [
                    (0x642E8, 0x8B920),
                    (0x642F0, 0x8B924),
                    (0x642F8, 0x8B91C),
                    (0x64300, 0x8B92C),
                    (0x64308, 0x8B928),
                ] {
                    self.put(pc, a, 0, emit);
                }
                self.put(0x64530, ctx, 10, emit);
                self.push_task(0x63F20, emit)?;
            }
            10 => match self.word(B + 4)? {
                0 => self.put(0x64530, ctx, 30, emit),
                3 => {
                    self.put(0x64378, 0x8B92C, 1, emit);
                    self.put(0x64388, B + 0xC, self.word(B + 0xC)? | 1, emit);
                    self.test_write(emit)?;
                    self.put(0x64530, ctx, 21, emit);
                }
                x => return crate::unsupported(format!("642A4 nested result {x:#x}")),
            },
            21 | 30 => {
                if step == 21 && self.consume_flags(true, emit)?.is_none() {
                    return Ok(false);
                }
                self.clear_events(emit);
                self.external.device.load(0)?;
                self.put(0x64530, ctx, 31, emit);
            }
            31 => {
                if let Some(code) = self.consume_flags(false, emit)? {
                    self.put(0x6440C, 0x8B928, code, emit);
                    if code == 4 {
                        self.clear_events(emit);
                        self.external.device.info(0)?;
                        self.info_calls = self.info_calls.wrapping_add(1);
                        self.put(0x64530, ctx, 50, emit);
                        return Ok(false);
                    }
                    if code != 0 {
                        return crate::unsupported(format!("642A4 load result {code:#x}"));
                    }
                    let result = if self.word(0x8B92C)? != 0 { 3 } else { 0 };
                    self.put(0x6446C, B + 4, result, emit);
                    return Ok(true);
                }
            }
            50 => {
                if let Some(code) = self.consume_flags(false, emit)? {
                    self.put(0x6450C, 0x8B928, code, emit);
                    if code == 0 {
                        self.put(0x64524, B + 4, 4, emit);
                        return Ok(true);
                    }
                    self.put(0x64530, ctx, 1, emit);
                }
            }
            _ => return crate::unsupported(format!("642A4 step {step:#x}")),
        }
        Ok(false)
    }
    pub(super) fn vblank_present(
        &mut self,
        emit: &mut impl FnMut(Store),
    ) -> Result<(), ActorError> {
        let depth = self.word(0x79C6C)?;
        if depth != u32::MAX {
            let ctx = 0x8BC70 + depth * 16;
            let task = self.word(0x8BCB0 + depth * 4)?;
            let step = self.word(ctx)?;
            let done = match task {
                0x63F20 => self.exist_task(ctx, step, emit)?,
                0x642A4 => self.accept_task(ctx, step, emit)?,
                0x647D0 | 0x64A38 => self.transfer_task(ctx, step, task == 0x64A38, emit)?,
                0x64CFC => self.create_task(ctx, step, emit)?,
                _ => return crate::unsupported(format!("libmcrd task {task:#x} step {step:#x}")),
            };
            if done {
                self.put(0x6CC14, 0x79C6C, depth.wrapping_sub(1), emit);
                if depth == 0 {
                    self.put(0x6538C, B + 8, 1, emit);
                    let cmd = self.word(B)?;
                    let result = self.word(B + 4)?;
                    self.put(0x6539C, 0x8B934, cmd, emit);
                    self.put(0x653A8, 0x8B938, result, emit);
                    self.put(0x653AC, B, 0, emit);
                    self.put(0x653B4, B + 4, 0, emit);
                    self.external.active = false;
                    if self.word(B + 0x44)? == 0x16E34 {
                        self.game_callback(result, &mut *emit)?;
                    }
                }
            }
        }
        for a in [B + 0x50, B + 0x54] {
            if let Some(v) = self.words.get(&a).copied() {
                self.put(
                    if a == B + 0x50 { 0x653DC } else { 0x653EC },
                    a,
                    v.wrapping_add(1),
                    emit,
                );
            }
        }
        Ok(())
    }
}
impl Card {
    /// Source64E04: enumerate the BIOS directory into reached DIRENTRY records.
    pub fn directory(
        &mut self,
        destination: u32,
        count: u32,
        mut emit: impl FnMut(Store),
    ) -> Result<u32, ActorError> {
        if self.word(B)? != 0 {
            return crate::unsupported("64E04 while libmcrd busy");
        }
        self.put(0x64E9C, B + 0xC, self.word(B + 0xC)? | 1, &mut emit);
        let mut entry = self.external.device.firstfile("bu00:*")?;
        let mut n = 0;
        while let Some(e) = entry {
            let base = destination + n * 40;
            let mut bytes = e.name.to_vec();
            for v in [e.attr, e.size, e.next, e.head, 0] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            for (i, v) in bytes.into_iter().enumerate() {
                emit(Store {
                    pc: 0x64FC8,
                    address: base + i as u32,
                    width: 1,
                    value: u32::from(v),
                });
            }
            n += 1;
            if n == 15 {
                break;
            }
            entry = self.external.device.nextfile()?;
        }
        emit(Store {
            pc: 0x6502C,
            address: count,
            width: 4,
            value: n,
        });
        Ok(0)
    }
    /// Source6454C: validate an existing file, close the probe, and open asynchronously.
    pub fn open_file(
        &mut self,
        name: &str,
        mode: u32,
        mut emit: impl FnMut(Store),
    ) -> Result<u32, ActorError> {
        if self.word(B + 0x14)? != u32::MAX {
            return crate::unsupported("6454C already open");
        }
        let path = format!("bu00:{name}");
        let probe = self.external.device.open(&path, 1)?;
        self.external.device.close(probe)?;
        self.clear_events(&mut emit);
        let fd = self.external.device.open(&path, mode | 0x8000)?;
        self.put(0x645C0, B + 0x10, 0, &mut emit);
        self.put(0x646A8, B + 0x14, fd, &mut emit);
        Ok(0)
    }
    /// Source646D4: close the retained asynchronous BIOS descriptor.
    pub fn close_file(&mut self, mut emit: impl FnMut(Store)) -> Result<(), ActorError> {
        let fd = self.word(B + 0x14)?;
        if fd != u32::MAX {
            self.external.device.close(fd)?;
            self.put(0x64704, B + 0x14, u32::MAX, &mut emit);
        }
        Ok(())
    }
    /// Source64718/64980: schedule a reached aligned transfer on the current file.
    pub fn transfer(
        &mut self,
        buffer: u32,
        offset: u32,
        len: u32,
        payload: Option<Vec<u8>>,
        mut emit: impl FnMut(Store),
    ) -> Result<u32, ActorError> {
        if buffer < 0x82F40 || !buffer.checked_add(len).is_some_and(|end| end <= 0x84F40) {
            return crate::unsupported("libmcrd transfer buffer outside save storage");
        }
        if self.word(B + 0x14)? == u32::MAX || offset & 127 != 0 || len & 127 != 0 {
            return crate::unsupported("libmcrd transfer alignment/descriptor");
        }
        if payload.as_ref().is_some_and(|p| p.len() != len as usize) {
            return crate::unsupported("libmcrd transfer payload length");
        }
        let writing = payload.is_some();
        let result = self.start_task(
            if writing { 6 } else { 5 },
            if writing { 0x64A38 } else { 0x647D0 },
            if writing { 0x649F0 } else { 0x64788 },
            &mut emit,
        )?;
        if result != 0 {
            for (pc, a, v) in [
                (if writing { 0x649FC } else { 0x64794 }, B + 0x18, offset),
                (if writing { 0x64A00 } else { 0x64798 }, B + 0x20, buffer),
                (if writing { 0x64A08 } else { 0x647A0 }, B + 0x1C, len),
            ] {
                self.put(pc, a, v, &mut emit);
            }
            self.external.payload = payload.unwrap_or_default();
        }
        Ok(result)
    }
    fn transfer_task(
        &mut self,
        ctx: u32,
        step: u32,
        writing: bool,
        emit: &mut impl FnMut(Store),
    ) -> Result<bool, ActorError> {
        match step {
            0 => {
                self.put(
                    if writing { 0x64A9C } else { 0x64830 },
                    if writing { 0x75500 } else { 0x754FC },
                    0,
                    emit,
                );
                self.put(if writing { 0x64AA4 } else { 0x64838 }, ctx, 10, emit);
                self.push_task(0x63F20, emit)?;
            }
            10 => {
                if self.word(B + 4)? != 0 {
                    return crate::unsupported("libmcrd transfer card changed");
                }
                let fd = self.word(B + 0x14)?;
                self.external
                    .device
                    .seek(fd, self.word(B + 0x18)? as usize)?;
                self.clear_events(emit);
                if writing {
                    self.external.device.write(fd, &self.external.payload)?;
                } else {
                    self.external.read_target = Some(self.word(B + 0x20)?);
                    self.external
                        .device
                        .read(fd, self.word(B + 0x1C)? as usize)?;
                }
                self.put(if writing { 0x64B14 } else { 0x648B0 }, ctx, 30, emit);
            }
            30 => {
                if let Some(code) = self.consume_flags(false, emit)? {
                    if code != 0 {
                        return crate::unsupported(format!("libmcrd transfer result {code:#x}"));
                    }
                    self.put(if writing { 0x64BA4 } else { 0x64940 }, B + 4, 0, emit);
                    return Ok(true);
                }
            }
            _ => return crate::unsupported(format!("libmcrd transfer step {step:#x}")),
        }
        Ok(false)
    }
    /// Source65190 accepts the selected channel before touching the raw directory.
    pub fn allocation_begin(&mut self) -> Result<(), ActorError> {
        self.put(0x6521C, B + 0xC, self.word(B + 0xC)? | 1, &mut |_| {});
        Ok(())
    }
    /// Source6DF50 reloads the BIOS directory after the completed raw writer.
    pub fn raw_load(&mut self) -> Result<(), ActorError> {
        self.clear_events(&mut |_| {});
        self.external.device.load(0)
    }
    /// Consumes the software completion of the final directory reload.
    pub fn raw_loaded(&mut self) -> Result<bool, ActorError> {
        match self.consume_flags(false, &mut |_| {})? {
            None => Ok(false),
            Some(0) => Ok(true),
            Some(v) => crate::unsupported(format!("6DF58 load result {v:#x}")),
        }
    }
    /// Begins a raw directory read from source6D91C.
    pub fn raw_read(&mut self, frame: u32) -> Result<(), ActorError> {
        self.external.raw.clear();
        self.clear_events(&mut |_| {});
        self.external.device.read_frame(0, frame)
    }
    /// Begins a raw directory write from source6D91C.
    pub fn raw_write(&mut self, frame: u32, bytes: &[u8]) -> Result<(), ActorError> {
        self.clear_events(&mut |_| {});
        self.external.device.write_frame(0, frame, bytes)
    }
    /// Takes a completed raw read; polling has no time effects.
    pub fn raw_result(&mut self) -> Result<Option<Vec<u8>>, ActorError> {
        match self.consume_flags(true, &mut |_| {})? {
            Some(0) => Ok(Some(std::mem::take(&mut self.external.raw))),
            Some(v) => crate::unsupported(format!("6D91C raw result {v:#x}")),
            None => Ok(None),
        }
    }
    /// Source64BE4 after6D91C returned: create task plus its original transfer arguments.
    pub fn create_file(
        &mut self,
        name: &str,
        buffer: u32,
        payload: Vec<u8>,
        mut emit: impl FnMut(Store),
    ) -> Result<u32, ActorError> {
        if self.word(B + 0x14)? != u32::MAX {
            return crate::unsupported("64BE4 file already open");
        }
        let result = self.start_task(4, 0x64CFC, 0x64C98, &mut emit)?;
        if result != 0 {
            for (pc, a, v) in [
                (0x64CA8, B + 0x20, buffer),
                (0x64CA4, B + 0x18, 0),
                (0x64CAC, B + 0x1C, payload.len() as u32),
                (0x64CB4, B + 0x10, 0),
            ] {
                self.put(pc, a, v, &mut emit);
            }
            for (i, b) in name.bytes().chain([0]).enumerate() {
                self.words.insert(B + 0x24 + i as u32, u32::from(b));
            }
            self.external.payload = payload;
        }
        Ok(result)
    }
    fn create_task(
        &mut self,
        ctx: u32,
        step: u32,
        emit: &mut impl FnMut(Store),
    ) -> Result<bool, ActorError> {
        match step {
            0 => {
                self.put(0x64D60, 0x75508, 0, emit);
                self.put(0x64D68, ctx, 10, emit);
                self.push_task(0x63F20, emit)?;
            }
            10 => {
                if self.word(B + 4)? != 0 {
                    return crate::unsupported("64CFC card changed");
                }
                let name = (0..20)
                    .map(|i| self.words.get(&(B + 0x24 + i)).copied().unwrap_or(0) as u8)
                    .take_while(|b| *b != 0)
                    .collect::<Vec<_>>();
                let name = String::from_utf8(name).map_err(|e| ActorError::Range(e.to_string()))?;
                let fd = self.external.device.open(&format!("bu00:{name}"), 0x8001)?;
                self.put(0x64D94, B + 0x14, fd, emit);
                self.put(0x64DBC, ctx, 20, emit);
                self.push_task(0x64A38, emit)?;
            }
            20 => {
                self.close_file(&mut *emit)?;
                return Ok(true);
            }
            _ => return crate::unsupported(format!("64CFC step {step:#x}")),
        }
        Ok(false)
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::unreachable)]
mod tests {
    use super::*;
    fn advance(c: &mut Card) -> (u32, u32) {
        for _ in 0..1024 {
            c.deliver_device(|_| {}).unwrap();
            c.vblank(|_| {}).unwrap();
            let (done, command, result) = c.sync(1, |_| {}).unwrap();
            if done == 1 {
                return (command.unwrap(), result.unwrap());
            }
        }
        unreachable!("bounded card completion")
    }
    #[test]
    fn memcard_present_accepts_new_card_on_nested_source_tasks() {
        let mut c = Card::default();
        c.start(|_| {}).unwrap();
        c.external
            .device
            .attach(Device::formatted_image().unwrap())
            .unwrap();
        c.exist(0, |_| {}).unwrap();
        assert_eq!(advance(&mut c), (1, 3));
        c.accept(0, |_| {}).unwrap();
        assert_eq!(advance(&mut c), (2, 3));
        assert_eq!(
            &c.device().image().unwrap()[63 * 128..64 * 128],
            &crate::memcard_device::bios_test_frame()
        );
        c.exist(0, |_| {}).unwrap();
        assert_eq!(advance(&mut c), (1, 0));
        assert_eq!(c.word(B + 0xC).unwrap() & 1, 1);
    }
    #[test]
    fn memcard_present_file_tasks_and_external_checkpoint() {
        use hp2_checkpoint::Snapshot;
        let mut image = Device::formatted_image().unwrap();
        let f = &mut image[128..256];
        f[0] = 0x51;
        f[4..8].copy_from_slice(&0x2000u32.to_le_bytes());
        f[10..22].copy_from_slice(b"BASLUS-01503");
        f[127] = f[..127].iter().fold(0, |a, b| a ^ b);
        let mut c = Card::default();
        c.start(|_| {}).unwrap();
        c.external.device.attach(image).unwrap();
        c.accept(0, |_| {}).unwrap();
        assert_eq!(advance(&mut c), (2, 3));
        c.open_file("BASLUS-01503", 0, |_| {}).unwrap();
        assert_eq!(
            c.transfer(0x83140, 0x200, 128, Some(vec![23; 128]), |_| {})
                .unwrap(),
            1
        );
        assert!(c.encode(&mut hp2_checkpoint::Encoder::new()).is_err());
        assert_eq!(advance(&mut c), (6, 0));
        c.transfer(0x83140, 0x200, 128, None, |_| {}).unwrap();
        assert_eq!(advance(&mut c), (5, 0));
        let stores = c.take_stores();
        assert_eq!(
            stores
                .iter()
                .filter(|s| s.address >= 0x83140 && s.address < 0x831C0 && s.value == 23)
                .count(),
            128
        );
        c.close_file(|_| {}).unwrap();
        let mut encoded = hp2_checkpoint::Encoder::new();
        c.external.encode(&mut encoded).unwrap();
        assert!(encoded.finish().is_empty());
        assert!(c.transfer(0x83140, 0x201, 128, None, |_| {}).is_err());
    }
}
