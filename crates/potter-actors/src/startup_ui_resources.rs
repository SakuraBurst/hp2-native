//! Borrowed resource reads delegated by the native startup UI owner.
//!
//! The caller supplies the texture-table address loaded from the actual `0x00080358` cell.
//! This view neither reads an `Engine.words` mirror nor owns or clones any resource owner.
use crate::{ActorError, material::Materials, startup_language_text::LanguageText};
use hp2_potter_static_world::{Executable, tpsx::TextureRecord};

const PROGRESS_TABLE: std::ops::Range<u32> = 0x0007_D0B0..0x0007_D146;
const DIGIT_TARGETS: std::ops::Range<u32> = 0x0007_AE1C..0x0007_AE3C;
const SINE_TABLE: std::ops::Range<u32> = 0x0007_18F8..0x0007_38F8;
const LANGUAGE_TABLE_POINTER: u32 = 0x0008_034C;
const TEXTURE_RECORD_BYTES: u32 = 12;

fn read_error(pc: u32, address: u32, width: u8, detail: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!(
        "startup UI resource read {pc:#x}: {width} bytes at {address:#x}: {detail}"
    ))
}

fn invalid(pc: u32, address: u32, width: u8) -> ActorError {
    read_error(
        pc,
        address,
        width,
        "unsupported source PC, width or resource span",
    )
}

/// Borrows the actual immutable/mutable resource owners behind startup UI reads.
pub struct UiResourceView<'a> {
    executable: &'a Executable,
    materials: &'a Materials,
    language: Option<&'a LanguageText>,
    texture_table_base: Result<u32, ActorError>,
}

impl<'a> UiResourceView<'a> {
    /// Creates a view over actual owners and a checked texture-table allocation address.
    ///
    /// `texture_table_base` is the value already loaded from actual guest cell `0x00080358`;
    /// this constructor does not obtain it from scalar memory. Missing language text is accepted
    /// here and reported only if one of the established language reads is executed.
    pub fn new(
        executable: &'a Executable,
        materials: &'a Materials,
        language: Option<&'a LanguageText>,
        texture_table_base: u32,
    ) -> Result<Self, ActorError> {
        let view =
            Self::with_deferred_table(executable, materials, language, Ok(texture_table_base));
        view.checked_texture_base(0, texture_table_base, 4)?;
        Ok(view)
    }

    pub(crate) fn with_deferred_table(
        executable: &'a Executable,
        materials: &'a Materials,
        language: Option<&'a LanguageText>,
        texture_table_base: Result<u32, ActorError>,
    ) -> Self {
        Self {
            executable,
            materials,
            language,
            texture_table_base,
        }
    }

    fn checked_texture_base(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        let texture_table_base = self
            .texture_table_base
            .clone()
            .map_err(|e| read_error(pc, address, width, e))?;
        let construction_error = |detail: &str| {
            ActorError::Range(format!(
                "startup UI resources: invalid texture table base {texture_table_base:#x}: {detail}"
            ))
        };
        if !texture_table_base.is_multiple_of(4) {
            return Err(construction_error("unaligned base"));
        }
        let count = u32::try_from(self.materials.len())
            .map_err(|_| construction_error("record count does not fit guest addressing"))?;
        let bytes = count
            .checked_mul(TEXTURE_RECORD_BYTES)
            .ok_or_else(|| construction_error("record byte count overflows"))?;
        texture_table_base
            .checked_add(bytes)
            .ok_or_else(|| construction_error("table end overflows guest addressing"))?;
        Ok(texture_table_base)
    }

