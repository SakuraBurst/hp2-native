//! Focused source/component tests for `506CC..5083C`; the memory backend is not production integration.
use std::cell::Cell;
use std::collections::BTreeMap;

use hp2_potter_actors::sound_chunk_service::{self, Call, Error, Event, Owner};

const CHUNK: u32 = 0x9000;
const CONTEXT: u32 = 0x8000;

struct Memory {
    chunk: u32,
    context: u32,
    words: BTreeMap<(u32, u32), Option<u32>>,
    context_words: BTreeMap<(u32, u32), Option<u32>>,
    calls: Vec<(u32, Call)>,
    context_address_calls: Cell<usize>,
    fail_read_pc: Option<u32>,
    fail_store_pc: Option<u32>,
    fail_call_pc: Option<u32>,
    mutate_transfer: bool,
    mutate_read: bool,
}

impl Memory {
    fn new() -> Self {
        let mut memory = Self {
            chunk: CHUNK,
            context: CONTEXT,
            words: BTreeMap::new(),
            context_words: BTreeMap::new(),
            calls: Vec::new(),
            context_address_calls: Cell::new(0),
            fail_read_pc: None,
            fail_store_pc: None,
            fail_call_pc: None,
            mutate_transfer: false,
            mutate_read: false,
        };
        for (offset, value) in [
            (0, 0x1234_5678),
            (0x10, 0x100),
            (0x14, 0x2000),
            (0x20, 0),
            (0x24, 0x40),
            (0x28, 0),
            (0x2C, 0x10),
            (0x38, 0x20),
            (0x4C, 0x80),
            (0x54, 0x1000),
            (0x58, 0x7000),
        ] {
            memory.set(offset, value);
        }
        memory.set_context(0x168, 0x4444);
        memory.set_context(0x16C, 0x4444);
        memory
    }

    fn set(&mut self, offset: u32, value: u32) {
        self.words.insert((self.chunk, offset), Some(value));
    }

    fn set_unknown(&mut self, offset: u32) {
        self.words.insert((self.chunk, offset), None);
    }

    fn set_context(&mut self, offset: u32, value: u32) {
        self.context_words
            .insert((self.context, offset), Some(value));
    }

    fn set_context_unknown(&mut self, offset: u32) {
        self.context_words.insert((self.context, offset), None);
    }

    fn word(&self, offset: u32) -> u32 {
        self.words[&(self.chunk, offset)].unwrap()
    }
}

impl Owner for Memory {
    type Error = &'static str;

    fn context_address(&self, pc: u32) -> u32 {
        assert!(matches!(pc, 0x50720 | 0x50774));
        self.context_address_calls
            .set(self.context_address_calls.get() + 1);
        self.context
    }

