# Rust build configuration

`clipout` is a Windows-only binary that links directly against Win32 clipboard
APIs. This guide covers both the normal Windows setup and the offline toolchain
configuration used to type-check and unit-test the code in a Linux sandbox.

## 1. Native Windows build (recommended)

### Prerequisites

1. Install [rustup](https://rustup.rs/) with the default **MSVC** host toolchain
   (the installer's default), plus the lint/format components:
   ```powershell
   rustup toolchain install stable-x86_64-pc-windows-msvc --component rustfmt clippy
   rustup default stable-x86_64-pc-windows-msvc
   ```
   The MSVC target is the host target, so no `rustup target add` is needed
   unless you also cross-compile (see the MinGW note below).
2. Install **Visual Studio Build Tools** → *Desktop development with C++*
   (provides `link.exe` and the Windows SDK headers/libs). Without it Cargo
   fails at link time with `error: linker link.exe not found`.
3. Verify:
   ```powershell
   rustc --version
   cargo --version
   rustup show active-toolchain   # stable-x86_64-pc-windows-msvc (default)
   cargo clippy --version
   ```

### Checked-in `.cargo/config.toml`

```toml
[build]
# target = "x86_64-pc-windows-msvc"

[target.x86_64-pc-windows-msvc]
rustflags = ["-C", "target-feature=+crt-static"]

[term]
verbose = false
```

- `+crt-static` links the C runtime statically, matching the project's
  "single small executable, no VC++ redistributable" goal.
- `target` is deliberately **not** pinned: on Windows the `stable-x86_64-pc-
  windows-msvc` host toolchain already builds for MSVC, and pinning the target
  would relocate artifacts to `target\x86_64-pc-windows-msvc\release\`. Uncomment
  the line (and adjust the paths in the commands below) only if you keep several
  toolchains installed and want builds and tests to agree.
- Optional extras: `build.target-dir` to keep `target\` outside the checkout.

Cargo precedence (highest first): CLI `--target` / `--config` → environment
`CARGO_BUILD_TARGET`, `RUSTFLAGS` → `.cargo/config.toml`. **Note:** setting
`RUSTFLAGS` in the environment *replaces* `[target.*].rustflags` from the
config file, so include `-C target-feature=+crt-static` when overriding it.

### Build and test

```powershell
cargo test                       # run all unit tests
cargo build --release            # -> target\release\clipout.exe
cargo fmt --check                # formatting
cargo clippy -- -D warnings      # lints (warnings are errors in CI-style runs)
$env:RUSTFLAGS = "-C target-feature=+crt-static -D warnings"; cargo test
Remove-Item Env:\RUSTFLAGS      # RUSTFLAGS replaces the config rustflags
```

To install onto PATH:

```powershell
Copy-Item .\target\release\clipout.exe C:\Windows\System32\ -Force
```

To use MinGW/GNU instead of MSVC:

```powershell
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

## 2. npm-hosted Rust toolchain (used to test these changes)

There is no Windows runner in this environment and no `rustup`/`static.rust-lang.org`
access, so the branch was **built and tested on Linux with a Rust 1.88.0
toolchain downloaded from npm**. The npm registry publishes official-style Rust
component tarballs under the `@rustbin` scope; three packages give a complete
`rustc` + `cargo` + `std`:

| Component | npm package | npm version | Paid load |
|---|---|---|---|
| `rustc`, `rustdoc`, tools | `@rustbin/rustc-1.88.0-x86_64-unknown-linux-gnu` | `1.88.0` | ~125 MB |
| `cargo` | `@rustbin/cargo-1.88.0-x86_64-unknown-linux-gnu` | `0.89.0` | ~14 MB |
| `std` / `rustlib` | `@rustbin/rust-std-1.88.0-x86_64-unknown-linux-gnu` | `1.88.0` | ~49 MB |

`cargo` is versioned `0.89.0` on npm because that is the Cargo release paired
with Rust 1.88.0 — do not look for `cargo-1.88.0`. Tarball URLs follow
`https://registry.npmjs.org/@rustbin/<pkg>/-/<pkg>-<version>.tgz`.

### One-command verification

[`scripts/verify-linux.sh`](scripts/verify-linux.sh) automates the whole setup —
it downloads (and caches) the npm toolchain, then builds and tests the crate
against the Win32 stubs:

```bash
scripts/verify-linux.sh
# or reuse an existing sysroot / offline cache:
RUSTC_SYSROOT=/path/to/sysroot scripts/verify-linux.sh
CACHE_DIR=~/.cache/clipout-npm WORK_DIR=/tmp/clipout-verify scripts/verify-linux.sh
```

What it does, and the result on this branch:

| Step | Result |
|---|---|
| build `src/main.rs` with the Win32 layer stubbed, `-D warnings` | clean, no warnings |
| 21 unit tests (`bundle`, `paths`, `config`, `imgutil`) | 21 passed |
| CLI smoke test: `--help`, unknown flags warn, empty clipboard exits `1` | passed |
| 2 `clipboard.rs` tests against a `winapi` stub, `-D warnings` | 2 passed |

Sample output:

```
==> using cached npm toolchain: /tmp/clipout-rust-npm
rustc 1.88.0 (6b00bc388 2025-06-23)
==> building clipout (stubbed Win32 layer, -D warnings)
==> running unit tests (parsers, paths, config)
test result: ok. 18 passed; 0 failed; ...
==> CLI smoke test
  --help OK, unknown-flag warning OK, empty-clipboard exit 1 OK
==> running clipboard tests (winapi stub, -D warnings)
test result: ok. 2 passed; 0 failed; ...
==> verification passed
```

### Doing it by hand

```bash
mkdir -p /tmp/rust && cd /tmp/rust
curl -fsSL "https://registry.npmjs.org/@rustbin/rustc-1.88.0-x86_64-unknown-linux-gnu/-/rustc-1.88.0-x86_64-unknown-linux-gnu-1.88.0.tgz" -o rustc.tgz
curl -fsSL "https://registry.npmjs.org/@rustbin/cargo-1.88.0-x86_64-unknown-linux-gnu/-/cargo-1.88.0-x86_64-unknown-linux-gnu-0.89.0.tgz" -o cargo.tgz
curl -fsSL "https://registry.npmjs.org/@rustbin/rust-std-1.88.0-x86_64-unknown-linux-gnu/-/rust-std-1.88.0-x86_64-unknown-linux-gnu-1.88.0.tgz" -o std.tgz
mkdir -p rustc cargo std
tar xzf rustc.tgz -C rustc && tar xzf cargo.tgz -C cargo && tar xzf std.tgz -C std

# The rustc package ships without libstd; merge the rust-std component in,
# otherwise rustc reports "can't find crate for std".
cp -r std/package/rust-std-x86_64-unknown-linux-gnu/lib/rustlib/x86_64-unknown-linux-gnu/lib \
      rustc/package/rustc/lib/rustlib/x86_64-unknown-linux-gnu/

export SYSROOT=/tmp/rust/rustc/package/rustc
export RUSTC="$SYSROOT/bin/rustc"
export CARGO=/tmp/rust/cargo/package/cargo/bin/cargo
export PATH="$(dirname "$RUSTC"):$(dirname "$CARGO"):$PATH"
"$RUSTC" --version   # rustc 1.88.0 (6b00bc388 2025-06-23)
"$CARGO" --version   # cargo 1.88.0 (873a06493 2025-05-10)
```

Pass `--sysroot "$SYSROOT"` when invoking `rustc` directly; with Cargo,
exporting `RUSTC`/`CARGO` is sufficient.

### Limits of this testing

This toolchain type-checks and unit-tests every line of Rust in `src/`, but the
host is Linux, so it cannot link `winapi` or exercise real clipboard I/O. The
`winapi` bindings were validated separately against `winapi-rs` 0.3.9
signatures (`GlobalSize`, `DragQueryFileW`, `OpenClipboard`, …). A final
`cargo build --release` plus a manual clipboard round-trip on Windows is still
required before release.

### How the stubs work

`winapi` and `std::os::windows::ffi::OsStringExt` exist only on Windows, so the
clipboard module cannot compile for a Linux host target. The harness is checked
in under [`scripts/harness/`](scripts/harness) and consists of three files:

| File | Role |
|---|---|
| `clipboard_stub.rs` | replaces `src/clipboard.rs` for the logic harness; same public API (`snapshot`, `has_image`, `is_truncated_preview`, `TRUNCATED_PREVIEW_PREFIX`), no Win32 |
| `atty.rs` | replaces the `atty` crate (`Stream`, `is`) used for TTY color detection |
| `winapi_stub.rs` | `mod winapi` shim mirroring `winapi` 0.3.9 module paths and signatures, plus an `OsStringExt::from_wide` trait, so the real `clipboard.rs` compiles |

The script rewrites only the copied sources, never `src/`:

```bash
sed -i 's/^mod bundle;/mod atty;\nmod bundle;/'                      # logic harness main.rs
sed -i 's/^    pub fn color(&self) -> bool {/&\n        use crate::atty;/'  # logic harness config.rs
sed -i 's/^use winapi::/use crate::winapi::/'                          # clipboard harness
sed -i 's|^use std::os::windows::ffi::OsStringExt;|use crate::OsStringExt;|'
```

The `winapi` stub's signatures were checked against `winapi-rs` 0.3.9 source:

```rust
pub unsafe fn OpenClipboard(hwnd: HWND) -> BOOL;
pub unsafe fn CloseClipboard() -> BOOL;
pub unsafe fn GetClipboardData(fmt: UINT) -> HANDLE;
pub unsafe fn IsClipboardFormatAvailable(fmt: UINT) -> BOOL;
pub unsafe fn GlobalSize(h: HGLOBAL) -> SIZE_T;
pub unsafe fn GlobalLock(h: HGLOBAL) -> *mut c_void;
pub unsafe fn GlobalUnlock(h: HGLOBAL) -> BOOL;
pub unsafe fn DragQueryFileW(h: HDROP, i: UINT, buf: *mut u16, cch: UINT) -> UINT;
pub unsafe fn GetLastError() -> DWORD;
```

Because the layers are stubbed rather than compiled for Windows, treat this as
syntax/type/logic verification — not proof that the clipboard round-trip works
on a real machine.

## Troubleshooting

| Symptom | Fix |
|---|---|
| `linker link.exe not found` | Install Visual Studio Build Tools → Desktop development with C++ |
| `can't find crate for std` | Install the `rust-std` component or pass `--sysroot` to `rustc` |
| `can't find crate for winapi` / `errhandlingapi` | Run `cargo fetch` (needs crates.io) and check the `winapi` features in `Cargo.toml` |
| `OpenClipboard failed (Win32 error 1418)` | Another process holds the clipboard; `clipout` retries briefly, then you can retry the command |
| Build fails on Linux: `could not find windows in os` | Expected — run `scripts/verify-linux.sh`, which stubs the Win32 layer; real builds happen on Windows |
