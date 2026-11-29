//! Physical source kernel `17454..17558`, including its original allocation size and stores.
//!
//! The allocation requests `pages << 16` bytes, while the loop counts halfwords. Consequently the
//! actual writes may exceed that nominal allocation size. The physical owner must model their real
//! destinations or reject them; this kernel neither clips the writes nor silently enlarges 107EC.
use crate::ActorError;

/// Actual allocator and physical halfword owner used by the original decoder.
pub trait Owner {
    /// Executes 1747C -> 107EC with the original wrapping byte count and returns actual v0.
    fn allocate(&mut self, pc: u32, bytes: u32) -> Result<u32, ActorError>;
    /// Executes LH/LHU as raw bits; the kernel applies the signed token interpretation.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Completes the actual SH, including a destination past the nominal allocation if present.
    fn write16(&mut self, pc: u32, address: u32, value: u16) -> Result<(), ActorError>;
}

/// Actual callee return and final native counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Allocation result returned to the caller by 17550.
    pub output: u32,
    /// Final s0, the wrapping number of written halfwords.
    pub written_halfwords: u32,
    /// Final s1 after the 17538 branch delay slot.
    pub consumed_halfwords: u32,
}

struct Budget(usize);
impl Budget {
    fn step(&mut self, pc: u32) -> Result<(), ActorError> {
        if self.0 == 0 {
            return Err(ActorError::Range(format!(
                "TPSX RLE budget exhausted at {pc:#X}"
            )));
        }
        self.0 -= 1;
        Ok(())
    }
}

/// Decodes on the same physical owner without using a precomputed parser output.
/// `memory_budget` bounds source halfword accesses after the actual allocation has completed.
/// Errors preserve that allocation and every completed SH; they never return a successful pointer.
pub fn execute(
    owner: &mut impl Owner,
    source: u32,
    pages: u32,
    memory_budget: usize,
) -> Result<Report, ActorError> {
    let bytes = pages.wrapping_shl(16);
    let output = owner.allocate(0x1747C, bytes)?;
    let limit = bytes.wrapping_sub(1);
    let mut written = 0u32;
    let mut consumed = 0u32;
    let mut cursor = source;
    let mut budget = Budget(memory_budget);
    if limit != 0 {
        loop {
            budget.step(0x17494)?;
            let token = i32::from(owner.read16(0x17494, cursor)? as i16);
            if token < 0 {
                let end = written.wrapping_sub(token as u32);
                cursor = cursor.wrapping_add(2);
                budget.step(0x174AC)?;
                let value = owner.read16(0x174AC, cursor)?;
                consumed = consumed.wrapping_add(1);
                let mut destination = output.wrapping_add(written.wrapping_shl(1));
                while written < end {
                    budget.step(0x174C4)?;
                    owner.write16(0x174C4, destination, value)?;
                    written = written.wrapping_add(1);
                    destination = destination.wrapping_add(2);
                }
                cursor = cursor.wrapping_add(2);
            } else {
                let end = written.wrapping_add(token as u32);
                cursor = cursor.wrapping_add(2);
                consumed = consumed.wrapping_add(1);
                let mut input = source.wrapping_add(consumed.wrapping_shl(1));
                let mut destination = output.wrapping_add(written.wrapping_shl(1));
                while written < end {
                    written = written.wrapping_add(1); // 17500 precedes the potentially failing LHU
                    budget.step(0x17504)?;
                    let value = owner.read16(0x17504, input)?;
                    input = input.wrapping_add(2);
                    cursor = cursor.wrapping_add(2);
                    consumed = consumed.wrapping_add(1);
                    budget.step(0x17514)?;
                    owner.write16(0x17514, destination, value)?;
                    destination = destination.wrapping_add(2);
                }
                // 17524/17528 and the shared 1752C cancel the speculative token advance.
                cursor = cursor.wrapping_sub(2).wrapping_add(2);
                consumed = consumed.wrapping_sub(1);
            }
            consumed = consumed.wrapping_add(1); // 17538 executes on the last iteration too
            if written >= limit {
                break;
            }
        }
    }
    Ok(Report {
        output,
        written_halfwords: written,
        consumed_halfwords: consumed,
    })
}
