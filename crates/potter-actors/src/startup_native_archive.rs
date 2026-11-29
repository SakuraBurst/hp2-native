//! Source archive reader on the retained native CD, clock and sector-buffer owners.
//!
//! File selection and callback registration precede this component. Polls use the machine's
//! existing functional I/O progress policy; they do not inject VBlanks, guessed read durations or
//! loading callback counts. Consequently this does not establish original CPU/I/O timing equality.

use crate::{
    ActorError, effect_nodes::Store, sound_native_machine::CdCall, sound_native_startup::Services,
    sound_native_table::LiveTable, sound_sdk_platform, startup_archive_read as source,
};
mod open;

/// Destination of the source byte-copy loop. Unknown or overlapping spans must fail explicitly.
pub trait Destination {
    /// Completes the byte store, returning false only when wholly outside this payload owner.
    fn write_byte(&mut self, pc: u32, address: u32, value: u8) -> Result<bool, ActorError>;
    /// Same completed copy when the destination itself lives inside the retained sound table.
    fn write_with_table(
        &mut self,
        _table: &mut LiveTable,
        pc: u32,
        address: u32,
        value: u8,
    ) -> Result<bool, ActorError> {
        self.write_byte(pc, address, value)
    }
}
impl Destination for crate::startup_font_payload::Payload {
    fn write_byte(&mut self, pc: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        self.write(pc, address, 1, u32::from(value))
    }
}

/// Bounded reader continuation. Any failed read is terminal; its copy/global prefix is retained.
#[derive(Debug, Default)]
pub struct Reader {
    terminal: bool,
    closed: bool,
    stores: Vec<Store>,
    local_stores: Vec<LocalStore>,
    selected_offset: Option<u32>,
}

/// Completed caller-local byte copy. Its offset is not a guest address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalStore {
    /// Original byte-copy instruction.
    pub pc: u32,
    /// Index in this native local destination.
    pub offset: u32,
    /// Stored byte.
    pub value: u8,
}

/// Original read arguments and explicit finite host bounds.
#[derive(Clone, Copy, Debug)]
pub struct Read {
    /// Original destination pointer.
    pub address: u32,
    /// Unmodified byte count.
    pub bytes: u32,
    /// Bound on source loop iterations, including copied bytes and polling.
    pub copy_budget: usize,
    /// Bound for each nested native I/O helper.
    pub io_budget: usize,
}

fn error(value: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native archive read: {value}"))
}

impl Reader {
    /// POTTER.DAT offset actually read from the matched catalog record by10BFC.
    pub const fn selected_offset(&self) -> Option<u32> {
        self.selected_offset
    }
    /// Creates an unused reader, without selecting a file or altering CD callbacks.
    pub fn new() -> Self {
        Self::default()
    }
    /// Completed copy and scalar stores in source order. Nested SDK/DMA events remain machine-owned.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }
    /// Whether a failure forbids resuming at a diagnostic PC with a different remaining length.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }
    /// Runs `10CF4` using the same table/services that produced the loading clock and callbacks.
    /// Both finite bounds are host execution guards, never success conditions or original delays.
    pub fn read<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        services: &mut Services<O>,
        table: &mut LiveTable,
        destination: &mut impl Destination,
        input: Read,
    ) -> Result<(), ActorError> {
        if self.terminal || self.closed {
            return Err(error("terminal or closed"));
        }
        // A rejected foreign pair is an entry rejection before source effects.
        services.check_archive_table(table).map_err(error)?;
        let result = source::execute(
            &mut Adapter {
                services,
                table,
                destination,
                io_budget: input.io_budget,
                stores: &mut self.stores,
                local_stores: None,
            },
            input.address,
            input.bytes,
            input.copy_budget,
        );
        self.terminal |= result.is_err();
        result
    }
    /// Completed local copies, distinct from guest-address stores.
    pub fn local_stores(&self) -> &[LocalStore] {
        &self.local_stores
    }
    /// Runs10CF4 into a typed caller-local word, without inventing a guest stack pointer.
    /// The local offset is interpreted only by the native destination; scalar/CD operations
    /// still address their original owners. Failed copies retain their known-byte prefix.
    pub fn read_local_word<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        services: &mut Services<O>,
        table: &mut LiveTable,
        word: &mut [Option<u8>; 4],
        copy_budget: usize,
        io_budget: usize,
    ) -> Result<u32, ActorError> {
        if self.terminal || self.closed {
            return Err(error("terminal or closed"));
        }
        services.check_archive_table(table).map_err(error)?;
        struct Word<'a>(&'a mut [Option<u8>; 4]);
        impl Destination for Word<'_> {
            fn write_byte(&mut self, _: u32, offset: u32, value: u8) -> Result<bool, ActorError> {
                let byte = self
                    .0
                    .get_mut(offset as usize)
                    .ok_or_else(|| error("local copy offset"))?;
                *byte = Some(value);
                Ok(true)
            }
        }
        let result = source::execute(
            &mut Adapter {
                services,
                table,
                destination: &mut Word(word),
                io_budget,
                stores: &mut self.stores,
                local_stores: Some(&mut self.local_stores),
            },
            0,
            4,
            copy_budget,
        )
        .and_then(|()| match *word {
            [Some(a), Some(b), Some(c), Some(d)] => Ok(u32::from_le_bytes([a, b, c, d])),
            _ => Err(error("incomplete local word")),
        });
        self.terminal |= result.is_err();
        result
    }

    /// Returns source10F1C arithmetic from the actual selected archive owner.
    pub fn position<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        services: &mut Services<O>,
        table: &mut LiveTable,
    ) -> Result<u32, ActorError> {
        if self.terminal || self.closed {
            return Err(error("terminal or closed"));
        }
        services.check_archive_table(table).map_err(error)?;
        struct NoDestination;
        impl Destination for NoDestination {
            fn write_byte(&mut self, _: u32, _: u32, _: u8) -> Result<bool, ActorError> {
                Err(error("unexpected position write"))
            }
        }
        let result = source::position(&mut Adapter {
            services,
            table,
            destination: &mut NoDestination,
            io_budget: 0,
            stores: &mut self.stores,
            local_stores: None,
        });
        self.terminal |= result.is_err();
        result
    }
    /// Executes10CC4 on the actual sector and DMA3 callback owners, retaining a failed prefix.
    pub fn close<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        services: &mut Services<O>,
        table: &mut LiveTable,
        io_budget: usize,
    ) -> Result<u32, ActorError> {
        if self.terminal || self.closed {
            return Err(error("terminal or closed"));
        }
        services.check_archive_table(table).map_err(error)?;
        let result = crate::startup_archive_open::close(&mut Close {
            services,
            table,
            io_budget,
        });
        self.terminal |= result.is_err();
        self.closed = result.is_ok();
        result
    }
}

