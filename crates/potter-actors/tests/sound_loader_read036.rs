//! The actual constructor payload is consumed; these tests do not provide buffer/stream fixtures.
use hp2_potter_actors::sound_buffer::RequestError;
use hp2_potter_actors::sound_context_init::{ContextInitEvent, ContextInitInput, ContextInitState};
use hp2_potter_actors::sound_context_owner::SoundContextOwner;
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
fn constructed() -> (SoundContextOwner, SoundInitAllocator, SpuAllocator) {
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
    (
        SoundContextOwner::from_constructor(context).unwrap(),
        cpu,
        spu,
    )
}

use hp2_potter_actors::sound_cd_dispatch::{CdCall, CdPlatform};
use hp2_potter_actors::sound_loader_read::{
    self as read, BufferPlatform, CurrentBuffers, NativeBuffers, NativeCdRead, Services,
};
use hp2_potter_actors::sound_loader_storage::LoaderStorage;
use hp2_potter_actors::sound_spsx_load::{LoadError, LoadInput, OrdinaryResourceTable};
#[derive(Default)]
struct Device {
    fail_read: bool,
    critical_calls: usize,
    mode: u32,
    calls: Vec<(u32, CdCall)>,
}
impl BufferPlatform for Device {
    type Error = &'static str;
    fn read_659dc(&mut self) -> Result<u32, Self::Error> {
        if self.fail_read {
            Err("mode read")
        } else {
            Ok(self.mode)
        }
    }
    fn critical_6292c(&mut self, a0: u32, word: &mut u32, a2: u32) -> Result<u32, Self::Error> {
        assert_eq!((a0, *word, a2), (14, 0xA0, 0));
        self.critical_calls += 1;
        Ok(1)
    }
}
impl CdPlatform for Device {
    type Error = &'static str;
    fn call(
        &mut self,
        pc: u32,
        call: CdCall,
        _: &mut ContextInitState,
        _: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<u32, Self::Error> {
        self.calls.push((pc, call));
        Ok(0)
    }
}
#[derive(Default)]
struct EmptyResource {
    words: [u32; 4],
}
impl OrdinaryResourceTable for EmptyResource {
    type Error = &'static str;
    fn resource_address(&self) -> u32 {
        0xD000
    }
    fn header_word(&self, offset: u32, _: u32) -> Result<u32, Self::Error> {
        Ok(self.words[offset as usize / 4])
    }
    fn store_header_word(&mut self, offset: u32, value: u32) -> Result<(), Self::Error> {
        self.words[offset as usize / 4] = value;
        Ok(())
    }
    fn descriptor_address(&self, _: u32, _: u32) -> Result<u32, Self::Error> {
        Err("empty")
    }
    fn descriptor_word(&self, _: u32, _: u32, _: u32) -> Result<u32, Self::Error> {
        Err("empty")
    }
    fn descriptor_half(&self, _: u32, _: u32, _: u32) -> Result<u16, Self::Error> {
        Err("empty")
    }
    fn store_descriptor_word(&mut self, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err("empty")
    }
    fn store_descriptor_half(&mut self, _: u32, _: u32, _: u16) -> Result<(), Self::Error> {
        Err("empty")
    }
}
#[test]
fn constructor_owners_continue_through_loader_buffer_read_queue_and_native_cd_dispatch() {
    let (mut owner, mut cpu, mut spu) = constructed();
    let mut loader = LoaderStorage::new();
    loader.allocate_tail(&mut cpu, |_| {}).unwrap();
    loader.prepare_language_chunk(|_| {}).unwrap();
    let mut resource = EmptyResource::default();
    let mut buffer_platform = Device {
        mode: 0xA0,
        ..Default::default()
    };
    let mut reader = NativeCdRead::new(Device::default());
    let mut events = Vec::new();
    assert_eq!(
        read::load_mode1(
            &mut owner,
            &mut loader,
            Services {
                allocator: &mut spu,
                resource: Some(&mut resource),
                buffer_platform: &mut buffer_platform,
                read: &mut reader,
                loop_budget: 1
            },
            LoadInput {
                mode: 1,
                requested_bytes: 0x800,
                file_position: 9 * 2048
            },
            |e| events.push(e)
        )
        .unwrap(),
        Ok(0xD000)
    );
    let chunk = loader.chunk().unwrap();
    let id = chunk.buffer_id().unwrap();
    assert_eq!(owner.buffers().serial_4cc68(Some(id)), Ok(1));
    assert_eq!(owner.context_word(0xC4).unwrap(), Some(2));
    assert_eq!(
        owner.core().command_word(0, 0x18).unwrap(),
        Some(chunk.guest_base())
    );
    assert_eq!(owner.core().command_word(0, 0x14).unwrap(), Some(1));
    assert_eq!(owner.core().command_word(0, 0xC).unwrap(), Some(9));
    assert_eq!(owner.context_word(0xD4).unwrap(), Some(0x40));
    assert_eq!(owner.context_word(0xD8).unwrap(), Some(2));
    assert_eq!(
        reader
            .platform()
            .calls
            .iter()
            .map(|(pc, _)| *pc)
            .collect::<Vec<_>>(),
        [0x4CED4, 0x4CEDC, 0x4CEFC, 0x4CF08, 0x4CF30]
    );
    assert_eq!(buffer_platform.critical_calls, 0);
    assert!(!events.is_empty());
    // MODE1 did not initialize +60: the raw add must complete without inventing a number.
    let before_remaining = owner.core().command_word(0, 8).unwrap().unwrap();
    let mut completion = CompletionDevice {
        sector: 9,
        payloads: 0,
        fail_sector: false,
    };
    let mut complete_events = Vec::new();
    let result = hp2_potter_actors::sound_cd_storage::callback(
        &mut owner,
        &mut loader,
        1,
        &mut completion,
        &mut |event| complete_events.push(event),
    )
    .unwrap();
    assert_eq!(result, Ok(()));
    let counters: Vec<_> = complete_events
        .iter()
        .filter_map(|event| match event {
            hp2_potter_actors::sound_cd_complete::Event::Counter(store) => Some(*store),
            _ => None,
        })
        .collect();
    assert_eq!(counters.len(), 1);
    assert_eq!(counters[0].read_pc, 0x4D09C);
    assert_eq!(counters[0].store_pc, 0x4D0AC);
    assert_eq!(counters[0].delta, 0x800);
    assert_eq!(counters[0].before, [None; 4]);
    assert_eq!(counters[0].after, [None; 4]);
    assert_eq!(completion.payloads, 1);
    assert_eq!(
        owner.core().command_word(0, 8).unwrap(),
        Some(before_remaining - 2048)
    );
    assert_eq!(owner.core().command_word(0, 0xC).unwrap(), Some(10));
    assert_eq!(owner.core().command_word(0, 0x10).unwrap(), Some(0x800));
    assert_eq!(loader.chunk().unwrap().word(0x24).unwrap(), Some(2048));
    assert_eq!(loader.chunk().unwrap().word(0x60).unwrap(), None);
    let next = owner.core().commands()[1].guest_base();
    assert_eq!(owner.core().command_word(0, 4).unwrap(), Some(0));
    assert_eq!(owner.core().context_word(0x168).unwrap(), Some(next));
    assert_eq!(owner.core().context_word(0xCC).unwrap(), Some(0));
    assert_eq!(loader.buffer()[0], Some(0x5A));
    assert_eq!(loader.buffer()[2047], Some(0x5A));
    assert_eq!(loader.buffer()[2048], None);
    assert!(
        owner
            .cpu_buffers()
            .buffer(0)
            .unwrap()
            .1
            .iter()
            .all(Option::is_none)
    );
    let id = loader.chunk().unwrap().buffer_id().unwrap();
    // Releasing the actual buffer changes raw current serial; an old handle fails before reuse.
    owner.release_buffer(Some(id), |_| {}).unwrap();
    assert_eq!(
        owner.buffers().current_serial(id.guest_address()),
        Ok(Some(0))
    );
    assert!(owner.buffers().serial_4cc68(Some(id)).is_err());
}
#[test]
fn missing_mode_read_keeps_allocation_prefix_and_does_not_offer_cd_dispatch() {
    let (mut owner, mut cpu, mut spu) = constructed();
    let mut loader = LoaderStorage::new();
    loader.allocate_tail(&mut cpu, |_| {}).unwrap();
    loader.prepare_language_chunk(|_| {}).unwrap();
    let mut resource = EmptyResource::default();
    let mut buffer_platform = Device {
        fail_read: true,
        ..Default::default()
    };
    let mut reader = NativeCdRead::new(Device::default());
    let mut events = Vec::new();
    let result = read::load_mode1(
        &mut owner,
        &mut loader,
        Services {
            allocator: &mut spu,
            resource: Some(&mut resource),
            buffer_platform: &mut buffer_platform,
            read: &mut reader,
            loop_budget: 1,
        },
        LoadInput {
            mode: 1,
            requested_bytes: 0x2000,
            file_position: 0,
        },
        |e| events.push(e),
    )
    .unwrap();
    assert!(matches!(
        result,
        Err(LoadError::BufferRequest(read::BufferFailure::Request(
            RequestError::ReadService {
                error: "mode read",
                ..
            }
        )))
    ));
    assert_eq!(owner.context_word(0xC4).unwrap(), Some(2));
    assert_eq!(owner.buffers().record_words(0).unwrap()[1], Some(1));
    assert!(loader.chunk().unwrap().buffer_id().is_none());
    assert!(reader.platform().calls.is_empty());
}
#[test]
fn native_buffer_service_uses_one_owner_for_critical_path_and_current_serial_reads() {
    use hp2_potter_actors::sound_buffer::{BufferContext, BufferContextInput, BufferRecordInput};
    use hp2_potter_actors::sound_mode1::BufferService;
    let mut records = [BufferRecordInput::unknown(); 3];
    for r in &mut records {
        r.set_word(4, 0).unwrap();
    }
    let mut context = BufferContext::new(BufferContextInput {
        guest_base: 0x1000,
        mode: 1,
        serial: 7,
        records,
    })
    .unwrap();
    let mut platform = Device::default();
    {
        let mut adapter = NativeBuffers::new(&mut context, &mut platform, 1);
        let result = adapter
            .request_4cc7c(0xDEADBEEF, 0x8000, 0x4000, &mut |_| {})
            .unwrap();
        let hp2_potter_actors::sound_buffer::RequestOutcome::Allocated(id) = result else {
            panic!("allocation")
        };
        assert_eq!(adapter.serial_4cc68(id), Ok(7));
        assert_eq!(adapter.current_serial(id.guest_address()), Ok(Some(7)));
        assert!(adapter.current_serial(id.guest_address() + 4).is_err());
    }
    assert_eq!(platform.critical_calls, 1);
    assert_eq!(context.serial_counter(), 8);
}

struct CompletionDevice {
    sector: u32,
    payloads: u32,
    fail_sector: bool,
}
impl<S: hp2_potter_actors::sound_cd_complete::DescriptorStorage>
    hp2_potter_actors::sound_cd_complete::CdDevice<S> for CompletionDevice
{
    type Error = &'static str;
    fn call(
        &mut self,
        _pc: u32,
        call: hp2_potter_actors::sound_cd_complete::CdCall,
        _context: &mut ContextInitState,
        storage: &mut S,
        _observe: &mut dyn FnMut(hp2_potter_actors::sound_cd_complete::Event),
    ) -> Result<(), Self::Error> {
        use hp2_potter_actors::sound_cd_complete::CdCall;
        if let CdCall::Call61A4C { destination, words } = call {
            if words == 3 {
                let pos = hp2_potter_actors::sound_cd_dispatch::cd_int_to_pos(self.sector);
                let mut header = [0; 12];
                header[..3].copy_from_slice(&pos);
                storage
                    .write_cpu(destination, 0x61A4C, &header)
                    .map_err(|_| "storage")?;
            } else {
                if self.fail_sector {
                    return Err("sector");
                }
                storage
                    .write_cpu(destination, 0x61A4C, &[0x5A; 2048])
                    .map_err(|_| "storage")?;
                self.payloads += 1;
                self.sector += 1;
            }
        }
        Ok(())
    }
}
