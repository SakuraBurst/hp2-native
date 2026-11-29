//! Physical-owner composition of the SPSX loader phase `17ED4..18048`.
//!
//! The selected archive stream and native sound table must already exist. The exact source kernel
//! remains in [`startup_spsx_phase`]; this module supplies its allocation, physical reader and live
//! registration boundaries. Every source or checked-representation failure is terminal and retains
//! the actual byte/event prefix. Later zone updates, relocations, UNIF and file-open work are outside
//! this phase.

use std::ops::Range;

use crate::{
    ActorError,
    effect_nodes::Store,
    sound_init::{SoundAllocatorEvent, SoundRollbackOutcome, SpsxSoundResources},
    sound_language_resources::LanguageResources,
    sound_native_startup::Services,
    sound_native_table::{LiveTable, OrdinaryEvent, OrdinaryInput, ZoneEvent},
    sound_sdk_platform,
    sound_stream_resources::Mode1DescriptorTable,
    startup_graphics_device::GraphicsDevice,
    startup_loading_service::Session,
    startup_native_archive::{Destination, Read, Reader},
    startup_spsx_phase,
};

fn error(message: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup SPSX construction: {message}"))
}

fn service_error(value: crate::sound_native_startup::Error) -> ActorError {
    error(value)
}

/// One allocated SPSX resource with independent byte validity and retired descriptor spans.
///
/// Only the physical archive [`Reader`] writes these bytes. Registration moves mutable descriptor
/// ownership into the native table; the corresponding source ranges then reject reads instead of
/// acting as a second, stale descriptor owner. Unmodified count/size words remain readable.
#[derive(Debug)]
pub struct Payload {
    base: u32,
    bytes: Vec<Option<u8>>,
    retired: Vec<Range<usize>>,
}

impl Payload {
    /// Retains an actual nonnull, word-aligned allocation as wholly unknown physical storage.
    pub fn new(base: u32, bytes: u32) -> Result<Self, ActorError> {
        if base == 0 || !base.is_multiple_of(4) || bytes == 0 {
            return Err(error(format!(
                "null, empty or unaligned allocation {base:#x}/{bytes:#x}"
            )));
        }
        base.checked_add(bytes)
            .ok_or_else(|| error(format!("wrapping allocation {base:#x}/{bytes:#x}")))?;
        let len =
            usize::try_from(bytes).map_err(|_| error("allocation length exceeds host size"))?;
        let mut storage = Vec::new();
        storage
            .try_reserve_exact(len)
            .map_err(|_| error("cannot reserve physical allocation"))?;
        storage.resize(len, None);
        Ok(Self {
            base,
            bytes: storage,
            retired: Vec::new(),
        })
    }

    /// Actual result of the source allocation call.
    pub const fn base(&self) -> u32 {
        self.base
    }

    /// Physical bytes and independent validity, including a partial failed archive read.
    pub fn bytes(&self) -> &[Option<u8>] {
        &self.bytes
    }

    /// Source ranges whose mutable representation now belongs to the native table.
    pub fn retired_ranges(&self) -> &[Range<usize>] {
        &self.retired
    }

    /// Reads one aligned little-endian word, or returns `None` outside this allocation.
    pub fn read32(&self, pc: u32, address: u32) -> Result<Option<u32>, ActorError> {
        if !address.is_multiple_of(4) {
            return Err(error(format!(
                "unaligned word read at {pc:#x}/{address:#x}"
            )));
        }
        let start = u64::from(address);
        let end = start + 4;
        let base = u64::from(self.base);
        let allocation_end = base + self.bytes.len() as u64;
        if start >= allocation_end || end <= base {
            return Ok(None);
        }
        if start < base || end > allocation_end {
            return Err(error(format!(
                "truncated word read at {pc:#x}/{address:#x}"
            )));
        }
        let offset = usize::try_from(start - base).map_err(|_| error("read offset host size"))?;
        self.check_live(pc, offset, 4)?;
        let source = self
            .bytes
            .get(offset..offset + 4)
            .ok_or_else(|| error("physical word disappeared"))?;
        let mut value = 0u32;
        for (shift, byte) in (0..32).step_by(8).zip(source) {
            let byte = byte.ok_or_else(|| {
                error(format!(
                    "unknown physical byte at {pc:#x}/{:#x}",
                    address.wrapping_add(shift / 8)
                ))
            })?;
            value |= u32::from(byte) << shift;
        }
        Ok(Some(value))
    }

