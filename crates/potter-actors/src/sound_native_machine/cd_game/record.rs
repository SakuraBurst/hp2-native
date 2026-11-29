//! Native owner facade for shared mode-1 `511A0` record construction.
//!
//! Record bytes, stream slots, buffers and CD services remain in their actual retained owners.
//! No semantic record mirror, RAM fixture or synthesized CD completion is used.
use super::{CdCall, Hardware, call};
use crate::sound_buffer::{BufferId, RequestError, RequestOutcome};
use crate::sound_cd_storage::Storage;
use crate::sound_command_storage::CommandStorageError;
use crate::sound_context_init::ContextInitState;
use crate::sound_loader_read::BufferFailure;
use crate::sound_mode1::construct_owner::{Owner, construct};
use crate::sound_mode1::{ConstructError, ConstructOutcome, Store, StoreValue, StreamContext};
use crate::sound_native_driver::Driver;
use crate::sound_native_machine::{Error as NativeError, Event as NativeEvent};
use crate::sound_native_record::NativeConstructInput;
use crate::sound_sdk_cd::{self as sdk, SdkCd};

/// Actual mutable owners borrowed by one native mode-1 record construction.
pub(super) struct Parts<'a, 'b> {
    /// Live integrating sound context.
    pub(super) context: &'a mut ContextInitState,
    /// Live buffers, stream slots, loader descriptors and CPU payload storage.
    pub(super) storage: &'a mut Storage<'b>,
    /// Live raw driver and record allocations.
    pub(super) driver: &'a mut Driver,
}

/// Executes shared `511A0` against the retained native record, stream and CD owners.
pub(super) fn run(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    parts: Parts<'_, '_>,
    input: NativeConstructInput<'_>,
    parameter_address: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<ConstructOutcome, ConstructError<BufferFailure<NativeError>>> {
    parts
        .driver
        .check_context(parts.context)
        .map_err(|_| ConstructError::ContextMismatch)?;
    if !parts
        .driver
        .records()
        .iter()
        .any(|record| record.address() == input.record_address)
    {
        return Err(ConstructError::Record(
            CommandStorageError::ForeignAddress {
                pc: 0x511B4,
                address: input.record_address.wrapping_add(0x44),
            },
        ));
    }
    let mut native = NativeOwner {
        sdk,
        hardware,
        parts,
        record_address: input.record_address,
        parameter_address,
    };
    construct(
        &mut native,
        input.descriptor_address,
        input.descriptor,
        input.argument_2c,
        observe,
    )
}

struct NativeOwner<'a, 'b, 'c, 'd> {
    sdk: &'a mut SdkCd,
    hardware: &'a mut Hardware<'b>,
    parts: Parts<'c, 'd>,
    record_address: u32,
    parameter_address: u32,
}

impl Owner for NativeOwner<'_, '_, '_, '_> {
    type ServiceError = BufferFailure<NativeError>;

    fn record_address(&self) -> u32 {
        self.record_address
    }

    fn sample(&self, descriptor_address: u32) -> StoreValue {
        StoreValue::Bits(descriptor_address)
    }

    fn record_mode(&self) -> Result<u32, CommandStorageError> {
        self.parts.driver.read_payload_bits(
            0x511B8,
            self.parts.driver.address().wrapping_add(0x4C),
            4,
        )
    }

    fn record_flags(&self) -> Result<u32, CommandStorageError> {
        self.parts
            .driver
            .read_payload_bits(0x51214, self.record_address.wrapping_add(0x1C), 4)
    }

    fn record_offset_48(&self) -> Result<Option<u32>, CommandStorageError> {
        self.parts
            .driver
            .read_payload_bits(0x5123C, self.record_address.wrapping_add(0x48), 4)
            .map(Some)
    }

    fn record_store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: StoreValue,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        let bits = match value {
            StoreValue::Bits(bits)
            | StoreValue::Sample { bits, .. }
            | StoreValue::Buffer { bits, .. } => bits,
            StoreValue::StreamSlot(slot) => slot.guest_address(),
        };
        let address = self.record_address.wrapping_add(offset);
        // The entry guard establishes this identity; each write still uses a fresh short borrow.
        {
            let mut access = self
                .parts
                .driver
                .payload_access(self.parts.context)
                .map_err(|_| CommandStorageError::ForeignAddress { pc, address })?;
            access.store(pc, address, width, bits)?;
        }
        observe(Store {
            pc,
            address,
            width,
            value,
        });
        Ok(())
    }

    fn record_clear_sample(
        &mut self,
        pc: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        self.record_store(pc, 0x44, 4, StoreValue::Bits(0), observe)
    }

    fn stream(&self) -> &StreamContext {
        self.parts.storage.streams()
    }

    fn stream_mut(&mut self) -> &mut StreamContext {
        self.parts.storage.streams_mut()
    }

    fn buffer_request(
        &mut self,
        _context_part: u32,
        word_54: u32,
        word_4c: u32,
        observe: &mut dyn FnMut(crate::sound_buffer::Store),
    ) -> Result<RequestOutcome, Self::ServiceError> {
        request_4cc7c(
            self.sdk,
            self.hardware,
            BufferParts {
                context: self.parts.context,
                storage: self.parts.storage,
                parameter_address: self.parameter_address,
            },
            word_54,
            word_4c,
            observe,
        )
        .map_err(BufferFailure::Request)
    }

    fn buffer_serial(&mut self, id: BufferId) -> Result<u32, Self::ServiceError> {
        self.parts
            .storage
            .loader_buffer_serial(id)
            .map_err(BufferFailure::Buffer)
    }
}

