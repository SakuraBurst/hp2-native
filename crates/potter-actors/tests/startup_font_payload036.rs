#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

pub use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_font_cache_init;
use hp2_potter_actors::startup_font_install;
use hp2_potter_actors::startup_native_text::NativeText;
use hp2_potter_language_frame::text::{FONT_H, FONT_W, Font, FontTables, FontVram, GlyphCache};

use hp2_potter_actors::startup_font_payload;

use startup_font_payload::{AllocationBases, Kind, Payload};

const FONT: u32 = 0x0001_0000;
const TEXTURE: u32 = 0x0003_0000;
const SLOTS: u32 = 0x0005_0000;
const IMAGE_X: u32 = 0x0007_DCD8;
const FONT_Y: u32 = 0x0007_DCDC;
const LOADING_STATE: u32 = 0x0007_DBB8;
const ICON_PALETTE_BYTES: u32 = 0x0006_FF28;
const TEXTURE_USED_BYTES: usize = FONT_W as usize * FONT_H as usize * 2;

fn tables() -> FontTables {
    FontTables {
        glyph_nibbles: [0; 16],
        icon_codes: [0; 15],
        icon_rows: [0; 8],
    }
}

fn vram() -> FontVram {
    FontVram { x: 0x3D0, y: 0x100 }
}

fn synthetic_font(glyphs: u16, icons: &[(i16, i16)]) -> Vec<u8> {
    let mut data = vec![0_u8; 0x1000 + icons.len() * 0x200];
    data[0] = 16;
    data[4..6].copy_from_slice(&glyphs.to_le_bytes());
    let extra = 0x10 + usize::from(glyphs) * 8;
    data[extra + 0x100..extra + 0x104].copy_from_slice(&(icons.len() as u32).to_le_bytes());
    for (index, (width, height)) in icons.iter().copied().enumerate() {
        let record = extra + 0x108 + index * 0x10;
        data[record + 8..record + 10].copy_from_slice(&width.to_le_bytes());
        data[record + 10..record + 12].copy_from_slice(&height.to_le_bytes());
    }
    data
}

#[derive(Default)]
struct Mock {
    payload: Payload,
    globals: BTreeMap<u32, u8>,
    loaded: Vec<u8>,
    next_allocation: usize,
    cache_calls: usize,
    read_calls: usize,
    gpu_calls: usize,
    skip_cache: bool,
}

impl Mock {
    fn new(loaded: Vec<u8>) -> Self {
        let mut mock = Self {
            loaded,
            payload: Payload::new(),
            ..Self::default()
        };
        mock.set_global(IMAGE_X, 4, vram().x as u32);
        mock.set_global(FONT_Y, 4, vram().y as u32);
        mock.set_global(LOADING_STATE, 4, 3);
        mock.set_global(ICON_PALETTE_BYTES, 1, 0);
        mock
    }

    fn set_global(&mut self, address: u32, width: u8, value: u32) {
        for byte in 0..width {
            self.globals.insert(
                address.wrapping_add(u32::from(byte)),
                value.wrapping_shr(u32::from(byte) * 8) as u8,
            );
        }
    }

    fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        if let Some(value) = self.payload.read(pc, address, width)? {
            return Ok(value);
        }
        let mut value = 0_u32;
        for byte in 0..width {
            let part = self
                .globals
                .get(&address.wrapping_add(u32::from(byte)))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!("missing mock global {pc:X}/{address:X}/{byte}"))
                })?;
            value |= u32::from(part).wrapping_shl(u32::from(byte) * 8);
        }
        Ok(value)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if self.payload.write(pc, address, width, value)? {
            return Ok(());
        }
        self.set_global(address, width, value);
        Ok(())
    }

    fn install(&mut self) -> startup_font_install::Report {
        let len = self.loaded.len() as u32;
        startup_font_install::execute(self, len).unwrap()
    }
}

