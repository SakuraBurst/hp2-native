//! Native sound table and mode-1 resource registration used by startup wrappers.
//!
//! This owner moves the existing driver/six-pointer table and descriptor payload together. It does
//! not construct a context, infer language-mapping bytes, or claim prestart sound history.

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::sound_service::SoundDriverTable;
use crate::sound_stream_resources::{DescriptorRelocationReport, Mode1DescriptorTable};
use crate::startup_sound_select::Resources;

/// Simultaneous borrows of one actual producer and the registered source descriptor payload.
pub struct SoundRequestParts<'a> {
    /// Source allocation layout of this producer's driver and records.
    pub layout: crate::sound_request::LogicalGroupLayout,
    /// Unique mutable producer borrowed from the enclosing driver table.
    pub producer: &'a mut crate::sound_request::SoundRequestProducer,
    /// Immutable registered descriptor owner, if the loader reached its registration.
    pub mode1: Option<&'a Mode1DescriptorTable>,
}

/// Single owner of the initialized driver table and its registered mode-1 descriptor payload.
#[derive(Debug)]
pub struct StartupSoundResources {
    drivers: SoundDriverTable,
    mode1: Option<Mode1DescriptorTable>,
    ordinary: [Option<crate::sound_ordinary_resources::Descriptors>; 6],
}

impl StartupSoundResources {
    /// Takes ownership of the existing table; no context or descriptor registration is invented.
    pub fn new(drivers: SoundDriverTable) -> Self {
        Self {
            drivers,
            mode1: None,
            ordinary: std::array::from_fn(|_| None),
        }
    }

    /// Borrows the actual driver and six-pointer table.
    pub const fn drivers(&self) -> &SoundDriverTable {
        &self.drivers
    }

    /// Borrows the registered mode-1 payload, if `52A70` has actually executed.
    pub const fn mode1(&self) -> Option<&Mode1DescriptorTable> {
        self.mode1.as_ref()
    }

    /// Borrows the actual ordinary descriptor bytes registered in a six-table slot.
    pub fn ordinary(&self, slot: usize) -> Option<&crate::sound_ordinary_resources::Descriptors> {
        self.ordinary.get(slot).and_then(Option::as_ref)
    }

    /// Executes `52A84` through its count/pointer stores, retaining the supplied payload owner.
    /// A null six-table entry follows the original no-op branch. Duplicate registration is an
    /// explicit unported lifecycle; it cannot silently replace a live mutable payload.
    pub fn register_ordinary(
        &mut self,
        slot: usize,
        descriptors: crate::sound_ordinary_resources::Descriptors,
        mut observe: impl FnMut(Store),
    ) -> Result<bool, ActorError> {
        let address = self.drivers.resource_address(slot).map_err(table_error)?;
        if address == 0 {
            return Ok(false);
        }
        if slot == 4 && self.mode1.is_some() {
            return Err(missing(
                "ordinary sound header already belongs to the auxiliary payload",
            ));
        }
        let target = self
            .ordinary
            .get_mut(slot)
            .ok_or_else(|| missing("ordinary sound resource slot"))?;
        if target.is_some() {
            return Err(missing("ordinary sound descriptor replacement lifecycle"));
        }
        let count = descriptors.count();
        let pointer = descriptors.address();
        *target = Some(descriptors);
        for (pc, offset, value) in [(0x52AB4, 0u8, count), (0x52ABC, 12, pointer)] {
            if address.wrapping_add(u32::from(offset)) & 3 != 0 {
                return Err(missing(&format!(
                    "ordinary sound unaligned header store at {pc:05X}"
                )));
            }
            let destination = self
                .drivers
                .write_resource_word(slot, offset, value)
                .map_err(table_error)?;
            observe(Store {
                pc,
                address: destination,
                width: 4,
                value,
            });
        }
        Ok(true)
    }