    /// Retires a transferred source subrange after its native-table owner exists.
    pub fn retire(&mut self, range: Range<usize>) -> Result<(), ActorError> {
        if range.start >= range.end || range.end > self.bytes.len() {
            return Err(error(format!(
                "invalid retired source range {range:?}/{}",
                self.bytes.len()
            )));
        }
        if self
            .retired
            .iter()
            .any(|old| range.start < old.end && old.start < range.end)
        {
            return Err(error(format!("overlapping retired source range {range:?}")));
        }
        self.retired.push(range);
        Ok(())
    }

    fn check_live(&self, pc: u32, offset: usize, width: usize) -> Result<(), ActorError> {
        let end = offset
            .checked_add(width)
            .ok_or_else(|| error("retired-range access overflow"))?;
        if self
            .retired
            .iter()
            .any(|range| offset < range.end && range.start < end)
        {
            return Err(error(format!(
                "read of retired descriptor storage at {pc:#x}/{}+{offset:#x}",
                self.base
            )));
        }
        Ok(())
    }

    fn known_bytes(&self) -> Result<Vec<u8>, ActorError> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(self.bytes.len())
            .map_err(|_| error("cannot reserve parser view"))?;
        for (offset, byte) in self.bytes.iter().enumerate() {
            bytes.push(byte.ok_or_else(|| {
                error(format!(
                    "resource parser reached unknown byte {:#x}",
                    self.base.wrapping_add(offset as u32)
                ))
            })?);
        }
        Ok(bytes)
    }
}

impl Destination for Payload {
    fn write_byte(&mut self, pc: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        let Some(offset) = address.checked_sub(self.base) else {
            return Ok(false);
        };
        let offset = usize::try_from(offset).map_err(|_| error("write offset host size"))?;
        if offset >= self.bytes.len() {
            return Ok(false);
        }
        self.check_live(pc, offset, 1)?;
        let byte = self
            .bytes
            .get_mut(offset)
            .ok_or_else(|| error("physical destination disappeared"))?;
        *byte = Some(value);
        Ok(true)
    }
}

/// Borrows the live loading session, native services and sound table for one attempt.
pub struct Context<'a, O> {
    /// Loader globals, including flags `7DFE8` and progress `7DFF4`.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Physical archive and ordinary-sample services.
    pub services: &'a mut Services<O>,
    /// Shared allocator and registered descriptor owners.
    pub table: &'a mut LiveTable,
}

/// Original chunk length and explicit finite host execution bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    /// Unmodified caller-stack byte count.
    pub chunk_len: u32,
    /// Bound on physical archive copy and polling iterations.
    pub copy_budget: usize,
    /// Bound for each nested native archive I/O helper.
    pub io_budget: usize,
    /// Bound for each reached ordinary `52A84` load.
    pub ordinary_budget: usize,
}

/// Completed source phase and its actual allocator rollback result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Exact source-kernel report, including primary-sample rollback pointer and real zero returns.
    pub phase: startup_spsx_phase::Report,
    /// Actual conditional `10844` result for that primary-sample pointer.
    pub rollback: SoundRollbackOutcome,
}

/// One terminal-or-successful physical SPSX construction.
#[derive(Debug)]
pub struct Construction {
    payload: Option<Payload>,
    reader: Reader,
    report: Option<Report>,
    terminal: bool,
    stores: Vec<Store>,
    allocator_events: Vec<SoundAllocatorEvent>,
    zone_events: Vec<ZoneEvent>,
    mode1_stores: Vec<Store>,
    ordinary_events: Vec<OrdinaryEvent>,
    rollback_outcome: Option<SoundRollbackOutcome>,
}

impl Construction {
    /// Creates an unused composition without allocation, archive access or table mutation.
    pub fn new() -> Self {
        Self {
            payload: None,
            reader: Reader::new(),
            report: None,
            terminal: false,
            stores: Vec::new(),
            allocator_events: Vec::new(),
            zone_events: Vec::new(),
            mode1_stores: Vec::new(),
            ordinary_events: Vec::new(),
            rollback_outcome: None,
        }
    }