    fn chunk_word(&self, chunk: u32, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error> {
        if self.fail_read_pc == Some(pc) {
            return Err("injected chunk read failure");
        }
        if chunk != self.chunk {
            return Err("foreign chunk identity");
        }
        self.words
            .get(&(chunk, offset))
            .copied()
            .ok_or("unknown descriptor offset")
    }

    fn context_word(
        &self,
        context: u32,
        offset: u32,
        _pc: u32,
    ) -> Result<Option<u32>, Self::Error> {
        if context != self.context {
            return Err("foreign context identity");
        }
        self.context_words
            .get(&(context, offset))
            .copied()
            .ok_or("unknown context offset")
    }

    fn store_chunk(
        &mut self,
        chunk: u32,
        offset: u32,
        pc: u32,
        value: u32,
    ) -> Result<(), Self::Error> {
        if self.fail_store_pc == Some(pc) {
            return Err("injected chunk store failure");
        }
        if chunk != self.chunk {
            return Err("foreign chunk store identity");
        }
        self.words.insert((chunk, offset), Some(value));
        Ok(())
    }

    fn call(&mut self, pc: u32, call: Call) -> Result<u32, Self::Error> {
        self.calls.push((pc, call));
        if self.fail_call_pc == Some(pc) {
            return Err("injected backend failure");
        }
        match call {
            Call::Transfer4C948 { .. } => {
                if self.mutate_transfer {
                    self.set(0x38, 0x100);
                    self.set(0x24, 0x300);
                    self.set(0x2C, 0x40);
                }
                Ok(0x8000_0001)
            }
            Call::Read4D1C8 { .. } => {
                if self.mutate_read {
                    self.set(0x14, 0xFFFF_FFF0);
                    self.set(0x10, 1);
                }
                Ok(0x9234_5678)
            }
            Call::Release4CD80 { .. } => Ok(0xA5A5_5A5A),
        }
    }
}

#[derive(Default)]
struct Fixture {
    memory: Option<Memory>,
    events: Vec<Event>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            memory: Some(Memory::new()),
            events: Vec::new(),
        }
    }

    fn memory(&mut self) -> &mut Memory {
        self.memory.as_mut().unwrap()
    }

    fn run(&mut self) -> Result<u32, Error<&'static str>> {
        let mut events = std::mem::take(&mut self.events);
        let result = sound_chunk_service::service(self.memory(), CHUNK, |event| events.push(event));
        self.events = events;
        result
    }

    fn run_null(&mut self) -> Result<u32, Error<&'static str>> {
        let mut events = std::mem::take(&mut self.events);
        let result = sound_chunk_service::service(self.memory(), 0, |event| events.push(event));
        self.events = events;
        result
    }

    fn store_pcs(&self) -> Vec<u32> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Store(store) => Some(store.pc),
                _ => None,
            })
            .collect()
    }

    fn store_rows(&self) -> Vec<(u32, u32, u32)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Store(store) => {
                    assert_eq!(store.width, 4);
                    Some((store.pc, store.address, store.value))
                }
                _ => None,
            })
            .collect()
    }

    fn event_pcs(&self) -> Vec<u32> {
        self.events
            .iter()
            .map(|event| match event {
                Event::Store(store) => store.pc,
                Event::Call { pc, .. } | Event::Return { pc, .. } => *pc,
            })
            .collect()
    }
}

#[test]
fn streaming_calls_use_current_words_and_ignore_nonzero_returns() {
    let mut f = Fixture::new();
    assert_eq!(f.run(), Ok(u32::MAX));
    assert_eq!(
        f.memory().calls,
        [
            (
                0x50738,
                Call::Transfer4C948 {
                    context: CONTEXT,
                    chunk: CHUNK,
                    source: 0x1010,
                    destination: 0x7020,
                    amount: 0x40,
                }
            ),
            (
                0x507D8,
                Call::Read4D1C8 {
                    chunk: CHUNK,
                    position: 0x2000,
                    offset: 0,
                    bytes: 0x80,
                }
            ),
        ]
    );
    assert_eq!(
        f.event_pcs(),
        [
            0x50738, 0x50738, 0x5074C, 0x50758, 0x50760, 0x507AC, 0x507B4, 0x507D8, 0x507D8,
            0x507E8, 0x507F4, 0x507FC,
        ]
    );
    assert!(f.events.contains(&Event::Return {
        pc: 0x50738,
        value: 0x8000_0001,
    }));
    assert!(f.events.contains(&Event::Return {
        pc: 0x507D8,
        value: 0x9234_5678,
    }));
    assert_eq!(f.memory().word(0x38), 0x60);
    assert_eq!(f.memory().word(0x24), 0);
    assert_eq!(f.memory().word(0x2C), 0);
    assert_eq!(f.memory().word(0x20), 0);
    assert_eq!(f.memory().word(0x28), 0x80);
    assert_eq!(f.memory().word(0x14), 0x2080);
    assert_eq!(f.memory().word(0x10), 0x80);
    assert_eq!(f.memory().context_address_calls.get(), 2);
}

#[test]
fn transfer_callback_mutations_drive_all_three_updates() {
    let mut f = Fixture::new();
    f.memory().mutate_transfer = true;
    f.run().unwrap();
    assert_eq!(
        &f.store_rows()[..3],
        [
            (0x5074C, CHUNK + 0x38, 0x140),
            (0x50758, CHUNK + 0x24, 0x2C0),
            (0x50760, CHUNK + 0x2C, 0x80),
        ]
    );
}

#[test]
fn read_callback_mutations_drive_post_read_wrapping_updates() {
    let mut f = Fixture::new();
    f.memory().mutate_read = true;
    f.run().unwrap();
    assert_eq!(
        &f.store_rows()[f.store_rows().len() - 3..],
        [
            (0x507E8, CHUNK + 0x28, 0x80),
            (0x507F4, CHUNK + 0x14, 0x70),
            (0x507FC, CHUNK + 0x10, 0xFFFF_FF81),
        ]
    );
}