    fn executable(
        &self,
        pc: u32,
        address: u32,
        width: u8,
        range: std::ops::Range<u32>,
    ) -> Result<u32, ActorError> {
        if !address.is_multiple_of(u32::from(width)) {
            return Err(invalid(pc, address, width));
        }
        let offset = address
            .checked_sub(range.start)
            .ok_or_else(|| invalid(pc, address, width))?;
        let end = offset
            .checked_add(u32::from(width))
            .ok_or_else(|| invalid(pc, address, width))?;
        if end > range.end - range.start {
            return Err(invalid(pc, address, width));
        }
        let bytes = self
            .executable
            .bytes_at(address, usize::from(width))
            .map_err(|e| read_error(pc, address, width, e))?;
        match width {
            1 => bytes
                .first()
                .copied()
                .map(u32::from)
                .ok_or_else(|| invalid(pc, address, width)),
            2 => Ok(u32::from(u16::from_le_bytes(
                bytes.try_into().map_err(|_| invalid(pc, address, width))?,
            ))),
            4 => Ok(u32::from_le_bytes(
                bytes.try_into().map_err(|_| invalid(pc, address, width))?,
            )),
            _ => Err(invalid(pc, address, width)),
        }
    }

    fn texture(
        &self,
        pc: u32,
        address: u32,
        width: u8,
        record_offset: u32,
    ) -> Result<u32, ActorError> {
        if !address.is_multiple_of(u32::from(width)) {
            return Err(invalid(pc, address, width));
        }
        let relative = address
            .checked_sub(self.checked_texture_base(pc, address, width)?)
            .ok_or_else(|| invalid(pc, address, width))?;
        if relative % TEXTURE_RECORD_BYTES != record_offset {
            return Err(invalid(pc, address, width));
        }
        let record = self
            .materials
            .record(relative / TEXTURE_RECORD_BYTES)
            .map_err(|e| read_error(pc, address, width, e))?;
        self.texture_record(pc, address, width, &record, record_offset)
    }

    fn texture_record(
        &self,
        pc: u32,
        address: u32,
        width: u8,
        record: &TextureRecord,
        record_offset: u32,
    ) -> Result<u32, ActorError> {
        let word_offset = record_offset / 4;
        let word_index = usize::try_from(word_offset).map_err(|_| invalid(pc, address, width))?;
        let word = record
            .words
            .get(word_index)
            .copied()
            .ok_or_else(|| invalid(pc, address, width))?;
        let shift = (record_offset % 4) * 8;
        match width {
            1 => Ok((word >> shift) & 0xFF),
            2 if record_offset % 4 == 2 => Ok((word >> shift) & 0xFFFF),
            _ => Err(invalid(pc, address, width)),
        }
    }

    fn language(
        &self,
        pc: u32,
        address: u32,
        width: u8,
        table_pointer: bool,
    ) -> Result<u32, ActorError> {
        if !address.is_multiple_of(4) || table_pointer && address != LANGUAGE_TABLE_POINTER {
            return Err(invalid(pc, address, width));
        }
        let language = self
            .language
            .ok_or_else(|| read_error(pc, address, width, "loaded language text is absent"))?;
        if !table_pointer {
            let table = language.read_word(LANGUAGE_TABLE_POINTER)?;
            let offset = address
                .checked_sub(table)
                .ok_or_else(|| invalid(pc, address, width))?;
            if offset >= 0x53C {
                return Err(invalid(pc, address, width));
            }
        }
        language
            .read_word(address)
            .map_err(|e| read_error(pc, address, width, e))
    }

