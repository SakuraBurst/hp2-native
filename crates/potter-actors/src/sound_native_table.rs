//! Fresh native `52324` outer driver-table constructor.
//!
//! One table owns the actual context, three driver attempts, shared allocators/pending and all
//! outer resource/aux allocations. It never reconstructs a legacy semantic driver table.

use std::convert::Infallible;
use std::fmt;

use crate::sound_command_storage::{CommandStorageError, Store};
use crate::sound_context_init::{
    ContextInitEvent, ContextInitFailure, ContextInitInput, ContextInitService, ContextInitState,
};
use crate::sound_context_owner::{SoundContextOwner, TransferError};
use crate::sound_init::{SoundAllocatorEvent, SoundInitAllocator, SoundRollbackOutcome};
use crate::sound_native_driver::{
    Construction, Driver, DriverInput, Event as DriverEvent, Mode1Service,
};
use crate::sound_pending::Pending;
use crate::sound_spu_allocator::SpuAllocator;

mod frame;
mod select078;
mod volume;
pub use volume::DriverVolumeError;
mod status;
pub use frame::{
    FrameServiceError, FrameServiceReport, set_output_mode_522ec, set_volume_ramp_520a4,
    ui_status_51184, update_reverb_volume_520d4,
};
pub use status::{StatusAccessError, StatusError};
mod tick;
pub(crate) use tick::TickHardware;
pub use tick::{TickAccessError, TickError, TickEvent};
mod hardware_service;
pub use hardware_service::{HardwareAccessError, HardwareError, HardwareEvent};
mod shutdown;
pub use shutdown::{RetireError, RetireEvent};
mod aux_request;
mod loader_access;
mod ordinary;
mod resident;
mod zone;
pub use ordinary::{DmaTail, OrdinaryBank, OrdinaryError, OrdinaryEvent, OrdinaryInput};
pub use resident::{ResidentAllocation, ResidentInput};
pub use zone::{ZoneAccessError, ZoneError, ZoneEvent, ZoneUpdate};
pub(crate) fn ordinary_hardware<'a>(
    machine: &'a mut crate::sound_native_machine::Machine,
    sdk: &'a mut crate::sound_sdk_transfer::SdkTransfer,
    voices: &'a mut crate::sound_voice_init::SoundVoiceInit,
) -> ordinary::Hardware<'a> {
    ordinary::Hardware {
        machine,
        sdk,
        voices,
    }
}

/// US.GAM load bias used by the established source identity.
pub const US_GAM_BIAS: u32 = 0xF800;
/// Actual context-global alias at `7D914`.
pub const CONTEXT_GLOBAL: u32 = 0x7D914;
/// First outer global/resource address.
pub const RESOURCE_BASE: u32 = 0x7D9F0;
/// End of the outer global/resource span, exclusive.
pub const RESOURCE_END: u32 = 0x7DA30;
/// Auxiliary 52-byte source region.
pub const AUX_BASE: u32 = 0x7E484;
/// Auxiliary region size.
pub const AUX_BYTES: usize = 0x34;
/// Number of 16-byte headers allocated before the three drivers.
pub const HEADER_COUNT: usize = 6;
/// Original GP address used for `gp+0x1100`-style stores.
pub const GP_BASE: u32 = 0x7C918;

/// Required context and mode-1 services supplied by the integrating owner.
pub trait Services: ContextInitService {
    /// Executes nested mode-1 setup against the same partial Driver/context and shared allocators.
    fn mode1(
        &mut self,
        driver: &mut Driver,
        context: &mut ContextInitState,
        cpu: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
        observe: &mut dyn FnMut(DriverEvent),
    ) -> Result<u32, Self::Error>;
}

/// Source-ordered outer constructor effects, including nested mode-1 effects in DriverEvent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Completed outer resource/global/header store.
    Resource(Store),
    /// Actual context construction event.
    Context(ContextInitEvent),
    /// Outer 16-byte/0x68/0x4000 allocator action.
    Allocator(SoundAllocatorEvent),
    /// Actual native driver constructor and nested mode-1 effects.
    Driver(DriverEvent),
}

/// Resource input failure before any constructor effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// Resource `7D914` is nonzero and therefore not the proven fresh constructor boundary.
    NonFreshContext {
        /// Rejected resource value.
        value: u32,
    },
    /// Immutable US.GAM source is shorter than a required resource span.
    Truncated {
        /// First missing resource address.
        address: u32,
    },
}
impl fmt::Display for ResourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFreshContext { value } => {
                write!(f, "non-fresh sound context resource {value:#x}")
            }
            Self::Truncated { address } => {
                write!(f, "truncated sound table resource at {address:#x}")
            }
        }
    }
}
impl std::error::Error for ResourceError {}

/// Terminal constructor failure retained in both the error and the partially built Table.
#[derive(Debug)]
pub enum Error<E> {
    /// Auxiliary sound payload has no writer, was already registered, or no longer matches its pointer.
    Mode1Resource,
    /// Source access to the retained zone table failed.
    ZoneResource(crate::sound_language_resources::Error),
    /// Actual auxiliary descriptor operation failed.
    Mode1Descriptor(crate::sound_stream_resources::SoundStreamResourceError),
    /// Loader ownership was already transferred or its original allocations/globals disagree.
    LoaderAdoption,
    /// Actual loader storage operation failed after its completed prefix.
    Loader(crate::sound_loader_storage::Error),
    /// This one-shot table already succeeded or failed; retry has no new effects.
    AlreadyStarted,
    /// Consumers require the complete constructor, never a failed or unstarted prefix.
    NotComplete,
    /// A selected resource pointer does not name one of this table's actual owners.
    ForeignPointer {
        /// Source dereference.
        pc: u32,
        /// Actual selected address.
        address: u32,
    },
    /// Actual record-group execution failed after its completed stores.
    Group(crate::sound_native_group::Error),
    /// Actual context constructor failed; its state remains in the Table.
    Context(ContextInitFailure<E>),
    /// A typed driver attempt failed before its slot store and before later attempts.
    Driver(Box<crate::sound_native_driver::Error<E>>),
    /// An actual allocation cannot be represented as one bounded 32-bit payload.
    AllocationSpan {
        /// First source access which requires the bounded allocation.
        pc: u32,
        /// Actual returned allocation base.
        base: u32,
        /// Requested payload byte count.
        bytes: u32,
    },
    /// Two actual outer allocation spans overlap.
    OverlappingAllocation {
        /// First base.
        first: u32,
        /// Second base.
        second: u32,
    },
    /// Invalid resource access or attempt to write the context-global alias through outer storage.
    ResourceAddress {
        /// Rejected address.
        address: u32,
    },
    /// Raw resource byte access failed.
    ResourceStorage(CommandStorageError),
    /// Selected driver/context lifetime mismatch.
    ContextMismatch,
}
impl<E: fmt::Debug> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native sound table construction: {self:?}")
    }
}
impl<E: fmt::Debug> std::error::Error for Error<E> {}