    /// Move the CPU bytes released by18044, after sound registration/DMA has completed.
    /// This is allocator reuse, not a read through a retired descriptor or a source store.
    pub(crate) fn take_reusable_tail(&mut self) -> Result<(u32, Vec<Option<u8>>), ActorError> {
        let pointer = self
            .report
            .ok_or_else(|| error("SPSX reuse before completion"))?
            .phase
            .rollback_pointer;
        let payload = self
            .payload
            .as_mut()
            .ok_or_else(|| error("SPSX reuse payload missing"))?;
        let offset = pointer
            .checked_sub(payload.base)
            .ok_or_else(|| error("SPSX reuse before allocation"))? as usize;
        let tail = payload
            .bytes
            .get_mut(offset..)
            .ok_or_else(|| error("SPSX reuse beyond allocation"))?;
        let bytes = tail.to_vec();
        tail.fill(None);
        Ok((pointer, bytes))
    }
    /// Actual allocated physical prefix after allocation, failure or success.
    pub const fn payload(&self) -> Option<&Payload> {
        self.payload.as_ref()
    }

    /// Archive reader and its separate physical-copy/global journal.
    pub const fn reader(&self) -> &Reader {
        &self.reader
    }

    /// Successful source and rollback report.
    pub const fn report(&self) -> Option<Report> {
        self.report
    }

    /// Completed caller-level scalar stores in source order.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }

    /// Completed shared allocation and rollback events.
    pub fn allocator_events(&self) -> &[SoundAllocatorEvent] {
        &self.allocator_events
    }

    /// Completed native zone-registration effects, including a failed prefix.
    pub fn zone_events(&self) -> &[ZoneEvent] {
        &self.zone_events
    }

    /// Completed native mode-1 registration stores.
    pub fn mode1_stores(&self) -> &[Store] {
        &self.mode1_stores
    }

    /// Completed ordinary registration/DMA effects in call order.
    pub fn ordinary_events(&self) -> &[OrdinaryEvent] {
        &self.ordinary_events
    }

    /// Actual rollback outcome once `10844` has returned.
    pub const fn rollback_outcome(&self) -> Option<SoundRollbackOutcome> {
        self.rollback_outcome
    }

    /// Whether the complete phase and rollback succeeded.
    pub const fn is_complete(&self) -> bool {
        self.report.is_some()
    }

    /// Whether a source failure or success forbids another attempt.
    pub const fn is_terminal(&self) -> bool {
        self.terminal || self.is_complete()
    }

    /// Executes exactly [`startup_spsx_phase::execute`] once against the current physical owners.
    pub fn run<O>(&mut self, context: Context<'_, O>, input: Input) -> Result<Report, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        self.run_observed(context, input, &mut |_| {})
    }

    /// Executes the phase and reports each ordinary-loader event at its producer.
    pub fn run_observed<O>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
        observe: &mut dyn FnMut(OrdinaryEvent),
    ) -> Result<Report, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        if self.is_terminal() {
            return Err(error("retry after failure or completion"));
        }
        context
            .services
            .check_table(context.table)
            .map_err(service_error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(service_error)?;
        context.session.update(|_| Ok(()))?;
        let result = self.run_inner(context, input, observe);
        self.terminal |= result.is_err();
        result
    }

    fn run_inner<O>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
        observe: &mut dyn FnMut(OrdinaryEvent),
    ) -> Result<Report, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        let Context {
            session,
            services,
            table,
        } = context;
        let phase = startup_spsx_phase::execute(
            &mut Adapter {
                construction: self,
                session,
                services,
                table,
                input,
                observe,
            },
            input.chunk_len,
        )?;
        let rollback = self
            .rollback_outcome
            .ok_or_else(|| error("kernel returned without an actual rollback outcome"))?;
        let report = Report { phase, rollback };
        self.report = Some(report);
        Ok(report)
    }
}

impl Default for Construction {
    fn default() -> Self {
        Self::new()
    }
}

struct Adapter<'a, O> {
    construction: &'a mut Construction,
    session: &'a mut Session<GraphicsDevice>,
    services: &'a mut Services<O>,
    table: &'a mut LiveTable,
    input: Input,
    observe: &'a mut dyn FnMut(OrdinaryEvent),
}