struct Adapter<'a, O, D> {
    services: &'a mut Services<O>,
    table: &'a mut LiveTable,
    destination: &'a mut D,
    io_budget: usize,
    stores: &'a mut Vec<Store>,
    local_stores: Option<&'a mut Vec<LocalStore>>,
}
impl<O: FnMut(sound_sdk_platform::Event), D: Destination> source::Owner for Adapter<'_, O, D> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.services
            .archive_read(self.table, pc, address, 1)
            .map(|v| v as u8)
            .map_err(error)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.services
            .archive_read(self.table, pc, address, 4)
            .map_err(error)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        let copied = matches!((pc, width), (0x10E28 | 0x10E80, 1))
            && self
                .destination
                .write_with_table(self.table, pc, address, value as u8)?;
        if copied {
            if let Some(local) = self.local_stores.as_mut() {
                local.push(LocalStore {
                    pc,
                    offset: address,
                    value: value as u8,
                });
                return Ok(());
            }
        } else {
            self.services
                .archive_write(self.table, pc, address, width, value)
                .map_err(error)?;
        }
        self.stores.push(Store {
            pc,
            address,
            width,
            value,
        });
        Ok(())
    }
    fn complete9_null(&mut self) -> Result<u32, ActorError> {
        self.services
            .cd_call(
                self.table,
                CdCall::Complete {
                    command: 9,
                    parameters: None,
                },
                self.io_budget,
            )
            .map_err(error)?
            .ok_or_else(|| error("missing 6292C return"))
    }
    fn int_to_pos(&mut self, sector: u32, destination: u32) -> Result<(), ActorError> {
        if destination != 0x7DD20 {
            return Err(error("foreign position destination"));
        }
        let [minute, second, frame] = crate::sound_cd_dispatch::cd_int_to_pos(sector);
        for (pc, offset, value) in [
            (0x62658, 2, frame),
            (0x62680, 1, second),
            (0x626AC, 0, minute),
        ] {
            self.write(pc, destination + offset, 1, u32::from(value))?;
        }
        Ok(())
    }
    fn complete6(&mut self, parameters: u32, result: u32) -> Result<u32, ActorError> {
        if (parameters, result) != (0x7DD20, 0x7DD58) {
            return Err(error("foreign read-start arguments"));
        }
        self.services
            .cd_call(self.table, CdCall::ArchiveReadStart, self.io_budget)
            .map_err(error)?
            .ok_or_else(|| error("missing 6292C return"))
    }
    fn wait_poll(&mut self, _: u32) -> Result<(), ActorError> {
        self.services
            .progress_io(self.table, self.io_budget)
            .map_err(error)
    }
}

struct Close<'a, O> {
    services: &'a mut Services<O>,
    table: &'a mut LiveTable,
    io_budget: usize,
}
impl<O: FnMut(sound_sdk_platform::Event)> crate::startup_archive_open::Owner for Close<'_, O> {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if (pc, address) != (0x10CCC, 0x7FBF4) {
            return Err(error("foreign close load"));
        }
        self.services.game_counter(self.table).map_err(error)
    }
    fn write(&mut self, _: u32, _: u32, _: u8, _: u32) -> Result<(), ActorError> {
        Err(error("unexpected close store"))
    }
    fn call(
        &mut self,
        pc: u32,
        call: crate::startup_archive_open::Call,
    ) -> Result<u32, ActorError> {
        use crate::startup_archive_open::Call;
        match (pc, call) {
            (0x10CD4, Call::Call60Ddc { callback: 0 }) => self
                .services
                .cd_call(self.table, CdCall::SectorCallback(0), self.io_budget)
                .map_err(error)?
                .ok_or_else(|| error("missing60DDCreturn")),
            (0x10CDC, Call::Call61A1C { callback: 0 }) => self
                .services
                .with_graphics_clock(self.table, |clock| clock.register_dma_callback(3, 0))
                .map_err(error),
            _ => Err(error("foreign close call")),
        }
    }
}

/// Actual pending535A0 allocation, without a second borrow or copied table.
pub struct ResidentDestination;
impl Destination for ResidentDestination {
    fn write_byte(&mut self, _: u32, _: u32, _: u8) -> Result<bool, ActorError> {
        Err(error("resident destination requires its table"))
    }
    fn write_with_table(
        &mut self,
        table: &mut LiveTable,
        pc: u32,
        address: u32,
        value: u8,
    ) -> Result<bool, ActorError> {
        table.resident_read_byte(pc, address, value)
    }
}
