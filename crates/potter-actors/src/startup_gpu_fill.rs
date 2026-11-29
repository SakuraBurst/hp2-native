//! Source `5F970..5FB9C`: native GPU rectangle fill and wrappers `5E760`/`5E7F0`.
//! Rectangle clamps, packet stores and nested GPU operations retain their original order and PCs.
use crate::{
    ActorError,
    startup_gpu_upload::{Rectangle, WrapperOwner, validate_rectangle_5e644},
};

const DISPATCH_POINTER: u32 = 0x0007_4A78;
const SCREEN_WIDTH: u32 = 0x0007_4A84;
const SCREEN_HEIGHT: u32 = 0x0007_4A86;
const GP1_POINTER: u32 = 0x0007_4B88;
const GP1_CONTROL: u32 = 0x1F80_1814;
const PACKET: u32 = 0x0008_7CB4;
const SECOND_PACKET: u32 = 0x0008_7CDC;
const FILL_CALLBACK: u32 = 0x0005_F970;
const QUEUE_TARGET: u32 = 0x0006_0154;

/// Required nested operations with their exact source call sites and arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Actual `60100(command)`, including its GP1 store and masked GP0-data return.
    GpuStatus60100 {
        /// Source direct call site.
        pc: u32,
        /// Original `a0`: three, four or five in the unaligned packet path.
        command: u32,
    },
    /// Actual `600B8(87CB4)` submission; the fill callback discards its return value.
    Submit600B8 {
        /// Source direct call site, exactly `5FB7C`.
        pc: u32,
        /// Original packet-list address, exactly `87CB4`.
        ot: u32,
    },
}

impl Call {
    /// Guest PC of the source nested call.
    pub const fn pc(self) -> u32 {
        match self {
            Self::GpuStatus60100 { pc, .. } | Self::Submit600B8 { pc, .. } => pc,
        }
    }
}

/// Actual upload owner plus the fill queue entry and required nested GPU services.
pub trait Owner: WrapperOwner {
    /// Executes one required nested operation and returns its original `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
    /// Actual `60154(5F970, rectangle, 8, color)` queue entry.
    fn queue_fill(&mut self, pc: u32, rectangle: Rectangle, color: u32) -> Result<u32, ActorError>;
}

fn unsupported<T>(what: String) -> Result<T, ActorError> {
    Err(ActorError::Unsupported { what, site: None })
}

fn clamp_dimension(
    owner: &mut impl WrapperOwner,
    signed: i32,
    original: u16,
    limit_address: u32,
    signed_limit_pc: u32,
    unsigned_limit_pc: u32,
) -> Result<u16, ActorError> {
    if signed < 0 {
        return Ok(0);
    }
    let signed_limit = i32::from(owner.read16(signed_limit_pc, limit_address)? as i16);
    let above_limit = signed_limit.wrapping_sub(1) < signed;
    let unsigned_limit = owner.read16(unsigned_limit_pc, limit_address)?;
    if above_limit {
        Ok(unsigned_limit.wrapping_sub(1))
    } else {
        Ok(original)
    }
}

fn gp1_address(owner: &mut impl WrapperOwner, pointer_pc: u32) -> Result<u32, ActorError> {
    let address = owner.read32(pointer_pc, GP1_POINTER)?;
    if address != GP1_CONTROL {
        return unsupported(format!(
            "startup GPU fill pointer {GP1_POINTER:#x} at {pointer_pc:#x}: {address:#x}, expected {GP1_CONTROL:#x}"
        ));
    }
    Ok(address)
}

/// Executes `60100`: the actual GP1 query followed by the low 24 bits of GP0 data.
/// The data pointer is loaded after the GP1 store, retaining that store on a later failure.
pub fn execute_query_60100(owner: &mut impl WrapperOwner, command: u32) -> Result<u32, ActorError> {
    let gp1 = gp1_address(owner, 0x60108)?;
    owner.write(0x60110, gp1, 4, command | 0x1000_0000)?;
    let gp0 = owner.read32(0x60118, 0x74B84)?;
    if gp0 != 0x1F80_1810 {
        return unsupported(format!("startup GPU query data pointer at60118: {gp0:#x}"));
    }
    Ok(owner.read32(0x60120, gp0)? & 0x00FF_FFFF)
}

