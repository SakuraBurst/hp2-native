//! The actual constructor payload is consumed; these tests do not provide buffer/stream fixtures.
use hp2_potter_actors::sound_buffer::{BufferError, RequestOutcome};
use hp2_potter_actors::sound_context_init::{
    ContextInitAccessError, ContextInitInput, ContextInitState,
};
use hp2_potter_actors::sound_context_owner::{SoundContextOwner, TransferError};
use hp2_potter_actors::sound_context_services::{ContextPlatform, NativeContextServices};
use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};
use hp2_potter_actors::sound_voice_init::{VoiceServiceCall, VoiceServicePayload};
struct Platform;
impl ContextPlatform for Platform {
    fn bind_context(
        &mut self,
        _: &hp2_potter_actors::sound_context_init::ContextInitState,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    type Error = &'static str;
    fn initialize_62a7c(&mut self, _: &ContextInitInput) -> Result<(), Self::Error> {
        Ok(())
    }
    fn voice_call(
        &mut self,
        _: VoiceServiceCall,
        _: VoiceServicePayload<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}
fn constructed() -> ContextInitState {
    let mut context = ContextInitState::new();
    let mut cpu = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: 0x200000,
        cursor: 0x9579C,
    });
    let mut spu = SpuAllocator::new(SpuAllocatorInput {
        guest_base: 0x7D918,
        snapshot: SpuAllocatorSnapshot {
            min: 0,
            max: 0,
            cursor: 0,
            limit: 0,
        },
    });
    let mut service = NativeContextServices::new(
        Platform,
        [
            0, 0x26C0, 0x2328, 0x4840, 0x6FE0, 0xADE0, 0xF6C0, 0x18040, 0x18040, 0x1BA0,
        ],
    );
    context
        .construct_with_service(
            ContextInitInput {
                existing_context: 0,
                word_00: 24,
                word_04: 1,
                word_08: 0x80000000,
                word_0c: 2,
            },
            &mut cpu,
            &mut spu,
            &mut service,
        )
        .unwrap();
    context
}
#[test]
fn constructor_transfer_preserves_partial_bytes_and_excludes_second_mutable_payload() {
    let mut state = constructed();
    state
        .store_context_bits(0xDEAD, 0xDC, 1, 0xAB, &mut |_| {})
        .unwrap();
    let before = state.context().words();
    let mut owner = SoundContextOwner::from_constructor(state).unwrap();
    assert!(owner.core().transferred());
    for offset in [0x94, 0x98, 0x9C, 0xC4, 0xDC, 0xE0, 0x144] {
        assert_eq!(
            owner.core().context_word(offset),
            Err(ContextInitAccessError::TransferredRange { offset })
        );
        let mut events = Vec::new();
        assert_eq!(
            owner.store_core_word(0, offset, 0xFFFFFFFF, &mut |e| events.push(e)),
            Err(ContextInitAccessError::TransferredRange { offset })
        );
        assert!(events.is_empty());
    }
    for (index, word) in before.iter().enumerate() {
        let offset = index as u32 * 4;
        if offset != 0x98 {
            assert_eq!(
                owner.context_word(offset).unwrap(),
                *word,
                "offset {offset:X}"
            );
        }
    }
    assert_eq!(owner.buffers().record_bytes(0).unwrap()[0], Some(0xAB));
    assert_eq!(owner.buffers().record_bytes(0).unwrap()[1], None);
    assert_eq!(owner.context_word(0xDC).unwrap(), None);
    assert_eq!(owner.context_word(0x98).unwrap(), Some(0x96EEC));
    assert_eq!(owner.streams().count(), 2);
    let slot = owner.streams().slot_bytes(0).unwrap();
    assert_eq!(slot[0x54..0x58], 0x96FC0u32.to_le_bytes().map(Some));
    assert_eq!(slot[0x58..0x5C], 0x1010u32.to_le_bytes().map(Some));
    assert!(slot[0x5C..0x60].iter().all(Option::is_none));
    for (start, end) in [(0x94, 0xA0), (0xC4, 0xC8), (0xDC, 0x148)] {
        assert!(
            owner.core().context().bytes()[start..end]
                .iter()
                .all(Option::is_none)
        );
    }
    owner
        .store_core_word(0x123, 0xB4, 0x456, &mut |_| {})
        .unwrap();
    assert_eq!(owner.context_word(0xB4).unwrap(), Some(0x456));
}
#[test]
fn actual_buffer_request_changes_merged_context_and_rejects_foreign_equal_addresses() {
    let mut owner = SoundContextOwner::from_constructor(constructed()).unwrap();
    let mut other = SoundContextOwner::from_constructor(constructed()).unwrap();
    let mut events = Vec::new();
    let RequestOutcome::Allocated(id) = owner
        .request_buffer(
            0xAF40C,
            0x4000,
            1,
            &mut || 0xA0,
            &mut |_, _, _| Err("unreached"),
            |e| events.push(e),
        )
        .unwrap()
    else {
        panic!("allocation")
    };
    assert_eq!(events.len(), 9);
    assert_eq!(id.guest_address(), 0x95878);
    assert_eq!(owner.context_word(0xC4).unwrap(), Some(2));
    assert_eq!(owner.context_word(0xE0).unwrap(), Some(1));
    assert_eq!(owner.context_word(0xFC).unwrap(), Some(1));
    assert_eq!(owner.context_word(0xF8).unwrap(), Some(0xAF40C));
    let error = other
        .release_buffer(Some(id), |_| panic!("foreign write"))
        .unwrap_err();
    assert_eq!(error, BufferError::ForeignBuffer { id });
    assert_eq!(other.context_word(0xC4).unwrap(), Some(1));
    owner.release_buffer(Some(id), |_| {}).unwrap();
    assert_eq!(owner.context_word(0xE0).unwrap(), Some(0));
    assert_eq!(owner.context_word(0xFC).unwrap(), Some(0));
    assert_eq!(owner.context_word(0xF8).unwrap(), Some(0xAF40C));
}
#[test]
fn rejected_transfer_preserves_whole_original_owner() {
    let failure = SoundContextOwner::from_constructor(ContextInitState::new()).unwrap_err();
    assert_eq!(failure.error, TransferError::IncompleteOrTransferred);
    assert!(!failure.state.started());
    let mut state = constructed();
    state.store_context_word(0, 0x94, 3, &mut |_| {}).unwrap();
    let bytes = *state.context().bytes();
    let slots = state
        .stream()
        .slots()
        .iter()
        .map(|s| *s.words())
        .collect::<Vec<_>>();
    let failure = SoundContextOwner::from_constructor(state).unwrap_err();
    assert!(matches!(failure.error, TransferError::Stream(_)));
    assert!(!failure.state.transferred());
    assert_eq!(failure.state.context().bytes(), &bytes);
    assert_eq!(
        failure
            .state
            .stream()
            .slots()
            .iter()
            .map(|s| *s.words())
            .collect::<Vec<_>>(),
        slots
    );
}
#[test]
fn failed_buffer_service_retains_source_prefix_in_the_transferred_owner() {
    let mut owner = SoundContextOwner::from_constructor(constructed()).unwrap();
    let error = owner
        .request_buffer(
            0x1234,
            0x8000,
            1,
            &mut || 0,
            &mut |_, _, _| Err("critical failure"),
            |_| {},
        )
        .unwrap_err();
    assert!(matches!(
        error,
        hp2_potter_actors::sound_buffer::RequestError::CriticalService { .. }
    ));
    assert_eq!(owner.context_word(0xC4).unwrap(), Some(2));
    assert_eq!(owner.context_word(0xE0).unwrap(), Some(1));
    assert_eq!(owner.context_word(0xF8).unwrap(), Some(0x1234));
}
