//! Native Harry Potter and the Chamber of Secrets engine (PlayStation, SLUS-01503).

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::unimplemented
)]

pub mod assets;
pub mod audio;
pub mod capture;
pub mod cli;
pub mod disc_identity;
pub mod frame;
pub mod hash;
pub mod json;
pub mod level_preview;
pub mod native_loader;
pub mod native_sound;
pub mod native_startup;
pub mod player_preview;

#[cfg(feature = "desktop")]
pub mod desktop;
