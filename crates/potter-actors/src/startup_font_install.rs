//! Source-ordered UNIF installation at `17AB4..17D64`.
//!
//! Allocation, resource loading, cache/palette initialization and GPU operations remain typed
//! operations on the caller's actual owner. This component neither emulates those callees nor
//! invents a guest address for either caller-local rectangle. The loading-bar branch at `17D64`
//! is the successful continuation of [`execute`]; [`finish_loading_tail`] executes that suffix.

use crate::ActorError;

const LOADING_STATE: u32 = 0x0007_DBB8;
const IMAGE_X: u32 = 0x0007_DCD8;
const FONT_Y: u32 = 0x0007_DCDC;
const IMAGE_RECORDS: u32 = 0x0007_DB64;
const ICON_COUNT_POINTER: u32 = 0x0007_DB68;
const FONT_BASE: u32 = 0x0007_DB6C;
const GLYPH_RECORDS: u32 = 0x0007_DB70;
const BITMAPS: u32 = 0x0007_DB74;
const TEXTURE_BASE: u32 = 0x0007_DB78;
const SLOTS_BASE: u32 = 0x0007_DB7C;
const EXTRA: u32 = 0x0007_DB60;
const ICON_PALETTE_BYTES: u32 = 0x0006_FF28;

/// Nested operations required by the original branch, with their exact call sites and arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Actual aligned allocator `107EC(byte_count)`.
    Allocate107ec {
        /// Source `jal` PC.
        pc: u32,
        /// Unmodified allocation argument.
        bytes: u32,
    },
    /// Actual resource read `10CF4(destination, byte_count)`.
    Read10cf4 {
        /// Source `jal` PC.
        pc: u32,
        /// Allocation returned by the preceding allocator call.
        destination: u32,
        /// UNIF chunk byte length from the caller.
        bytes: u32,
    },
    /// Actual cache/palette initialization `5B054()` at `17B18`.
    Cache5b054,
    /// Actual GPU synchronization `5E5DC(mode)`.
    DrawSync5e5dc {
        /// Source `jal` PC.
        pc: u32,
        /// Unmodified mode argument.
        mode: u32,
    },
    /// Actual image upload `5E888(rectangle, source)`.
    LoadImage5e888 {
        /// Source `jal` PC.
        pc: u32,
        /// Caller-local `x,y,width,height`; no fabricated guest stack pointer.
        rectangle: [u16; 4],
        /// Source pointer in the loaded UNIF allocation or retained loading-bar resource.
        source: u32,
    },
}

impl Call {
    /// Guest PC of the source call.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Allocate107ec { pc, .. }
            | Self::Read10cf4 { pc, .. }
            | Self::DrawSync5e5dc { pc, .. }
            | Self::LoadImage5e888 { pc, .. } => pc,
            Self::Cache5b054 => 0x0001_7B18,
        }
    }
}

