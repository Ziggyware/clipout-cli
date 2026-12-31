//! Win32 stub used to compile and test `src/clipboard.rs` on a non-Windows host.
//!
//! Module paths, type aliases and function signatures mirror `winapi` 0.3.9
//! (`um::winuser`, `um::winbase`, `um::shellapi`, `um::errhandlingapi`,
//! `shared::windef`, `ctypes`), so the real clipboard code compiles unchanged
//! except for the `use crate::winapi::...` rewrite done by the verify script.
#![allow(dead_code, non_camel_case_types, non_snake_case)]

use std::ffi::OsString;

/// Host stand-in for `std::os::windows::ffi::OsStringExt`.
trait OsStringExt {
    fn from_wide(w: &[u16]) -> OsString;
}

impl OsStringExt for OsString {
    fn from_wide(w: &[u16]) -> OsString {
        OsString::from(String::from_utf16_lossy(w))
    }
}

mod winapi {
    pub mod ctypes {
        pub type c_void = std::ffi::c_void;
    }
    pub mod shared {
        pub mod windef {
            pub type HWND = *mut std::ffi::c_void;
        }
    }
    pub mod um {
        pub mod errhandlingapi {
            pub type DWORD = u32;
            pub unsafe fn GetLastError() -> u32 {
                0
            }
        }
        pub mod shellapi {
            pub type HDROP = *mut std::ffi::c_void;
            pub unsafe fn DragQueryFileW(_h: HDROP, _i: u32, _b: *mut u16, _c: u32) -> u32 {
                0
            }
        }
        pub mod winbase {
            use std::ffi::c_void;
            pub unsafe fn GlobalLock(_h: *mut c_void) -> *mut c_void {
                std::ptr::null_mut()
            }
            pub unsafe fn GlobalUnlock(_h: *mut c_void) -> i32 {
                0
            }
            pub unsafe fn GlobalSize(_h: *mut c_void) -> usize {
                0
            }
        }
        pub mod winuser {
            use crate::winapi::shared::windef::HWND;
            use std::ffi::c_void;
            pub type UINT = u32;
            pub type BOOL = i32;
            pub type HANDLE = *mut c_void;
            pub unsafe fn OpenClipboard(_h: HWND) -> BOOL {
                0
            }
            pub unsafe fn CloseClipboard() -> BOOL {
                0
            }
            pub unsafe fn GetClipboardData(_f: UINT) -> HANDLE {
                std::ptr::null_mut()
            }
            pub unsafe fn IsClipboardFormatAvailable(_f: UINT) -> BOOL {
                0
            }
        }
    }
}

mod clipboard;

fn main() {}
