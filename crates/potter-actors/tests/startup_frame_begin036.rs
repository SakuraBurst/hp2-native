use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_frame_begin;

use startup_frame_begin::{Call, Owner, execute_10720};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Call(Call),
    Write {
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    },
}

impl Event {
    const fn pc(&self) -> u32 {
        match self {
            Self::Call(call) => call.pc(),
            Self::Write { pc, .. } => *pc,
        }
    }
}

#[derive(Default)]
struct MockOwner {
    events: Vec<Event>,
    fail_pc: Option<u32>,
}

impl MockOwner {
    fn check(&self, pc: u32) -> Result<(), ActorError> {
        if self.fail_pc == Some(pc) {
            Err(ActorError::Range(format!("injected failure at {pc:05X}")))
        } else {
            Ok(())
        }
    }
}

impl Owner for MockOwner {
    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        self.check(call.pc())?;
        self.events.push(Event::Call(call));
        Ok(())
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.check(pc)?;
        self.events.push(Event::Write {
            pc,
            address,
            width,
            value,
        });
        Ok(())
    }
}

fn expected_events() -> Vec<Event> {
    vec![
        Event::Call(Call::Clear141B8),
        Event::Call(Call::Input13208 { a0: 0 }),
        Event::Call(Call::Fade2B4D4),
        Event::Call(Call::Sound52658),
        Event::Write {
            pc: 0x10754,
            address: 0x7CDE0,
            width: 4,
            value: 1,
        },
        Event::Write {
            pc: 0x1075C,
            address: 0x7E114,
            width: 4,
            value: 0,
        },
    ]
}

#[test]
fn exact_source_order_call_arguments_and_final_words() {
    let mut owner = MockOwner::default();
    execute_10720(&mut owner).unwrap();
    assert_eq!(owner.events, expected_events());
}

#[test]
fn every_call_or_store_failure_preserves_only_the_completed_prefix() {
    let expected = expected_events();
    for (index, attempted) in expected.iter().enumerate() {
        let mut owner = MockOwner {
            events: Vec::new(),
            fail_pc: Some(attempted.pc()),
        };
        let error = execute_10720(&mut owner).unwrap_err();
        match error {
            ActorError::Range(message) => {
                assert_eq!(
                    message,
                    format!("injected failure at {:05X}", attempted.pc())
                );
            }
            other => panic!("unexpected error: {other:?}"),
        }
        assert_eq!(owner.events, expected[..index], "failure at {attempted:?}");
    }
}

#[test]
fn all_eighteen_instruction_words_match_actual_usgam_at_bias_f800() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    let words = [
        (0x10720, 0x27BDFFE8),
        (0x10724, 0xAFBF0010),
        (0x10728, 0x0C00506E),
        (0x1072C, 0x00000000),
        (0x10730, 0x0C004C82),
        (0x10734, 0x00002021),
        (0x10738, 0x0C00AD35),
        (0x1073C, 0x00000000),
        (0x10740, 0x0C014996),
        (0x10744, 0x00000000),
        (0x10748, 0x8FBF0010),
        (0x1074C, 0x24020001),
        (0x10750, 0x3C010008),
        (0x10754, 0xAC22CDE0),
        (0x10758, 0x3C010008),
        (0x1075C, 0xAC20E114),
        (0x10760, 0x03E00008),
        (0x10764, 0x27BD0018),
    ];
    for (pc, expected) in words {
        let offset = usize::try_from(pc - 0xF800).unwrap();
        let actual = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected, "US.GAM instruction at {pc:05X}");
    }
}