/// One actual 16-byte header allocation and its bytes after the attempted clear.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Header {
    base: u32,
    bytes: [Option<u8>; 16],
}
impl Header {
    /// Actual allocation result; null makes the original memset return without stores.
    pub const fn base(&self) -> u32 {
        self.base
    }
    /// Independently valid header bytes.
    pub const fn bytes(&self) -> &[Option<u8>; 16] {
        &self.bytes
    }
}

/// One raw 0x68 or 0x4000 allocation whose bytes are not initialized by this constructor.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct AuxAllocation {
    base: u32,
    bytes: Vec<Option<u8>>,
}
impl AuxAllocation {
    /// Actual allocation result, including zero.
    pub const fn base(&self) -> u32 {
        self.base
    }
    /// Independently valid raw bytes, initially unknown after a nonnull allocation.
    pub fn bytes(&self) -> &[Option<u8>] {
        &self.bytes
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::sound_context_init::ContextInitState {}
    impl Sealed for crate::sound_context_owner::SoundContextOwner {}
}
/// The two allowed phases of this table's actual context owner.
/// External implementations cannot substitute a coordinate-equivalent context provider.
pub trait TableContext: sealed::Sealed {
    /// The original constructor core, retaining the same private lifetime after a live transfer.
    fn core(&self) -> &ContextInitState;
}
impl TableContext for ContextInitState {
    fn core(&self) -> &ContextInitState {
        self
    }
}
impl TableContext for SoundContextOwner {
    fn core(&self) -> &ContextInitState {
        SoundContextOwner::core(self)
    }
}
/// One table after its context subranges have moved into their live buffer/stream owners.
pub type LiveTable = Table<SoundContextOwner>;
/// Rejected live transfer, with the entire unmodified table retained for diagnostics.
#[derive(Debug)]
pub struct LiveTransferFailure {
    /// Exact transition error; `None` means construction was incomplete.
    pub error: Option<TransferError>,
    /// Actual original table, including all allocators, drivers and partial payloads.
    pub table: Table,
}
/// Single move-only owner of the fresh outer table and all retained attempts/prefixes.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Table<C: TableContext = ContextInitState> {
    context: C,
    cpu: SoundInitAllocator,
    spu: SpuAllocator,
    pending: Pending,
    globals: [Option<u8>; (RESOURCE_END - RESOURCE_BASE) as usize],
    aux: [Option<u8>; AUX_BYTES],
    headers: Vec<Header>,
    attempts: Vec<Construction>,
    failed_driver: Option<Driver>,
    aux_68: Option<AuxAllocation>,
    aux_4000: Option<AuxAllocation>,
    loader: Option<crate::sound_loader_storage::LoaderStorage>,
    mode1: Option<crate::sound_stream_resources::Mode1DescriptorTable>,
    master_mode1: Option<crate::sound_stream_resources::Mode1DescriptorTable>,
    ordinary: [Option<OrdinaryBank>; HEADER_COUNT],
    zone: Option<crate::sound_language_resources::LanguageResources>,
    ordinary_terminal: bool,
    resident: Option<ResidentAllocation>,
    started: bool,
    completed: bool,
}
impl<C: TableContext> Table<C> {
    /// Whether the one-shot constructor already ran, including a terminal failure.
    pub const fn started(&self) -> bool {
        self.started
    }
    /// Actual context after success or any typed failure.
    pub fn context(&self) -> &ContextInitState {
        self.context.core()
    }
    /// Shared CPU allocator after all completed allocation/rollback actions.
    pub const fn cpu(&self) -> &SoundInitAllocator {
        &self.cpu
    }
    pub(crate) fn scene_allocator(&mut self) -> Result<&mut SoundInitAllocator, Error<Infallible>> {
        self.require_complete()?;
        Ok(&mut self.cpu)
    }
    /// Executes a reaching scene-loader `107EC` on the same CPU cursor as sound construction.
    /// Only the actual wrapping cursor operation is performed; the caller owns the resulting
    /// resource payload and must retain this completed allocation if a later read fails.
    pub fn allocate_scene_observed(
        &mut self,
        bytes: u32,
        caller_pc: u32,
        mut observe: impl FnMut(SoundAllocatorEvent),
    ) -> Result<u32, Error<Infallible>> {
        self.require_complete()?;
        Ok(self
            .cpu
            .allocate_aligned_observed(bytes, caller_pc, &mut observe))
    }
    /// Executes the scene loader's `10844` for its actual computed retained-prefix pointer.
    /// The original unsigned inclusive bounds decide whether the shared cursor changes;
    /// an out-of-bounds pointer retains the cursor and still produces an outcome event.
    pub fn rollback_scene_address_observed(
        &mut self,
        address: u32,
        caller_pc: u32,
        mut observe: impl FnMut(SoundAllocatorEvent),
    ) -> Result<SoundRollbackOutcome, Error<Infallible>> {
        self.require_complete()?;
        Ok(self
            .cpu
            .rollback_address_observed(address, caller_pc, &mut observe))
    }
    /// Shared SPU descriptor allocator.
    pub const fn spu(&self) -> &SpuAllocator {
        &self.spu
    }
    /// Shared global pending payload after every completed driver attempt.
    pub const fn pending(&self) -> &Pending {
        &self.pending
    }
    /// Actual six 16-byte headers allocated so far.
    pub fn headers(&self) -> &[Header] {
        &self.headers
    }
    /// Actual attempts in source order, including original Null outcomes.
    pub fn attempts(&self) -> &[Construction] {
        &self.attempts
    }
    /// Raw 0x68 allocation, if its source allocation was reached.
    pub const fn aux_68(&self) -> Option<&AuxAllocation> {
        self.aux_68.as_ref()
    }
    /// Raw 0x4000 allocation, if its source allocation was reached.
    pub const fn aux_4000(&self) -> Option<&AuxAllocation> {
        self.aux_4000.as_ref()
    }
    /// Actual loader owner after its one-time transfer, with no second mutable payload.
    pub const fn loader(&self) -> Option<&crate::sound_loader_storage::LoaderStorage> {
        self.loader.as_ref()
    }
    /// Moves the actual 0x68 and 0x4000 constructor allocations into their loader owner.
    /// No allocator call, source store or byte initialization occurs. Pointer aliases then read
    /// from that owner; attempts to replace either alias are rejected before mutation.
    pub fn adopt_loader(&mut self) -> Result<(), Error<Infallible>> {
        self.require_complete()?;
        if self.loader.is_some() {
            return Err(Error::LoaderAdoption);
        }
        let chunk = self.aux_68.as_ref().ok_or(Error::LoaderAdoption)?;
        let buffer = self.aux_4000.as_ref().ok_or(Error::LoaderAdoption)?;
        if self.resource_word(0, 0x7D9F0)? != chunk.base
            || self.resource_word(0, 0x7DA2C)? != buffer.base
            || chunk.bytes.len() != if chunk.base == 0 { 0 } else { 0x68 }
            || buffer.bytes.len() != if buffer.base == 0 { 0 } else { 0x4000 }
        {
            return Err(Error::LoaderAdoption);
        }
        let chunk = self.aux_68.take().ok_or(Error::LoaderAdoption)?;
        let base = chunk.base;
        let bytes = if base == 0 {
            [None; 0x68]
        } else {
            match chunk.bytes.try_into() {
                Ok(bytes) => bytes,
                Err(bytes) => {
                    self.aux_68 = Some(AuxAllocation { base, bytes });
                    return Err(Error::LoaderAdoption);
                }
            }
        };
        let buffer = self.aux_4000.take().ok_or(Error::LoaderAdoption)?;
        self.loader = Some(crate::sound_loader_storage::LoaderStorage::from_allocated(
            crate::sound_spsx_load::ChunkDescriptor::from_owned_bytes(base, bytes),
            buffer.base,
            buffer.bytes,
            self.context.core().identity(),
        ));
        // Erase the transferred pointer bytes; reads now resolve only through the loader owner.
        for range in [0..4, 0x3C..0x40] {
            self.globals
                .get_mut(range)
                .ok_or(Error::LoaderAdoption)?
                .fill(None);
        }
        Ok(())
    }
    /// Executes the original language-chunk descriptor writes on the transferred actual payload.
    pub fn prepare_language_chunk(
        &mut self,
        observe: impl FnMut(crate::sound_loader_storage::Event),
    ) -> Result<(), Error<Infallible>> {
        self.require_complete()?;
        self.loader
            .as_mut()
            .ok_or(Error::LoaderAdoption)?
            .prepare_language_chunk(observe)
            .map_err(Error::Loader)
    }
    /// The registered auxiliary descriptor payload, retained after any completed registration prefix.
    pub const fn mode1_resources(
        &self,
    ) -> Option<&crate::sound_stream_resources::Mode1DescriptorTable> {
        self.mode1.as_ref()
    }
    /// Executes the actual 17FB8 count gate and 52A58 auxiliary/header registration stores.
    /// Replacing an existing mutable resource lifetime is an explicit unsupported boundary.
    pub fn register_mode1_resources(
        &mut self,
        table: crate::sound_stream_resources::Mode1DescriptorTable,
        mut observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<bool, Error<Infallible>> {
        self.require_complete()?;
        if table.count() == 0 {
            return Ok(false);
        }
        let resource = self.resource_address(4)?;
        let Some(registration) =
            table.registration_52a58(self.context.core().global_context() != 0, resource)
        else {
            return Ok(false);
        };
        if self.mode1.is_some() || self.ordinary.get(4).is_some_and(Option::is_some) {
            return Err(Error::Mode1Resource);
        }
        self.validate_span(
            0x52A70,
            table.auxiliary_guest_address(),
            table
                .count()
                .checked_mul(16)
                .and_then(|n| n.checked_add(8))
                .ok_or(Error::Mode1Resource)?,
            HEADER_COUNT,
        )?;
        self.mode1 = Some(table);
        self.write_resource_word(0x52A70, 0x7DA24, 4, registration.auxiliary_guest_address)?;
        observe(crate::effect_nodes::Store {
            pc: 0x52A70,
            address: 0x7DA24,
            width: 4,
            value: registration.auxiliary_guest_address,
        });
        for (pc, offset, value) in [
            (0x52A74, 0, registration.count),
            (0x52A78, 12, registration.descriptor_guest_base),
        ] {
            self.store_header_bits(pc, 4, offset, 4, value)?;
            observe(crate::effect_nodes::Store {
                pc,
                address: resource.wrapping_add(offset),
                width: 4,
                value,
            });
        }
        Ok(true)
    }
    /// Executes the auxiliary descriptor part of 526A4 using its actual saved pointer and payload.
    /// A source-null pointer skips the pass. Repeating a nonnull pass adds its delta again.
    pub fn relocate_mode1_resources(
        &mut self,
        end_position: u32,
        mut observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<Option<crate::sound_stream_resources::DescriptorRelocationReport>, Error<Infallible>>
    {
        self.require_complete()?;
        let pointer = self.resource_word(0x52700, 0x7DA24)?;
        if pointer == 0 {
            return Ok(None);
        }
        let table = self.mode1.as_mut().ok_or(Error::Mode1Resource)?;
        if table.auxiliary_guest_address() != pointer {
            return Err(Error::ForeignPointer {
                pc: 0x52714,
                address: pointer,
            });
        }
        table
            .relocate_observed(end_position, |s| {
                observe(crate::effect_nodes::Store {
                    pc: s.pc,
                    address: s.address,
                    width: s.width,
                    value: s.value,
                })
            })
            .map(Some)
            .map_err(Error::Mode1Descriptor)
    }
    ///536A0..5372C after the actual FE3_WIZC read/position/close. Header five is distinct
    /// from the per-room SPSX table in header four, and both remain available to record starts.
    pub fn install_master_mode1(
        &mut self,
        table: crate::sound_stream_resources::Mode1DescriptorTable,
        end_position: u32,
        mut observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<(), Error<Infallible>> {
        self.require_complete()?;
        if self.master_mode1.is_some() {
            return Err(Error::Mode1Resource);
        }
        //536A8 tests payload size. A nonempty zero-count header still publishes7DA28/header5.
        if table.auxiliary_range().is_empty() {
            return Ok(());
        }
        let pointer = table.auxiliary_guest_address();
        self.write_resource_word(0x536C0, 0x7DA28, 4, pointer)?;
        observe(crate::effect_nodes::Store {
            pc: 0x536C0,
            address: 0x7DA28,
            width: 4,
            value: pointer,
        });
        self.master_mode1 = Some(table);
        let table = self.master_mode1.as_mut().ok_or(Error::Mode1Resource)?;
        table
            .relocate_observed(end_position, |s| {
                observe(crate::effect_nodes::Store {
                    pc: 0x536E8,
                    address: s.address,
                    width: s.width,
                    value: s.value,
                })
            })
            .map_err(Error::Mode1Descriptor)?;
        let count = table.count();
        let descriptors = table.descriptor_guest_base();
        let header = self.resource_address(5)?;
        if self.context.core().global_context() != 0 && header != 0 {
            for (pc, offset, value) in [(0x53728, 12, descriptors), (0x5372C, 0, count)] {
                self.store_header_bits(pc, 5, offset, 4, value)?;
                observe(crate::effect_nodes::Store {
                    pc,
                    address: header.wrapping_add(offset),
                    width: 4,
                    value,
                });
            }
        }
        Ok(())
    }
    /// Executes the signed-selector/unsigned-count gate and pointer read at 51884..518A4.
    /// Rejected selectors return null before reading the descriptor pointer or payload owner.
    pub fn mode1_descriptor(
        &self,
        selector: i16,
    ) -> Result<Option<crate::sound_stream_resources::Mode1Descriptor>, Error<Infallible>> {
        self.require_complete()?;
        let count = self.header_bits(0x51888, 4, 0, 4)?;
        if (i32::from(selector) as u32) >= count {
            return Ok(None);
        }
        let address = self.header_bits(0x5189C, 4, 12, 4)?;
        if address.wrapping_add((i32::from(selector) as u32).wrapping_mul(16)) == 0 {
            return Ok(None);
        }
        let table = self.mode1.as_ref().ok_or(Error::Mode1Resource)?;
        if address != table.descriptor_guest_base() {
            return Err(Error::ForeignPointer {
                pc: 0x5189C,
                address,
            });
        }
        table
            .select(selector)
            .map(Some)
            .map_err(Error::Mode1Descriptor)
    }
    /// Borrows one complete driver; original Null attempts have no working driver.
    pub fn driver(&self, index: usize) -> Option<&Driver> {
        match self.attempts.get(index) {
            Some(Construction::Complete(driver)) => Some(driver),
            _ => None,
        }
    }
    /// Executes the actual `52CB0` slot load and unsigned cap using this table's context.
    pub fn construct_group_52cb0(
        &mut self,
        selector: u32,
        count: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<crate::sound_native_group::Report, Error<Infallible>> {
        self.require_complete()?;
        let slot = 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4));
        let address = self.resource_word(0x52CD4, slot)?;
        let driver = if address == 0 {
            None
        } else {
            Some(
                self.attempts
                    .iter_mut()
                    .find_map(|attempt| match attempt {
                        Construction::Complete(driver) if driver.address() == address => {
                            Some(driver)
                        }
                        _ => None,
                    })
                    .ok_or(Error::ForeignPointer {
                        pc: 0x52CD4,
                        address,
                    })?,
            )
        };
        crate::sound_native_group::construct_52cb0(self.context.core(), driver, count, observe)
            .map_err(Error::Group)
    }
    /// Executes `52D8C/51E1C` through the actual driver and shared pending command/queue.
    pub fn stop_52d8c(
        &mut self,
        selector: u32,
        request: &crate::startup_sound_request::Scratch,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Error<Infallible>> {
        self.require_complete()?;
        let result = (|| {
            let slot = 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4));
            let address = self.resource_word(0x52DA4, slot)?;
            let driver = if address == 0 {
                None
            } else {
                Some(
                    self.attempts
                        .iter_mut()
                        .find_map(|a| match a {
                            Construction::Complete(d) if d.address() == address => Some(d),
                            _ => None,
                        })
                        .ok_or(Error::ForeignPointer {
                            pc: 0x52DA4,
                            address,
                        })?,
                )
            };
            crate::sound_native_group::stop_51e1c(
                self.context.core(),
                driver,
                request,
                &mut self.pending,
                observe,
            )
            .map_err(Error::Group)
        })();
        self.ordinary_terminal |= result.is_err();
        result
    }
    /// Executes `52CF0` and `50CBC` against the selected actual driver and shared pending command.
    pub fn release_group_52cf0(
        &mut self,
        selector: u32,
        bank: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<crate::sound_native_group::ReleaseReport, Error<Infallible>> {
        self.require_complete()?;
        let result = (|| {
            let slot = 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4));
            let address = self.resource_word(0x52D08, slot)?;
            let driver = if address == 0 {
                None
            } else {
                Some(
                    self.attempts
                        .iter_mut()
                        .find_map(|attempt| match attempt {
                            Construction::Complete(driver) if driver.address() == address => {
                                Some(driver)
                            }
                            _ => None,
                        })
                        .ok_or(Error::ForeignPointer {
                            pc: 0x52D08,
                            address,
                        })?,
                )
            };
            crate::sound_native_group::release_50cbc(
                self.context.core(),
                driver,
                bank,
                &mut self.pending,
                observe,
            )
            .map_err(Error::Group)
        })();
        self.ordinary_terminal |= result.is_err();
        result
    }