/// Executes source `5F970` with a guest-addressed rectangle.
pub fn execute_5f970(
    owner: &mut impl Owner,
    rectangle: u32,
    color: u32,
) -> Result<u32, ActorError> {
    execute_rectangle_5f970(owner, &mut Rectangle::Memory(rectangle), color)
}

/// Executes complete `5F970(rectangle, color)` for a typed rectangle owner.
///
/// Width is stored before height clamping; height is stored in the x-alignment branch delay slot.
/// Aligned x and width produce a six-word packet: one tag plus five payload words. Every other
/// case produces nine words (one tag plus eight payload words) and three actual `60100` calls
/// whose masked GP0-data returns feed the following packet words.
pub fn execute_rectangle_5f970(
    owner: &mut impl Owner,
    rectangle: &mut Rectangle,
    color: u32,
) -> Result<u32, ActorError> {
    let width_signed = i32::from(rectangle.read16(owner, 0x0005_F988, 4)? as i16);
    let width_original = rectangle.read16(owner, 0x0005_F98C, 4)?;
    let width = clamp_dimension(
        owner,
        width_signed,
        width_original,
        SCREEN_WIDTH,
        0x0005_F99C,
        0x0005_F9B0,
    )?;
    let height_signed = i32::from(rectangle.read16(owner, 0x0005_F9C8, 6)? as i16);
    let height_original = rectangle.read16(owner, 0x0005_F9CC, 6)?;
    rectangle.write16(owner, 0x0005_F9D4, 4, u32::from(width))?;
    let height = clamp_dimension(
        owner,
        height_signed,
        height_original,
        SCREEN_HEIGHT,
        0x0005_F9DC,
        0x0005_F9F0,
    )?;
    let x = rectangle.read16(owner, 0x0005_FA08, 0)?;
    rectangle.write16(owner, 0x0005_FA18, 6, u32::from(height))?;

    let aligned = if x & 0x3F == 0 {
        rectangle.read16(owner, 0x0005_FA1C, 4)? & 0x3F == 0
    } else {
        false
    };
    let texture = ((color >> 31) << 10) | 0xE100_0000;
    if aligned {
        owner.write(0x0005_FB1C, PACKET, 4, 0x05FF_FFFF)?;
        owner.write(0x0005_FB2C, PACKET.wrapping_add(4), 4, 0xE600_0000)?;
        let gp1 = gp1_address(owner, 0x0005_FB34)?;
        let status = owner.read32(0x0005_FB3C, gp1)?;
        owner.write(
            0x0005_FB48,
            PACKET.wrapping_add(12),
            4,
            (color & 0x00FF_FFFF) | 0x0200_0000,
        )?;
        owner.write(
            0x0005_FB5C,
            PACKET.wrapping_add(8),
            4,
            (status & 0x7FF) | texture,
        )?;
        let position = rectangle.read32(owner, 0x0005_FB60, 0)?;
        owner.write(0x0005_FB68, PACKET.wrapping_add(16), 4, position)?;
        let size = rectangle.read32(owner, 0x0005_FB6C, 4)?;
        owner.write(0x0005_FB74, PACKET.wrapping_add(20), 4, size)?;
    } else {
        owner.write(
            0x0005_FA68,
            PACKET,
            4,
            (SECOND_PACKET & 0x00FF_FFFF) | 0x0800_0000,
        )?;
        owner.write(0x0005_FA7C, PACKET.wrapping_add(16), 4, 0xE600_0000)?;
        let gp1 = gp1_address(owner, 0x0005_FA84)?;
        owner.write(0x0005_FA8C, PACKET.wrapping_add(4), 4, 0xE300_0000)?;
        owner.write(0x0005_FA90, PACKET.wrapping_add(8), 4, 0xE4FF_FFFF)?;
        owner.write(0x0005_FA94, PACKET.wrapping_add(12), 4, 0xE500_0000)?;
        let status = owner.read32(0x0005_FA98, gp1)?;
        owner.write(
            0x0005_FAA8,
            PACKET.wrapping_add(24),
            4,
            (color & 0x00FF_FFFF) | 0x6000_0000,
        )?;
        owner.write(
            0x0005_FAB4,
            PACKET.wrapping_add(20),
            4,
            (status & 0x7FF) | texture,
        )?;
        let position = rectangle.read32(owner, 0x0005_FAB8, 0)?;
        owner.write(0x0005_FAC0, PACKET.wrapping_add(28), 4, position)?;
        let size = rectangle.read32(owner, 0x0005_FAC4, 4)?;
        owner.write(0x0005_FACC, SECOND_PACKET, 4, 0x03FF_FFFF)?;
        owner.write(0x0005_FAD4, PACKET.wrapping_add(32), 4, size)?;
        let status = owner.call(Call::GpuStatus60100 {
            pc: 0x0005_FAD0,
            command: 3,
        })?;
        owner.write(
            0x0005_FAE4,
            SECOND_PACKET.wrapping_add(4),
            4,
            status | 0xE300_0000,
        )?;
        let status = owner.call(Call::GpuStatus60100 {
            pc: 0x0005_FAE0,
            command: 4,
        })?;
        owner.write(
            0x0005_FAF8,
            SECOND_PACKET.wrapping_add(8),
            4,
            status | 0xE400_0000,
        )?;
        let status = owner.call(Call::GpuStatus60100 {
            pc: 0x0005_FAF4,
            command: 5,
        })?;
        owner.write(
            0x0005_FB04,
            SECOND_PACKET.wrapping_add(12),
            4,
            status | 0xE500_0000,
        )?;
    }
    owner.call(Call::Submit600B8 {
        pc: 0x0005_FB7C,
        ot: PACKET,
    })?;
    Ok(0)
}