impl<O> Adapter<'_, O>
where
    O: FnMut(sound_sdk_platform::Event),
{
    fn payload(&self) -> Result<&Payload, ActorError> {
        self.construction
            .payload
            .as_ref()
            .ok_or_else(|| error("resource access before allocation"))
    }

    fn parsed_bytes(&self) -> Result<Vec<u8>, ActorError> {
        self.payload()?.known_bytes()
    }

    fn allocate(&mut self, pc: u32, bytes: u32) -> Result<Option<u32>, ActorError> {
        if pc != 0x0001_7EDC || bytes != self.input.chunk_len {
            return Err(error(format!("foreign allocation {pc:#x}/{bytes:#x}")));
        }
        let events = &mut self.construction.allocator_events;
        let base = self
            .table
            .allocate_scene_observed(bytes, pc, |event| events.push(event))
            .map_err(error)?;
        self.construction.payload = Some(Payload::new(base, bytes)?);
        Ok(Some(base))
    }

    fn read_resource(&mut self, pc: u32, destination: u32, bytes: u32) -> Result<(), ActorError> {
        if pc != 0x0001_7EEC
            || bytes != self.input.chunk_len
            || self.payload()?.base() != destination
        {
            return Err(error(format!(
                "foreign physical read {pc:#x}/{destination:#x}/{bytes:#x}"
            )));
        }
        let payload = self
            .construction
            .payload
            .as_mut()
            .ok_or_else(|| error("physical read before allocation"))?;
        self.construction.reader.read(
            self.services,
            self.table,
            payload,
            Read {
                address: destination,
                bytes,
                copy_budget: self.input.copy_budget,
                io_budget: self.input.io_budget,
            },
        )
    }

    fn register_zone(&mut self, pc: u32, count: u32, pointer: u32) -> Result<(), ActorError> {
        if pc != 0x0001_7F8C {
            return Err(error(format!("foreign zone call {pc:#x}")));
        }
        let bytes = self.parsed_bytes()?;
        let parsed = SpsxSoundResources::parse(&bytes).map_err(error)?;
        let range = parsed.relocation_range.clone();
        if resource_word(&bytes, range.start)? != count
            || guest_address(self.payload()?.base(), range.start + 4)? != pointer
        {
            return Err(error(format!(
                "zone arguments differ from parsed resource {count:#x}/{pointer:#x}"
            )));
        }
        let resources =
            LanguageResources::from_spsx(&parsed, &bytes, self.payload()?.base()).map_err(error)?;
        let events = &mut self.construction.zone_events;
        let already_owned = self.table.zone_resources().is_some();
        let result = self
            .table
            .register_zone_resources(resources, |event| events.push(event))
            .map_err(error);
        if !already_owned && self.table.zone_resources().is_some() {
            self.construction
                .payload
                .as_mut()
                .ok_or_else(|| error("zone payload disappeared"))?
                .retire(range)?;
        }
        result
    }

    fn register_mode1(&mut self, pc: u32, count: u32, pointer: u32) -> Result<(), ActorError> {
        if pc != 0x0001_7FC0 {
            return Err(error(format!("foreign mode-1 call {pc:#x}")));
        }
        let bytes = self.parsed_bytes()?;
        let parsed = SpsxSoundResources::parse(&bytes).map_err(error)?;
        let range = parsed.auxiliary.range.clone();
        if parsed.auxiliary.count != count
            || guest_address(self.payload()?.base(), range.start)? != pointer
        {
            return Err(error(format!(
                "mode-1 arguments differ from parsed resource {count:#x}/{pointer:#x}"
            )));
        }
        let descriptors = range
            .start
            .checked_add(8)
            .map(|start| start..range.end)
            .ok_or_else(|| error("mode-1 descriptor range overflow"))?;
        let table =
            Mode1DescriptorTable::from_spsx_bytes(&bytes, self.payload()?.base()).map_err(error)?;
        let events = &mut self.construction.mode1_stores;
        let already_owned = self.table.mode1_resources().is_some();
        let result = self
            .table
            .register_mode1_resources(table, |store| events.push(store))
            .map_err(error);
        if !already_owned && self.table.mode1_resources().is_some() {
            self.construction
                .payload
                .as_mut()
                .ok_or_else(|| error("mode-1 payload disappeared"))?
                .retire(descriptors)?;
        }
        result.map(|_| ())
    }

    fn load_ordinary(
        &mut self,
        pc: u32,
        count: u32,
        descriptors: u32,
        bytes: u32,
        samples: u32,
        slot: u32,
    ) -> Result<Option<u32>, ActorError> {
        let expected_pc = match slot {
            1 => 0x0001_7FF4,
            2 => 0x0001_803C,
            _ => return Err(error(format!("foreign ordinary slot {slot}"))),
        };
        if pc != expected_pc {
            return Err(error(format!("foreign ordinary call {pc:#x}/{slot}")));
        }
        let resource = self.parsed_bytes()?;
        let parsed = SpsxSoundResources::parse(&resource).map_err(error)?;
        let sample = match slot {
            1 => parsed.primary.clone(),
            2 if parsed.flags & 1 != 0 => parsed.secondary.clone(),
            _ => return Err(error("ordinary slot disappeared")),
        };
        let descriptor_range = sample.descriptor_range();
        let data_range = sample.data_range();
        if sample.count() != count
            || guest_address(self.payload()?.base(), descriptor_range.start)? != descriptors
            || u32::try_from(sample.data().len()).map_err(|_| error("ordinary byte count"))?
                != bytes
            || guest_address(self.payload()?.base(), data_range.start)? != samples
        {
            return Err(error(format!(
                "ordinary arguments differ from parsed resource at {pc:#x}"
            )));
        }
        let spsx_base = self.payload()?.base();
        let slot = usize::try_from(slot).map_err(|_| error("ordinary slot host size"))?;
        let events = &mut self.construction.ordinary_events;
        let already_owned = self.table.ordinary_bank(slot).is_some();
        let result = self.services.load_ordinary(
            self.table,
            OrdinaryInput {
                sample,
                resource: &resource,
                spsx_base,
                slot,
            },
            self.input.ordinary_budget,
            |event| {
                events.push(event);
                (self.observe)(event);
            },
        );
        if !already_owned
            && self.table.ordinary_bank(slot).is_some()
            && !descriptor_range.is_empty()
        {
            self.construction
                .payload
                .as_mut()
                .ok_or_else(|| error("ordinary payload disappeared"))?
                .retire(descriptor_range)?;
        }
        result.map(Some).map_err(service_error)
    }

    fn rollback(&mut self, pc: u32, pointer: u32) -> Result<(), ActorError> {
        if pc != 0x0001_8044 {
            return Err(error(format!("foreign rollback call {pc:#x}")));
        }
        let events = &mut self.construction.allocator_events;
        let outcome = self
            .table
            .rollback_scene_address_observed(pointer, pc, |event| events.push(event))
            .map_err(error)?;
        self.construction.rollback_outcome = Some(outcome);
        Ok(())
    }
}