#[test]
fn signed_clamp_keeps_negative_and_clamps_only_above_2000() {
    for (initial, expected) in [
        (0xFFFF_FFFF, 0xFFFF_FFFF),
        (0x2000, 0x2000),
        (0x2001, 0x2000),
        (0x8000_0000, 0x8000_0000),
    ] {
        let mut f = Fixture::new();
        f.memory().set(0x24, initial);
        f.run().unwrap();
        match f.memory().calls[0].1 {
            Call::Transfer4C948 { amount, .. } => assert_eq!(amount, expected),
            other => panic!("unexpected call {other:?}"),
        }
    }
}

#[test]
fn context_and_unsigned_cursor_gates_are_not_backend_errors() {
    let mut mismatch = Fixture::new();
    mismatch.memory().set(0x24, 0);
    mismatch.memory().set_context(0x16C, 0x5555);
    assert_eq!(mismatch.run(), Ok(u32::MAX));
    assert!(mismatch.memory().calls.is_empty());
    assert!(mismatch.events.is_empty());

    let mut cursor = Fixture::new();
    cursor.memory().set(0x24, 0);
    cursor.memory().set(0x20, 0);
    cursor.memory().set(0x28, 0xFFFF_FFFF);
    assert_eq!(cursor.run(), Ok(u32::MAX));
    assert!(cursor.memory().calls.is_empty());
    assert!(cursor.events.is_empty());
}

#[test]
fn zero_amount_skips_transfer_and_zero_remaining_still_clears_before_release() {
    let mut streaming = Fixture::new();
    streaming.memory().set(0x24, 0);
    assert_eq!(streaming.run(), Ok(u32::MAX));
    assert!(
        !streaming
            .memory()
            .calls
            .iter()
            .any(|(_, call)| matches!(call, Call::Transfer4C948 { .. }))
    );
    assert_eq!(
        streaming.store_pcs(),
        [0x507AC, 0x507B4, 0x507E8, 0x507F4, 0x507FC]
    );

    let mut release = Fixture::new();
    release.memory().set(0x24, 0);
    release.memory().set(0x10, 0);
    assert_eq!(release.run(), Ok(0));
    assert_eq!(release.store_pcs(), [0x507AC, 0x507B4]);
    assert_eq!(
        release.memory().calls,
        [(
            0x5081C,
            Call::Release4CD80 {
                buffer: 0x1234_5678
            }
        )]
    );
}

#[test]
fn null_destination_uses_signed_gate_and_actual_buffer_argument() {
    let mut release = Fixture::new();
    release.memory().set(0x58, 0);
    release.memory().set(0x24, 0);
    release.memory().set(0x20, 0xFFFF_FFFF);
    release.memory().set(0, 0xDEAD_BEEF);
    assert_eq!(release.run(), Ok(0));
    assert_eq!(
        release.memory().calls,
        [(
            0x5081C,
            Call::Release4CD80 {
                buffer: 0xDEAD_BEEF
            }
        )]
    );
    assert!(release.events.contains(&Event::Return {
        pc: 0x5081C,
        value: 0xA5A5_5A5A,
    }));

    let mut gate = Fixture::new();
    gate.memory().set(0x58, 0);
    gate.memory().set(0x24, 0xFFFF_FFFF);
    gate.memory().set(0x20, 1);
    assert_eq!(gate.run(), Ok(u32::MAX));
    assert!(gate.memory().calls.is_empty());
}

#[test]
fn null_chunk_returns_without_owner_effects() {
    let mut f = Fixture::new();
    assert_eq!(f.run_null(), Ok(u32::MAX));
    assert!(f.events.is_empty());
    assert!(f.memory().calls.is_empty());
    assert_eq!(f.memory().context_address_calls.get(), 0);
}

#[test]
fn transfer_failure_has_call_but_no_return_or_stores() {
    let mut f = Fixture::new();
    f.memory().fail_call_pc = Some(0x50738);
    assert!(matches!(
        f.run(),
        Err(Error::Service {
            pc: 0x50738,
            call: Call::Transfer4C948 { .. },
            source: "injected backend failure",
        })
    ));
    assert_eq!(f.event_pcs(), [0x50738]);
    assert_eq!(f.memory().word(0x38), 0x20);
    assert_eq!(f.memory().word(0x24), 0x40);
}

