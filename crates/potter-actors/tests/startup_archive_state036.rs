use hp2_potter_actors::startup_archive_state::{Event, State};

fn source() -> Vec<u8> {
    let mut source = vec![0; 0x7CB1C - 0xF800];
    for index in 0..16usize {
        let offset = 0x7CADC - 0xF800 + index * 4;
        source[offset..offset + 4]
            .copy_from_slice(&(0x1F0000u32 + index as u32 * 0x800).to_le_bytes());
    }
    source
}

#[test]
fn executable_pointers_do_not_initialize_bss_or_sector_payload() {
    let mut state = State::from_us_gam(&source()).unwrap();
    assert_eq!(state.read(0x10934, 0x7CADC, 4).unwrap(), 0x1F0000);
    assert!(state.read(0x10D1C, 0x7DD60, 4).is_err());
    assert!(state.read(0x10E1C, 0x1F0000, 1).is_err());
    state.write(0x10DDC, 0x7DD64, 4, 0x800).unwrap();
    state.write(0x10DE0, 0x7DD60, 4, 17).unwrap();
    assert_eq!(state.read(0x10DE4, 0x7DD60, 4).unwrap(), 17);
    assert!(state.write(0, 0x7CADC, 4, 0xDEADBEEF).is_err());
    assert!(state.write(0, 0x7DD61, 4, 0).is_err());
    assert_eq!(state.events().len(), 2);
    assert!(state.buffer(0).unwrap().iter().all(Option::is_none));
}

#[test]
fn actual_dma_prefix_and_partial_validity_survive_rejected_spans() {
    let mut state = State::from_us_gam(&source()).unwrap();
    assert!(!state.write_dma(0x100000, &[1, 2, 3, 4]).unwrap());
    assert!(state.write_dma(0x1F0000, &[0x12, 0x34]).unwrap());
    assert_eq!(state.read(0, 0x1F0000, 2).unwrap(), 0x3412);
    assert!(state.read(0, 0x1F0000, 4).is_err());
    assert!(state.write_dma(0x1F07FF, &[9, 9]).is_err());
    assert!(state.write_dma(0x1EFFFF, &[9, 9]).is_err());
    assert!(state.write_dma(u32::MAX, &[9, 9]).is_err());
    assert!(state.write_dma(0x1F0000, &[]).is_err());
    assert_eq!(
        state.events(),
        &[Event::DmaWrite {
            address: 0x1F0000,
            bytes: vec![0x12, 0x34]
        }]
    );
    assert_eq!(
        &state.buffer(0).unwrap()[..4],
        &[Some(0x12), Some(0x34), None, None]
    );
}

#[test]
fn invalid_executable_pointer_ownership_is_rejected() {
    assert!(State::from_us_gam(&[]).is_err());
    for base in [0, 0x1F0001, 0x1F0800, 0x1FFC00, u32::MAX, 0x7CADC, 0x7DD60] {
        let mut bytes = source();
        let start = 0x7CADC - 0xF800;
        bytes[start..start + 4].copy_from_slice(&base.to_le_bytes());
        assert!(State::from_us_gam(&bytes).is_err(), "{base:#x}");
    }
}

#[test]
fn callback_uses_actual_executable_pointer_table_without_a_kseg_rewrite() {
    use hp2_potter_actors::{ActorError, startup_archive_callbacks as callback};
    struct Owner(State);
    impl callback::GenericOwner for Owner {
        fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
            self.0.read(pc, address, 4)
        }
        fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
            self.0.write(pc, address, 4, value)
        }
        fn get_sector61a4c(
            &mut self,
            pc: u32,
            destination: u32,
            words: u32,
        ) -> Result<u32, ActorError> {
            assert_eq!((pc, destination, words), (0x10938, 0x1F0000, 0x200));
            Ok(1)
        }
        fn wait_poll(&mut self, _: u32) -> Result<(), ActorError> {
            panic!("unexpected retry")
        }
    }
    let mut owner = Owner(State::from_us_gam(&source()).unwrap());
    for address in [0x7DD78, 0x7DD88, 0x7DD8C, 0x7DD90] {
        owner.0.write(0, address, 4, 0).unwrap();
    }
    callback::sector(&mut owner, 1, 2).unwrap();
    assert_eq!(owner.0.read(0, 0x7DD88, 4).unwrap(), 1);
    assert_eq!(owner.0.read(0, 0x7DD78, 4).unwrap(), 0);
}