    /// Reads only an established resource instruction PC, source width and checked span.
    ///
    /// There is deliberately no address-only fallback: the same address at another PC or with
    /// another width is rejected. Texture reads resolve through [`Materials::record`] each time,
    /// so an unwritten swap-pool record remains unknown and a later real swap remains visible.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        match (pc, width) {
            (0x29460, 4) => return self.language(pc, address, width, true),
            (0x29468, 4) => return self.language(pc, address, width, false),
            (0x34674 | 0x34734, 4) => return self.executable(pc, address, width, 0x6FFC0..0x6FFDC),
            (0x346BC, 4) => return self.executable(pc, address, width, 0x7D648..0x7D658),
            _ => {}
        }
        if width == 4 && (0x34464..0x34930).contains(&pc) {
            return self.language(pc, address, width, address == LANGUAGE_TABLE_POINTER);
        }
        if width == 4 && ((0x30E04..0x32CE8).contains(&pc) || (0x3371C..0x3397C).contains(&pc)) {
            return self.language(pc, address, width, address == LANGUAGE_TABLE_POINTER);
        }
        if width == 4
            && ((0x35F88..0x37FB0).contains(&pc)
                || (0x16F80..0x17068).contains(&pc)
                || (0x170D4..0x17184).contains(&pc)
                || matches!(pc, 0x39108 | 0x39120))
        {
            return self.language(pc, address, width, address == LANGUAGE_TABLE_POINTER);
        }
        match (pc, width) {
            (0x10220 | 0x10240 | 0x102D4, 4) => {
                self.executable(pc, address, width, 0x7C918..0x7CA38)
            }
            (0x26290 | 0x2629C | 0x262B4, 1) | (0x262A8, 2) => {
                self.executable(pc, address, width, 0x7CE7C..0x7CECC)
            }
            (
                0x38DD0 | 0x38E00 | 0x38E18 | 0x38E30 | 0x38E48 | 0x38E94 | 0x38EAC | 0x38EC4
                | 0x38EDC | 0x38EFC,
                4,
            ) => self.language(pc, address, width, true),
            (
                0x38DD8 | 0x38E08 | 0x38E20 | 0x38E38 | 0x38E50 | 0x38E9C | 0x38EB4 | 0x38ECC
                | 0x38EE4 | 0x38F08,
                4,
            ) => self.language(pc, address, width, false),
            (0x16088 | 0x160D8 | 0x164D8 | 0x16530, 2) => {
                self.executable(pc, address, width, SINE_TABLE)
            }
            (0x16158, 2 | 4) => self.executable(pc, address, width, 0x7CC94..0x7CCB4),
            (0x28F24 | 0x28F3C | 0x28F54, 4) => self.language(pc, address, width, true),
            (0x28F2C | 0x28F44 | 0x28F5C, 4) => self.language(pc, address, width, false),
            (0x3307C | 0x33464 | 0x334C4 | 0x33500 | 0x33590 | 0x33690 | 0x336F0 | 0x33864, 1) => {
                self.executable(pc, address, width, 0x7D5EC..0x7D61C)
            }
            (0x33AAC | 0x33ACC | 0x33AF8, 1) => {
                self.executable(pc, address, width, 0x7D62F..0x7D647)
            }
            (0x33A24, 4) => self.language(pc, address, width, true),
            (0x33A30, 4) => self.language(pc, address, width, false),
            (0x2FD48, 4) => self.executable(pc, address, width, 0x7DB34..0x7DB38),
            (0x339C8, 2) => self.executable(pc, address, width, 0x7D486..0x7D488),
            (0x12C8C, 4) => self.executable(pc, address, width, 0x7CB94..0x7CB98),
            (0x12E24, 4) => self.executable(
                pc,
                address,
                width,
                crate::input::CALIBRATION..crate::input::CALIBRATION + 24,
            ),
            (0x24DBC, 1) => self.executable(pc, address, width, 0x7CE4C..0x7CE52),
            (0x350F4, 1) => self.executable(pc, address, width, 0x7D6B0..0x7D6C4),
            (0x65400, 1) => self.executable(
                pc,
                address,
                width,
                if (0x7CCC8..0x7CCDC).contains(&address) {
                    0x7CCC8..0x7CCDC
                } else {
                    0x7D6B0..0x7D6C4
                },
            ),
            (0x16B58, 2) => self.executable(pc, address, width, 0x6FDC4..0x6FFDC),
            (0x16B78 | 0x16B7C, 2) => self.executable(pc, address, width, 0x7CCBC..0x7CCC8),
            (0x3883C, 2) => self.executable(pc, address, width, 0x6FFDC..0x6FFFC),
            (0x38874, 1) => self.executable(pc, address, width, 0x6FFFC..0x7017C),
            (0x39048 | 0x391CC, 2) => self.executable(pc, address, width, SINE_TABLE),
            (0x11224 | 0x11234, 2) => self.executable(pc, address, width, 0x7CB8C..0x7CB94),
            (0x1297C | 0x12A04, 2) => self.executable(pc, address, width, 0x738F8..0x73AF8),
            (0x584A4, 1) => self.executable(pc, address, width, 0x75525..0x75625),
            (0x393C8 | 0x393D8 | 0x393E8, 1) => {
                if (0x7D51C..0x7D51E).contains(&address) {
                    self.executable(pc, address, width, 0x7D51C..0x7D51E)
                } else {
                    self.executable(pc, address, width, 0x7DB04..0x7DB0C)
                }
            }
            (0x29388 | 0x29398 | 0x293B8, 1) => self.executable(pc, address, width, PROGRESS_TABLE),
            (0x2CD60 | 0x2CDD8, 1) => self.executable(pc, address, width, 0x7CE54..0x7CE58),
            (0x2CF30, 1) => self.executable(pc, address, width, 0x7D4E8..0x7D4F8),
            (0x2E7AC, 4) => self.executable(pc, address, width, DIGIT_TARGETS),
            (
                0x2BE14 | 0x2BE18 | 0x2BE44 | 0x2BE48 | 0x2BE74 | 0x2BE78 | 0x2BEA4 | 0x2BEA8
                | 0x2BED4 | 0x2BED8 | 0x2BF04 | 0x2BF08 | 0x2BF34 | 0x2BF38 | 0x2BF64 | 0x2BF68,
                2,
            ) => self.executable(pc, address, width, SINE_TABLE),
            (0x2BCF8, 1) => self.texture(pc, address, width, 0x0A),
            (0x2BCFC, 1) => self.texture(pc, address, width, 0x0B),
            (0x2BD10, 1) => self.texture(pc, address, width, 0),
            (0x2BD14, 1) => self.texture(pc, address, width, 1),
            // 2C520/2C574 texture extents (task 038 attic HUD).
            (0x2C554, 1) => self.texture(pc, address, width, 5),
            (0x2C558, 1) => self.texture(pc, address, width, 0x0B),
            (0x2C5A8, 1) => self.texture(pc, address, width, 8),
            (0x2C5AC, 1) => self.texture(pc, address, width, 0x0A),
            (0x2C268 | 0x2C290, 2) => self.texture(pc, address, width, 6),
            (0x2C280, 2) => self.texture(pc, address, width, 2),
            (
                0x36140 | 0x36160 | 0x36180 | 0x361A8 | 0x366E0 | 0x36294 | 0x362B4 | 0x362DC
                | 0x3630C | 0x36334 | 0x290F8 | 0x29198 | 0x291B8 | 0x29204 | 0x29244 | 0x29284
                | 0x283F4 | 0x28414 | 0x2842C | 0x28528 | 0x285DC | 0x2860C | 0x2CCDC | 0x2CD1C
                | 0x2CD94 | 0x2D6E0 | 0x2D710 | 0x2D748 | 0x2D780 | 0x2F634 | 0x2F664 | 0x594D0
                | 0x594FC,
                4,
            ) => self.language(pc, address, width, true),
            (
                0x3614C | 0x3616C | 0x3618C | 0x361BC | 0x366F4 | 0x362A0 | 0x362C0 | 0x362F0
                | 0x36320 | 0x36340 | 0x29104 | 0x291A0 | 0x291C0 | 0x29210 | 0x29250 | 0x2928C
                | 0x283FC | 0x2841C | 0x28434 | 0x28530 | 0x285E4 | 0x28614 | 0x2CCE4 | 0x2CD24
                | 0x2CD9C | 0x2D6E8 | 0x2D718 | 0x2D750 | 0x2D788 | 0x2F63C | 0x2F66C | 0x594E4
                | 0x59510,
                4,
            ) => self.language(pc, address, width, false),
            _ => Err(invalid(pc, address, width)),
        }
    }
}
