//! Main's BIOS Load/Exec services. Loading bytes does not execute a MIPS instruction.
use super::*;
pub(super) struct Load {
    file: FileRecord,
    bytes: Vec<u8>,
    sector: u32,
    credit: u32,
}
impl Loader {
    pub(super) fn begin_exec(&mut self) -> Result<Load, ActorError> {
        //1053C4 retires PAD's counter clear mode before removing the handler.
        self.clock.stop_pad()?;
        //102528 saves the current kernel; BIOS services keep their native identity.
        //105408/668EC retires the SPU SDK initialized by1052D8.
        self.clock.stop_callback()?;
        self.sound.quit(&mut self.audio, &mut self.clock)?;
        self.printf(0x110F80)?;
        //1052C0/A0(72h) CdRemove closes the BIOS filesystem device;105488/A0(71h)
        //CdInit reinstalls it. BIOS Load uses this device, not the retired SDK reader.
        self.bios_disc = None;
        self.bios_disc = Some(Disc::open(&self.cue).map_err(error)?);
        self.printf(0x110F94)?;
        self.mark(0x105248);
        let file = self
            .bios_disc
            .as_mut()
            .ok_or_else(|| error("BIOS CD device absent"))?
            .root_file(b"US.GAM;1")
            .map_err(error)?;
        Ok(Load {
            file,
            bytes: Vec::new(),
            sector: 0,
            credit: 0,
        })
    }
    pub(super) fn exec_vblank(&mut self, load: &mut Load, lines: u16) -> Result<bool, ActorError> {
        let sectors = clock::sectors(&mut load.credit, 150, lines)?;
        for _ in 0..sectors {
            if load.sector == load.file.data_length().div_ceil(2048) {
                break;
            }
            let sector = self
                .bios_disc
                .as_mut()
                .ok_or_else(|| error("BIOS CD device absent"))?
                .read_raw_mode2_sector(
                    load.file
                        .extent_lba()
                        .checked_add(load.sector)
                        .ok_or_else(|| error("BIOS Load LBA exhausted"))?,
                )
                .map_err(error)?;
            load.bytes.extend_from_slice(
                sector
                    .get(24..2072)
                    .ok_or_else(|| error("BIOS Load sector"))?,
            );
            load.sector += 1;
        }
        if load.sector != load.file.data_length().div_ceil(2048) {
            return Ok(false);
        }
        load.bytes.truncate(load.file.data_length() as usize);
        // BIOS Load returns a parsed execution descriptor. The existing root's parser
        // independently consumes this same checked executable at handoff.
        hp2_potter_static_world::Executable::parse(&load.bytes).map_err(error)?;
        // Main's retained s1 is zero on the reached path (100264), selecting110FB4.
        self.printf(0x110FB4)?;
        self.printf(0x110FC8)?;
        self.clock.hardware.services.enter_critical();
        self.mark(0x105258);
        self.phase = Phase::Complete;
        Ok(true)
    }
}