impl startup_font_install::Owner for Mock {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|value| value as u8)
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|value| value as u16)
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        Mock::write(self, pc, address, width, value)
    }

    fn call(&mut self, call: startup_font_install::Call) -> Result<u32, ActorError> {
        use startup_font_install::Call;
        match call {
            Call::Allocate107ec { bytes, .. } => {
                let (kind, base) = [
                    (Kind::Font, FONT),
                    (Kind::Texture, TEXTURE),
                    (Kind::Slots, SLOTS),
                ][self.next_allocation];
                self.next_allocation += 1;
                self.payload.claim(kind, base, bytes)?;
                Ok(base)
            }
            Call::Read10cf4 {
                destination, bytes, ..
            } => {
                assert_eq!(destination, FONT);
                assert_eq!(usize::try_from(bytes).unwrap(), self.loaded.len());
                self.payload.load_font(&self.loaded)?;
                self.read_calls += 1;
                Ok(0)
            }
            Call::Cache5b054 => {
                self.cache_calls += 1;
                if !self.skip_cache {
                    startup_font_cache_init::execute(self)?;
                }
                Ok(0)
            }
            Call::DrawSync5e5dc { .. } | Call::LoadImage5e888 { .. } => {
                self.gpu_calls += 1;
                Ok(0)
            }
        }
    }
}

impl startup_font_cache_init::Owner for Mock {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|value| value as u8)
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|value| value as u16)
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        Mock::write(self, pc, address, width, value)
    }
}

fn source_mock(skip_cache: bool) -> Mock {
    let mut mock = Mock::new(synthetic_font(3, &[(8, 4), (12, 2)]));
    mock.skip_cache = skip_cache;
    let report = mock.install();
    assert_eq!(report.font_base, FONT);
    assert_eq!(report.texture_base, TEXTURE);
    assert_eq!(report.slots_base, SLOTS);
    assert_eq!(report.next_pc, 0x17D64);
    mock
}

fn known_bytes(payload: &Payload, kind: Kind) -> Vec<u8> {
    payload
        .bytes(kind)
        .unwrap()
        .iter()
        .map(|byte| byte.unwrap())
        .collect()
}

fn snapshot(payload: &Payload) -> Vec<(u32, Vec<Option<u8>>)> {
    [Kind::Font, Kind::Texture, Kind::Slots]
        .into_iter()
        .map(|kind| {
            (
                payload.base(kind).unwrap(),
                payload.bytes(kind).unwrap().to_vec(),
            )
        })
        .collect()
}

#[test]
fn malformed_claims_do_not_register_or_disturb_existing_allocations() {
    let mut payload = Payload::new();
    for (kind, base, len) in [
        (Kind::Font, 0, 4),
        (Kind::Font, 2, 4),
        (Kind::Font, 0x1000, 0),
        (Kind::Font, 0x1000, 6),
        (Kind::Texture, 0x2000, 0x5FFC),
        (Kind::Slots, 0x2000, 0x2FC),
        (Kind::Font, u32::MAX - 3, 4),
        (Kind::Font, 0x001F_FFFC, 8),
    ] {
        assert!(
            payload.claim(kind, base, len).is_err(),
            "{kind:?}/{base:X}/{len:X}"
        );
        assert_eq!(payload.base(kind), None);
    }

    payload.claim(Kind::Font, 0x1000, 0x100).unwrap();
    assert!(payload.claim(Kind::Font, 0x2000, 0x100).is_err());
    assert!(payload.claim(Kind::Texture, 0x1080, 0x6000).is_err());
    assert_eq!(payload.base(Kind::Texture), None);
    assert_eq!(payload.base(Kind::Font), Some(0x1000));
    assert_eq!(payload.bytes(Kind::Font).unwrap().len(), 0x100);

    let mut exact_end = Payload::new();
    exact_end.claim(Kind::Font, 0x001F_0000, 0x10000).unwrap();
    assert_eq!(exact_end.base(Kind::Font), Some(0x001F_0000));
}

