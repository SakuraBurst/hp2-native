#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use hp2_potter_actors::{sound_command_storage::Store, sound_native_stream_start as source};
use std::collections::BTreeMap;
struct Raw(BTreeMap<u32, u8>);
impl Raw {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for (lane, byte) in value
            .to_le_bytes()
            .into_iter()
            .take(width as usize)
            .enumerate()
        {
            self.0.insert(address + lane as u32, byte);
        }
    }
}
impl source::WholeOwner for Raw {
    type Error = &'static str;
    fn read_bits(&mut self, _pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        let mut value = 0;
        for i in 0..u32::from(width) {
            value |= u32::from(*self.0.get(&(address + i)).ok_or("missing byte")?) << (i * 8);
        }
        Ok(value)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        let mut before = [None; 4];
        let mut after = [None; 4];
        for i in 0..usize::from(width) {
            before[i] = self.0.get(&(address + i as u32)).copied();
            after[i] = Some(value.to_le_bytes()[i]);
        }
        self.put(address, width, value);
        Ok(Store {
            pc,
            address,
            width,
            before,
            after,
        })
    }
    fn call(
        &mut self,
        _pc: u32,
        call: source::Call,
        _observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error> {
        assert!(!matches!(call, source::Call::Allocate4DA5C { .. }));
        Ok(0) // All callees on this zero-channel component path have ignored return registers.
    }
}
#[test]
fn nonzero_state_branch_executes_addiu_one_in_its_delay_slot() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source_bytes = hp2_test_data::us_gam().unwrap();
    let word = |pc: usize| {
        u32::from_le_bytes(
            source_bytes[pc - 0xF800..pc - 0xF800 + 4]
                .try_into()
                .unwrap(),
        )
    };
    assert_eq!(word(0x4F4D4), 0x1460_0017);
    assert_eq!(word(0x4F4D8), 0x2402_0001);
    for state in [1, 3, 255] {
        let mut owner = Raw(BTreeMap::new());
        for (base, len) in [(0x1000, 0x64), (0x2000, 0x4C), (0x3000, 0x68), (0x4000, 16)] {
            for address in base..base + len {
                owner.0.insert(address, 0);
            }
        }
        owner.put(0x1048, 4, 0x2000);
        owner.put(0x2018, 4, 0x3000);
        owner.put(0x2044, 4, 0x4000);
        owner.put(0x203A, 1, state);
        let mut stores = Vec::new();
        source::stream_start_4f490(&mut owner, 0x1000, 0x103C, &mut |s| stores.push(s)).unwrap();
        assert_eq!(stores[0].pc, 0x4F534);
        assert_eq!(stores[0].after[0], Some(1));
    }
}

impl hp2_potter_actors::sound_native_voice_start::WholeOwner for Raw {
    type Error = &'static str;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        source::WholeOwner::read_bits(self, pc, address, width)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        source::WholeOwner::store_bits(self, pc, address, width, value)
    }
    fn call(
        &mut self,
        _pc: u32,
        call: hp2_potter_actors::sound_native_voice_start::Call,
        _observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error> {
        assert!(!matches!(
            call,
            hp2_potter_actors::sound_native_voice_start::Call::Status664CC { .. }
        ));
        Ok(0) // Explicit isolated list-call boundary; return ignored by the allocator helper.
    }
}
#[test]
fn allocation_returns_boolean_while_storing_the_actual_voice_pointer() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source_bytes = hp2_test_data::us_gam().unwrap();
    assert_eq!(
        u32::from_le_bytes(
            source_bytes[0x4DAFC - 0xF800..0x4DB00 - 0xF800]
                .try_into()
                .unwrap()
        ),
        0x0010_102B
    );
    let mut owner = Raw(BTreeMap::new());
    for (base, len) in [(0x1000, 0x170), (0x2000, 0x4C), (0x3000, 0x54)] {
        for address in base..base + len {
            owner.0.insert(address, 0);
        }
    }
    owner.put(0x1008, 4, 0x3000);
    owner.put(0x3014, 4, 8);
    let returned = hp2_potter_actors::sound_native_voice_start::allocate_voice_4da5c(
        &mut owner,
        0x1000,
        0x2000,
        0,
        0x7F,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        source::WholeOwner::read_bits(&mut owner, 0, 0x2010, 4).unwrap(),
        0x3000
    );
    assert_eq!(returned, 1);
}

impl hp2_potter_actors::sound_native_voice_start::PriorityOwner for Raw {
    fn store_priority(
        &mut self,
        pc: u32,
        record: u32,
        priority: Option<u8>,
    ) -> Result<Store, Self::Error> {
        if record != 0x2000 {
            return Err("foreign record");
        }
        if let Some(value) = priority {
            return source::WholeOwner::store_bits(self, pc, record + 0x3C, 1, u32::from(value));
        }
        let before = [self.0.remove(&(record + 0x3C)), None, None, None];
        Ok(Store {
            pc,
            address: record + 0x3C,
            width: 1,
            before,
            after: [None; 4],
        })
    }
}
#[test]
fn opaque_priority_copy_never_turns_unknown_into_a_numeric_value() {
    use hp2_potter_actors::sound_native_voice_start::allocate_with_priority_4da5c;
    for available in [0, 0x3000] {
        let mut owner = Raw(BTreeMap::new());
        for (base, len) in [(0x1000, 0x170), (0x2000, 0x4C), (0x3000, 0x54)] {
            for address in base..base + len {
                owner.0.insert(address, 0);
            }
        }
        owner.0.remove(&0x203C);
        owner.put(0x1008, 4, available);
        owner.put(0x3014, 4, 8);
        let mut stores = Vec::new();
        let value = allocate_with_priority_4da5c(&mut owner, 0x1000, 0x2000, 0, None, &mut |s| {
            stores.push(s)
        })
        .unwrap();
        assert_eq!(value, u32::from(available != 0));
        assert_eq!(
            stores[0],
            Store {
                pc: 0x4DA88,
                address: 0x203C,
                width: 1,
                before: [None; 4],
                after: [None; 4]
            }
        );
        assert!(source::WholeOwner::read_bits(&mut owner, 0, 0x203C, 1).is_err());
        assert!(
            allocate_with_priority_4da5c(&mut owner, 0x1000, 0x7000, 0, None, &mut |_| panic!(
                "foreign store"
            ))
            .is_err()
        );
    }
}
