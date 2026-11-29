//! 52A84 registration and MODE0 loading on the actual table/header, context and DMA owners.
use super::*;
use crate::sound_init::SampleTable;
use crate::sound_native_dma4::Source;
use crate::sound_native_machine::{DmaOwners, Machine, ResourceTransfers};
use crate::sound_ordinary_resources::{self as ordinary, Descriptors, Headers};
use crate::sound_sdk_transfer::SdkTransfer;
use crate::sound_spsx_mode0::{self as mode0, Progress};
use crate::sound_voice_init::SoundVoiceInit;

pub(super) type HeaderError = Error<Infallible>;
pub(super) type ResourceError = ordinary::Error<HeaderError>;
/// One resource-backed 52A84 call. The SPSX address remains a loader allocation input.
#[derive(Clone, Debug)]
pub struct OrdinaryInput<'a> {
    /// Parsed 20-byte descriptors and the actual embedded sample data.
    pub sample: SampleTable<'a>,
    /// Actual SPSX bytes, including adjacent resource bytes consumed by DMA's 64-byte rounding.
    pub resource: &'a [u8],
    /// Guest address of this SPSX resource, excluding its WAD chunk header.
    pub spsx_base: u32,
    /// Original fifth argument selecting one of the six allocated headers.
    pub slot: usize,
}
/// Zero-filled bytes beyond the SPSX resource in a rounded ordinary DMA upload (ADR 0038).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct DmaTail {
    /// Source upload function performing the 64-byte rounding.
    pub pc: u32,
    /// First byte beyond the supplied SPSX resource.
    pub address: u32,
    /// Number of substituted bytes, at most 63.
    pub bytes: u32,
}
/// Ordered ordinary-loader effects; native machine diagnostics remain in that same Machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrdinaryEvent {
    /// Rounded upload tail outside the SPSX allocation, explicitly filled with zero.
    DmaTail(DmaTail),
    /// Actual resident-bank CPU allocator operation.
    Allocator(crate::sound_init::SoundAllocatorEvent),
    /// Actual 535F0 source halfword or 53638 auxiliary-pointer store.
    Resident(Store),
    /// Actual group-constructor store after the resident upload returns.
    Group(Store),
    /// Actual registration or null-loader cleanup store.
    Registration(crate::effect_nodes::Store),
    /// Actual MODE0 helper effects, including the transfer queue and descriptor relocation.
    Load(mode0::Event),
}
/// First ordinary-loader failure, retaining all completed effects and the resource payload.
#[derive(Debug)]
pub enum OrdinaryError {
    /// Constructor or prior load has failed, or a mutable resource lifetime would be replaced.
    Lifecycle,
    /// The actual header/global owner rejected an access.
    Header(HeaderError),
    /// Checked sample metadata or native allocation is invalid.
    Input(ordinary::Error),
    /// A descriptor or header access failed.
    Resource(ResourceError),
    /// Actual native context/SDK/DMA lifetime or operation failed.
    Machine(crate::sound_native_machine::Error),
    /// MODE0 failed at its source access, preserving the prefix.
    Load(mode0::Error<crate::sound_native_machine::Error, ResourceError>),
    /// Native execution budget exhausted at a still-pending original wait.
    Budget {
        /// Original poll call site.
        pc: u32,
    },
}
impl fmt::Display for OrdinaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native ordinary sound load: {self:?}")
    }
}
impl std::error::Error for OrdinaryError {}
/// Sole ordinary descriptor payload and immutable CPU sample bytes used by its original upload.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct OrdinaryBank {
    pub(super) descriptors: Descriptors,
    pub(super) source: u32,
    pub(super) data: Vec<Option<u8>>,
    pub(super) requested: u32,
}
impl OrdinaryBank {
    fn from_input(
        input: &OrdinaryInput<'_>,
        mut observe: impl FnMut(OrdinaryEvent),
    ) -> Result<Self, ordinary::Error> {
        if input.sample.has_external_data() {
            return Err(ordinary::Error::Layout);
        }
        let range = input.sample.data_range();
        let offset = u32::try_from(range.start).map_err(|_| ordinary::Error::Layout)?;
        let source = input
            .spsx_base
            .checked_add(offset)
            .ok_or(ordinary::Error::Layout)?;
        let length =
            u32::try_from(input.sample.data().len()).map_err(|_| ordinary::Error::Layout)?;
        source.checked_add(length).ok_or(ordinary::Error::Layout)?;
        if range.end.checked_sub(range.start) != Some(input.sample.data().len()) {
            return Err(ordinary::Error::Layout);
        }
        if input.resource.get(range.clone()) != Some(input.sample.data())
            || input.resource.get(input.sample.descriptor_range())
                != Some(input.sample.descriptors())
        {
            return Err(ordinary::Error::Layout);
        }
        // Preserve real adjacent bytes; ADR 0038 supplies only the tail beyond this resource.
        let rounded = length.checked_add(63).ok_or(ordinary::Error::Layout)? & !63;
        let end = range
            .start
            .checked_add(usize::try_from(rounded).map_err(|_| ordinary::Error::Layout)?)
            .ok_or(ordinary::Error::Layout)?
            .min(input.resource.len());
        let bytes = input
            .resource
            .get(range.start..end)
            .ok_or(ordinary::Error::Layout)?;
        let mut data = Vec::new();
        data.try_reserve_exact(bytes.len())
            .map_err(|_| ordinary::Error::Allocation)?;
        data.extend(bytes.iter().copied().map(Some));
        let descriptors = Descriptors::from_sample(&input.sample, input.spsx_base)?;
        let rounded_len = usize::try_from(rounded).map_err(|_| ordinary::Error::Layout)?;
        let tail = rounded_len
            .checked_sub(data.len())
            .ok_or(ordinary::Error::Layout)?;
        if tail != 0 {
            if !matches!(input.slot, 1 | 2) || tail > 63 {
                return Err(ordinary::Error::Layout);
            }
            let address = source
                .checked_add(u32::try_from(data.len()).map_err(|_| ordinary::Error::Layout)?)
                .ok_or(ordinary::Error::Layout)?;
            data.try_reserve_exact(tail)
                .map_err(|_| ordinary::Error::Allocation)?;
            data.resize(rounded_len, Some(0));
            observe(OrdinaryEvent::DmaTail(DmaTail {
                pc: 0x4C9A0,
                address,
                bytes: tail as u32,
            }));
        }
        Ok(Self {
            descriptors,
            source,
            data,
            requested: length,
        })
    }
    /// Actual current 20-byte descriptor payload, including MODE0 relocations.
    pub const fn descriptors(&self) -> &Descriptors {
        &self.descriptors
    }
    /// Immutable upload bytes retained for diagnostics after an original CPU rollback.
    /// This view does not grant a live allocation lifetime after that release.
    pub fn source(&self) -> Source<'_> {
        Source {
            address: self.source,
            bytes: &self.data,
        }
    }
}
/// Exclusive view of the actual six header pointers and allocation payloads.
pub(super) struct HeaderView<'a> {
    pub(super) globals: &'a [Option<u8>],
    pub(super) headers: &'a mut [Header],
}
impl HeaderView<'_> {
    fn checked(&self, pc: u32, slot: usize) -> Result<&Header, HeaderError> {
        let address = self.address(slot)?;
        if address == 0 {
            return Err(Error::ResourceStorage(CommandStorageError::NullAddress {
                pc,
                address,
            }));
        }
        self.headers
            .get(slot)
            .filter(|h| h.base == address)
            .ok_or(Error::ForeignPointer { pc, address })
    }
}
impl Headers for HeaderView<'_> {
    type Error = HeaderError;
    fn address(&self, slot: usize) -> Result<u32, HeaderError> {
        if slot >= HEADER_COUNT {
            return Err(Error::ResourceAddress { address: 0x7DA00 });
        }
        read_resource(
            self.globals,
            0x52AA4,
            RESOURCE_BASE,
            0x7DA00u32.wrapping_add((slot as u32).wrapping_mul(4)),
            4,
        )
        .map_err(Error::ResourceStorage)
    }
    fn word(&self, pc: u32, slot: usize, offset: u8) -> Result<u32, HeaderError> {
        let header = self.checked(pc, slot)?;
        read_resource(
            &header.bytes,
            pc,
            header.base,
            header.base.wrapping_add(u32::from(offset)),
            4,
        )
        .map_err(Error::ResourceStorage)
    }
    fn store(&mut self, pc: u32, slot: usize, offset: u8, value: u32) -> Result<(), HeaderError> {
        let address = self.checked(pc, slot)?.base;
        let header = self
            .headers
            .get_mut(slot)
            .ok_or(Error::ForeignPointer { pc, address })?;
        write_bytes(
            &mut header.bytes,
            pc,
            address,
            address.wrapping_add(u32::from(offset)),
            4,
            value,
        )
        .map(|_| ())
        .map_err(Error::ResourceStorage)
    }
}
pub(crate) struct Hardware<'a> {
    pub machine: &'a mut Machine,
    pub sdk: &'a mut SdkTransfer,
    pub voices: &'a mut SoundVoiceInit,
}
impl<C: TableContext> Table<C> {
    /// Actual ordinary payload retained after successful or failed loading.
    pub fn ordinary_bank(&self, slot: usize) -> Option<&OrdinaryBank> {
        self.ordinary.get(slot).and_then(Option::as_ref)
    }
}
impl LiveTable {
    pub(crate) fn load_ordinary(
        &mut self,
        hardware: Hardware<'_>,
        input: OrdinaryInput<'_>,
        budget: usize,
        mut observe: impl FnMut(OrdinaryEvent),
    ) -> Result<u32, OrdinaryError> {
        if !self.completed || self.ordinary_terminal {
            return Err(OrdinaryError::Lifecycle);
        }
        // Reject a foreign machine/SDK/voice tuple before installing any resource or header store.
        hardware
            .machine
            .check_dma_owners(&DmaOwners {
                sdk: hardware.sdk,
                context: self.context.parts_mut().0,
                voices: hardware.voices,
            })
            .map_err(OrdinaryError::Machine)?;
        let address = self
            .resource_address(input.slot)
            .map_err(OrdinaryError::Header)?;
        if address == 0 {
            return Ok(0);
        } // 52AAC, no context or sample dereference.
        let bank = OrdinaryBank::from_input(&input, &mut observe).map_err(OrdinaryError::Input)?;
        self.load_prepared(hardware, bank, input.slot, budget, observe)
    }
    pub(super) fn load_prepared(
        &mut self,
        hardware: Hardware<'_>,
        prepared: OrdinaryBank,
        slot: usize,
        budget: usize,
        mut observe: impl FnMut(OrdinaryEvent),
    ) -> Result<u32, OrdinaryError> {
        // Two headers must not manufacture independent mutable copies at the same CPU address.
        // Existing constructor/header/descriptor payloads retain their actual native owners.
        self.validate_span(
            0x52ABC,
            prepared.descriptors.address(),
            prepared.descriptors.count().saturating_mul(20),
            HEADER_COUNT,
        )
        .map_err(OrdinaryError::Header)?;
        self.validate_span(
            0x50318,
            prepared.source,
            u32::try_from(prepared.data.len()).map_err(|_| OrdinaryError::Lifecycle)?,
            HEADER_COUNT,
        )
        .map_err(OrdinaryError::Header)?;
        if (slot == 4 && self.mode1.is_some()) || (slot == 3 && self.zone.is_some()) {
            return Err(OrdinaryError::Lifecycle);
        }
        let bank = self
            .ordinary
            .get_mut(slot)
            .ok_or(OrdinaryError::Lifecycle)?;
        if bank.is_some() {
            return Err(OrdinaryError::Lifecycle);
        }
        *bank = Some(prepared);
        let result = (|| {
            let address = self.resource_address(slot).map_err(OrdinaryError::Header)?;
            if address == 0 {
                return Ok(0);
            }
            let bank = self
                .ordinary
                .get_mut(slot)
                .and_then(Option::as_mut)
                .ok_or(OrdinaryError::Lifecycle)?;
            let mut headers = HeaderView {
                globals: &self.globals,
                headers: &mut self.headers,
            };
            let source = Source {
                address: bank.source,
                bytes: &bank.data,
            };
            let length = bank.requested;
            let transfers = ResourceTransfers::new(
                hardware.machine,
                DmaOwners {
                    sdk: hardware.sdk,
                    context: self.context.parts_mut().0,
                    voices: hardware.voices,
                },
                source,
            )
            .map_err(OrdinaryError::Machine)?;
            for (pc, offset, value) in [
                (0x52AB4, 0, bank.descriptors.count()),
                (0x52ABC, 12, bank.descriptors.address()),
            ] {
                headers
                    .store(pc, slot, offset, value)
                    .map_err(OrdinaryError::Header)?;
                observe(OrdinaryEvent::Registration(crate::effect_nodes::Store {
                    pc,
                    address: address.wrapping_add(u32::from(offset)),
                    width: 4,
                    value,
                }));
            }
            let mut resource = ordinary::Table::new(&mut headers, slot, &mut bank.descriptors)
                .map_err(OrdinaryError::Resource)?;
            let returned = {
                let mut load = mode0::Load::new(
                    transfers,
                    &mut self.spu,
                    Some(&mut resource),
                    length,
                    source.address,
                );
                let mut waiting = 0x502E0;
                let mut returned = None;
                for _ in 0..budget {
                    match load
                        .step(|e| observe(OrdinaryEvent::Load(e)))
                        .map_err(OrdinaryError::Load)?
                    {
                        Progress::Waiting { pc } => waiting = pc,
                        Progress::Returned(value) => {
                            returned = Some(value);
                            break;
                        }
                    }
                }
                returned.ok_or(OrdinaryError::Budget { pc: waiting })?
            };
            resource
                .finish_registration(returned, |e| observe(OrdinaryEvent::Registration(e)))
                .map_err(OrdinaryError::Resource)
        })();
        self.ordinary_terminal |= result.is_err();
        result
    }
}

