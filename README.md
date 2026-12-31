# clipout

A fast, single-binary clipboard-**output** utility for Windows — paste whatever is on the clipboard to disk: files copied in Explorer, images, LLM fenced-block bundles, or text. The inverse of [clipin](https://github.com/ziggyware/clipin-cli).

Rust port of the original `clipout.ps1`, trading ~300–500 ms of interpreter startup for a native executable that starts in single-digit milliseconds.

```
clipout [destination] [flags]
```

## Why

The PowerShell version paid a fixed interpreter tax on every paste and needed STA-thread re-entry for COM clipboard access. This port keeps the same behavior while removing both costs — no runtime, no re-launch, one small executable callable from any shell.

## Install

### Build from source

Requires the Rust toolchain ([rustup.rs](https://rustup.rs/)) with the default MSVC target.

```powershell
git clone https://github.com/ziggyware/clipout-cli.git
cd clipout-cli
cargo build --release
```

The binary lands at `target\release\clipout.exe`.

The checked-in [`.cargo/config.toml`](.cargo/config.toml) statically links the
CRT so `clipout.exe` needs no Visual C++ redistributable. See
[RUST_CONFIG.md](RUST_CONFIG.md) for the full toolchain, Cargo config, and
verification setup instructions.

### Verification without Windows

The current sources were built and unit-tested on Linux using a Rust 1.88.0
toolchain pulled from npm (`registry.npmjs.org/@rustbin/...`) because `rustup`
was unavailable: 18 logic tests plus 2 clipboard tests pass with `-D warnings`.
The whole recipe is scripted:

```bash
scripts/verify-linux.sh    # downloads/caches the toolchain, builds, tests
```

It compiles the crate against checked-in Win32 stubs, so it catches syntax, type,
borrow, and parser/path regressions — but the real `winapi` link and clipboard
round-trip still need `cargo build --release` on Windows.

### Put it on your PATH

```powershell
Copy-Item .\target\release\clipout.exe C:\Windows\System32\ -Force
```

Then `clipout` works from any directory. To confirm which binary resolves:

```powershell
Get-Command clipout -All | Format-Table CommandType, Name, Source -Auto
```

## Usage

### Flags

| Flag | Alias | Effect |
|------|-------|--------|
| `--h` | `--help` | Show help |
| `--t` | `--trace` | Verbose diagnostics + written-file summary |
| `--i` | `--image` | Treat the clipboard as an image |
| `--view` | `--v` | View full clipboard text |
| `--names` | `--list`, `--n` | List file names on the clipboard (file-drop and/or LLM bundle) |
| `--preview` | | Preview files in an LLM bundle (names, sizes, first lines) |
| `--b64` | `--b` | Write the clipboard image as a Base64 text file |
| `--data` | `--d` | Write the clipboard image as an HTML Base64 data URI file |
| `--files` | `--f` | Force file-drop paste (ignore clipboard text) |
| `--text` | | Force plain-text output (ignore files/image) |
| `--llm` | `--l` | Extract an LLM fenced-block bundle to disk |
| `--u` | `--unnamed`, `--all` | Include unnamed `file_?.txt` fenced blocks |
| `--skip-existing` | `--no-overwrite` | Never overwrite an existing file |
| `--dry-run` | | Show what would be written without changing disk |
| `--no-color` | | Disable ANSI colors |
| `--fmt:<ext>` | `--fmt=<ext>` | Output image format (`png` \| `jpg` \| `bmp` \| `gif` \| `tif`) |
| `--fence:<chars>` | `--fence=<chars>` | Fence marker for `--llm` (default: three backticks) |
| `/diff [target]` | `--diff` | Diff clipboard against disk |

### Mode selection

`clipout` reads the clipboard once (text + files atomically) and selects a mode in this order:

1. **Inspection** — `--help`, `--names`, `--preview`, `--view`, `/diff` never modify disk.
2. **Explicit mode** — `--files`, `--image`/`--b64`/`--data`, `--llm`, `--text` force that mode.
3. **Auto-detection**:
   - **Copied files (`CF_HDROP`)** — pasted to the destination directory. This works for files copied in Explorer *and* for anything `clipin` put on the clipboard, including `clipin --summary` (whose text is only a 128-byte preview). No `clipin` step required.
   - **Image** — a clipboard bitmap written to the given file (or `clipboard.png` when no file is named).
   - **LLM bundle** — with no destination, previews the file names, sizes and first lines; with a directory destination, extracts the files automatically. `--llm` extracts into the current directory by default.
   - **Text → file** — clipboard text written to the named file, or `clipboard_output.txt` inside an explicit directory.
   - **Text → console** — with no destination at all, clipboard text is echoed to the terminal.

### Examples

```powershell
clipout                         # Paste copied files into cwd (or preview an LLM bundle / echo text)
clipout --names                 # Just show the file names on the clipboard
clipout --preview               # Show names, sizes and previews of an LLM bundle's files
clipout .\out\                  # Paste copied files (or extract an LLM bundle) into .\out\
clipout --files --dry-run       # Preview a file-drop paste without writing anything
clipout --llm                   # Extract every fenced file from an LLM bundle into cwd
clipout --llm .\out\ --fence:~~~
clipout shot.png                # Save a clipboard screenshot
clipout shot.jpg --fmt:jpg      # Save, converting the format
clipout diagram.png --b64       # Write the image as a Base64 string
clipout diagram.png --data      # Write the image as an HTML data URI
clipout notes.txt               # Write clipboard text to a file
clipout --diff notes.txt        # Diff clipboard text against notes.txt
clipout                         # Echo plain clipboard text to the console
```

### Destination rules

- No destination: files paste into the current directory; images become `clipboard.png` (`clipboard.b64.txt` / `clipboard.data.txt` for encodings); plain text is echoed; LLM text is previewed.
- Trailing `\` or `/` (or an existing directory): always treated as a destination directory, created if needed.
- Any other path: treated as a file path for text/images. When pasting copied files into a file path, `clipout` prints an error instead of silently writing elsewhere.
- `--skip-existing` protects existing files; duplicate filenames within a single paste are disambiguated with ` (2)`, ` (3)`, etc.
- Copied folders are copied recursively, and a source file is never copied onto itself.

## Behavior notes

- **Round-trips with clipin.** A bundle produced by `clipin *.rs --llm` is extracted by `clipout --llm`; matching `--fence:` markers keeps custom fences intact. `clipin` bundles with a manifest, `symbols:` lines, longer backtick fences, and `base64` blocks for images/PDFs/binary files are all supported — base64 blocks are decoded back into real bytes.
- **Truncated previews.** `clipin --summary` puts a 128-byte text preview *and* the full `CF_HDROP` file list on the clipboard. `clipout` pastes the real files by default, and refuses to write the truncated text over a file if no file-drop is present.
- **Encoding.** Text files are written as clean UTF-8 (no byte-order mark). Line endings in extracted bundle text files are normalized to CRLF.
- **Errors & diagnostics.** Unknown flags are reported instead of silently ignored, binary files are not diffed as text, unsafe bundle paths (`..\`, drive letters, `CON`/`NUL`) are skipped, and `--trace` shows detected clipboard formats and mode decisions.

## Testing

```powershell
cargo test                 # 20 unit tests (bundle parser, paths, config, clipboard helpers)
cargo clippy -- -D warnings
```

On a non-Windows host, run `scripts/verify-linux.sh` instead; it fetches a
matching Rust toolchain from npm if needed and runs the same tests against
Win32 stubs.

## Compatibility

Windows only. Clipboard access is implemented directly against the Win32 API (`OpenClipboard`, `GetClipboardData`, `DragQueryFileW` for file-drops), with a short retry on clipboard lock contention and `CF_TEXT` (Windows-1252) fallback. Clipboard-image extraction shells out to PowerShell's `System.Windows.Forms.Clipboard` for bitmap decoding; the text, file-drop, and bundle paths are fully native.

## License

MIT — see [LICENSE](LICENSE).