fn guest_address(base: u32, offset: usize) -> Result<u32, ActorError> {
    let offset = u32::try_from(offset).map_err(|_| error("resource offset exceeds guest word"))?;
    base.checked_add(offset)
        .ok_or_else(|| error(format!("wrapping resource address {base:#x}+{offset:#x}")))
}

fn resource_word(bytes: &[u8], offset: usize) -> Result<u32, ActorError> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| error("resource word offset overflow"))?;
    let word = bytes
        .get(offset..end)
        .and_then(|word| word.try_into().ok())
        .ok_or_else(|| error(format!("truncated resource word at {offset:#x}")))?;
    Ok(u32::from_le_bytes(word))
}

impl<O> startup_spsx_phase::Owner for Adapter<'_, O>
where
    O: FnMut(sound_sdk_platform::Event),
{
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if let Some(value) = self
            .construction
            .payload
            .as_ref()
            .map(|payload| payload.read32(pc, address))
            .transpose()?
            .flatten()
        {
            return Ok(value);
        }
        self.session
            .update(|parts| parts.globals.read(pc, address, 4))
    }

    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
        self.session
            .update(|parts| parts.globals.write(pc, address, 4, value))?;
        self.construction.stores.push(Store {
            pc,
            address,
            width: 4,
            value,
        });
        Ok(())
    }

    fn call(&mut self, call: startup_spsx_phase::Call) -> Result<Option<u32>, ActorError> {
        use startup_spsx_phase::Call;
        match call {
            Call::Allocate107EC { pc, bytes } => self.allocate(pc, bytes),
            Call::Read10CF4 {
                pc,
                destination,
                bytes,
            } => self.read_resource(pc, destination, bytes).map(|()| None),
            Call::RegisterZone52758 { pc, count, pointer } => {
                self.register_zone(pc, count, pointer).map(|()| None)
            }
            Call::RegisterMode1_52A58 { pc, count, pointer } => {
                self.register_mode1(pc, count, pointer).map(|()| None)
            }
            Call::LoadOrdinary52A84 {
                pc,
                count,
                descriptors,
                bytes,
                samples,
                slot,
            } => self.load_ordinary(pc, count, descriptors, bytes, samples, slot),
            Call::Rollback10844 { pc, pointer } => self.rollback(pc, pointer).map(|()| None),
        }
    }
}