    /// Executes the nullable auxiliary-zone mask reader `527E8`, including the `-1` sentinel.
    pub fn zone_mask_527e8(&self) -> Result<u32, Error<Infallible>> {
        self.require_complete()?;
        let address = self.resource_word(0x527E8, 0x7DA20)?;
        if address == 0 {
            return Ok(0);
        }
        let value = if let Some(zone) = &self.zone {
            if address != zone.table_address() {
                return Err(Error::ForeignPointer {
                    pc: 0x527F8,
                    address,
                });
            }
            zone.table_word(0x527F8, address)
                .map_err(Error::ZoneResource)?
        } else {
            read_resource(&self.aux, 0x527F8, AUX_BASE, address, 4)
                .map_err(Error::ResourceStorage)?
        };
        Ok(if value == u32::MAX { 0 } else { value })
    }

    /// Reads the current pointer in the actual six-header array.
    pub fn resource_address(&self, slot: usize) -> Result<u32, Error<Infallible>> {
        if slot >= HEADER_COUNT {
            return Err(Error::ResourceAddress { address: 0x7DA00 });
        }
        self.resource_word(0, 0x7DA00u32.wrapping_add((slot as u32).wrapping_mul(4)))
    }
    /// Reads header bytes only when the current slot points to that actual allocation.
    pub fn header_bits(
        &self,
        pc: u32,
        slot: usize,
        offset: u32,
        width: u8,
    ) -> Result<u32, Error<Infallible>> {
        let address = self.resource_address(slot)?;
        let header = self.checked_header(pc, slot, address)?;
        read_resource(
            &header.bytes,
            pc,
            address,
            address.wrapping_add(offset),
            width,
        )
        .map_err(Error::ResourceStorage)
    }
    /// Mutates the single header payload without creating a semantic table mirror.
    pub fn store_header_bits(
        &mut self,
        pc: u32,
        slot: usize,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Error<Infallible>> {
        self.require_complete()?;
        let address = self.resource_address(slot)?;
        self.checked_header(pc, slot, address)?;
        let header = self
            .headers
            .get_mut(slot)
            .ok_or(Error::ForeignPointer { pc, address })?;
        write_bytes(
            &mut header.bytes,
            pc,
            address,
            address.wrapping_add(offset),
            width,
            value,
        )
        .map_err(Error::ResourceStorage)
    }
    fn checked_header(
        &self,
        pc: u32,
        slot: usize,
        address: u32,
    ) -> Result<&Header, Error<Infallible>> {
        if address == 0 {
            return Err(Error::ResourceStorage(CommandStorageError::NullAddress {
                pc,
                address,
            }));
        }
        self.headers
            .get(slot)
            .filter(|header| header.base == address)
            .ok_or(Error::ForeignPointer { pc, address })
    }
    fn require_complete<E>(&self) -> Result<(), Error<E>> {
        if self.completed && !self.ordinary_terminal && !self.context.core().is_retired() {
            Ok(())
        } else {
            Err(Error::NotComplete)
        }
    }
    /// Whether every source operation completed successfully.
    pub const fn completed(&self) -> bool {
        self.completed
    }
    /// Retained partial driver from a terminal typed constructor failure.
    pub const fn failed_driver(&self) -> Option<&Driver> {
        self.failed_driver.as_ref()
    }
    /// Actual auxiliary 52-byte resource region after its completed clear.
    pub const fn aux_bytes(&self) -> &[Option<u8>; AUX_BYTES] {
        &self.aux
    }

    /// Reads an outer global word or the actual context-global alias.
    pub fn resource_word(&self, pc: u32, address: u32) -> Result<u32, Error<Infallible>> {
        if address == CONTEXT_GLOBAL {
            return Ok(self.context.core().global_context());
        }
        if let Some(loader) = &self.loader {
            let value = match address {
                0x7D9F0 => Some(loader.chunk_global()),
                0x7DA2C => Some(loader.read_global()),
                _ => None,
            };
            if let Some(value) = value {
                return value.ok_or(Error::LoaderAdoption);
            }
        }
        read_resource(&self.globals, pc, RESOURCE_BASE, address, 4).map_err(Error::ResourceStorage)
    }

    /// Writes actual outer resource bytes and returns the completed before/after store.
    pub fn write_resource_word(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Error<Infallible>> {
        self.require_complete()?;
        if address == CONTEXT_GLOBAL {
            return Err(Error::ResourceAddress { address });
        }
        if self.loader.is_some()
            && [0x7D9F0u32, 0x7DA2C].iter().any(|base| {
                u64::from(address) < u64::from(*base) + 4
                    && u64::from(address) + u64::from(width) > u64::from(*base)
            })
        {
            return Err(Error::ResourceAddress { address });
        }
        write_bytes(&mut self.globals, pc, RESOURCE_BASE, address, width, value)
            .map_err(Error::ResourceStorage)
    }

    fn validate_span<E>(
        &self,
        pc: u32,
        base: u32,
        bytes: u32,
        header_index: usize,
    ) -> Result<(), Error<E>> {
        if base == 0 {
            return Ok(());
        }
        if u64::from(base) + u64::from(bytes) > 0x1_0000_0000 {
            return Err(Error::AllocationSpan { pc, base, bytes });
        }
        let mut spans = Vec::new();
        if let Some(context) = self.context.core().context_base() {
            spans.push((context, 0x170));
        }
        if let Some(commands) = self.context.core().commands().first() {
            spans.push((
                commands.guest_base(),
                crate::sound_context_init::COMMAND_STORAGE_BYTES,
            ));
        }
        spans.push((RESOURCE_BASE, RESOURCE_END - RESOURCE_BASE));
        spans.push((AUX_BASE, AUX_BYTES as u32));
        for bank in self.ordinary.iter().flatten() {
            spans.push((
                bank.descriptors().address(),
                bank.descriptors().count().saturating_mul(20),
            ));
        }
        for table in [&self.mode1, &self.master_mode1].into_iter().flatten() {
            spans.push((
                table.descriptor_guest_base(),
                table.count().saturating_mul(16),
            ));
        }
        if let Some(zone) = &self.zone {
            spans.push((
                zone.table_address().wrapping_sub(4),
                u32::try_from(zone.byte_len()).map_err(|_| Error::AllocationSpan {
                    pc,
                    base,
                    bytes,
                })?,
            ));
        }
        if let Some(loader) = &self.loader {
            if let Some(chunk) = loader.chunk_global() {
                spans.push((chunk, 0x68));
            }
            if let Some(buffer) = loader.read_global() {
                spans.push((buffer, 0x4000));
            }
        }
        for (index, header) in self.headers.iter().enumerate() {
            if index != header_index {
                spans.push((header.base, 16));
            }
        }
        for attempt in &self.attempts {
            if let Construction::Complete(driver) = attempt {
                spans.push((driver.address(), 0x64));
                if let Some(queue) = driver.queue() {
                    let bytes = u32::try_from(queue.nodes().len())
                        .ok()
                        .and_then(|n| n.checked_mul(0x1C))
                        .ok_or(Error::AllocationSpan {
                            pc,
                            base: driver.command_address(),
                            bytes: u32::MAX,
                        })?;
                    spans.push((driver.command_address(), bytes));
                }
                for record in driver.records() {
                    spans.push((record.address(), 0x4C));
                }
            }
        }
        if let Some(aux) = &self.aux_68 {
            spans.push((aux.base, 0x68));
        }
        if let Some(aux) = &self.aux_4000 {
            spans.push((aux.base, 0x4000));
        }
        for (other, other_bytes) in spans {
            if overlaps(base, bytes, other, other_bytes) {
                return Err(Error::OverlappingAllocation {
                    first: other,
                    second: base,
                });
            }
        }
        Ok(())
    }

    fn resource_store<E>(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<E>> {
        let store = if (AUX_BASE..AUX_BASE + AUX_BYTES as u32).contains(&address) {
            write_bytes(&mut self.aux, pc, AUX_BASE, address, width, value)
        } else {
            write_bytes(&mut self.globals, pc, RESOURCE_BASE, address, width, value)
        }
        .map_err(Error::ResourceStorage)?;
        observe(Event::Resource(store));
        Ok(())
    }
}

impl Table {
    /// Parses the fresh resource boundary without executing any constructor or clearing inputs.
    pub fn from_us_gam(
        source: &[u8],
        cpu: SoundInitAllocator,
        spu: SpuAllocator,
        pending: Pending,
    ) -> Result<Self, ResourceError> {
        let globals =
            resource_array::<{ (RESOURCE_END - RESOURCE_BASE) as usize }>(source, RESOURCE_BASE)?;
        let context_bytes = resource_array::<4>(source, CONTEXT_GLOBAL)?;
        let fresh = read_resource(&context_bytes, 0x50238, CONTEXT_GLOBAL, CONTEXT_GLOBAL, 4)
            .map_err(|_| ResourceError::Truncated {
                address: CONTEXT_GLOBAL,
            })?;
        if fresh != 0 {
            return Err(ResourceError::NonFreshContext { value: fresh });
        }
        Ok(Self {
            context: ContextInitState::new(),
            cpu,
            spu,
            pending,
            globals,
            // 7E484 is outside US.GAM initialized data; 52458 clears it before use.
            aux: [None; AUX_BYTES],
            headers: Vec::new(),
            attempts: Vec::new(),
            failed_driver: None,
            aux_68: None,
            aux_4000: None,
            loader: None,
            mode1: None,
            master_mode1: None,
            zone: None,
            ordinary: std::array::from_fn(|_| None),
            ordinary_terminal: false,
            resident: None,
            started: false,
            completed: false,
        })
    }
    /// Executes the fresh constructor once, retaining all state after ordinary Null or typed error.
    pub fn construct<S: Services>(
        &mut self,
        services: &mut S,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<S::Error>> {
        if self.started {
            return Err(Error::AlreadyStarted);
        }
        self.started = true;
        for address in [0x7D9F4, 0x7DA00, AUX_BASE] {
            let count = match address {
                0x7D9F4 => 0x0C,
                0x7DA00 => 0x18,
                _ => AUX_BYTES as u32,
            };
            for index in 0..count {
                self.resource_store(0x657D4, address.wrapping_add(index), 1, 0, observe)?;
            }
        }
        for (pc, address) in [
            (0x52464, 0x7DA18),
            (0x52468, 0x7DA1C),
            (0x5246C, 0x7DA20),
            (0x52470, 0x7DA24),
            (0x52474, 0x7DA28),
            (0x52478, 0x7D9F0),
            (0x5247C, 0x7DA2C),
        ] {
            self.resource_store(pc, address, 4, 0, observe)?;
        }

        self.context
            .construct_with_service_observed(
                ContextInitInput {
                    existing_context: 0,
                    word_00: 24,
                    word_04: 1,
                    word_08: 0x8000_0000,
                    word_0c: 2,
                },
                &mut self.cpu,
                &mut self.spu,
                services,
                |event| observe(Event::Context(event)),
            )
            .map_err(Error::Context)?;

        for index in 0..HEADER_COUNT {
            let base = self
                .cpu
                .allocate_aligned_observed(16, 0x5236C, &mut |event| {
                    observe(Event::Allocator(event))
                });
            self.headers.push(Header {
                base,
                bytes: [None; 16],
            });
            self.resource_store(
                0x52374,
                0x7DA00u32.wrapping_add((index as u32).wrapping_mul(4)),
                4,
                base,
                observe,
            )?;
            self.validate_span(0x657D4, base, 16, index)?;
            if base == 0 {
                // 657BC branches directly to return; its delay slot sets v0=0.
                continue;
            }
            let bytes = &mut self
                .headers
                .get_mut(index)
                .ok_or(Error::ResourceAddress { address: base })?
                .bytes;
            for offset in 0..16u32 {
                let store = write_bytes(bytes, 0x657D4, base, base.wrapping_add(offset), 1, 0)
                    .map_err(Error::ResourceStorage)?;
                observe(Event::Resource(store));
            }
        }

        for (index, mode, count, slot_pc) in [
            (0usize, 0u32, 128u32, 0x523B4),
            (1, 1, 32, 0x523D0),
            (2, 1, 16, 0x523E4),
        ] {
            let result = {
                let mut adapter = Mode1Adapter {
                    services,
                    spu: &mut self.spu,
                };
                crate::sound_native_driver::construct(
                    DriverInput {
                        mode,
                        record_count: count,
                    },
                    &mut self.context,
                    &mut self.pending,
                    &mut self.cpu,
                    &mut adapter,
                    &mut |event| observe(Event::Driver(event)),
                )
            };
            match result {
                Ok(construction) => {
                    let returned = match &construction {
                        Construction::Complete(driver) => driver.address(),
                        Construction::Null(_) => 0,
                    };
                    self.attempts.push(construction);
                    self.resource_store(
                        slot_pc,
                        0x7D9F4u32.wrapping_add((index as u32).wrapping_mul(4)),
                        4,
                        returned,
                        observe,
                    )?;
                }
                Err(failure) => {
                    let crate::sound_native_driver::ConstructionFailure { error, driver } =
                        *failure;
                    self.failed_driver = Some(driver);
                    return Err(Error::Driver(Box::new(error)));
                }
            }
        }

        let base = self
            .cpu
            .allocate_aligned_observed(0x68, 0x523E8, &mut |event| {
                observe(Event::Allocator(event))
            });
        self.validate_span(0x523F0, base, 0x68, usize::MAX)?;
        self.aux_68 = Some(AuxAllocation {
            base,
            bytes: vec![None; if base == 0 { 0 } else { 0x68 }],
        });
        self.resource_store(0x523F0, 0x7D9F0, 4, base, observe)?;
        let base = self
            .cpu
            .allocate_aligned_observed(0x4000, 0x523F4, &mut |event| {
                observe(Event::Allocator(event))
            });
        self.validate_span(0x52408, base, 0x4000, usize::MAX)?;
        self.aux_4000 = Some(AuxAllocation {
            base,
            bytes: vec![None; if base == 0 { 0 } else { 0x4000 }],
        });
        self.resource_store(0x52408, 0x7DA2C, 4, base, observe)?;
        self.completed = true;
        Ok(())
    }

    /// Moves the same completed context into its live buffer/stream owners. No source stores run.
    /// Driver identities and every outer allocation are moved unchanged; failure returns all owners.
    pub fn into_live(self) -> Result<LiveTable, Box<LiveTransferFailure>> {
        if !self.completed {
            return Err(Box::new(LiveTransferFailure {
                error: None,
                table: self,
            }));
        }
        match SoundContextOwner::from_constructor(self.context) {
            Ok(context) => Ok(Table {
                context,
                cpu: self.cpu,
                spu: self.spu,
                pending: self.pending,
                globals: self.globals,
                aux: self.aux,
                headers: self.headers,
                attempts: self.attempts,
                failed_driver: self.failed_driver,
                aux_68: self.aux_68,
                aux_4000: self.aux_4000,
                loader: self.loader,
                mode1: self.mode1,
                master_mode1: self.master_mode1,
                zone: self.zone,
                ordinary: self.ordinary,
                ordinary_terminal: self.ordinary_terminal,
                resident: self.resident,
                started: self.started,
                completed: self.completed,
            }),
            Err(failure) => Err(Box::new(LiveTransferFailure {
                error: Some(failure.error),
                table: Table {
                    context: failure.state,
                    cpu: self.cpu,
                    spu: self.spu,
                    pending: self.pending,
                    globals: self.globals,
                    aux: self.aux,
                    headers: self.headers,
                    attempts: self.attempts,
                    failed_driver: self.failed_driver,
                    aux_68: self.aux_68,
                    aux_4000: self.aux_4000,
                    loader: self.loader,
                    mode1: self.mode1,
                    master_mode1: self.master_mode1,
                    zone: self.zone,
                    ordinary: self.ordinary,
                    ordinary_terminal: self.ordinary_terminal,
                    resident: self.resident,
                    started: self.started,
                    completed: self.completed,
                },
            })),
        }
    }
}

impl LiveTable {
    pub(crate) fn cd_parts_mut(
        &mut self,
    ) -> Option<(
        &mut SoundContextOwner,
        &mut crate::sound_loader_storage::LoaderStorage,
    )> {
        if !self.completed || self.ordinary_terminal {
            return None;
        }
        self.loader
            .as_mut()
            .map(|loader| (&mut self.context, loader))
    }
    /// Actual live context, whose core retains the drivers' constructor lifetime.
    pub const fn live_context(&self) -> &SoundContextOwner {
        &self.context
    }
}

struct Mode1Adapter<'a, S> {
    services: &'a mut S,
    spu: &'a mut SpuAllocator,
}
impl<S: Services> Mode1Service for Mode1Adapter<'_, S> {
    type Error = S::Error;
    fn mode1(
        &mut self,
        driver: &mut Driver,
        context: &mut ContextInitState,
        cpu: &mut SoundInitAllocator,
        observe: &mut dyn FnMut(DriverEvent),
    ) -> Result<u32, Self::Error> {
        self.services.mode1(driver, context, cpu, self.spu, observe)
    }
}

fn resource_array<const N: usize>(
    source: &[u8],
    base: u32,
) -> Result<[Option<u8>; N], ResourceError> {
    let start = usize::try_from(base - US_GAM_BIAS)
        .map_err(|_| ResourceError::Truncated { address: base })?;
    let end = start
        .checked_add(N)
        .ok_or(ResourceError::Truncated { address: base })?;
    let bytes = source
        .get(start..end)
        .ok_or(ResourceError::Truncated { address: base })?;
    let mut result = [None; N];
    for (output, input) in result.iter_mut().zip(bytes) {
        *output = Some(*input);
    }
    Ok(result)
}

fn read_resource(
    bytes: &[Option<u8>],
    pc: u32,
    base: u32,
    address: u32,
    width: u8,
) -> Result<u32, CommandStorageError> {
    if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(CommandStorageError::UnalignedAddress { pc, address, width });
    }
    if address == 0 {
        return Err(CommandStorageError::NullAddress { pc, address });
    }
    let offset = address.wrapping_sub(base);
    let start =
        usize::try_from(offset).map_err(|_| CommandStorageError::ForeignAddress { pc, address })?;
    let end = start
        .checked_add(usize::from(width))
        .filter(|end| *end <= bytes.len())
        .ok_or(CommandStorageError::ForeignAddress { pc, address })?;
    let mut raw = [None; 4];
    let source = bytes
        .get(start..end)
        .ok_or(CommandStorageError::ForeignAddress { pc, address })?;
    for (out, input) in raw.iter_mut().zip(source) {
        *out = *input;
    }
    let mut value = 0u32;
    for (shift, byte) in (0..32).step_by(8).zip(raw).take(usize::from(width)) {
        value |= u32::from(byte.ok_or(CommandStorageError::MissingBytes {
            pc,
            address,
            width,
            bytes: raw,
        })?) << shift;
    }
    Ok(value)
}

fn write_bytes(
    bytes: &mut [Option<u8>],
    pc: u32,
    base: u32,
    address: u32,
    width: u8,
    value: u32,
) -> Result<Store, CommandStorageError> {
    if address == 0 {
        return Err(CommandStorageError::NullAddress { pc, address });
    }
    let offset = address.wrapping_sub(base);
    let start =
        usize::try_from(offset).map_err(|_| CommandStorageError::ForeignAddress { pc, address })?;
    let end = start
        .checked_add(usize::from(width))
        .filter(|end| *end <= bytes.len())
        .ok_or(CommandStorageError::ForeignAddress { pc, address })?;
    if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(CommandStorageError::UnalignedAddress { pc, address, width });
    }
    let target = bytes
        .get_mut(start..end)
        .ok_or(CommandStorageError::ForeignAddress { pc, address })?;
    let mut before = [None; 4];
    let mut after = [None; 4];
    for (((old, new), byte), value) in before
        .iter_mut()
        .zip(&mut after)
        .zip(target)
        .zip(value.to_le_bytes())
    {
        *old = *byte;
        *byte = Some(value);
        *new = *byte;
    }
    Ok(Store {
        pc,
        address,
        width,
        before,
        after,
    })
}

