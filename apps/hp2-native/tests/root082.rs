//! Full diagnostic requests explain the supported fresh-root entry.
#![allow(clippy::unwrap_used, clippy::panic)]
use hp2_native::player_preview::{PlayerPreview, checkpoint::Start};
use std::path::Path;

#[test]
fn full_checkpoint_diagnostics_explain_the_supported_root_entry() {
    let cue = Path::new("not-opened.cue");
    let error = match PlayerPreview::load_start_traced(cue, Start::Courtyard) {
        Ok(_) => panic!("checkpoint cannot supply the full prior journal"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("use --start boot"));
}