/// Actual scalar owner and implementations of the nested original calls.
pub trait Owner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes one required nested operation and returns its actual source `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

/// Allocation results whose stores were completed by a successful installation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Value stored at `7DB6C` by `17ADC`.
    pub font_base: u32,
    /// Value stored at `7DB78` by `17B04`.
    pub texture_base: u32,
    /// Value stored at `7DB7C` by `17B14`.
    pub slots_base: u32,
    /// Exact instruction at which this bounded component stops.
    pub next_pc: u32,
    /// Actual `LW 17D54` value retained for the following branch (not reread by the tail).
    pub loading_state: u32,
}

/// Completed UNIF loading-bar suffix, returning to the original chunk loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TailReport {
    /// Whether the source state/auxiliary gate selected the upload and progress writes.
    pub uploaded: bool,
    /// Original loop continuation, including paths that skip the upload.
    pub next_pc: u32,
}

/// Continues `17D64..17DF4` from the state word already read by [`execute`].
/// Local rectangle stores are represented by the exact upload arguments, without fabricated
/// guest stack storage. The final watchdog store belongs to the caller's actual clock owner.
pub fn finish_loading_tail(
    owner: &mut impl Owner,
    report: Report,
) -> Result<TailReport, ActorError> {
    if report.next_pc != 0x17D64 {
        return Err(ActorError::Range(
            "font loading tail has a foreign continuation".into(),
        ));
    }
    let uploaded = if report.loading_state.wrapping_sub(2) < 2 {
        true
    } else {
        // 17D70 is still read for states other than1, before the comparison at17D80.
        let auxiliary = owner.read32(0x17D70, 0x7E030)?;
        auxiliary != 0 && report.loading_state == 1
    };
    if uploaded {
        owner.call(Call::DrawSync5e5dc {
            pc: 0x17DA8,
            mode: 0,
        })?;
        owner.call(Call::LoadImage5e888 {
            pc: 0x17DB8,
            rectangle: [960, 460, 12, 14],
            source: 0x7E164,
        })?;
        owner.call(Call::DrawSync5e5dc {
            pc: 0x17DC0,
            mode: 0,
        })?;
        owner.write(0x17DDC, 0x80334, 4, 0x1EB000)?;
        owner.write(0x17DE8, 0x80330, 4, 0x1ED800)?;
        owner.write(0x17DEC, 0x7DFF8, 4, 1)?;
    }
    Ok(TailReport {
        uploaded,
        next_pc: 0x179B4,
    })
}

const fn half(value: u32) -> u32 {
    value & 0xFFFF
}

const fn signed_half(value: u32) -> u32 {
    ((value << 16) as i32 >> 16) as u32
}

/// Executes the UNIF branch from `17AB4` through the condition computation at `17D60`.
///
/// Counts and record dimensions are read from the loaded resource through `owner`; the icon loop
/// is not limited to the reaching count. Guest additions, shifts and signed products wrap as in
/// the original instructions. Errors return immediately and retain only the prefix completed by
/// `owner`. On success, `17D64` is reported without executing that branch or the loading-bar tail.
pub fn execute(owner: &mut impl Owner, chunk_len: u32) -> Result<Report, ActorError> {
    let font_base = owner.call(Call::Allocate107ec {
        pc: 0x0001_7AB8,
        bytes: chunk_len,
    })?;
    owner.call(Call::Read10cf4 {
        pc: 0x0001_7AC8,
        destination: font_base,
        bytes: chunk_len,
    })?;

    let mut glyph_count = owner.read16(0x0001_7AD0, font_base.wrapping_add(4))?;
    let glyph_records = font_base.wrapping_add(0x10);
    owner.write(0x0001_7ADC, FONT_BASE, 4, font_base)?;
    owner.write(0x0001_7AE4, GLYPH_RECORDS, 4, glyph_records)?;
    let bitmaps = glyph_records.wrapping_add(u32::from(glyph_count).wrapping_shl(3));
    owner.write(0x0001_7AF4, BITMAPS, 4, bitmaps)?;

    let texture_base = owner.call(Call::Allocate107ec {
        pc: 0x0001_7AF8,
        bytes: 0x6000,
    })?;
    owner.write(0x0001_7B04, TEXTURE_BASE, 4, texture_base)?;
    let slots_base = owner.call(Call::Allocate107ec {
        pc: 0x0001_7B08,
        bytes: 0x300,
    })?;
    owner.write(0x0001_7B14, SLOTS_BASE, 4, slots_base)?;
    owner.call(Call::Cache5b054)?;

    let loaded_font = owner.read32(0x0001_7B24, FONT_BASE)?;
    let loaded_bitmaps = owner.read32(0x0001_7B2C, BITMAPS)?;
    let extra_offset = owner.read32(0x0001_7B30, loaded_font.wrapping_add(0xC))?;
    glyph_count = owner.read16(0x0001_7B34, loaded_font.wrapping_add(4))?;
    let extra = loaded_bitmaps.wrapping_add(extra_offset);
    let icon_count_pointer = extra.wrapping_add(0x100);
    owner.write(0x0001_7B44, ICON_COUNT_POINTER, 4, icon_count_pointer)?;
    let mut icon_count = owner.read32(0x0001_7B48, icon_count_pointer)?;
    owner.write(0x0001_7B50, EXTRA, 4, extra)?;
    let icon_records = extra.wrapping_add(0x108);
    owner.write(0x0001_7B5C, IMAGE_RECORDS, 4, icon_records)?;
    let mut source = icon_records.wrapping_add(icon_count.wrapping_shl(4));

    let mut glyph_index = 0u32;
    while glyph_index < u32::from(glyph_count) {
        let records = owner.read32(0x0001_7B74, GLYPH_RECORDS)?;
        let record_offset = glyph_index.wrapping_shl(3);
        owner.write(
            0x0001_7B80,
            records.wrapping_add(record_offset).wrapping_add(7),
            1,
            0x41,
        )?;
        let font = owner.read32(0x0001_7B88, FONT_BASE)?;
        let records = owner.read32(0x0001_7B90, GLYPH_RECORDS)?;
        let height = owner.read8(0x0001_7B94, font)?;
        owner.write(
            0x0001_7B9C,
            records.wrapping_add(record_offset).wrapping_add(6),
            1,
            u32::from(height),
        )?;
        let font = owner.read32(0x0001_7BA4, FONT_BASE)?;
        glyph_count = owner.read16(0x0001_7BAC, font.wrapping_add(4))?;
        glyph_index = glyph_index.wrapping_add(1);
    }

    let y_origin = owner.read32(0x0001_7BC4, FONT_Y)?;
    let loaded_icon_count_pointer = owner.read32(0x0001_7BD8, ICON_COUNT_POINTER)?;
    let image_origin = owner.read32(0x0001_7BE0, IMAGE_X)?;
    icon_count = owner.read32(0x0001_7BE4, loaded_icon_count_pointer)?;
    let clut_x = image_origin.wrapping_sub(0x10);
    let mut clut_y = y_origin.wrapping_add(0xF8);
    let image_y_base = y_origin.wrapping_add(0x42);
    let odd_image_x = signed_half(image_origin.wrapping_sub(8));
    let mut icon_index = 0u32;
    let mut record_offset = 0u32;

    while icon_index < icon_count {
        let records = owner.read32(0x0001_7C0C, IMAGE_RECORDS)?;
        let record = records.wrapping_add(record_offset);
        owner.write(0x0001_7C18, record.wrapping_add(4), 2, half(clut_x))?;
        owner.write(0x0001_7C20, record.wrapping_add(6), 2, half(clut_y))?;
        owner.call(Call::DrawSync5e5dc {
            pc: 0x0001_7C38,
            mode: 0,
        })?;
        owner.call(Call::LoadImage5e888 {
            pc: 0x0001_7C44,
            rectangle: [clut_x as u16, clut_y as u16, 0x10, 1],
            source,
        })?;
        owner.call(Call::DrawSync5e5dc {
            pc: 0x0001_7C4C,
            mode: 0,
        })?;
        source = source.wrapping_add(0x20);
        clut_y = clut_y.wrapping_sub(1);

        let image_x = if icon_index & 1 != 0 {
            let records = owner.read32(0x0001_7C68, IMAGE_RECORDS)?;
            let record = records.wrapping_add(record_offset);
            owner.write(0x0001_7C78, record, 2, half(clut_x.wrapping_add(0x20)))?;
            odd_image_x
        } else {
            let records = owner.read32(0x0001_7C84, IMAGE_RECORDS)?;
            let record = records.wrapping_add(record_offset);
            owner.write(0x0001_7C90, record, 2, half(clut_x))?;
            signed_half(clut_x)
        };

        let palette = owner.read8(
            0x0001_7C9C,
            ICON_PALETTE_BYTES.wrapping_add(icon_index >> 1),
        )?;
        let records = owner.read32(0x0001_7CA4, IMAGE_RECORDS)?;
        let record = records.wrapping_add(record_offset);
        let image_y = image_y_base.wrapping_add(u32::from(palette));
        owner.write(0x0001_7CB4, record.wrapping_add(2), 2, half(image_y))?;
        let signed_width = i32::from(owner.read16(0x0001_7CBC, record.wrapping_add(8))? as i16);
        let adjusted_width = if signed_width < 0 {
            signed_width.wrapping_add(3)
        } else {
            signed_width
        };
        let transfer_width = (adjusted_width >> 2) as u16;
        let transfer_height = owner.read16(0x0001_7CD8, record.wrapping_add(0xA))?;
        owner.call(Call::DrawSync5e5dc {
            pc: 0x0001_7CE0,
            mode: 0,
        })?;
        owner.call(Call::LoadImage5e888 {
            pc: 0x0001_7CEC,
            rectangle: [
                image_x as u16,
                image_y as u16,
                transfer_width,
                transfer_height,
            ],
            source,
        })?;
        owner.call(Call::DrawSync5e5dc {
            pc: 0x0001_7CF4,
            mode: 0,
        })?;

        let records = owner.read32(0x0001_7D00, IMAGE_RECORDS)?;
        let record = records.wrapping_add(record_offset);
        let width = i32::from(owner.read16(0x0001_7D0C, record.wrapping_add(8))? as i16);
        let height = i32::from(owner.read16(0x0001_7D10, record.wrapping_add(0xA))? as i16);
        let product = width.wrapping_mul(height);
        let advance = product.wrapping_add((product < 0) as i32) >> 1;
        icon_index = icon_index.wrapping_add(1);
        record_offset = record_offset.wrapping_add(0x10);
        let count_pointer = owner.read32(0x0001_7D34, ICON_COUNT_POINTER)?;
        icon_count = owner.read32(0x0001_7D3C, count_pointer)?;
        source = source.wrapping_add(advance as u32);
    }

    let loading_state = owner.read32(0x0001_7D54, LOADING_STATE)?;
    Ok(Report {
        font_base,
        texture_base,
        slots_base,
        next_pc: 0x0001_7D64,
        loading_state,
    })
}
