//! Shared MODE1 instruction flow with short borrows around callback-capable operations.
use super::{BufferId, Event, LoadInput, ReadCall, RequestOutcome};

pub(crate) enum Failure {
    UnsupportedMode(u32),
    MissingBufferIdentity,
}
pub(crate) trait Owner {
    type Error;
    fn failure(&self, failure: Failure) -> Self::Error;
    fn context_base(&self) -> u32;
    fn context_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error>;
    fn context_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
    fn rollback(&mut self, address: u32, observe: &mut dyn FnMut(Event))
    -> Result<(), Self::Error>;
    fn allocate(&mut self, bytes: u32, observe: &mut dyn FnMut(Event)) -> Result<u32, Self::Error>;
    fn chunk_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error>;
    fn chunk_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
    fn bind_buffer(&mut self, id: BufferId) -> Result<(), Self::Error>;
    fn buffer_request(
        &mut self,
        context: u32,
        address: u32,
        bytes: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<RequestOutcome, Self::Error>;
    fn buffer_serial(&mut self, id: BufferId) -> Result<u32, Self::Error>;
    fn read(&mut self, call: ReadCall, observe: &mut dyn FnMut(Event)) -> Result<(), Self::Error>;
    fn resource_address(&self) -> Result<u32, Self::Error>;
    fn header_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error>;
    fn descriptor_word(&self, index: u32, offset: u32, pc: u32) -> Result<u32, Self::Error>;
    fn descriptor_half(&self, index: u32, offset: u32, pc: u32) -> Result<u16, Self::Error>;
    fn header_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
    fn word_store(
        &mut self,
        index: u32,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
    fn half_store(
        &mut self,
        index: u32,
        pc: u32,
        offset: u32,
        value: u16,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
}
// 50604..506A0: caller-owned CPU destination; no SPU reservation or resource table.
fn load_raw<O: Owner>(
    owner: &mut O,
    input: LoadInput,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, O::Error> {
    let address = owner.chunk_word(0x54, 0x50604)?;
    let capacity = owner.chunk_word(0x4C, 0x50608)?;
    let outcome = owner.buffer_request(
        owner.context_base().wrapping_add(0x148),
        address,
        capacity,
        observe,
    )?;
    let bits = outcome.guest_bits();
    if (bits as i32) <= 0 {
        return Ok(0);
    }
    let RequestOutcome::Allocated(id) = outcome else {
        return Err(owner.failure(Failure::MissingBufferIdentity));
    };
    owner.chunk_store(0x50624, 8, 0, observe)?;
    owner.chunk_store(0x5062C, 0, bits, observe)?;
    owner.bind_buffer(id)?;
    let serial = owner.buffer_serial(id)?;
    let capacity = owner.chunk_word(0x4C, 0x50630)?;
    for (pc, off, v) in [
        (0x50634, 0x10, input.requested_bytes),
        (0x5063C, 0x5C, serial),
        (0x50640, 0x20, input.requested_bytes),
        (0x50644, 0x24, 0),
        (0x50648, 0x34, 0),
        (0x5064C, 0x14, input.file_position),
        (0x50650, 0x58, 0),
        (0x50654, 0x38, 0),
        (0x50658, 0x2C, 0),
        (0x50664, 0x3C, 0),
    ] {
        owner.chunk_store(pc, off, v, observe)?;
    }
    let length = capacity.min(input.requested_bytes);
    let call = ReadCall {
        pc: 0x50678,
        file_position: owner.chunk_word(0x14, 0x50674)?,
        offset: 0,
        length,
    };
    observe(Event::Read(call));
    owner.read(call, observe)?;
    let p = owner.chunk_word(0x14, 0x50680)?;
    let n = owner.chunk_word(0x10, 0x50684)?;
    for (pc, off, v) in [
        (0x5068C, 0x28, length),
        (0x50698, 0x14, p.wrapping_add(length)),
        (0x506A0, 0x10, n.wrapping_sub(length)),
    ] {
        owner.chunk_store(pc, off, v, observe)?;
    }
    Ok(1)
}
pub(crate) fn load<O: Owner>(
    owner: &mut O,
    input: LoadInput,
    mut observe: impl FnMut(Event),
) -> Result<u32, O::Error> {
    if owner.context_base() == 0 {
        return Ok(0);
    }
    if input.mode == 3 {
        return load_raw(owner, input, &mut observe);
    }
    if input.mode != 1 {
        return Err(owner.failure(Failure::UnsupportedMode(input.mode)));
    }

    let old_b4 = owner.context_word(0xB4, 0x5041C)?;
    if old_b4 != 0 {
        owner.rollback(old_b4, &mut observe)?;
        owner.context_store(0x0005_0444, 0xB4, 0, &mut observe)?;
    }

    let spu_base = owner.allocate(input.requested_bytes, &mut observe)?;
    owner.context_store(0x0005_0464, 0xB4, spu_base, &mut observe)?;
    if spu_base == 0 {
        return Ok(0);
    }

    let word_54 = owner.chunk_word(0x54, 0x0005_0468)?;
    let word_4c = owner.chunk_word(0x4C, 0x0005_046C)?;
    let context_part = owner.context_base().wrapping_add(0x148);
    let outcome = owner.buffer_request(context_part, word_54, word_4c, &mut observe)?;
    let buffer_bits = outcome.guest_bits();
    if (buffer_bits as i32) <= 0 {
        return Ok(0);
    }
    let buffer_id = match outcome {
        RequestOutcome::Allocated(id) => id,
        RequestOutcome::ModeDisabled | RequestOutcome::Exhausted => {
            return Err(owner.failure(Failure::MissingBufferIdentity));
        }
    };

    owner.chunk_store(0x0005_0480, 8, 0, &mut observe)?;
    owner.chunk_store(0x0005_0488, 0, buffer_bits, &mut observe)?;
    owner.bind_buffer(buffer_id)?;
    let serial = owner.buffer_serial(buffer_id)?;
    let length = owner
        .chunk_word(0x4C, 0x0005_048C)?
        .min(input.requested_bytes);
    for (pc, offset, value) in [
        (0x0005_0490, 0x10, input.requested_bytes),
        (0x0005_0498, 0x5C, serial),
        (0x0005_049C, 0x20, 0),
        (0x0005_04A0, 0x24, 0),
        (0x0005_04A4, 0x34, 0),
        (0x0005_04A8, 0x14, input.file_position),
        (0x0005_04AC, 0x58, spu_base),
        (0x0005_04B0, 0x38, 0),
        (0x0005_04B4, 0x2C, 0),
        (0x0005_04C0, 0x3C, 0),
    ] {
        owner.chunk_store(pc, offset, value, &mut observe)?;
    }

    let file_position = owner.chunk_word(0x14, 0x0005_04D0)?;
    let call = ReadCall {
        pc: 0x0005_04D4,
        file_position,
        offset: 0,
        length,
    };
    observe(Event::Read(call));
    owner.read(call, &mut observe)?;

    let old_position = owner.chunk_word(0x14, 0x0005_04DC)?;
    let old_remaining = owner.chunk_word(0x10, 0x0005_04E0)?;
    owner.chunk_store(0x0005_04E8, 0x28, length, &mut observe)?;
    owner.chunk_store(
        0x0005_04F4,
        0x14,
        old_position.wrapping_add(length),
        &mut observe,
    )?;
    owner.chunk_store(
        0x0005_04F8,
        0x10,
        old_remaining.wrapping_sub(length),
        &mut observe,
    )?;

    let address = owner.resource_address()?;
    let count = owner.header_word(0, 0x504FC)?;
    owner.header_store(0x0005_0504, 8, 0, &mut observe)?;
    owner.header_store(0x0005_050C, 4, 0, &mut observe)?;
    let mut cumulative = 0u32;
    let mut index = 0u32;
    if count == 0 {
        return Ok(address);
    }
    loop {
        let flags = owner.descriptor_half(index, 8, 0x0005_0520)?;
        if flags & 0x4000 == 0 {
            let old_data = owner.descriptor_word(index, 0x10, 0x0005_053C)?;
            owner.word_store(
                index,
                0x0005_0540,
                0x10,
                spu_base.wrapping_add(cumulative),
                &mut observe,
            )?;
            let size = old_data & 0x000F_FFFF;
            let sample_count = (size >> 4).wrapping_mul(0x1C);
            owner.word_store(index, 0x0005_0560, 0, sample_count, &mut observe)?;

            let flags_0e = owner.descriptor_half(index, 0x0E, 0x0005_0570)?;
            if flags_0e & 0x1F < 4 {
                owner.half_store(index, 0x0005_058C, 0x0E, flags_0e | 4, &mut observe)?;
            }
            cumulative = cumulative.wrapping_add(size);

            let loop_half = owner.descriptor_half(index, 0x0A, 0x0005_059C)?;
            if loop_half != 0 {
                let flags_0c = owner.descriptor_half(index, 0x0C, 0x0005_05AC)?;
                if (flags_0c >> 8) & 0x7F < 0x20 {
                    owner.half_store(index, 0x0005_05C8, 0x0C, flags_0c | 0x2000, &mut observe)?;
                }
            }
            let flags = owner.descriptor_half(index, 8, 0x0005_05D8)?;
            owner.half_store(index, 0x0005_05E4, 8, flags | 0x4000, &mut observe)?;
        }
        index = index.wrapping_add(1);
        let current_count = owner.header_word(0, 0x505E8)?;
        if index >= current_count {
            break;
        }
    }
    Ok(address)
}

pub(super) struct Component<'a, C, B, R, T> {
    pub(super) descriptor: &'a mut super::ChunkDescriptor,
    pub(super) services: super::LoadServices<'a, C, B, R, T>,
}
type ComponentError<C, B, R, T> = super::LoadError<
    <C as super::ContextAccess>::Error,
    <B as crate::sound_mode1::BufferService>::Error,
    <R as super::ReadService<C, B>>::Error,
    <T as super::OrdinaryResourceTable>::Error,
>;
impl<C, B, R, T> Component<'_, C, B, R, T>
where
    C: super::ContextAccess,
    B: crate::sound_mode1::BufferService,
    R: super::ReadService<C, B>,
    T: super::OrdinaryResourceTable,
{
    fn resource(&self) -> Result<&T, ComponentError<C, B, R, T>> {
        self.services
            .resource
            .as_deref()
            .ok_or(super::LoadError::NullResource)
    }
    fn resource_mut(&mut self) -> Result<&mut T, ComponentError<C, B, R, T>> {
        self.services
            .resource
            .as_deref_mut()
            .ok_or(super::LoadError::NullResource)
    }
}
impl<C, B, R, T> Owner for Component<'_, C, B, R, T>
where
    C: super::ContextAccess,
    B: crate::sound_mode1::BufferService,
    R: super::ReadService<C, B>,
    T: super::OrdinaryResourceTable,
{
    type Error = ComponentError<C, B, R, T>;
    fn failure(&self, failure: Failure) -> Self::Error {
        match failure {
            Failure::UnsupportedMode(mode) => super::LoadError::UnsupportedMode { mode },
            Failure::MissingBufferIdentity => super::LoadError::MissingBufferIdentity,
        }
    }
    fn context_base(&self) -> u32 {
        self.services.context.context_base()
    }
    fn context_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.services
            .context
            .read_word(offset)
            .map_err(super::LoadError::Context)?
            .ok_or(super::LoadError::Descriptor(
                super::DescriptorError::MissingWord { pc, offset },
            ))
    }
    fn context_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        super::context_store(self.services.context, pc, offset, value, &mut |e| {
            observe(e)
        })
    }
    fn rollback(
        &mut self,
        address: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        self.services
            .allocator
            .rollback_4c6f0_observed(super::SPU_DESCRIPTOR_ADDRESS, address, |e| {
                observe(Event::Spu(e))
            })
            .map_err(super::LoadError::Allocator)?;
        Ok(())
    }
    fn allocate(&mut self, bytes: u32, observe: &mut dyn FnMut(Event)) -> Result<u32, Self::Error> {
        self.services
            .allocator
            .allocate_4c6bc_observed(super::SPU_DESCRIPTOR_ADDRESS, bytes, |e| {
                observe(Event::Spu(e))
            })
            .map_err(super::LoadError::Allocator)
    }
    fn chunk_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.descriptor
            .required_word(offset, pc)
            .map_err(super::LoadError::Descriptor)
    }
    fn chunk_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        super::descriptor_store(self.descriptor, pc, offset, value, &mut |e| observe(e))
    }
    fn bind_buffer(&mut self, id: BufferId) -> Result<(), Self::Error> {
        self.descriptor
            .bind_buffer(id)
            .map_err(super::LoadError::Descriptor)
    }
    fn buffer_request(
        &mut self,
        context: u32,
        address: u32,
        bytes: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<RequestOutcome, Self::Error> {
        self.services
            .buffer
            .request_4cc7c(context, address, bytes, &mut |e| observe(Event::Buffer(e)))
            .map_err(super::LoadError::BufferRequest)
    }
    fn buffer_serial(&mut self, id: BufferId) -> Result<u32, Self::Error> {
        self.services
            .buffer
            .serial_4cc68(id)
            .map_err(super::LoadError::BufferSerial)
    }
    fn read(&mut self, call: ReadCall, observe: &mut dyn FnMut(Event)) -> Result<(), Self::Error> {
        self.services
            .read
            .read_4d1c8(
                self.descriptor,
                self.services.context,
                self.services.buffer,
                call,
                observe,
            )
            .map_err(super::LoadError::Read)?;
        Ok(())
    }
    fn resource_address(&self) -> Result<u32, Self::Error> {
        let address = self.resource()?.resource_address();
        if address == 0 {
            Err(super::LoadError::NullResource)
        } else {
            Ok(address)
        }
    }
    fn header_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.resource()?
            .header_word(offset, pc)
            .map_err(super::LoadError::Resource)
    }
    fn descriptor_word(&self, index: u32, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.resource()?
            .descriptor_word(index, offset, pc)
            .map_err(super::LoadError::Resource)
    }
    fn descriptor_half(&self, index: u32, offset: u32, pc: u32) -> Result<u16, Self::Error> {
        self.resource()?
            .descriptor_half(index, offset, pc)
            .map_err(super::LoadError::Resource)
    }
    fn header_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        super::resource_store_header(self.resource_mut()?, pc, offset, value, &mut |e| observe(e))
    }
    fn word_store(
        &mut self,
        index: u32,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        super::resource_store_word(self.resource_mut()?, index, pc, offset, value, &mut |e| {
            observe(e)
        })
    }
    fn half_store(
        &mut self,
        index: u32,
        pc: u32,
        offset: u32,
        value: u16,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        super::resource_store_half(self.resource_mut()?, index, pc, offset, value, &mut |e| {
            observe(e)
        })
    }
}
