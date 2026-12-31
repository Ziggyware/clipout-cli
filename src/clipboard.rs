//! Win32 clipboard access.
//!
//! Clipboard data is read as a single snapshot (text + file-drop together) so
//! dual-format payloads written by `clipin` (`CF_HDROP` + `CF_UNICODETEXT`)
//! never mix data from two different clipboard states.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;
use std::thread;
use std::time::Duration;

use winapi::um::errhandlingapi::GetLastError;
use winapi::um::shellapi::{DragQueryFileW, HDROP};
use winapi::um::winbase::{GlobalLock, GlobalSize, GlobalUnlock};
use winapi::um::winuser::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
};

pub const CF_TEXT: u32 = 1;
pub const CF_BITMAP: u32 = 2;
pub const CF_DIB: u32 = 8;
pub const CF_UNICODETEXT: u32 = 13;
pub const CF_HDROP: u32 = 15;
pub const CF_DIBV5: u32 = 17;

/// Prefix emitted by `clipin --summary` when only a truncated preview of each
/// file (first 128 bytes) is placed in the clipboard text. The full files are
/// still present as `CF_HDROP`, so callers should prefer the file-drop.
pub const TRUNCATED_PREVIEW_PREFIX: &str =
    "This is only the first 128 bytes of the file contents";

/// True when `text` starts with the truncated-preview prefix (a leading BOM is
/// tolerated).
pub fn is_truncated_preview(text: &str) -> bool {
    text.strip_prefix('\u{FEFF}')
        .unwrap_or(text)
        .starts_with(TRUNCATED_PREVIEW_PREFIX)
}

pub struct ClipboardSession;

impl ClipboardSession {
    /// Open the clipboard, retrying briefly when another process holds the lock.
    pub fn acquire() -> Option<Self> {
        let mut delay_ms = 1u64;
        for attempt in 0..16 {
            if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                return Some(ClipboardSession);
            }
            if attempt < 4 {
                thread::yield_now();
            } else {
                thread::sleep(Duration::from_millis(delay_ms));
                delay_ms = (delay_ms * 2).min(32);
            }
        }
        let err = unsafe { GetLastError() };
        if cfg!(debug_assertions) {
            eprintln!("clipout: OpenClipboard failed (Win32 error {})", err);
        }
        None
    }
}

impl Drop for ClipboardSession {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

pub fn has_format(fmt: u32) -> bool {
    unsafe { IsClipboardFormatAvailable(fmt) != 0 }
}

pub fn has_image() -> bool {
    has_format(CF_BITMAP) || has_format(CF_DIB) || has_format(CF_DIBV5)
}

/// Windows-1252 mapping for bytes 0x80..=0x9F (used by CF_TEXT fallback).
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
    '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}',
    '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
    '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}',
    '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

fn decode_cp1252(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len());
    for &b in bytes {
        if b < 0x80 || b >= 0xA0 {
            s.push(b as char);
        } else {
            s.push(CP1252_HIGH[(b - 0x80) as usize]);
        }
    }
    s
}

/// Must be called while the clipboard is open.
unsafe fn read_text() -> Option<String> {
    let h = GetClipboardData(CF_UNICODETEXT);
    if !h.is_null() {
        let max_u16 = (GlobalSize(h) as usize) / 2;
        if max_u16 > 0 {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let mut len = 0usize;
                while len < max_u16 && *p.add(len) != 0 {
                    len += 1;
                }
                let s = OsString::from_wide(std::slice::from_raw_parts(p, len));
                GlobalUnlock(h);
                return Some(match s.into_string() {
                    Ok(text) => text,
                    Err(os) => os.to_string_lossy().into_owned(),
                });
            }
        }
    }

    // Fallback for applications that only put ANSI text on the clipboard.
    let h = GetClipboardData(CF_TEXT);
    if !h.is_null() {
        let max_bytes = GlobalSize(h) as usize;
        if max_bytes > 0 {
            let p = GlobalLock(h) as *const u8;
            if !p.is_null() {
                let mut len = 0usize;
                while len < max_bytes && *p.add(len) != 0 {
                    len += 1;
                }
                let bytes = std::slice::from_raw_parts(p, len);
                let text = decode_cp1252(bytes);
                GlobalUnlock(h);
                return Some(text);
            }
        }
    }
    None
}

/// Must be called while the clipboard is open.
unsafe fn read_file_drop() -> Vec<PathBuf> {
    let h = GetClipboardData(CF_HDROP);
    if h.is_null() {
        return Vec::new();
    }
    let hdrop = h as HDROP;
    let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, ptr::null_mut(), 0);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let need = DragQueryFileW(hdrop, i, ptr::null_mut(), 0) as usize;
        let mut buf = vec![0u16; need + 1];
        DragQueryFileW(hdrop, i, buf.as_mut_ptr(), (need + 1) as u32);
        buf.truncate(need);
        // Keep paths as OsString/PathBuf so non-UTF-16-successor filenames survive.
        out.push(PathBuf::from(OsString::from_wide(&buf)));
    }
    out
}

/// Read both text and file-drop in one clipboard session.
pub fn snapshot() -> (String, Vec<PathBuf>) {
    let _session = match ClipboardSession::acquire() {
        Some(s) => s,
        None => return (String::new(), Vec::new()),
    };
    unsafe { (read_text().unwrap_or_default(), read_file_drop()) }
}

pub fn get_text() -> Option<String> {
    let _session = ClipboardSession::acquire()?;
    unsafe { read_text() }
}

pub fn get_file_drop() -> Option<Vec<PathBuf>> {
    let _session = ClipboardSession::acquire()?;
    unsafe {
        if GetClipboardData(CF_HDROP).is_null() {
            None
        } else {
            Some(read_file_drop())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_truncated_preview_with_bom() {
        assert!(is_truncated_preview(TRUNCATED_PREVIEW_PREFIX));
        assert!(is_truncated_preview(&format!("\u{FEFF}{} of x.rs", TRUNCATED_PREVIEW_PREFIX)));
        assert!(!is_truncated_preview("just normal text"));
    }

    #[test]
    fn decodes_cp1252_smart_quotes() {
        assert_eq!(decode_cp1252(b"a\x93b\x94"), "a\u{201C}b\u{201D}");
        assert_eq!(decode_cp1252(&[0x80, 0xE9]), "\u{20AC}\u{E9}");
    }
}