#[test]
fn partial_access_preserves_other_byte_validity_and_never_fakes_zero() {
    let mut payload = Payload::new();
    payload.claim(Kind::Font, 0x1000, 0x100).unwrap();
    assert!(payload.read(0x10, 0x1000, 1).is_err());
    assert_eq!(payload.read(0x10, 0x2000, 4).unwrap(), None);
    assert_eq!(payload.read(0x10, 0x0FFE, 2).unwrap(), None);
    assert!(payload.read(0x10, 0x0FFF, 4).is_err());

    assert!(payload.write(0x20, 0x1001, 1, 0xAABBCCDD).unwrap());
    assert_eq!(payload.bytes(Kind::Font).unwrap()[0], None);
    assert_eq!(payload.bytes(Kind::Font).unwrap()[1], Some(0xDD));
    assert_eq!(payload.bytes(Kind::Font).unwrap()[2], None);
    assert!(payload.read(0x30, 0x1000, 4).is_err());
    assert!(payload.write(0x20, 0x1002, 2, 0x11223344).unwrap());
    assert!(payload.write(0x20, 0x1000, 1, 0xAA).unwrap());
    assert_eq!(payload.read(0x30, 0x1000, 4).unwrap(), Some(0x3344DDAA));
    assert_eq!(payload.bytes(Kind::Font).unwrap()[4], None);

    assert!(payload.read(0x30, 0x1001, 2).is_err());
    assert!(payload.write(0x20, 0x1002, 4, 0xFFFFFFFF).is_err());
    assert!(payload.read(0x30, 0x10FE, 4).is_err());
    assert!(payload.write(0x20, 0x10FE, 4, 0xFFFFFFFF).is_err());
    assert!(payload.read(0x30, 0x1000, 3).is_err());
    assert!(!payload.write(0x20, 0x2000, 4, 0xFFFFFFFF).unwrap());
    assert_eq!(payload.read(0x30, 0x1000, 4).unwrap(), Some(0x3344DDAA));
}