fn overlaps(first: u32, first_bytes: u32, second: u32, second_bytes: u32) -> bool {
    if first == 0 || second == 0 {
        return false;
    }
    let first_end = u64::from(first) + u64::from(first_bytes);
    let second_end = u64::from(second) + u64::from(second_bytes);
    u64::from(first) < second_end && u64::from(second) < first_end
}

/// A `52C88` read silenced by ADR 0037 (packet buffers) or ADR 0042 (selector `0xFFFF`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct PacketSelectorRead {
    /// Source load instruction.
    pub pc: u32,
    /// Computed guest byte address.
    pub address: u32,
    /// Index of the original double buffer allocation, or `None` outside both buffers.
    pub buffer: Option<usize>,
}

/// Narrow selector adapter joining the retained table/zone owner with live engine words.
///
/// The current language is read from the borrowed [`crate::engine_globals::Globals`] only when
/// `52C5C` is reached. No language snapshot or second zone payload is created.
pub struct LanguageSelector<'a, C: TableContext> {
    table: &'a mut Table<C>,
    words: &'a crate::engine_globals::Globals,
    zone_pointer: Option<u32>,
    dpsx: Option<DpsxMapping<'a>>,
    packets: &'a [(u32, u32)],
    packet_read: Option<&'a mut dyn FnMut(PacketSelectorRead)>,
}