/// Actual context/storage and caller-local parameter address for one complete `4CC7C` call.
pub(super) struct BufferParts<'a, 'b> {
    /// Live integrating sound context.
    pub(super) context: &'a mut ContextInitState,
    /// Live buffers, streams and CPU payload storage.
    pub(super) storage: &'a mut Storage<'b>,
    /// Original `sp+0x10` address passed to `6292C`.
    pub(super) parameter_address: u32,
}

/// Executes complete native `4CC7C`, ending the buffer borrow before CD callbacks can run.
pub(super) fn request_4cc7c(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    parts: BufferParts<'_, '_>,
    word_54: u32,
    word_4c: u32,
    observe: &mut dyn FnMut(crate::sound_buffer::Store),
) -> Result<RequestOutcome, RequestError<NativeError>> {
    let BufferParts {
        context,
        storage,
        parameter_address,
    } = parts;
    let outcome = storage.loader_buffer_prefix::<NativeError>(word_54, word_4c, observe)?;
    let RequestOutcome::Allocated(id) = outcome else {
        return Ok(outcome);
    };

    let temporary_word = crate::sound_buffer::EXPECTED_659DC;
    let mode = cd_value(sdk, hardware, context, storage, CdCall::Mode)
        .map_err(|error| RequestError::ReadService { buffer: id, error })?;
    if mode == temporary_word {
        return Ok(outcome);
    }

    let attempts = hardware.budget;
    for attempt in 0..attempts {
        let parameters = temporary_word.to_le_bytes();
        let result = cd_value(
            sdk,
            hardware,
            context,
            storage,
            CdCall::Complete {
                command: 0x0E,
                parameters: Some(sdk::Parameters::Known {
                    address: parameter_address,
                    bytes: &parameters,
                }),
            },
        );
        match result {
            Ok(0) => {}
            Ok(_) => return Ok(outcome),
            Err(error) => {
                return Err(RequestError::CriticalService {
                    buffer: id,
                    attempts: attempt.saturating_add(1),
                    temporary_word,
                    error,
                });
            }
        }
    }
    Err(RequestError::LoopBudgetExhausted {
        buffer: id,
        attempts,
        temporary_word,
    })
}

fn cd_value(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    context: &mut ContextInitState,
    storage: &mut Storage<'_>,
    operation: CdCall<'_>,
) -> Result<u32, NativeError> {
    let events = hardware.events;
    let value = call(sdk, hardware, context, storage, operation, &mut |event| {
        events.borrow_mut().push(NativeEvent::SdkCd(event))
    })?;
    value.ok_or(NativeError::Lifecycle)
}
