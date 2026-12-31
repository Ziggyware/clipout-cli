#!/usr/bin/env bash
# Host-side verification for clipout on Linux (or any non-Windows host).
#
# clipout is a Windows-only binary, so `cargo build` cannot run here: the
# clipboard layer needs `winapi` and `std::os::windows`. This script instead
# compiles the whole crate against small stubs (scripts/harness/*.rs) and runs
# every unit test plus a CLI smoke test, so syntax/type/borrow errors and
# parser/path regressions are caught without Windows.
#
# The Rust toolchain is fetched from npm when a local one is missing, so no
# rustup or access to static.rust-lang.org is required.
#
# Usage:
#   scripts/verify-linux.sh                 # download/use cached toolchain
#   RUSTC_SYSROOT=/path/to/sysroot scripts/verify-linux.sh   # use existing
#   CACHE_DIR=~/.cache/clipout-npm scripts/verify-linux.sh
#
# Exit code is 0 only when the build is warning-free and every test passes.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CACHE_DIR="${CACHE_DIR:-${TMPDIR:-/tmp}/clipout-rust-npm}"
WORK_DIR="${WORK_DIR:-${TMPDIR:-/tmp}/clipout-verify}"
RUST_VERSION="1.88.0"
CARGO_VERSION="0.89.0" # npm version pair for Rust 1.88.0
HOST_TRIPLE="x86_64-unknown-linux-gnu"
NPM_BASE="https://registry.npmjs.org/@rustbin"

say() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

# ---------------------------------------------------------------- toolchain --
fetch_pkg() { # $1 = package name suffix, $2 = version, $3 = dest dir
  local pkg="$1" ver="$2" dest="$3"
  local url="${NPM_BASE}/${pkg}/-/${pkg}-${ver}.tgz"
  mkdir -p "$dest"
  printf '  fetching %s %s\n' "$pkg" "$ver"
  curl -fsSL --retry 3 "$url" -o "${dest}.tgz" || die "download failed: $url"
  tar xzf "${dest}.tgz" -C "$dest"
}

resolve_toolchain() {
  if [[ -n "${RUSTC_SYSROOT:-}" ]]; then
    SYSROOT="$RUSTC_SYSROOT"
    say "using toolchain from RUSTC_SYSROOT: $SYSROOT"
  elif [[ -x "$CACHE_DIR/rustc/package/rustc/bin/rustc" ]]; then
    SYSROOT="$CACHE_DIR/rustc/package/rustc"
    say "using cached npm toolchain: $CACHE_DIR"
  else
    say "downloading Rust $RUST_VERSION from npm (@rustbin) into $CACHE_DIR"
    mkdir -p "$CACHE_DIR"
    fetch_pkg "rustc-${RUST_VERSION}-${HOST_TRIPLE}" "$RUST_VERSION" "$CACHE_DIR/rustc"
    fetch_pkg "cargo-${RUST_VERSION}-${HOST_TRIPLE}" "$CARGO_VERSION" "$CACHE_DIR/cargo"
    fetch_pkg "rust-std-${RUST_VERSION}-${HOST_TRIPLE}" "$RUST_VERSION" "$CACHE_DIR/std"
    SYSROOT="$CACHE_DIR/rustc/package/rustc"
    # The rustc package ships without libstd; merge the rust-std component in.
    local stdlib="$CACHE_DIR/std/package/rust-std-${HOST_TRIPLE}/lib/rustlib/${HOST_TRIPLE}/lib"
    [[ -d "$stdlib" ]] || die "unexpected rust-std layout: $stdlib"
    mkdir -p "$SYSROOT/lib/rustlib/${HOST_TRIPLE}"
    cp -r "$stdlib" "$SYSROOT/lib/rustlib/${HOST_TRIPLE}/"
  fi
  RUSTC="$SYSROOT/bin/rustc"
  [[ -x "$RUSTC" ]] || die "rustc not found at $RUSTC"
  "$RUSTC" --version
}

# ------------------------------------------------------------------- builds --
build_logic_harness() {
  local dir="$WORK_DIR/logic"
  rm -rf "$dir" && mkdir -p "$dir/src"
  cp "$REPO_ROOT"/src/*.rs "$dir/src/"
  cp "$REPO_ROOT/scripts/harness/clipboard_stub.rs" "$dir/src/clipboard.rs"
  cp "$REPO_ROOT/scripts/harness/atty.rs" "$dir/src/atty.rs"
  # Wire the stubs into the copied sources (the repo sources stay untouched).
  sed -i 's/^mod bundle;/mod atty;\nmod bundle;/' "$dir/src/main.rs"
  sed -i 's/^    pub fn color(&self) -> bool {/&\n        use crate::atty;/' "$dir/src/config.rs"

  say "building clipout (stubbed Win32 layer, -D warnings)"
  "$RUSTC" --sysroot "$SYSROOT" --edition 2021 -D warnings \
    "$dir/src/main.rs" -o "$dir/clipout"

  say "running unit tests (parsers, paths, config)"
  "$RUSTC" --sysroot "$SYSROOT" --test --edition 2021 -D warnings \
    "$dir/src/main.rs" -o "$dir/tests"
  "$dir/tests"

  say "CLI smoke test"
  "$dir/clipout" --help >/dev/null
  # Unknown flags warn but must not fail (the original CLI ignored them).
  err="$("$dir/clipout" --definitely-not-a-flag 2>&1 >/dev/null || true)"
  case "$err" in
    *"unrecognized argument"*) ;;
    *) die "unknown flag did not warn: $err" ;;
  esac
  # The stubbed clipboard is empty, so a bare run must report that and exit 1
  # without writing anything.
  "$dir/clipout" >/dev/null 2>&1 && die "empty clipboard should exit 1"
  [[ $? -eq 1 ]] || die "empty clipboard exit code was not 1"
  echo "  --help OK, unknown-flag warning OK, empty-clipboard exit 1 OK"
}

build_clipboard_harness() {
  local dir="$WORK_DIR/clipboard"
  rm -rf "$dir" && mkdir -p "$dir/src"
  cp "$REPO_ROOT/src/clipboard.rs" "$dir/src/clipboard.rs"
  cp "$REPO_ROOT/scripts/harness/winapi_stub.rs" "$dir/src/main.rs"
  # Rewrite the two Windows-only imports for the host harness: `winapi` becomes
  # the local stub crate, and `std::os::windows::ffi::OsStringExt` (which holds
  # `OsString::from_wide`) becomes the stub trait declared in the harness main.
  sed -i 's/^use winapi::/use crate::winapi::/' "$dir/src/clipboard.rs"
  sed -i 's|^use std::os::windows::ffi::OsStringExt;|use crate::OsStringExt;|' \
    "$dir/src/clipboard.rs"

  say "running clipboard tests (winapi stub, -D warnings)"
  "$RUSTC" --sysroot "$SYSROOT" --test --edition 2021 -D warnings \
    "$dir/src/main.rs" -o "$dir/tests"
  "$dir/tests"
}

main() {
  resolve_toolchain
  build_logic_harness
  build_clipboard_harness
  say "verification passed"
  cat <<'EOF'
Note: this validates Rust syntax, types, borrows and all pure logic. The real
Win32 clipboard calls and the PowerShell bitmap shim require a Windows build:
    cargo build --release    # -> target\release\clipout.exe
EOF
}

main "$@"
