//! Reached null-table `53088` path and native `520D4` reverb-volume updates.
use super::*;

/// Exact failure in a source access or before an unported nonempty table branch.
#[derive(Debug)]
pub enum FrameServiceError {
    /// Actual table lifetime or global access failed.
    Table(Error<Infallible>),
    /// Actual context access failed.
    Context(crate::sound_context_init::ContextInitAccessError),
    /// The context gate has no reaching bytes.
    Missing {
        /// Original read instruction.
        pc: u32,
        /// Actual context-relative offset.
        offset: u32,
    },
    /// A real selected source branch remains outside this bounded path.
    Unsupported {
        /// First unimplemented source instruction.
        pc: u32,
    },
}
impl fmt::Display for FrameServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native frame sound service: {self:?}")
    }
}
impl std::error::Error for FrameServiceError {}

/// Completed source gates; skipped second-table reads are distinct from a known null pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameServiceReport {
    /// Source environment halfword bits 8..14, passed to both `520D4` arguments.
    pub environment_volume: u32,
    /// Actual first table pointer read at `530D0`.
    pub first_table: u32,
    /// Actual second table pointer, read only if the first pointer was nonzero.
    pub second_table: Option<u32>,
}

impl LiveTable {
    /// Final520D4 call after the live53088 zone pass.
    pub(crate) fn frame_reverb(
        &mut self,
        values: [u32; 2],
        mut observe: impl FnMut(ContextInitEvent),
    ) -> Result<(), FrameServiceError> {
        self.require_complete().map_err(FrameServiceError::Table)?;
        let result = update_reverb_volume_520d4(self.context.parts_mut().0, values, &mut observe);
        self.ordinary_terminal |= result.is_err();
        result
    }

    /// Executes `525EC -> 522EC` on the actual context. The wrapper preserves the full argument;
    /// caller `10404` supplies a signed byte, while other callers may pass different values.
    pub fn set_output_mode_525ec(
        &mut self,
        mode: u32,
        mut observe: impl FnMut(ContextInitEvent),
    ) -> Result<u32, FrameServiceError> {
        self.require_complete().map_err(FrameServiceError::Table)?;
        let result = set_output_mode_522ec(self.context.parts_mut().0, mode, &mut observe);
        self.ordinary_terminal |= result.is_err();
        result
    }
    /// Executes5260C/52308, including the original null-context return.
    pub fn output_mode_5260c(&self) -> Result<u32, FrameServiceError> {
        self.require_complete().map_err(FrameServiceError::Table)?;
        if self.context.core().global_context() == 0 {
            return Ok(0);
        }
        required(self.context.core(), 0x52318, 0xA4, 4)
    }
    /// Executes `52B2C -> 51184`, reading the actual context status without advancing sound.
    pub fn ui_status_52b2c(&self) -> Result<u32, FrameServiceError> {
        self.require_complete().map_err(FrameServiceError::Table)?;
        ui_status_51184(self.context.core())
    }
    /// Executes `52520 -> 520A4` on this table's actual retained context.
    /// Both arguments undergo the wrapper's signed-halfword conversion; source `520A4`
    /// masks the target to 13 bits and stores the signed step in its return delay slot.
    pub fn set_volume_ramp_52520(
        &mut self,
        arguments: [u32; 2],
        mut observe: impl FnMut(crate::sound_context_init::ContextInitEvent),
    ) -> Result<(), FrameServiceError> {
        self.require_complete().map_err(FrameServiceError::Table)?;
        let arguments = arguments.map(|v| i32::from(v as i16) as u32);
        let result = set_volume_ramp_520a4(self.context.parts_mut().0, arguments, &mut observe);
        self.ordinary_terminal |= result.is_err();
        result
    }
    /// Executes the reached null-table branch of `53088`, including `520D4`'s real context gate.
    /// `environment_half` is the caller's actual `[7E0F8]+4E` read, or `None` for a null resource.
    /// Nonempty tables return a terminal boundary; the final reverb helper uses actual context bytes.
    pub fn frame_service_53088(
        &mut self,
        environment_half: Option<u16>,
        mut observe: impl FnMut(crate::sound_context_init::ContextInitEvent),
    ) -> Result<FrameServiceReport, FrameServiceError> {
        self.require_complete().map_err(FrameServiceError::Table)?;
        let result = self.frame_service_inner(environment_half, &mut observe);
        self.ordinary_terminal |= result.is_err();
        result
    }

    fn frame_service_inner(
        &mut self,
        environment_half: Option<u16>,
        observe: &mut dyn FnMut(crate::sound_context_init::ContextInitEvent),
    ) -> Result<FrameServiceReport, FrameServiceError> {
        let environment_volume = u32::from(environment_half.unwrap_or(0) & 0x7F00) >> 8;
        let first_table = self
            .resource_word(0x530D0, 0x7DA18)
            .map_err(FrameServiceError::Table)?;
        let second_table = if first_table != 0 {
            let second = self
                .resource_word(0x530E0, 0x7DA1C)
                .map_err(FrameServiceError::Table)?;
            if second != 0 {
                return Err(FrameServiceError::Unsupported { pc: 0x530F0 });
            }
            Some(second)
        } else {
            None
        };
        // 534E4 always calls 520D4, including both early null-table branches.
        update_reverb_volume_520d4(self.context.parts_mut().0, [environment_volume; 2], observe)?;
        Ok(FrameServiceReport {
            environment_volume,
            first_table,
            second_table,
        })
    }
}

