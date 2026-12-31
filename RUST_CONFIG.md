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

## 2. Offline Rust config used to verify these changes

The development sandbox for this branch is Linux with no `rustup` and no access
to `static.rust-lang.org`, but it has access to `registry.npmjs.org`. A matching
Rust 1.88.0 toolchain is published there as three npm packages:

| Component | npm package |
|---|---|
| `rustc`, `rustdoc`, tools | `@rustbin/rustc-1.88.0-x86_64-unknown-linux-gnu` |
| `cargo` | `@rustbin/cargo-1.88.0-x86_64-unknown-linux-gnu` |
| `std` / `rustlib` | `@rustbin/rust-std-1.88.0-x86_64-unknown-linux-gnu` |

### Install into a local sysroot

```bash
mkdir -p /tmp/rust && cd /tmp/rust
curl -fsSL "https://registry.npmjs.org/@rustbin/rustc-1.88.0-x86_64-unknown-linux-gnu/-/rustc-1.88.0-x86_64-unknown-linux-gnu-1.88.0.tgz" -o rustc.tgz
curl -fsSL "https://registry.npmjs.org/@rustbin/cargo-1.88.0-x86_64-unknown-linux-gnu/-/cargo-1.88.0-x86_64-unknown-linux-gnu-0.89.0.tgz" -o cargo.tgz
curl -fsSL "https://registry.npmjs.org/@rustbin/rust-std-1.88.0-x86_64-unknown-linux-gnu/-/rust-std-1.88.0-x86_64-unknown-linux-gnu-1.88.0.tgz" -o std.tgz
mkdir -p rustc cargo std
tar xzf rustc.tgz -C rustc
tar xzf cargo.tgz -C cargo
tar xzf std.tgz   -C std

# The rustc package ships no libstd; merge the matching rust-std component in.
cp -r std/package/rust-std-x86_64-unknown-linux-gnu/lib/rustlib/x86_64-unknown-linux-gnu/lib \
      rustc/package/rustc/lib/rustlib/x86_64-unknown-linux-gnu/

export SYSROOT=/tmp/rust/rustc/package/rustc
export RUSTC="$SYSROOT/bin/rustc"
export CARGO=/tmp/rust/cargo/package/cargo/bin/cargo
export PATH="$(dirname "$RUSTC"):$(dirname "$CARGO"):$PATH"
"$RUSTC" --version   # rustc 1.88.0 (6b00bc388 2025-06-23)
"$CARGO" --version   # cargo 1.88.0 (873a06493 2025-05-10)
```

If you invoke `rustc` directly (without Cargo), pass
`--sysroot <path-to>/package/rustc`; otherwise `rustc` reports
`can't find crate for std`. With Cargo, `RUSTC` and `CARGO` above are enough;
`--sysroot` can also be supplied through `RUSTFLAGS="--sysroot=..."` if using
a relocated sysroot.

### Why stubs were needed for verification

`winapi` and `std::os::windows::ffi::OsStringExt` only exist on Windows, so
`#![cfg(windows)]` code cannot be compiled against the Linux host target.
Compilation was verified with two scratch harnesses (outside the repository):

1. **All modules except `clipboard.rs`** — copy `src/*.rs` into a scratch
   crate, replace `src/clipboard.rs` with a stub exposing the same public API
   (`snapshot()`, `has_image()`, `is_truncated_preview()`,
   `TRUNCATED_PREVIEW_PREFIX`), add a stub `atty` module
   (`enum Stream { Stdout }`, `fn is(Stream) -> bool`), then run:
   ```bash
   "$RUSTC" --sysroot "$SYSROOT" --test --edition 2021 -D warnings src/main.rs -o tests
   ./tests
   ```
2. **`clipboard.rs` itself** — copy `src/clipboard.rs` into a second scratch
   crate with `use crate::winapi::...`, a local `OsStringExt::from_wide`
   trait shim, and a `winapi` stub whose signatures match `winapi-rs` 0.3.9:
   `GetLastError`, `DragQueryFileW`, `GlobalLock`/`GlobalUnlock`/`GlobalSize`,
   `OpenClipboard`/`CloseClipboard`/`GetClipboardData`/
   `IsClipboardFormatAvailable`. Compile with the same `rustc --test -D warnings`
   invocation.

Both harnesses compile with zero warnings and pass all 20 unit tests. This
validates Rust syntax, types, borrows, and pure parsing/path logic; the actual
Win32 calls and PowerShell image shim still require a final
`cargo build --release` on Windows.

## Troubleshooting

| Symptom | Fix |
|---|---|
| `linker link.exe not found` | Install Visual Studio Build Tools → Desktop development with C++ |
| `can't find crate for std` | Install the `rust-std` component or pass `--sysroot` to `rustc` |
| `can't find crate for winapi` / `errhandlingapi` | Run `cargo fetch` (needs crates.io) and check the `winapi` features in `Cargo.toml` |
| `OpenClipboard failed (Win32 error 1418)` | Another process holds the clipboard; `clipout` retries briefly, then you can retry the command |
| Build fails on Linux | Expected — use the stub harness or build on Windows; `.cargo/config.toml` targets MSVC |
