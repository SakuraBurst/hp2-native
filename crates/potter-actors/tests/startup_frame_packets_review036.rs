//! Independent packet-link register-dataflow review.
use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_frame_packets as source;
use source::{Call, GenericOwner};
use std::collections::BTreeMap;
struct Owner(BTreeMap<u32, u32>);
impl GenericOwner for Owner {
    fn read8(&mut self, _: u32, a: u32) -> Result<u8, ActorError> {
        Ok(*self.0.get(&a).unwrap() as u8)
    }
    fn read16(&mut self, _: u32, _: u32) -> Result<u16, ActorError> {
        panic!("unexpected halfword")
    }
    fn read32(&mut self, _: u32, a: u32) -> Result<u32, ActorError> {
        Ok(*self.0.get(&a).unwrap())
    }
    fn write(&mut self, _: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        assert_eq!(w, 4);
        self.0.insert(a, v);
        Ok(())
    }
    fn call(&mut self, _: Call) -> Result<(), ActorError> {
        Ok(())
    }
}
#[test]
fn second_display_packet_links_to_first_packet_after_tail_store() {
    for ordinary in [false, true] {
        let first = 0x7DD98 + 12;
        let second = 0x7DDD8 + 12;
        let tail = 0x90000 + 0xFFC;
        let mut owner = Owner(BTreeMap::from([
            (0x7DB50, 0),
            (0x7CB94, 0),
            (0x7FC00, 0x90000),
            (first, 0xAB123456),
            (second, 0xCD654321),
            (tail, 0xEF000001),
            (0x7DDF0 + 92 + 0x18, 0),
        ]));
        if ordinary {
            source::execute_11474(&mut owner).unwrap();
        } else {
            source::execute_11598(&mut owner).unwrap();
        }
        assert_eq!(
            owner.0[&0x7DB50], 0,
            "present must not toggle the OT buffer"
        );
        assert_eq!(owner.0[&0x7CB94], 1, "gp+27C is the display buffer");
        assert_eq!(owner.0[&first], 0xAB000001);
        assert_eq!(owner.0[&tail], 0xEF000000 | second);
        // 11628 puts first into v1 before 1162C stores it; 11634 masks this NEW v1.
        assert_eq!(owner.0[&second], 0xCD000000 | first, "ordinary={ordinary}");
    }
}
