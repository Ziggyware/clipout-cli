//! Stub of `src/clipboard.rs` for host-side verification.
//!
//! Keeps the module's public API so `main.rs`, `bundle.rs`, `paths.rs` and
//! `config.rs` can be type-checked and unit-tested without Win32.
use std::path::PathBuf;

pub const TRUNCATED_PREVIEW_PREFIX: &str = "This is only the first 128 bytes of the file contents";

pub fn is_truncated_preview(text: &str) -> bool {
    text.strip_prefix('\u{FEFF}')
        .unwrap_or(text)
        .starts_with(TRUNCATED_PREVIEW_PREFIX)
}

pub fn has_image() -> bool {
    false
}

pub fn snapshot() -> (String, Vec<PathBuf>) {
    (String::new(), Vec::new())
}