#[derive(Clone, Copy)]
pub(crate) struct DpsxMapping<'a> {
    pub(crate) base: u32,
    pub(crate) source: &'a [u8],
    pub(crate) writes: &'a std::collections::BTreeMap<u32, u32>,
}
impl DpsxMapping<'_> {
    pub(crate) fn bits(&self, address: u32, width: u8) -> Option<u32> {
        let offset = address.checked_sub(self.base)?;
        let mut result = 0u32;
        for i in 0..u32::from(width) {
            let relative = offset.checked_add(i)?;
            let original = *self.source.get(usize::try_from(relative).ok()?)?;
            let byte = self
                .writes
                .get(&(relative & !3))
                .map_or(original, |v| (v >> ((relative & 3) * 8)) as u8);
            result |= u32::from(byte) << (8 * i);
        }
        Some(result)
    }
}

impl<'a, C: TableContext> LanguageSelector<'a, C> {
    /// Adds only allocator-derived `13BF4` spans and a call-local diagnostic sink.
    pub fn with_packet_buffers(
        mut self,
        spans: &'a [(u32, u32)],
        observe: &'a mut dyn FnMut(PacketSelectorRead),
    ) -> Self {
        self.packets = spans;
        self.packet_read = Some(observe);
        self
    }
}

impl<C: TableContext> Table<C> {
    /// Borrows this actual table and external engine words for one `52C14` selection.
    pub fn language_selector<'a>(
        &'a mut self,
        words: &'a crate::engine_globals::Globals,
    ) -> LanguageSelector<'a, C> {
        LanguageSelector {
            table: self,
            words,
            zone_pointer: None,
            dpsx: None,
            packets: &[],
            packet_read: None,
        }
    }

    /// Borrows the actual live DPSX for a `52C88` address leaving the SPSX mapping span.
    /// The reached weak-barrel sound argument computes such an alias. Both original bytes
    /// and completed DPSX writes remain owned by the same World, without a copied fixture.
    pub fn language_selector_with_dpsx<'a>(
        &'a mut self,
        words: &'a crate::engine_globals::Globals,
        base: u32,
        source: &'a [u8],
        writes: &'a std::collections::BTreeMap<u32, u32>,
    ) -> LanguageSelector<'a, C> {
        let mut selector = self.language_selector(words);
        selector.dpsx = Some(DpsxMapping {
            base,
            source,
            writes,
        });
        selector
    }

    fn selector_slot_address(&self, slot: u32) -> Result<u32, crate::ActorError> {
        self.require_complete().map_err(native_resource_error)?;
        self.resource_word(0x52C2C, 0x7DA00u32.wrapping_add(slot.wrapping_mul(4)))
            .map_err(native_resource_error)
    }

    fn selector_slot_count(&self, slot: u32) -> Result<u32, crate::ActorError> {
        let slot = usize::try_from(slot)
            .map_err(|_| crate::ActorError::Range("native sound resource slot".into()))?;
        self.header_bits(0x52CA4, slot, 0, 4)
            .map_err(native_resource_error)
    }

    fn selector_zone(
        &self,
        pc: u32,
        pointer: u32,
    ) -> Result<&crate::sound_language_resources::LanguageResources, crate::ActorError> {
        self.zone
            .as_ref()
            .filter(|zone| zone.table_address() == pointer)
            .ok_or_else(|| {
                native_resource_error(Error::ForeignPointer {
                    pc,
                    address: pointer,
                })
            })
    }

    fn selector_language_mask(&self, pointer: u32) -> Result<u32, crate::ActorError> {
        self.selector_zone(0x52C48, pointer)?
            .table_word(0x52C48, pointer)
            .map_err(native_language_error)
    }

    fn selector_mapping_byte(&self, pointer: u32, offset: u32) -> Result<u8, crate::ActorError> {
        let zone = self.selector_zone(0x52C7C, pointer)?;
        let base = zone
            .table_word(0x52C7C, pointer.wrapping_add(8))
            .map_err(native_language_error)?;
        zone.mapping_byte(0x52C88, base.wrapping_add(offset))
            .map_err(native_language_error)
    }
}

