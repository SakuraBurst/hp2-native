//! Source 52758 / zone part of 526A4 / complete 528B4 control flow on the retained native owners.
use super::*;
use crate::sound_language_resources::{self as zone, LanguageResources};
use crate::sound_native_machine::{self as machine, Machine};
use crate::sound_ordinary_resources::Headers;
use crate::sound_sdk_platform::Platform;
use crate::sound_spsx_load::{self as load, OrdinaryResourceTable};
use crate::sound_voice_init::SoundVoiceInit;
type HeaderError = Error<Infallible>;
/// Failure in the actual shared slot-three header or its zone descriptor payload.
#[derive(Debug)]
pub enum ZoneAccessError {
    /// Actual slot pointer/header access failed.
    Header(HeaderError),
    /// Actual descriptor payload access failed.
    Resource(zone::Error),
}
impl fmt::Display for ZoneAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "zone resource access: {self:?}")
    }
}
impl std::error::Error for ZoneAccessError {}
/// First zone-resource operation failure, retaining every completed source prefix.
#[derive(Debug)]
pub enum ZoneError {
    /// Required constructor, adopted loader or one-shot resource lifetime is unavailable.
    Lifecycle,
    /// Actual native header/global access failed.
    Table(HeaderError),
    /// Actual owned zone payload access failed.
    Resource(zone::Error),
    /// Source initialization/relocation failed against the actual globals.
    Global(zone::Error<HeaderError>),
    /// Actual native MODE1 entry failed after its source prefix.
    Load(Box<machine::SpsxLoadError<ZoneAccessError>>),
    /// Actual native ownership, CD/DMA or chunk operation failed.
    Native(machine::Error),
}
impl fmt::Display for ZoneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native zone sound: {self:?}")
    }
}
impl std::error::Error for ZoneError {}
/// Completed effects of zone initialization, selection and loading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneEvent {
    /// Actual relocation header/global write.
    Resource(zone::Event),
    /// Actual header, chunk or phase store from 528B4.
    Store(crate::effect_nodes::Store),
    /// Native 50274 prefix and descriptor writes.
    Load(load::Event),
}
/// Actual source selector and finite host bounds for one 528B4 invocation.
pub struct ZoneUpdate {
    /// Original a0 mask; the camera-zone wrapper forms it with a wrapping variable shift.
    pub requested_mask: u32,
    /// Diagnostic address of the native CD Setmode caller's parameter word.
    pub parameter_address: u32,
    /// Maximum work for a native SDK wait; not an original timeout or completion input.
    pub budget: usize,
}
struct Globals<'a> {
    core: &'a ContextInitState,
    bytes: &'a mut [Option<u8>],
}
impl zone::GlobalAccess for Globals<'_> {
    type Error = HeaderError;
    fn context_word(&self, _: u32) -> Result<u32, HeaderError> {
        Ok(self.core.global_context())
    }
    fn global_word(&self, pc: u32, address: u32) -> Result<u32, HeaderError> {
        read_resource(self.bytes, pc, RESOURCE_BASE, address, 4).map_err(Error::ResourceStorage)
    }
    fn store_global_word(&mut self, pc: u32, address: u32, value: u32) -> Result<(), HeaderError> {
        write_bytes(self.bytes, pc, RESOURCE_BASE, address, 4, value)
            .map(|_| ())
            .map_err(Error::ResourceStorage)
    }
}
impl<C: TableContext> Table<C> {
    /// The one retained zone payload, including all loader descriptor mutations.
    pub const fn zone_resources(&self) -> Option<&LanguageResources> {
        self.zone.as_ref()
    }
    /// Moves and initializes the checked SPSX zone table without duplicating its mutable rows.
    pub fn register_zone_resources(
        &mut self,
        resources: LanguageResources,
        mut observe: impl FnMut(ZoneEvent),
    ) -> Result<(), ZoneError> {
        self.require_complete().map_err(ZoneError::Table)?;
        if self.zone.is_some()
            || self.ordinary_terminal
            || self.ordinary.get(3).is_some_and(Option::is_some)
        {
            return Err(ZoneError::Lifecycle);
        }
        self.validate_span(
            0x52778,
            resources.table_address().wrapping_sub(4),
            u32::try_from(resources.byte_len()).map_err(|_| ZoneError::Lifecycle)?,
            HEADER_COUNT,
        )
        .map_err(ZoneError::Table)?;
        self.zone = Some(resources);
        let resource = self.zone.as_mut().ok_or(ZoneError::Lifecycle)?;
        let result = resource
            .initialize_52758(
                resource.relocation_count(),
                &mut Globals {
                    core: self.context.core(),
                    bytes: &mut self.globals,
                },
                |e| observe(ZoneEvent::Resource(e)),
            )
            .map(|_| ())
            .map_err(ZoneError::Global);
        self.ordinary_terminal |= result.is_err();
        result
    }
    /// Executes the zone-row prefix of 526A4; the auxiliary relocation remains its following call.
    pub fn relocate_zone_resources(
        &mut self,
        end_position: u32,
        mut observe: impl FnMut(ZoneEvent),
    ) -> Result<(), ZoneError> {
        self.require_complete().map_err(ZoneError::Table)?;
        if self.ordinary_terminal {
            return Err(ZoneError::Lifecycle);
        }
        if self
            .resource_word(0x526AC, zone::LANGUAGE_GLOBAL)
            .map_err(ZoneError::Table)?
            == 0
        {
            return Ok(());
        }
        let resource = self.zone.as_mut().ok_or(ZoneError::Lifecycle)?;
        let result = resource
            .relocate_language_526a4(
                end_position,
                &mut Globals {
                    core: self.context.core(),
                    bytes: &mut self.globals,
                },
                |e| observe(ZoneEvent::Resource(e)),
            )
            .map(|_| ())
            .map_err(ZoneError::Global);
        self.ordinary_terminal |= result.is_err();
        result
    }
    fn zone_word(&self, pc: u32, address: u32) -> Result<u32, ZoneError> {
        self.zone
            .as_ref()
            .ok_or(ZoneError::Lifecycle)?
            .table_word(pc, address)
            .map_err(ZoneError::Resource)
    }
    fn zone_pointer(&self, pc: u32) -> Result<u32, ZoneError> {
        let pointer = self
            .resource_word(pc, zone::LANGUAGE_GLOBAL)
            .map_err(ZoneError::Table)?;
        if pointer != 0
            && self
                .zone
                .as_ref()
                .is_none_or(|zone| zone.table_address() != pointer)
        {
            return Err(ZoneError::Table(Error::ForeignPointer {
                pc,
                address: pointer,
            }));
        }
        Ok(pointer)
    }
    fn zone_store(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        observe: &mut impl FnMut(ZoneEvent),
    ) -> Result<(), ZoneError> {
        self.zone
            .as_mut()
            .ok_or(ZoneError::Lifecycle)?
            .store_table_word(pc, address, value)
            .map_err(ZoneError::Resource)?;
        observe(ZoneEvent::Store(crate::effect_nodes::Store {
            pc,
            address,
            width: 4,
            value,
        }));
        Ok(())
    }
    fn zone_header_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut impl FnMut(ZoneEvent),
    ) -> Result<(), ZoneError> {
        let store = self
            .store_header_bits(pc, 3, offset, 4, value)
            .map_err(ZoneError::Table)?;
        observe(ZoneEvent::Store(crate::effect_nodes::Store {
            pc,
            address: store.address,
            width: 4,
            value,
        }));
        Ok(())
    }
    fn zone_chunk_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut impl FnMut(ZoneEvent),
    ) -> Result<(), ZoneError> {
        let address = self.resource_word(pc, 0x7D9F0).map_err(ZoneError::Table)?;
        let loader = self.loader.as_mut().ok_or(ZoneError::Lifecycle)?;
        let (chunk, _, _) = loader
            .parts_mut()
            .map_err(|e| ZoneError::Table(Error::Loader(e)))?;
        if chunk.guest_base() != address {
            return Err(ZoneError::Table(Error::ForeignPointer { pc, address }));
        }
        chunk.store_word_at(pc, offset, value).map_err(|e| {
            ZoneError::Table(Error::Loader(
                crate::sound_loader_storage::Error::Descriptor(e),
            ))
        })?;
        observe(ZoneEvent::Store(crate::effect_nodes::Store {
            pc,
            address: address.wrapping_add(offset),
            width: 4,
            value,
        }));
        Ok(())
    }
}
struct Resource<'a> {
    address: u32,
    headers: ordinary::HeaderView<'a>,
    zone: &'a mut LanguageResources,
}
impl OrdinaryResourceTable for Resource<'_> {
    type Error = ZoneAccessError;
    fn resource_address(&self) -> u32 {
        self.address
    }
    fn header_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.headers
            .word(
                pc,
                3,
                u8::try_from(offset)
                    .map_err(|_| ZoneAccessError::Resource(zone::Error::Layout("header offset")))?,
            )
            .map_err(ZoneAccessError::Header)
    }
    fn store_header_word(&mut self, offset: u32, value: u32) -> Result<(), Self::Error> {
        self.store_header_word_at(offset, value, 0)
    }
    fn store_header_word_at(
        &mut self,
        offset: u32,
        value: u32,
        pc: u32,
    ) -> Result<(), Self::Error> {
        self.headers
            .store(
                pc,
                3,
                u8::try_from(offset)
                    .map_err(|_| ZoneAccessError::Resource(zone::Error::Layout("header offset")))?,
                value,
            )
            .map_err(ZoneAccessError::Header)
    }
    fn descriptor_address(&self, index: u32, pc: u32) -> Result<u32, Self::Error> {
        Ok(self
            .header_word(12, pc)?
            .wrapping_add(index.wrapping_mul(20)))
    }
    fn descriptor_word(&self, index: u32, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.zone
            .descriptor_bits(
                pc,
                self.descriptor_address(index, pc)?.wrapping_add(offset),
                4,
            )
            .map_err(ZoneAccessError::Resource)
    }
    fn descriptor_half(&self, index: u32, offset: u32, pc: u32) -> Result<u16, Self::Error> {
        self.zone
            .descriptor_bits(
                pc,
                self.descriptor_address(index, pc)?.wrapping_add(offset),
                2,
            )
            .map(|v| v as u16)
            .map_err(ZoneAccessError::Resource)
    }
    fn store_descriptor_word(
        &mut self,
        index: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Self::Error> {
        self.store_descriptor_word_at(index, offset, value, 0)
    }
    fn store_descriptor_half(
        &mut self,
        index: u32,
        offset: u32,
        value: u16,
    ) -> Result<(), Self::Error> {
        self.store_descriptor_half_at(index, offset, value, 0)
    }
    fn store_descriptor_word_at(
        &mut self,
        index: u32,
        offset: u32,
        value: u32,
        pc: u32,
    ) -> Result<(), Self::Error> {
        let address = self.descriptor_address(index, pc)?.wrapping_add(offset);
        self.zone
            .store_descriptor_bits(pc, address, 4, value)
            .map_err(ZoneAccessError::Resource)
    }
    fn store_descriptor_half_at(
        &mut self,
        index: u32,
        offset: u32,
        value: u16,
        pc: u32,
    ) -> Result<(), Self::Error> {
        let address = self.descriptor_address(index, pc)?.wrapping_add(offset);
        self.zone
            .store_descriptor_bits(pc, address, 2, u32::from(value))
            .map_err(ZoneAccessError::Resource)
    }
}
impl LiveTable {
    pub(crate) fn update_zone<O>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        voices: &mut SoundVoiceInit,
        input: ZoneUpdate,
        mut observe: impl FnMut(ZoneEvent),
    ) -> Result<(), ZoneError> {
        if !self.completed || self.ordinary_terminal {
            return Err(ZoneError::Lifecycle);
        }
        let (sdk, machine) = platform.live_parts_mut().ok_or(ZoneError::Lifecycle)?;
        machine
            .check_dma_owners(&machine::DmaOwners {
                sdk,
                context: self.context.parts_mut().0,
                voices,
            })
            .map_err(ZoneError::Native)?;
        if !self.spu.belongs_to(self.context.core().identity()) {
            return Err(ZoneError::Native(machine::Error::ForeignSoundOwner));
        }
        if self
            .loader
            .as_ref()
            .is_some_and(|loader| !loader.belongs_to(self.context.core().identity()))
        {
            return Err(ZoneError::Native(machine::Error::ForeignSoundOwner));
        }
        let result = self.zone_flow(platform, voices, input, &mut observe);
        self.ordinary_terminal |= result.is_err();
        result
    }
    fn zone_flow<O>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        voices: &mut SoundVoiceInit,
        input: ZoneUpdate,
        observe: &mut impl FnMut(ZoneEvent),
    ) -> Result<(), ZoneError> {
        let pointer = self.zone_pointer(0x528B4)?;
        if pointer == 0 {
            return Ok(());
        }
        let state = self.zone_word(0x528D0, pointer)?;
        if state == u32::MAX {
            let chunk = self
                .resource_word(0x529E0, 0x7D9F0)
                .map_err(ZoneError::Table)?;
            let loader = self.loader.as_mut().ok_or(ZoneError::Lifecycle)?;
            let value = platform
                .io_operation(
                    &mut self.context,
                    loader,
                    voices,
                    input.budget,
                    machine::IoCall::Service(chunk),
                )
                .map_err(ZoneError::Native)?;
            if value == Some(0) {
                let chunk = self
                    .resource_word(0x529F4, 0x7D9F0)
                    .map_err(ZoneError::Table)?;
                let pointer = self.zone_pointer(0x529F8)?;
                let descriptor = self
                    .loader
                    .as_ref()
                    .and_then(|l| l.chunk())
                    .ok_or(ZoneError::Lifecycle)?;
                if descriptor.guest_base() != chunk {
                    return Err(ZoneError::Table(Error::ForeignPointer {
                        pc: 0x529FC,
                        address: chunk,
                    }));
                }
                let mask = descriptor.read_word_at(0x529FC, 0x64).map_err(|e| {
                    ZoneError::Table(Error::Loader(
                        crate::sound_loader_storage::Error::Descriptor(e),
                    ))
                })?;
                self.zone_store(0x52A04, pointer, mask, observe)?;
            }
            return Ok(());
        }
        if state != 0 {
            let pointer = self.zone_pointer(0x52A08)?;
            if self.zone_word(0x52A10, pointer)? == input.requested_mask {
                return Ok(());
            }
            if self
                .resource_word(0x52A20, 0x7DA0C)
                .map_err(ZoneError::Table)?
                != 0
            {
                self.zone_header_store(0x52A30, 0, 0, observe)?;
                self.zone_header_store(0x52A34, 12, 0, observe)?;
            }
            let pointer = self.zone_pointer(0x52A38)?;
            return self.zone_store(0x52A40, pointer, 0, observe);
        }
        let header = self
            .resource_word(0x528F4, 0x7DA0C)
            .map_err(ZoneError::Table)?;
        let availability = self.zone_word(0x528F8, pointer.wrapping_add(4))?;
        if header == 0 || input.requested_mask == 1 {
            return Ok(());
        }
        let mut row_offset = 12u32;
        for bit in 1..16u32 {
            let mask = 1u32 << bit;
            if input.requested_mask & availability & mask != 0 {
                let row = self.zone_pointer(0x52928)?.wrapping_add(row_offset);
                let count = self.zone_word(0x52934, row.wrapping_add(4))?;
                if count != 0 {
                    self.zone_header_store(0x52944, 0, count, observe)?;
                    let descriptors = self.zone_word(0x52948, row)?;
                    self.resource_word(0x5294C, 0x7D9F0)
                        .map_err(ZoneError::Table)?;
                    let read = self
                        .resource_word(0x52950, 0x7DA2C)
                        .map_err(ZoneError::Table)?;
                    self.zone_header_store(0x52954, 12, descriptors, observe)?;
                    for (pc, offset, value) in [
                        (0x52958, 0x54, read),
                        (0x52960, 0x4C, 0x4000),
                        (0x52968, 4, 2),
                        (0x5296C, 12, 1),
                    ] {
                        self.zone_chunk_store(pc, offset, value, observe)?;
                    }
                    let file_position = self.zone_word(0x52970, row.wrapping_add(8))?;
                    let requested_bytes = self.zone_word(0x5297C, row.wrapping_add(12))?;
                    let mut resource = Resource {
                        address: header,
                        headers: ordinary::HeaderView {
                            globals: &self.globals,
                            headers: &mut self.headers,
                        },
                        zone: self.zone.as_mut().ok_or(ZoneError::Lifecycle)?,
                    };
                    let value = platform
                        .load_spsx(
                            machine::SpsxOwners {
                                context: &mut self.context,
                                loader: self.loader.as_mut().ok_or(ZoneError::Lifecycle)?,
                                allocator: &mut self.spu,
                                resource: Some(&mut resource),
                            },
                            machine::SpsxInput {
                                load: load::LoadInput {
                                    mode: 1,
                                    file_position,
                                    requested_bytes,
                                },
                                parameter_address: input.parameter_address,
                                budget: input.budget,
                            },
                            &mut |e| observe(ZoneEvent::Load(e)),
                        )
                        .map_err(|e| ZoneError::Load(Box::new(e)))?;
                    if value == 0 {
                        self.zone_header_store(0x52990, 0, 0, observe)?;
                        self.zone_header_store(0x52998, 12, 0, observe)?;
                    }
                }
                break;
            }
            if availability & mask != 0 {
                row_offset = row_offset.wrapping_add(16);
            }
        }
        self.zone_chunk_store(0x529C0, 0x64, input.requested_mask, observe)?;
        let count = self
            .header_bits(0x529C4, 3, 0, 4)
            .map_err(ZoneError::Table)?;
        let pointer = self.zone_pointer(0x529C8)?;
        self.zone_store(
            0x529DC,
            pointer,
            if count != 0 {
                u32::MAX
            } else {
                input.requested_mask
            },
            observe,
        )
    }
}