#[cfg(test)]
mod dma_tail_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::sound_init::SpsxSoundResources;

    fn input_bytes(length: u32, secondary: bool) -> Vec<u8> {
        let mut words = vec![if secondary { 0x11u32 } else { 0 }, 1, 0, 0, 0, 0, length];
        if secondary {
            words.extend_from_slice(&[20, 0, 0, 0, 0, 64]);
        }
        words.push(length);
        let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        bytes.extend(std::iter::repeat_n(0xA5, length as usize));
        if secondary {
            bytes.extend_from_slice(&64u32.to_le_bytes());
            bytes.extend_from_slice(&[0xC7; 64]);
        }
        bytes
    }
    #[test]
    fn rounded_spsx_upload_has_only_its_outside_resource_tail_zeroed() {
        for (length, secondary, expected_tail) in [(16, false, 48), (16, true, 0), (64, false, 0)] {
            let resource = input_bytes(length, secondary);
            let parsed = SpsxSoundResources::parse(&resource).unwrap();
            let range = parsed.primary.data_range();
            let mut events = Vec::new();
            let bank = OrdinaryBank::from_input(
                &OrdinaryInput {
                    sample: parsed.primary,
                    resource: &resource,
                    spsx_base: 0x100000,
                    slot: 1,
                },
                |e| events.push(e),
            )
            .unwrap();
            assert_eq!(bank.data.len(), 64);
            assert!(
                bank.data[..length as usize]
                    .iter()
                    .all(|b| *b == Some(0xA5))
            );
            if expected_tail != 0 {
                assert_eq!(
                    events,
                    [OrdinaryEvent::DmaTail(DmaTail {
                        pc: 0x4C9A0,
                        address: 0x100000 + resource.len() as u32,
                        bytes: expected_tail,
                    })]
                );
                assert!(bank.data[length as usize..].iter().all(|b| *b == Some(0)));
            } else {
                assert!(events.is_empty());
                assert_eq!(
                    bank.data,
                    resource[range.start..range.start + 64]
                        .iter()
                        .copied()
                        .map(Some)
                        .collect::<Vec<_>>()
                );
            }
        }
    }
}