impl<C: TableContext> crate::startup_sound_select::Resources for LanguageSelector<'_, C> {
    fn slot_address(&mut self, slot: u32) -> Result<u32, crate::ActorError> {
        self.table.selector_slot_address(slot)
    }

    fn slot_count(&mut self, slot: u32) -> Result<u32, crate::ActorError> {
        self.table.selector_slot_count(slot)
    }

    fn language_mask(&mut self) -> Result<Option<u32>, crate::ActorError> {
        self.table
            .require_complete()
            .map_err(native_resource_error)?;
        let pointer = self
            .table
            .resource_word(0x52C38, crate::sound_language_resources::LANGUAGE_GLOBAL)
            .map_err(native_resource_error)?;
        self.zone_pointer = (pointer != 0).then_some(pointer);
        if pointer == 0 {
            Ok(None)
        } else {
            self.table.selector_language_mask(pointer).map(Some)
        }
    }

    fn language(&mut self) -> Result<u32, crate::ActorError> {
        self.words.read(0x52C5C, 0x7F280, 4)
    }

    fn mapped_selector(&mut self, offset: u32, selector: u16) -> Result<u8, crate::ActorError> {
        let pointer = self
            .zone_pointer
            .ok_or_else(|| crate::ActorError::Unsupported {
                what: "native sound language mapping requested before 52C38".into(),
                site: None,
            })?;
        let zone = self.table.selector_zone(0x52C7C, pointer)?;
        let base = zone
            .table_word(0x52C7C, pointer.wrapping_add(8))
            .map_err(native_language_error)?;
        let address = base.wrapping_add(offset);
        match zone.mapping_byte(0x52C88, address) {
            Ok(byte) => Ok(byte),
            Err(error @ crate::sound_language_resources::Error::MappingBounds { .. }) => {
                if let Some(dpsx) = &self.dpsx
                    && let Some(relative) = address.checked_sub(dpsx.base)
                    && let Some(original) = dpsx.source.get(relative as usize)
                {
                    return Ok(dpsx
                        .writes
                        .get(&(relative & !3))
                        .map_or(*original, |word| (word >> ((relative & 3) * 8)) as u8));
                }
                let buffer = self.packets.iter().position(|&(base, bytes)| {
                    address
                        .checked_sub(base)
                        .is_some_and(|offset| offset < bytes)
                });
                if buffer.is_some() || selector == u16::MAX {
                    if let Some(observe) = &mut self.packet_read {
                        observe(PacketSelectorRead {
                            pc: 0x52C88,
                            address,
                            buffer,
                        });
                    }
                    return Ok(0xFF);
                }
                Err(native_language_error(error))
            }
            Err(error) => Err(native_language_error(error)),
        }
    }
}