#[test]
fn read_failure_retains_exact_pre_read_store_prefix() {
    let mut f = Fixture::new();
    f.memory().fail_call_pc = Some(0x507D8);
    assert!(matches!(
        f.run(),
        Err(Error::Service {
            pc: 0x507D8,
            call: Call::Read4D1C8 { .. },
            source: "injected backend failure",
        })
    ));
    assert_eq!(f.store_pcs(), [0x5074C, 0x50758, 0x50760, 0x507AC, 0x507B4]);
    assert_eq!(f.event_pcs().last(), Some(&0x507D8));
    assert_eq!(f.memory().word(0x14), 0x2000);
    assert_eq!(f.memory().word(0x10), 0x100);
    assert_eq!(f.memory().word(0x28), 0);
}

#[test]
fn release_failure_retains_clear_prefix_and_is_not_fake_zero() {
    let mut f = Fixture::new();
    f.memory().set(0x24, 0);
    f.memory().set(0x10, 0);
    f.memory().fail_call_pc = Some(0x5081C);
    assert!(matches!(
        f.run(),
        Err(Error::Service {
            pc: 0x5081C,
            call: Call::Release4CD80 { .. },
            source: "injected backend failure",
        })
    ));
    assert_eq!(f.store_pcs(), [0x507AC, 0x507B4]);
    assert_eq!(f.event_pcs().last(), Some(&0x5081C));
}

#[test]
fn pointer_sums_and_post_call_updates_use_wrapping_arithmetic() {
    let mut f = Fixture::new();
    f.memory().set(0x54, 0xFFFF_FFF0);
    f.memory().set(0x58, 0xFFFF_FFF0);
    f.memory().set(0x38, 0xFFFF_FFF0);
    f.memory().set(0x24, 0x40);
    f.memory().set(0x2C, 0x20);
    f.memory().mutate_read = true;
    f.run().unwrap();
    match f.memory().calls[0].1 {
        Call::Transfer4C948 {
            source,
            destination,
            ..
        } => {
            assert_eq!(source, 0x10);
            assert_eq!(destination, 0xFFFF_FFE0);
        }
        other => panic!("unexpected call {other:?}"),
    }
    assert_eq!(f.memory().word(0x38), 0x30);
    assert_eq!(f.memory().word(0x24), 0);
    assert_eq!(f.memory().word(0x14), 0x70);
    assert_eq!(f.memory().word(0x10), 0xFFFF_FF81);
}

#[test]
fn unknown_required_words_are_typed_and_preserve_completed_prefix() {
    let mut first = Fixture::new();
    first.memory().set_unknown(0x58);
    assert_eq!(
        first.run(),
        Err(Error::MissingChunk {
            pc: 0x506EC,
            address: CHUNK + 0x58,
        })
    );
    assert!(first.events.is_empty());

    let mut context = Fixture::new();
    context.memory().set_context_unknown(0x16C);
    assert_eq!(
        context.run(),
        Err(Error::MissingContext {
            pc: 0x50780,
            address: CONTEXT + 0x16C,
        })
    );
    assert_eq!(context.store_pcs(), [0x5074C, 0x50758, 0x50760]);
}