impl LiveTable {
    pub(crate) fn attach_raw_image(
        &mut self,
        base: u32,
        bytes: Vec<Option<u8>>,
    ) -> Result<(), ZoneError> {
        self.require_complete().map_err(ZoneError::Table)?;
        if let Some(loader) = &self.loader {
            let b = loader.read_global().ok_or(ZoneError::Lifecycle)?;
            if u64::from(base) < u64::from(b) + loader.buffer().len() as u64
                && u64::from(b) < u64::from(base) + bytes.len() as u64
            {
                return Err(ZoneError::Lifecycle);
            }
        }
        self.context
            .completion_parts_mut()
            .3
            .attach_external(base, bytes)
            .map_err(|e| ZoneError::Native(machine::Error::CdStorage(e)))
    }
    pub(crate) fn take_raw_image(&mut self, base: u32) -> Result<Vec<Option<u8>>, ZoneError> {
        self.context
            .completion_parts_mut()
            .3
            .take_external(base)
            .map_err(|e| ZoneError::Native(machine::Error::CdStorage(e)))
    }
    pub(crate) fn raw_52814<O>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        voices: &mut SoundVoiceInit,
        start: Option<(u32, u32, u32)>,
        parameter_address: u32,
        budget: usize,
        observe: &mut impl FnMut(ZoneEvent),
    ) -> Result<u32, ZoneError> {
        let pointer = self.zone_pointer(0x52818)?;
        if pointer != 0 && self.zone_word(0x52828, pointer)? == u32::MAX {
            return Ok(0);
        }
        if let Some((destination, bytes, file_position)) = start {
            for (pc, off, v) in [
                (0x5286C, 0x54, destination),
                (0x52874, 0x4C, bytes),
                (0x52878, 4, 2),
                (0x5287C, 12, 1),
            ] {
                self.zone_chunk_store(pc, off, v, observe)?;
            }
            let value = platform
                .load_spsx::<Resource<'_>>(
                    machine::SpsxOwners {
                        context: &mut self.context,
                        loader: self.loader.as_mut().ok_or(ZoneError::Lifecycle)?,
                        allocator: &mut self.spu,
                        resource: None,
                    },
                    machine::SpsxInput {
                        load: load::LoadInput {
                            mode: 3,
                            file_position,
                            requested_bytes: bytes,
                        },
                        parameter_address,
                        budget,
                    },
                    &mut |e| observe(ZoneEvent::Load(e)),
                )
                .map_err(|e| ZoneError::Load(Box::new(e)))?;
            Ok(if value == 0 { 1 } else { 4 })
        } else {
            let chunk = self
                .resource_word(0x5284C, 0x7D9F0)
                .map_err(ZoneError::Table)?;
            let r = platform
                .io_operation(
                    &mut self.context,
                    self.loader.as_mut().ok_or(ZoneError::Lifecycle)?,
                    voices,
                    budget,
                    machine::IoCall::Service(chunk),
                )
                .map_err(ZoneError::Native)?;
            Ok(if r == Some(0) { 5 } else { 4 })
        }
    }
}
