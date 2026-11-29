//! Clock and current-command dispatch borrowing the actual table, SDK and voices.
use super::*;
use crate::sound_native_machine::{self as machine, Machine};
use crate::sound_native_tick::{self as source, DispatchOwner};
use crate::sound_sdk_platform::{self as sdk, Platform};
use crate::sound_voice_init::SoundVoiceInit;
use std::cell::RefCell;
mod mix;
mod pause;
mod sample;
mod start;
mod stream;
/// First failed access or nested native clock operation.
#[derive(Debug)]
pub enum TickAccessError {
    /// Current native resource or shared LCG owner access failed.
    World(crate::ActorError),
    /// Actual outer driver-slot read failed.
    ResourceTable(Box<super::Error<Infallible>>),
    /// A cyclic logical-record list was reached by a pause/resume producer.
    PauseCycle {
        /// Source next-record load.
        pc: u32,
        /// Repeated logical record.
        address: u32,
    },
    /// Ordinary sample start or completion failed after its completed prefix.
    SampleStart(Box<crate::sound_native_sample_start::Error<TickAccessError>>),
    /// Raw CPU-to-SPU stream helper failed after its completed prefix.
    StreamTransfer(Box<crate::sound_native_stream_transfer::Error<TickAccessError>>),
    /// Raw stream-play helper failed after its completed prefix.
    StreamPlay(Box<crate::sound_native_stream_play::Error<TickAccessError>>),
    /// Raw stream-start helper failed after its completed prefix.
    StreamStart(Box<crate::sound_native_stream_start::Error<TickAccessError>>),
    /// Raw stream-refill helper failed after its completed prefix.
    StreamRead(Box<crate::sound_native_stream_read::Error<TickAccessError>>),
    /// Raw voice allocation or leaf failed after its completed prefix.
    VoiceStart(Box<crate::sound_native_voice_start::Error<TickAccessError>>),
    /// Actual SDK voice status operation failed.
    Sdk(sdk::LiveVoiceError<machine::Error>),
    /// Actual physical voice access failed.
    Voice(crate::sound_voice_init::VoiceAccessError),
    /// Native voice-stop/recycle helper failed after completed stores.
    VoiceStop(Box<crate::sound_native_voice_stop::Error<TickAccessError>>),
    /// Actual raw payload access failed.
    Payload(CommandStorageError),
    /// Context binding or lifetime failed.
    Driver(crate::sound_native_driver::Error<Infallible>),
    /// Actual context word is unavailable or invalid.
    Context(crate::sound_context_init::ContextInitAccessError),
    /// CD/DMA progress or callback failed.
    Machine(machine::Error),
    /// Hardware tail failed after its completed prefix.
    Hardware(Box<HardwareError>),
    /// Actual stream lifetime or source access failed.
    Stream(crate::sound_mode1::StreamError),
    /// Actual retained language descriptor access failed.
    LanguageResource(crate::sound_language_resources::Error),
    /// Source resource descriptor access failed.
    Resource(crate::sound_stream_resources::SoundStreamResourceError),
    /// Actual buffer release failed.
    Buffer(crate::sound_buffer::BufferError),
    /// Stream heartbeat or release failed after its prefix.
    StreamTick(Box<crate::sound_native_stream_tick::Error<TickAccessError>>),
    /// Pitch/volume command failed after its completed source stores.
    CommandMix(Box<crate::sound_native_command_mix::Error<TickAccessError>>),
    /// A nested dispatcher failed.
    Dispatch(Box<source::Error<TickAccessError>>),
    /// A source-selected callee is not yet integrated.
    Unsupported {
        /// Original call instruction.
        pc: u32,
        /// Selected native target.
        address: u32,
    },
}
impl fmt::Display for TickAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native sound tick: {self:?}")
    }
}
impl std::error::Error for TickAccessError {}
/// A guard or source failure, with every earlier completed store retained.
#[derive(Debug)]
pub enum TickError {
    /// Same-owner guard rejected execution before source effects.
    Guard(Box<HardwareError>),
    /// Source clock or dispatcher stopped after its prefix.
    Source(Box<source::Error<TickAccessError>>),
}
impl fmt::Display for TickError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native sound tick: {self:?}")
    }
}
impl std::error::Error for TickError {}
/// Ordered source effects from a live tick, including nested queue and hardware writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickEvent {
    /// Actual core field mutation.
    Context(ContextInitEvent),
    /// Actual driver, current-command or queue mutation.
    Payload(Store),
    /// Original hardware-tail effects.
    Hardware(HardwareEvent),
    /// Callee entry, before its effects.
    Call {
        /// Source instruction.
        pc: u32,
        /// Exact arguments.
        call: source::Call,
    },
    /// Successful call completion; ignored CPU registers remain unspecified.
    Return {
        /// Source instruction.
        pc: u32,
        /// Exact arguments.
        call: source::Call,
        /// Established callback delay, otherwise unspecified.
        value: Option<u32>,
    },
}
struct Owner<'a, 'o, O, F> {
    world: Option<&'a mut crate::world::World>,
    table: &'a mut LiveTable,
    platform: &'a mut Platform<Machine, O>,
    voices: &'a mut SoundVoiceInit,
    reservation: &'a [u32; 10],
    handlers: &'a source::HandlerTables,
    mode1: &'a mut crate::sound_driver_mode1::Mode1Setup,
    limits: source::Limits,
    io_budget: usize,
    observe: &'a RefCell<&'o mut F>,
}
impl<O, F> Owner<'_, '_, O, F> {
    fn check_context(&self, pc: u32, address: u32) -> Result<(), TickAccessError> {
        if address == self.table.context.core().global_context() {
            Ok(())
        } else {
            Err(TickAccessError::Payload(
                CommandStorageError::ForeignAddress { pc, address },
            ))
        }
    }
    fn driver_index(&self, pc: u32, address: u32) -> Result<usize, TickAccessError> {
        self.table
            .attempts
            .iter()
            .position(|a| matches!(a, Construction::Complete(d) if d.address()==address))
            .ok_or(TickAccessError::Payload(
                CommandStorageError::ForeignAddress { pc, address },
            ))
    }
    fn driver(
        &mut self,
        pc: u32,
        address: u32,
    ) -> Result<(&mut Driver, &ContextInitState), TickAccessError> {
        let index = self.driver_index(pc, address)?;
        let Some(Construction::Complete(driver)) = self.table.attempts.get_mut(index) else {
            return Err(TickAccessError::Payload(
                CommandStorageError::ForeignAddress { pc, address },
            ));
        };
        Ok((driver, self.table.context.core()))
    }
}
impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> source::Owner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn global_context(&mut self, _: u32) -> Result<u32, Self::Error> {
        Ok(self.table.context.core().global_context())
    }
    fn context_word(&mut self, pc: u32, context: u32, offset: u32) -> Result<u32, Self::Error> {
        self.check_context(pc, context)?;
        self.table.context.context_word(offset).map_err(TickAccessError::Context)?.ok_or(TickAccessError::Payload(CommandStorageError::MissingBytes { pc, address:context.wrapping_add(offset), width:4, bytes: self.table.context.core().context().bytes().get(offset as usize..(offset as usize).saturating_add(4)).and_then(|b| b.try_into().ok()).ok_or(TickAccessError::Context(crate::sound_context_init::ContextInitAccessError::InvalidContextOffset {offset}))? }))
    }
    fn context_store(
        &mut self,
        pc: u32,
        context: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Self::Error> {
        self.check_context(pc, context)?;
        self.table
            .context
            .store_core_word(pc, offset, value, &mut |e| {
                (self.observe.borrow_mut())(TickEvent::Context(e))
            })
            .map_err(TickAccessError::Context)
    }
    fn driver_word(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u32, Self::Error> {
        let (d, context) = self.driver(pc, driver)?;
        d.payload_access(context)
            .map_err(TickAccessError::Driver)?
            .read(pc, driver.wrapping_add(offset), 4)
            .map_err(TickAccessError::Payload)
    }
    fn driver_store(
        &mut self,
        pc: u32,
        driver: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Self::Error> {
        let (d, context) = self.driver(pc, driver)?;
        let store = d
            .payload_access(context)
            .map_err(TickAccessError::Driver)?
            .store(pc, driver.wrapping_add(offset), 4, value)
            .map_err(TickAccessError::Payload)?;
        (self.observe.borrow_mut())(TickEvent::Payload(store));
        Ok(())
    }
    fn call(&mut self, pc: u32, call: source::Call) -> Result<Option<u32>, Self::Error> {
        (self.observe.borrow_mut())(TickEvent::Call { pc, call });
        let value = match call {
            source::Call::Cd4CB1C { context } => {
                self.check_context(pc, context)?;
                let (owner, loader) = self
                    .table
                    .cd_parts_mut()
                    .ok_or(TickAccessError::Machine(machine::Error::Lifecycle))?;
                self.platform
                    .io_operation(
                        owner,
                        loader,
                        self.voices,
                        self.io_budget,
                        machine::IoCall::Background,
                    )
                    .map_err(TickAccessError::Machine)?;
                None
            }
            source::Call::Hardware4D8AC { context } => {
                self.check_context(pc, context)?;
                let observer = self.observe;
                self.table
                    .hardware_service(
                        self.platform,
                        self.voices,
                        self.reservation,
                        self.io_budget,
                        |e| (observer.borrow_mut())(TickEvent::Hardware(e)),
                    )
                    .map_err(|e| TickAccessError::Hardware(Box::new(e)))?;
                None
            }
            source::Call::Callback { address, driver } => {
                let delay = match address {
                    0x4F22C => source::dispatch_4f22c(self, driver, self.limits.dispatch),
                    0x4FDE8 => source::dispatch_4fde8(self, driver, self.limits.dispatch),
                    _ => return Err(TickAccessError::Unsupported { pc, address }),
                }
                .map_err(|e| TickAccessError::Dispatch(Box::new(e)))?;
                Some(delay)
            }
            source::Call::Handler {
                address,
                driver,
                command,
            } => {
                if command != driver.wrapping_add(0x3C) {
                    return Err(TickAccessError::Payload(
                        CommandStorageError::ForeignAddress {
                            pc,
                            address: command,
                        },
                    ));
                }
                if address == 0x4FAA4 {
                    self.mode1_heartbeat(driver, command)?;
                } else if address == 0x4DE7C {
                    let observe = self.observe;
                    crate::sound_native_stream_tick::request_stop_4de7c(
                        self,
                        driver,
                        command,
                        |s| (observe.borrow_mut())(TickEvent::Payload(s)),
                    )
                    .map_err(|e| TickAccessError::StreamTick(Box::new(e)))?;
                } else if address == 0x4DE54 {
                    let observe = self.observe;
                    let (d, context) = self.driver(pc, driver)?;
                    d.heartbeat_4de54(context, &mut |e| {
                        (observe.borrow_mut())(TickEvent::Payload(e))
                    })
                    .map_err(TickAccessError::Driver)?;
                } else if matches!(address, 0x4F490 | 0x4F308 | 0x4F2AC | 0x4F8C0) {
                    self.command_stream(address, driver, command)?;
                } else if matches!(
                    address,
                    0x4E06C | 0x4E2E0 | 0x4DF84 | 0x4E9F4 | 0x4F078 | 0x4EEB8 | 0x4F148 | 0x4EDF0
                ) {
                    self.command_sample(address, driver, command)?;
                } else if matches!(address, 0x4E354 | 0x4E3F8 | 0x4E5AC | 0x4E85C | 0x4E928) {
                    self.command_mix(address, driver, command)?;
                } else {
                    return Err(TickAccessError::Unsupported { pc, address });
                }
                None
            }
        };
        (self.observe.borrow_mut())(TickEvent::Return { pc, call, value });
        Ok(value)
    }
}
impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> Owner<'_, '_, O, F> {
    fn mode1_heartbeat(&mut self, driver: u32, command: u32) -> Result<(), TickAccessError> {
        let observe = self.observe;
        crate::sound_native_stream_tick::heartbeat_4faa4(self, driver, command, |s| {
            (observe.borrow_mut())(TickEvent::Payload(s))
        })
        .map_err(|e| TickAccessError::StreamTick(Box::new(e)))
    }
}
impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> DispatchOwner for Owner<'_, '_, O, F> {
    fn current_half(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u16, Self::Error> {
        let (d, context) = self.driver(pc, driver)?;
        d.check_context(context).map_err(TickAccessError::Driver)?;
        d.current()
            .half(pc, offset)
            .map_err(TickAccessError::Payload)
    }
    fn pop_current(&mut self, pc: u32, driver: u32) -> Result<Option<u32>, Self::Error> {
        let observe = self.observe;
        let (d, context) = self.driver(pc, driver)?;
        d.pop_current(context, &mut |e| {
            (observe.borrow_mut())(TickEvent::Payload(e))
        })
        .map_err(TickAccessError::Driver)
    }
    fn handler_word(&mut self, pc: u32, table: u32, opcode: u16) -> Result<u32, Self::Error> {
        self.handlers
            .word(table, opcode)
            .ok_or(TickAccessError::Payload(
                CommandStorageError::ForeignAddress {
                    pc,
                    address: table.wrapping_add(u32::from(opcode).wrapping_mul(4)),
                },
            ))
    }
}
pub(crate) struct TickHardware<'a, O> {
    pub(crate) world: Option<&'a mut crate::world::World>,
    pub(crate) platform: &'a mut Platform<Machine, O>,
    pub(crate) voices: &'a mut SoundVoiceInit,
    pub(crate) reservation: &'a [u32; 10],
    pub(crate) handlers: &'a source::HandlerTables,
    pub(crate) mode1: &'a mut crate::sound_driver_mode1::Mode1Setup,
}
impl LiveTable {
    pub(crate) fn tick<O: FnMut(sdk::Event)>(
        &mut self,
        hardware: TickHardware<'_, O>,
        limits: source::Limits,
        io_budget: usize,
        mut observe: impl FnMut(TickEvent),
    ) -> Result<(), TickError> {
        let TickHardware {
            platform,
            voices,
            reservation,
            handlers,
            mode1,
            world,
        } = hardware;
        self.check_hardware_owners(platform, voices)
            .map_err(|e| TickError::Guard(Box::new(e)))?;
        let observer = RefCell::new(&mut observe);
        let result = source::tick_52684(
            &mut Owner {
                table: self,
                world,
                platform,
                voices,
                reservation,
                handlers,
                mode1,
                limits,
                io_budget,
                observe: &observer,
            },
            limits,
        )
        .map_err(|e| TickError::Source(Box::new(e)));
        self.ordinary_terminal |= result.is_err();
        result
    }
}
