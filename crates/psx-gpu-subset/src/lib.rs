//! A bounded CPU model of the PlayStation GPU commands that draw the language-selection frame of
//! Harry Potter and the Chamber of Secrets (PlayStation, SLUS-01503).
//!
//! The reference for every pixel rule is the PCSX-Redux soft renderer of the exact emulator build
//! used for the task-010 oracle (commit `176ab98188e2f7d7ed86f4f0963a2448ae264779`), not a claim about the console's GPU. The model covers
//! exactly the operations that frame and the live language scene of task 011 (its fade overlay
//! and lightning sprite) use and returns [`GpuError::Unsupported`] for anything else:
//!
//! | Command | Covered | Not covered |
//! |---|---|---|
//! | GP0(02h) fill | yes, inside 1024 x 512 | the core's clip of fills crossing the edge |
//! | GP0(20h..3Fh) polygons | textured flat (tri/quad, opaque or semi), textured gouraud with dithering, 4- and 8-bit CLUT pages | untextured, 15-bit, gouraud without dithering, blend modes 2/3 |
//! | GP0(60h..7Fh) rectangles | textured opaque, textured semi-transparent with blend functions 0/1, 4/8-bit CLUT and opaque 15-bit (task 050); untextured opaque and semi-transparent with blend function 2 (task 011) | other blend functions, semi-transparent 15-bit |
//! | GP0(80h) copy | the in-place no-op copy; unmasked in-bounds copies that move pixels (task 038) | wrapping/clipped copies, mask bits |
//! | GP0(E1h..E6h) | page, area, offset, draw-to-display; zero texture window; mask setting 0 | texture windows, mask bits, NTSC 480i row skipping |
//!
//! Flat GP0(40h/42h) two-vertex lines cover the reached native startup effects (task 036);
//! Gouraud lines and polylines remain unsupported. [`Gp0Stream`] additionally handles reached
//! GP0(A0h) image uploads. Readbacks are unsupported; [`Vram::write_rect`] remains a separate completed `LoadImage` boundary. The model has no 480i row skipping and
//! no 2 MiB upper bank. Every VRAM read records why it happens; reading a word nothing wrote since
//! [`Vram::new`] is [`GpuError::UnwrittenRead`].
//!
//! For diagnostics, [`Gpu::track_owners`] and [`Gpu::execute_tagged`] record per VRAM word the tag
//! of the last command that drew it and the tags whose commands sampled it as a texel or CLUT
//! entry; they do not change any pixel.
//!
//! # Equivalences used
//!
//! The soft renderer writes opaque and semi-transparent *flat* textured pixels in pairs through
//! packed 32-bit helpers. For the blend functions the model supports, a pair write equals two
//! scalar writes (the per-halfword masks keep the lanes apart, a zero texel keeps its destination
//! halfword, and `((B << 7) + F * m) >> 8 == (B + ((F * m) >> 7)) >> 1`), so the model writes
//! pixels one at a time in the same order. Gouraud textured pixels with dithering are scalar in
//! the soft renderer as well.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

mod command;
mod device;
mod gpu;
mod raster;
mod stream;
mod vram;

pub use command::{Gp0, Line, PolyVertex, Polygon, Rectangle, command_len, decode, decode_all};
pub use device::{Device, RASTER_STATUS_MASK};
pub use gpu::{ClutRule, DitherSetting, Gpu};
pub use stream::Gp0Stream;
pub use vram::{Provenance, ReadPurpose, Rect, VRAM_HEIGHT, VRAM_WIDTH, Vram};

use std::fmt;

/// Errors of the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuError {
    /// A command would consume source bits that have no established writer.
    UnknownCommandBits {
        /// Zero-based word ordinal in the retained GP0 command.
        word: usize,
        /// Required but unknown bits in that word.
        missing: u32,
    },
    /// A command, field value or state the model does not cover.
    Unsupported {
        /// What is not covered.
        what: &'static str,
        /// The command word or field value concerned.
        value: u32,
    },
    /// A command was cut short.
    Truncated {
        /// Words the command needs.
        needed: usize,
        /// Words available.
        got: usize,
    },
    /// A transfer rectangle is empty or reaches outside 1024 x 512.
    RectOutsideVram {
        /// The rectangle.
        rect: Rect,
    },
    /// A transfer's data length does not match its rectangle.
    TransferLength {
        /// The rectangle.
        rect: Rect,
        /// Words given.
        words: usize,
    },
    /// A read or write reached outside the modelled VRAM.
    OutsideVram {
        /// Linear word index (or byte index / 2 for texel reads).
        index: i64,
        /// Why the model accessed VRAM.
        purpose: ReadPurpose,
    },
    /// A texel, CLUT entry or blending destination that nothing wrote.
    UnwrittenRead {
        /// Column.
        x: usize,
        /// Row.
        y: usize,
        /// Why the model read it.
        purpose: ReadPurpose,
    },
    /// An internal inconsistency (a bug of the model).
    Internal(&'static str),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::UnknownCommandBits { word, missing } => {
                write!(f, "GP0 word {word} consumes unknown bits {missing:#x}")
            }
            GpuError::Unsupported { what, value } => {
                write!(f, "not covered by the GPU model: {what} ({value:#x})")
            }
            GpuError::Truncated { needed, got } => {
                write!(f, "GP0 command needs {needed} words, got {got}")
            }
            GpuError::RectOutsideVram { rect } => {
                write!(f, "rectangle {rect:?} is empty or outside 1024x512 VRAM")
            }
            GpuError::TransferLength { rect, words } => {
                write!(
                    f,
                    "transfer of {words} words does not fill rectangle {rect:?}"
                )
            }
            GpuError::OutsideVram { index, purpose } => {
                write!(f, "{purpose:?} access outside VRAM at index {index}")
            }
            GpuError::UnwrittenRead { x, y, purpose } => {
                write!(
                    f,
                    "{purpose:?} read of VRAM ({x}, {y}), which nothing in the model wrote"
                )
            }
            GpuError::Internal(what) => write!(f, "internal error of the GPU model: {what}"),
        }
    }
}

impl std::error::Error for GpuError {}