#[test]
fn font_load_requires_the_actual_allocation_length() {
    let mut payload = Payload::new();
    assert!(payload.load_font(&[1, 2, 3, 4]).is_err());
    payload.claim(Kind::Font, 0x1000, 8).unwrap();
    assert!(payload.load_font(&[1, 2, 3, 4]).is_err());
    assert!(
        payload
            .bytes(Kind::Font)
            .unwrap()
            .iter()
            .all(Option::is_none)
    );
    payload.load_font(&[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    assert_eq!(payload.read(0x40, 0x1000, 4).unwrap(), Some(0x04030201));
    assert_eq!(payload.read(0x40, 0x1004, 4).unwrap(), Some(0x08070605));
}

#[test]
fn actual_source_ports_build_initialized_cache_and_retain_texture_and_padding() {
    let mut mock = source_mock(false);
    assert_eq!(mock.cache_calls, 1);
    assert_eq!(mock.read_calls, 1);
    assert_eq!(mock.gpu_calls, 12);
    assert_eq!(mock.next_allocation, 3);

    for slot in 0..96_u32 {
        assert!(
            mock.payload
                .write(0x9000, SLOTS + slot * 8 + 3, 1, 0xA0 + slot)
                .unwrap()
        );
    }
    for word in 0..usize::from(FONT_W) * usize::from(FONT_H) {
        let value = (word as u16).wrapping_mul(3).wrapping_add(1);
        assert!(
            mock.payload
                .write(0x9004, TEXTURE + (word * 2) as u32, 2, u32::from(value))
                .unwrap()
        );
    }
    assert!(
        mock.payload
            .write(0x9008, TEXTURE + TEXTURE_USED_BYTES as u32, 1, 0xAA)
            .unwrap()
    );
    assert!(
        mock.payload
            .write(0x900C, TEXTURE + TEXTURE_USED_BYTES as u32 + 1, 1, 0xBB)
            .unwrap()
    );

    let expected_font =
        Font::from_initialized(known_bytes(&mock.payload, Kind::Font), &tables(), vram()).unwrap();
    let expected_texture = mock.payload.bytes(Kind::Texture).unwrap()[..TEXTURE_USED_BYTES]
        .chunks_exact(2)
        .map(|pair| Some(u16::from_le_bytes([pair[0].unwrap(), pair[1].unwrap()])))
        .collect();
    let expected = GlyphCache::from_initialized(
        expected_font,
        mock.payload.bytes(Kind::Slots).unwrap(),
        expected_texture,
        true,
    )
    .unwrap();

    let completed = mock.payload.finish(&tables(), vram(), true).unwrap();
    let actual_bases: AllocationBases = completed.bases();
    assert_eq!(actual_bases.font(), FONT);
    assert_eq!(actual_bases.texture(), TEXTURE);
    assert_eq!(actual_bases.slots(), SLOTS);
    assert_eq!(completed.cache(), &expected);
    assert!(completed.cache().dirty);
    assert_eq!(
        completed.cache().texture.len(),
        usize::from(FONT_W) * usize::from(FONT_H)
    );
    assert!(completed.cache().texture.iter().all(Option::is_some));
    assert_eq!(completed.cache().texture[17], Some(52));
    assert_eq!(completed.texture_tail().len(), 0x6000 - TEXTURE_USED_BYTES);
    assert_eq!(completed.texture_tail()[0], Some(0xAA));
    assert_eq!(completed.texture_tail()[1], Some(0xBB));
    assert!(completed.texture_tail()[2..].iter().all(Option::is_none));

    let (cache, bases, tail) = completed.into_parts();
    let native = NativeText::from_initialized_cache(cache, tables());
    assert!(native.cache().dirty);
    assert_eq!(native.cache().texture[17], Some(52));
    assert_eq!(bases.base(Kind::Font), FONT);
    assert_eq!(tail[1], Some(0xBB));
}

#[test]
fn missing_initializer_stores_fail_without_dropping_the_prefix() {
    let mock = source_mock(true);
    let before = snapshot(&mock.payload);
    let failure = mock.payload.finish(&tables(), vram(), false).unwrap_err();
    assert!(
        failure
            .error()
            .to_string()
            .contains("initialization incomplete")
    );
    assert_eq!(snapshot(failure.payload()), before);
    assert!(
        failure
            .payload()
            .bytes(Kind::Slots)
            .unwrap()
            .iter()
            .all(Option::is_none)
    );
    let (payload, _) = failure.into_parts();
    assert_eq!(payload.base(Kind::Font), Some(FONT));
    assert_eq!(payload.read(0x50, FONT, 1).unwrap(), Some(16));
}

#[test]
fn partial_texture_halfword_fails_and_preserves_both_validity_and_other_writes() {
    let mut mock = source_mock(false);
    assert!(mock.payload.write(0xA000, TEXTURE, 1, 0x5A).unwrap());
    let before = snapshot(&mock.payload);
    let failure = mock.payload.finish(&tables(), vram(), true).unwrap_err();
    assert!(
        failure
            .error()
            .to_string()
            .contains("partially known texture halfword")
    );
    assert_eq!(snapshot(failure.payload()), before);
    assert_eq!(
        failure.payload().bytes(Kind::Texture).unwrap()[0],
        Some(0x5A)
    );
    assert_eq!(failure.payload().bytes(Kind::Texture).unwrap()[1], None);
    assert!(failure.payload().read(0xA004, SLOTS + 3, 1).is_err());
    assert_eq!(failure.payload().bytes(Kind::Slots).unwrap()[3], None);
}

#[test]
fn missing_allocations_are_a_retained_handoff_failure() {
    let payload = Payload::new();
    let failure = payload.finish(&tables(), vram(), false).unwrap_err();
    assert_eq!(failure.payload().base(Kind::Font), None);
    assert!(
        failure
            .error()
            .to_string()
            .contains("missing Font allocation")
    );
}
