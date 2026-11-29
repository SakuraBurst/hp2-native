//! Source-derived SLUS relocation of shared SDK keys; no US.GAM data is read here.
use super::*;
// Instruction correspondences from prep/slus-twins.txt. These are native service keys.
const CODE: &[(u32, u32, u32)] = &[
    (0x10484, 0x100040, 0x10C),
    (0x10768, 0x100484, 0x30),
    (0x107B8, 0x1004D4, 0x8C),
    (0x108C4, 0x100588, 0xA4),
    (0x10968, 0x10062C, 0x54),
    (0x109BC, 0x100680, 0x154),
    (0x10CF4, 0x100984, 0x228),
    (0x11190, 0x101BD4, 0x50),
    (0x111E0, 0x101C24, 0x40),
    (0x11474, 0x101EBC, 0x124),
    (0x5DD2C, 0x102464, 0x30),
    (0x5DD5C, 0x102494, 0x30),
    (0x5DD8C, 0x1024C4, 0x30),
    (0x5DDBC, 0x1024F4, 0x34),
    //102528 dispatches offset10 (StopCallback), unlike the masked twin5DD2C.
    (0x5DE30, 0x102568, 0xAB8),
    (0x5EA00, 0x103020, 0x730),
    (0x5F164, 0x103750, 0x5E0),
    (0x5F6AC, 0x103D30, 0x98),
    (0x5F7DC, 0x103DC8, 0x1340),
    (0x60C0C, 0x1051D8, 0x70),
    (0x60D9C, 0x105268, 0x38),
    (0x62A7C, 0x1052D8, 0x20),
    (0x62E8C, 0x1052F8, 0xCC),
    (0x668EC, 0x105408, 0x70),
    (0x60DFC, 0x105498, 0xB4),
    (0x60EBC, 0x105558, 0x210),
    (0x610CC, 0x105778, 0x948),
    (0x61A1C, 0x1060C8, 0x20),
    (0x61A4C, 0x1060F8, 0x160),
    (0x61BBC, 0x106268, 0x964),
    (0x6252C, 0x106BF8, 0x184),
    (0x626BC, 0x106D88, 0x3C0),
    (0x65F7C, 0x107D78, 0x20),
    (0x62BCC, 0x1084EC, 0xF0),
    (0x6756C, 0x1085DC, 0x3C),
    (0x675B8, 0x108628, 0xF0),
    (0x5E350, 0x108718, 0x20),
    (0x676D8, 0x108748, 0x278),
    (0x5E350, 0x1089C0, 0x20),
    (0x6595C, 0x108A38, 0x30),
    (0x6AD50, 0x108AA4, 0x694),
    (0x6BE90, 0x109144, 0xE8),
    (0x690D8, 0x10949C, 0x97C),
    (0x69A64, 0x109E18, 0x8C0),
    (0x6A304, 0x10A6EC, 0x20),
    (0x6A304, 0x10A70C, 0x20),
    (0x6A304, 0x10A72C, 0x20),
    (0x6A3AC, 0x10A760, 0x99C),
    (0x6E134, 0x10B124, 0x4FC),
    (0x6E934, 0x10B620, 0x44),
    (0x6EAC4, 0x10B664, 0x5C),
    (0x61A1C, 0x10B6CC, 0x20),
    (0x6B3F0, 0x10B71C, 0x54),
    (0x6577C, 0x10B77C, 0x30),
    (0x6B450, 0x10B7BC, 0xB8),
    (0x6B510, 0x10B87C, 0x100),
    (0x67A24, 0x10B97C, 0x14AC),
    (0x6B620, 0x10CE38, 0x60),
    (0x6B690, 0x10CEA8, 0x800),
    (0x6CA50, 0x10D6A8, 0xE0),
    (0x65F7C, 0x10D788, 0x20),
    (0x6BFF0, 0x10D8F4, 0xA38),
    (0x6F76C, 0x10E334, 0x138),
    (0x61A4C, 0x10E4AC, 0x20),
    (0x65F7C, 0x10E4CC, 0x20),
    (0x65F7C, 0x10E50C, 0x20),
    (0x6F934, 0x10E54C, 0x30),
];
pub(super) fn source_pc(key: u32) -> u32 {
    CODE.iter()
        .find_map(|&(u, s, n)| (key >= u && key < u + n).then(|| s + key - u))
        .unwrap_or(key)
}
fn source_address(a: u32) -> u32 {
    match a {
        0x7DDB0..=0x7DE67 => a + 0x93430,
        0x73988..=0x74BC3 => a + 0x9AE5C,
        0x74BFC..=0x74C3B => a + 0x9AE6C,
        0x755B4..=0x7560B => a + 0x9A76C,
        0x75614..=0x75617 => a + 0x9A76C,
        0x87CB4..=0x8952B => a + 0x8B6BC,
        _ => a,
    }
}
fn pointer_key(value: u32) -> u32 {
    if let Some(key) = CODE
        .iter()
        .find_map(|&(u, s, n)| (value >= s && value < s + n).then(|| u + value - s))
    {
        return key;
    }
    match value {
        0x10E7E4..=0x10FA1F => value - 0x9AE5C,
        0x10FD20..=0x10FD77 => value - 0x9A76C,
        _ => value,
    }
}
fn pointer_slot(a: u32) -> bool {
    (0x749F0..0x74A80).contains(&a)
        || (0x74B84..0x74BA8).contains(&a)
        || ((0x87D04..0x89504).contains(&a) && (a - 0x87D04).is_multiple_of(96))
}
/// Relocated scalar view borrowed from the loader's sole SLUS memory owner.
pub(super) struct View<'a>(pub &'a mut Memory);
impl View<'_> {
    pub(super) fn image_byte(memory: &Memory, a: u32) -> Option<u8> {
        let word = a & !3;
        if pointer_slot(word) {
            let value = pointer_key(memory.read(0, source_address(word), 4).ok()?);
            Some((value >> ((a & 3) * 8)) as u8)
        } else {
            memory.read(0, source_address(a), 1).ok().map(|b| b as u8)
        }
    }
}
impl hp2_potter_actors::startup_graphics_device::Memory for View<'_> {
    fn read(&self, pc: u32, a: u32, width: u8) -> Result<u32, ActorError> {
        let actual = source_address(a);
        let value = self.0.read(source_pc(pc), actual, width).map_err(error)?;
        Ok(if width == 4 && pointer_slot(a) {
            pointer_key(value)
        } else {
            value
        })
    }
    fn write(&mut self, pc: u32, a: u32, width: u8, value: u32) -> Result<(), ActorError> {
        let value = if width == 4 && pointer_slot(a) {
            let pc = source_pc(value);
            if pc == value {
                source_address(value)
            } else {
                pc
            }
        } else {
            value
        };
        self.0
            .write(source_pc(pc), source_address(a), width, value)
            .map_err(error)
    }
    fn bytes(&self, a: u32) -> [Option<u8>; 4] {
        std::array::from_fn(|i| Self::image_byte(self.0, a.wrapping_add(i as u32)))
    }
    fn retire(&mut self, a: u32, width: u8) {
        self.0.retire(source_address(a), width);
    }
}