#[test]
fn raw_source_words_cover_full_506cc_5083c_window() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x506CCusize, 0x27BDFFD8u32),
        (0x506D0usize, 0xAFB00018u32),
        (0x506D4usize, 0x00808021u32),
        (0x506D8usize, 0xAFB20020u32),
        (0x506DCusize, 0x2412FFFFu32),
        (0x506E0usize, 0xAFBF0024u32),
        (0x506E4usize, 0x1200004Fu32),
        (0x506E8usize, 0xAFB1001Cu32),
        (0x506ECusize, 0x8E020058u32),
        (0x506F0usize, 0x8E110024u32),
        (0x506F4usize, 0x10400004u32),
        (0x506F8usize, 0x2A222001u32),
        (0x506FCusize, 0x14400002u32),
        (0x50700usize, 0x00000000u32),
        (0x50704usize, 0x24112000u32),
        (0x50708usize, 0x12200016u32),
        (0x5070Cusize, 0x00000000u32),
        (0x50710usize, 0x8E030058u32),
        (0x50714usize, 0x00000000u32),
        (0x50718usize, 0x10600039u32),
        (0x5071Cusize, 0x02002821u32),
        (0x50720usize, 0x8F840FFCu32),
        (0x50724usize, 0x8E020054u32),
        (0x50728usize, 0x8E06002Cu32),
        (0x5072Cusize, 0x8E070038u32),
        (0x50730usize, 0xAFB10010u32),
        (0x50734usize, 0x00463021u32),
        (0x50738usize, 0x0C013252u32),
        (0x5073Cusize, 0x00673821u32),
        (0x50740usize, 0x8E020038u32),
        (0x50744usize, 0x8E030024u32),
        (0x50748usize, 0x00511021u32),
        (0x5074Cusize, 0xAE020038u32),
        (0x50750usize, 0x8E02002Cu32),
        (0x50754usize, 0x00711823u32),
        (0x50758usize, 0xAE030024u32),
        (0x5075Cusize, 0x00511021u32),
        (0x50760usize, 0xAE02002Cu32),
        (0x50764usize, 0x8E020058u32),
        (0x50768usize, 0x00000000u32),
        (0x5076Cusize, 0x10400024u32),
        (0x50770usize, 0x00000000u32),
        (0x50774usize, 0x8F820FFCu32),
        (0x50778usize, 0x00000000u32),
        (0x5077Cusize, 0x8C430168u32),
        (0x50780usize, 0x8C42016Cu32),
        (0x50784usize, 0x00000000u32),
        (0x50788usize, 0x14620027u32),
        (0x5078Cusize, 0x02401021u32),
        (0x50790usize, 0x8E020020u32),
        (0x50794usize, 0x8E030028u32),
        (0x50798usize, 0x00000000u32),
        (0x5079Cusize, 0x0043102Bu32),
        (0x507A0usize, 0x14400021u32),
        (0x507A4usize, 0x02401021u32),
        (0x507A8usize, 0x8E070010u32),
        (0x507ACusize, 0xAE000020u32),
        (0x507B0usize, 0x10E00019u32),
        (0x507B4usize, 0xAE00002Cu32),
        (0x507B8usize, 0x8E03004Cu32),
        (0x507BCusize, 0x00E08821u32),
        (0x507C0usize, 0x0071102Bu32),
        (0x507C4usize, 0x10400002u32),
        (0x507C8usize, 0x02002021u32),
        (0x507CCusize, 0x00608821u32),
        (0x507D0usize, 0x00003021u32),
        (0x507D4usize, 0x8E050014u32),
        (0x507D8usize, 0x0C013472u32),
        (0x507DCusize, 0x02203821u32),
        (0x507E0usize, 0x8E020014u32),
        (0x507E4usize, 0x8E030010u32),
        (0x507E8usize, 0xAE110028u32),
        (0x507ECusize, 0x00511021u32),
        (0x507F0usize, 0x00711823u32),
        (0x507F4usize, 0xAE020014u32),
        (0x507F8usize, 0x08014209u32),
        (0x507FCusize, 0xAE030010u32),
        (0x50800usize, 0x8E020024u32),
        (0x50804usize, 0x8E030020u32),
        (0x50808usize, 0x00000000u32),
        (0x5080Cusize, 0x0043102Au32),
        (0x50810usize, 0x14400005u32),
        (0x50814usize, 0x02401021u32),
        (0x50818usize, 0x8E040000u32),
        (0x5081Cusize, 0x0C013360u32),
        (0x50820usize, 0x00009021u32),
        (0x50824usize, 0x02401021u32),
        (0x50828usize, 0x8FBF0024u32),
        (0x5082Cusize, 0x8FB20020u32),
        (0x50830usize, 0x8FB1001Cu32),
        (0x50834usize, 0x8FB00018u32),
        (0x50838usize, 0x03E00008u32),
        (0x5083Cusize, 0x27BD0028u32),
    ];
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in expected {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            expected,
            "source {pc:X}"
        );
    }
    eprintln!("HP2_CHUNK_SERVICE_RAW anchors={}", expected.len());
}