    /// Borrows the actual header and its existing descriptor owner for loader/consumer access.
    pub fn ordinary_table(
        &mut self,
        slot: usize,
    ) -> Result<crate::sound_ordinary_resources::Table<'_>, ActorError> {
        let descriptors = self
            .ordinary
            .get_mut(slot)
            .and_then(Option::as_mut)
            .ok_or_else(|| missing("ordinary sound descriptor registration"))?;
        crate::sound_ordinary_resources::Table::new(&mut self.drivers, slot, descriptors)
            .map_err(|error| missing(&format!("ordinary sound table: {error:?}")))
    }

    /// Borrows one actual producer, its allocation layout and the registered descriptor payload.
    /// The enclosing table cannot be replaced through this borrow.
    pub fn request_parts(
        &mut self,
        slot: usize,
    ) -> Result<Option<SoundRequestParts<'_>>, ActorError> {
        let Some((layout, producer)) = self
            .drivers
            .producer_for_slot_mut(slot)
            .map_err(table_error)?
        else {
            return Ok(None);
        };
        Ok(Some(SoundRequestParts {
            layout,
            producer,
            mode1: self.mode1.as_ref(),
        }))
    }

    /// Executes the loader count gate `17FB8` and actual `52A58` registration stores.
    /// A failure writing the resource payload retains the completed global-pointer prefix.
    pub fn register_mode1(
        &mut self,
        table: Mode1DescriptorTable,
        context_ready: bool,
        mut observe: impl FnMut(Store),
    ) -> Result<bool, ActorError> {
        if table.count() == 0 {
            return Ok(false);
        }
        if self.ordinary.get(4).and_then(Option::as_ref).is_some() {
            return Err(missing(
                "auxiliary sound header already belongs to an ordinary payload",
            ));
        }
        let resource = self.drivers.resource_address(4).map_err(table_error)?;
        let Some(registration) = table.registration_52a58(context_ready, resource) else {
            return Ok(false);
        };
        // The native payload attachment is the pointer writer: later relocation and selection
        // resolve this same owner rather than indexing a second mutable resource copy.
        self.mode1 = Some(table);
        observe(Store {
            pc: 0x52A70,
            address: 0x7DA24,
            width: 4,
            value: registration.auxiliary_guest_address,
        });
        let address = self
            .drivers
            .write_resource_word(4, 0, registration.count)
            .map_err(table_error)?;
        observe(Store {
            pc: 0x52A74,
            address,
            width: 4,
            value: registration.count,
        });
        let address = self
            .drivers
            .write_resource_word(4, 12, registration.descriptor_guest_base)
            .map_err(table_error)?;
        observe(Store {
            pc: 0x52A78,
            address,
            width: 4,
            value: registration.descriptor_guest_base,
        });
        Ok(true)
    }

    /// Executes the descriptor part of `526A4` on the registered payload after the END header.
    /// Other relocation-table branches remain the responsibility of their existing resource owner.
    pub fn relocate_mode1(
        &mut self,
        absolute_end_read_position: u32,
        mut observe: impl FnMut(Store),
    ) -> Result<DescriptorRelocationReport, ActorError> {
        let table = self
            .mode1
            .as_mut()
            .ok_or_else(|| missing("sound auxiliary pointer writer 52A70"))?;
        table
            .relocate_observed(absolute_end_read_position, |store| {
                observe(Store {
                    pc: store.pc,
                    address: store.address,
                    width: store.width,
                    value: store.value,
                })
            })
            .map_err(|error| missing(&format!("sound mode1 relocation: {error}")))
    }
}

fn missing(what: &str) -> ActorError {
    ActorError::Unsupported {
        what: what.into(),
        site: None,
    }
}

fn table_error(error: crate::sound_service::SoundServiceError) -> ActorError {
    missing(&format!("startup sound table: {error}"))
}

impl Resources for StartupSoundResources {
    fn slot_address(&mut self, slot: u32) -> Result<u32, ActorError> {
        let slot =
            usize::try_from(slot).map_err(|_| missing("sound resource slot representation"))?;
        self.drivers.resource_address(slot).map_err(table_error)
    }

    fn slot_count(&mut self, slot: u32) -> Result<u32, ActorError> {
        let slot =
            usize::try_from(slot).map_err(|_| missing("sound resource slot representation"))?;
        self.drivers.resource_word(slot, 0).map_err(table_error)
    }

    fn language_mask(&mut self) -> Result<Option<u32>, ActorError> {
        Err(missing("sound language-mapping owner at 52C38"))
    }

    fn language(&mut self) -> Result<u32, ActorError> {
        Err(missing("sound current-language writer at 52C58"))
    }

    fn mapped_selector(&mut self, _offset: u32, _selector: u16) -> Result<u8, ActorError> {
        Err(missing("sound language-mapping byte at 52C88"))
    }
}
