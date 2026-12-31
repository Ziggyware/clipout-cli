//! Stub of the `atty` crate for host-side (non-Windows) verification.
//! `clipout` only uses it to decide whether ANSI color is safe.
#[allow(dead_code)]
pub enum Stream {
    Stdout,
    Stderr,
}

pub fn is(_stream: Stream) -> bool {
    false
}