impl Table<ContextInitState> {
    /// Executes `525EC -> 522EC` after construction and before the context moves into live owners.
    pub fn set_output_mode_525ec(
        &mut self,
        mode: u32,
        mut observe: impl FnMut(ContextInitEvent),
    ) -> Result<u32, FrameServiceError> {
        self.require_complete().map_err(FrameServiceError::Table)?;
        let result = set_output_mode_522ec(&mut self.context, mode, &mut observe);
        self.ordinary_terminal |= result.is_err();
        result
    }
}

/// Executes `522EC`'s null-context gate and the exact full-word store at `522FC`.
/// Its original return-delay instruction sets `v0` to zero on both paths.
pub fn set_output_mode_522ec(
    context: &mut ContextInitState,
    mode: u32,
    observe: &mut dyn FnMut(ContextInitEvent),
) -> Result<u32, FrameServiceError> {
    if context.global_context() != 0 {
        context
            .store_context_word(0x522FC, 0xA4, mode, observe)
            .map_err(FrameServiceError::Context)?;
    }
    Ok(0)
}

/// Executes the real null-context gate and unsigned status-word load at `51194`.
pub fn ui_status_51184(context: &ContextInitState) -> Result<u32, FrameServiceError> {
    if context.global_context() == 0 {
        return Ok(0);
    }
    required(context, 0x51194, 0xD4, 4)
}

/// Executes the null-context gate and two actual source stores of `520A4`.
pub fn set_volume_ramp_520a4(
    context: &mut ContextInitState,
    arguments: [u32; 2],
    observe: &mut dyn FnMut(crate::sound_context_init::ContextInitEvent),
) -> Result<(), FrameServiceError> {
    if context.global_context() == 0 {
        return Ok(());
    }
    context
        .store_context_word(0x520B8, 0xB8, arguments[0] & 0x1FFF, observe)
        .map_err(FrameServiceError::Context)?;
    context
        .store_context_word(
            0x520C8,
            0xBC,
            i32::from(arguments[1] as i16) as u32,
            observe,
        )
        .map_err(FrameServiceError::Context)
}

fn required(
    context: &ContextInitState,
    pc: u32,
    offset: u32,
    width: u8,
) -> Result<u32, FrameServiceError> {
    context
        .context()
        .bits(offset, width)
        .map_err(FrameServiceError::Context)?
        .ok_or(FrameServiceError::Missing { pc, offset })
}

/// Executes `520D4` on the caller's actual context, preserving signed LH and wrapping shifts.
/// All completed halfword and attribute-mask writes survive a later missing source read.
pub fn update_reverb_volume_520d4(
    context: &mut ContextInitState,
    arguments: [u32; 2],
    observe: &mut dyn FnMut(crate::sound_context_init::ContextInitEvent),
) -> Result<(), FrameServiceError> {
    if context.global_context() == 0 || required(context, 0x520E4, 0x80, 4)? == 0 {
        return Ok(());
    }
    let mut values = arguments.map(|v| v.wrapping_shl(8) as i32);
    let falling = required(context, 0x520F8, 0x90, 4)? & 4 != 0;
    for (index, value) in values.iter_mut().enumerate() {
        let offset = if index == 0 { 0x84 } else { 0x86 };
        if falling {
            let magnitude = if *value < 0 {
                value.wrapping_neg()
            } else {
                *value
            };
            if magnitude > 0x800 {
                *value = if *value < 0 { -0x800 } else { 0x800 };
                let pc = if index == 0 { 0x52130 } else { 0x52178 };
                let current = required(context, pc, offset, 2)? as i16 as i32;
                if *value < current && value.wrapping_sub(0x200) < current {
                    *value = current.wrapping_sub(0x200);
                }
            }
        } else {
            let pc = if index == 0 { 0x521A0 } else { 0x521C4 };
            let current = required(context, pc, offset, 2)? as i16 as i32;
            if current < *value && current < value.wrapping_sub(0x200) {
                *value = current.wrapping_add(0x200);
            }
        }
    }
    for (index, value) in values.into_iter().enumerate() {
        let (offset, read_pc, mask_pc, half_pc, store_pc, bit) = if index == 0 {
            (0x84, 0x521E8, 0x521F8, 0x521FC, 0x52204, 2)
        } else {
            (0x86, 0x52208, 0x52218, 0x5221C, 0x52224, 4)
        };
        let current = required(context, read_pc, offset, 2)? as i16 as i32;
        if current != value {
            let mask = required(context, mask_pc, 0x7C, 4)?;
            context
                .store_context_bits(half_pc, offset, 2, value as u32, observe)
                .map_err(FrameServiceError::Context)?;
            context
                .store_context_word(store_pc, 0x7C, mask | bit, observe)
                .map_err(FrameServiceError::Context)?;
        }
    }
    Ok(())
}
