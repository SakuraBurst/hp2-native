//! Reached voice start, record completion, status and owner-release transitions.
//!
//! The component is independent of the actor world and has no clock. Owner fields, the selected
//! voice record, stream linkage and the start allocator's result are explicit inputs. The status
//! subset is the `request+0x0E == -1`, request-flag-bit-zero-clear path of
//! `fn_00051784`/`fn_000513D8` reached by object `0x0019FC24`: a selected record contributes its
//! voice bit when its `+0x44` word is non-zero and bit `0x8` of its `+0x1C` word is set. The record
//! part of command 4 is [`complete_record`]. Record-list selection, generation of that command and
//! driver calls remain outside this component. Consequently this is not an autonomous audio or
//! voice-completion backend.

use std::fmt;

/// The owner fields read by the reached start, status and release paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerState {
    /// Object byte `+0xAF`: the index in the module's driver table at `0x0007D9F4`.
    pub slot: u8,
    /// Object word `+0xBC`: the owner handle; zero suppresses the status pass.
    pub handle: u32,
    /// Object word `+0xB8`: the owner's voice mask.
    pub voice_mask: u32,
}

/// The fields of the already selected record that affect the reached status mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceRecord {
    /// Record word `+0x1C`; bit `0x8` gates the voice bit in the reached path.
    pub flags: u32,
    /// Record halfword `+0x38`: the voice index used by the original `sllv`.
    pub voice: u16,
    /// Record word `+0x44`: an opaque activity token, tested only against zero here.
    pub activity: u32,
}

/// Explicit inputs of one reached status query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusInput {
    /// Request word `+0x00`; bit zero and the high flag bit select unsupported driver paths.
    pub request_flags: u32,
    /// The record selected by the caller from the original request's record list.
    pub record: VoiceRecord,
}

/// Explicit record and stream inputs of the reached command-4 completion callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompletionInput {
    /// Record word `+0x1C` before command 4; bit `0x10` suppresses completion.
    pub flags: u32,
    /// Record byte `+0x3A` before command 4.
    pub state: u8,
    /// Whether both `record+0x10` and `[[record+0x10]+0x10]` are non-null.
    pub stream_linked: bool,
}

/// The record transition performed by command 4 and `fn_0004DF84`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompletionTransition {
    /// Record word `+0x1C` before the transition.
    pub previous_flags: u32,
    /// Record word `+0x1C` after the mask at `0x0004E038..0x0004E04C`.
    pub flags: u32,
    /// Record byte `+0x3A` before the transition.
    pub previous_state: u8,
    /// Record byte `+0x3A` after the clear at `0x0004E044`.
    pub state: u8,
}

/// Applies the reached record part of command callback 4 (`fn_0004E2E0`).
///
/// A linked stream or record flag `0x10` returns `None`. Otherwise the callback writes state 3 at
/// `0x0004E338`, and `fn_0004DF84` clears that state and applies flag mask `0x9FFFFE05`. The
/// original calls to `fn_0004D4F8`/`fn_0004DB1C` and their driver side effects are outside this
/// pure record transition. Record word `+0x44` is not written by this path.
pub fn complete_record(input: CompletionInput) -> Option<CompletionTransition> {
    if input.stream_linked || input.flags & 0x10 != 0 {
        return None;
    }
    Some(CompletionTransition {
        previous_flags: input.flags,
        flags: input.flags & 0x9FFF_FE05,
        previous_state: input.state,
        state: 0,
    })
}

/// The result of the voice allocation performed by `fn_00052B80`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartOutcome {
    /// A voice index returned by the original start service.
    Allocated {
        /// The index whose bit is ORed into the owner's mask.
        voice: u16,
    },
    /// The original `-1` result: no voice bit is added.
    Unavailable,
}

/// The owner-mask transition caused by a start request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartTransition {
    /// The explicit allocator result.
    pub outcome: StartOutcome,
    /// The mask before the request.
    pub previous_mask: u32,
    /// The mask after the request.
    pub voice_mask: u32,
}

/// The owner-mask transition caused by a status query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusTransition {
    /// The mask before the query.
    pub previous_mask: u32,
    /// The mask computed from the selected record.
    pub status_mask: u32,
    /// The owner mask stored after the query.
    pub voice_mask: u32,
}