struct QueueContext {
    red: u32,
    green: u32,
    blue: u32,
    high_bit: bool,
    label: u32,
    table_pc: u32,
    callback_pc: u32,
    queue_pc: u32,
    call_pc: u32,
}

fn queue_wrapper(
    owner: &mut impl Owner,
    rectangle: Rectangle,
    context: QueueContext,
) -> Result<u32, ActorError> {
    validate_rectangle_5e644(owner, context.label, rectangle)?;
    let color = ((context.blue & 0xFF) << 16)
        | ((context.green & 0xFF) << 8)
        | (context.red & 0xFF)
        | if context.high_bit { 0x8000_0000 } else { 0 };
    let table = owner.read32(context.table_pc, DISPATCH_POINTER)?;
    let callback = owner.read32(context.callback_pc, table.wrapping_add(0x0C))?;
    let queue = owner.read32(context.queue_pc, table.wrapping_add(8))?;
    if callback != FILL_CALLBACK {
        return unsupported(format!(
            "startup GPU fill callback {callback:#x} at {:#x}, expected {FILL_CALLBACK:#x}",
            context.callback_pc
        ));
    }
    if queue != QUEUE_TARGET {
        return unsupported(format!(
            "startup GPU fill queue target {queue:#x} at {:#x}, expected {QUEUE_TARGET:#x}",
            context.queue_pc
        ));
    }
    owner.queue_fill(context.call_pc, rectangle, color)
}

/// Executes original `5E760(rectangle, red, green, blue)` and returns actual queue `v0`.
pub fn execute_clear_image_5e760(
    owner: &mut impl Owner,
    rectangle: Rectangle,
    red: u32,
    green: u32,
    blue: u32,
) -> Result<u32, ActorError> {
    queue_wrapper(
        owner,
        rectangle,
        QueueContext {
            red,
            green,
            blue,
            high_bit: false,
            label: 0x0007_BCFC,
            table_pc: 0x0005_E7B8,
            callback_pc: 0x0005_E7C0,
            queue_pc: 0x0005_E7C4,
            call_pc: 0x0005_E7CC,
        },
    )
}

/// Executes original `5E7F0`, which sets bit 31 in the queued fill color.
pub fn execute_clear_image_5e7f0(
    owner: &mut impl Owner,
    rectangle: Rectangle,
    red: u32,
    green: u32,
    blue: u32,
) -> Result<u32, ActorError> {
    queue_wrapper(
        owner,
        rectangle,
        QueueContext {
            red,
            green,
            blue,
            high_bit: true,
            label: 0x0007_BD08,
            table_pc: 0x0005_E850,
            callback_pc: 0x0005_E858,
            queue_pc: 0x0005_E85C,
            call_pc: 0x0005_E864,
        },
    )
}