impl<C: TableContext> crate::startup_sound_select::Resources for Table<C> {
    fn slot_address(&mut self, slot: u32) -> Result<u32, crate::ActorError> {
        self.selector_slot_address(slot)
    }
    fn slot_count(&mut self, slot: u32) -> Result<u32, crate::ActorError> {
        self.selector_slot_count(slot)
    }
    fn language_mask(&mut self) -> Result<Option<u32>, crate::ActorError> {
        self.require_complete().map_err(native_resource_error)?;
        let pointer = self
            .resource_word(0x52C38, crate::sound_language_resources::LANGUAGE_GLOBAL)
            .map_err(native_resource_error)?;
        if pointer == 0 {
            Ok(None)
        } else {
            self.selector_language_mask(pointer).map(Some)
        }
    }
    fn language(&mut self) -> Result<u32, crate::ActorError> {
        Err(crate::ActorError::Unsupported {
            what: "native sound current language owner at 7F280 (52C5C)".into(),
            site: None,
        })
    }
    fn mapped_selector(&mut self, offset: u32, _selector: u16) -> Result<u8, crate::ActorError> {
        let pointer = self
            .resource_word(0x52C38, crate::sound_language_resources::LANGUAGE_GLOBAL)
            .map_err(native_resource_error)?;
        self.selector_mapping_byte(pointer, offset)
    }
}
fn native_language_error(error: crate::sound_language_resources::Error) -> crate::ActorError {
    crate::ActorError::Unsupported {
        what: format!("native sound language resources: {error}"),
        site: None,
    }
}
fn native_resource_error(error: Error<Infallible>) -> crate::ActorError {
    crate::ActorError::Unsupported {
        what: format!("native sound resources: {error}"),
        site: None,
    }
}

mod start;
pub(crate) use start::{ConstructorOwners, RecordConstructor};
pub use start::{StartError, StartEvent};