/// The explicit driver-release operation and resulting owner cleanup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseTransition {
    /// The driver-table slot passed to `fn_00052CF0`.
    pub slot: u8,
    /// The owner handle passed as the second argument to `fn_00052CF0`.
    pub handle: u32,
}

/// A reached-only sound transition outside the implemented subset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundError {
    /// The input selects record refresh, synchronization or another driver side effect.
    Unsupported(&'static str),
}

impl fmt::Display for SoundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SoundError::Unsupported(what) => write!(f, "unsupported sound transition: {what}"),
        }
    }
}

impl std::error::Error for SoundError {}

/// Computes the status mask of the reached selected-record path.
///
/// The original voice shift uses the low five bits of the index, as does `wrapping_shl` here.
/// Record refresh (`request_flags & 1`) and high-bit synchronization are rejected rather than
/// performed partially. A zero activity token returns zero before the latter check, matching the
/// original branch order.
pub fn status_mask(input: StatusInput) -> Result<u32, SoundError> {
    if input.request_flags & 1 != 0 {
        return Err(SoundError::Unsupported(
            "request record refresh at 0x00051458/0x000514D8",
        ));
    }
    if input.record.activity == 0 {
        return Ok(0);
    }
    if input.request_flags & 0x8000_0000 != 0 || input.record.flags & 0x8000_0000 != 0 {
        return Err(SoundError::Unsupported(
            "request/record high-bit synchronization at 0x00051598/0x000516E8",
        ));
    }
    if input.record.flags & 0x8 == 0 {
        return Ok(0);
    }
    Ok(1u32.wrapping_shl(u32::from(input.record.voice)))
}

/// The standalone state machine for one sound owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundState {
    owner: OwnerState,
}

impl SoundState {
    /// Starts from explicit owner fields; no driver or record state is captured implicitly.
    pub const fn new(owner: OwnerState) -> Self {
        Self { owner }
    }

    /// Returns the current owner fields.
    pub const fn owner(&self) -> &OwnerState {
        &self.owner
    }

    /// Applies the reached `fn_00052B80` result as the original OR at `0x0003DFD8..0x0003DFE4`.
    pub fn start(&mut self, outcome: StartOutcome) -> StartTransition {
        let previous_mask = self.owner.voice_mask;
        if let StartOutcome::Allocated { voice } = outcome {
            self.owner.voice_mask |= 1u32.wrapping_shl(u32::from(voice));
        }
        StartTransition {
            outcome,
            previous_mask,
            voice_mask: self.owner.voice_mask,
        }
    }

    /// Runs the reached status phase when a handle and a voice mask are both present.
    ///
    /// Returns `None` without inspecting `input` when the original gate at `0x0003B7C0` or
    /// `0x0003B81C` suppresses the query. Every result replaces the owner mask at `0x0003B914`,
    /// the delay slot of the branch on a non-zero status. This method does not update the
    /// record itself: its flags and activity are the caller's explicit driver input.
    pub fn status(&mut self, input: StatusInput) -> Result<Option<StatusTransition>, SoundError> {
        if self.owner.handle == 0 || self.owner.voice_mask == 0 {
            return Ok(None);
        }
        let previous_mask = self.owner.voice_mask;
        let status_mask = status_mask(input)?;
        self.owner.voice_mask = status_mask;
        Ok(Some(StatusTransition {
            previous_mask,
            status_mask,
            voice_mask: self.owner.voice_mask,
        }))
    }

    /// Emits the release operation of `fn_00052CF0` and clears the owner as `fn_0003B7B0` does.
    ///
    /// The returned operation identifies the driver work still to be performed by the caller;
    /// driver list unlinking is not represented in this owner state. A zero handle emits nothing.
    pub fn release(&mut self) -> Option<ReleaseTransition> {
        if self.owner.handle == 0 {
            return None;
        }
        let release = ReleaseTransition {
            slot: self.owner.slot,
            handle: self.owner.handle,
        };
        self.owner.handle = 0;
        self.owner.voice_mask = 0;
        Some(release)
    }
}
