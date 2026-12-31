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
was unavailable: 21 logic tests plus 2 clipboard tests pass with `-D warnings`.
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
| `--names` | `--list`, `--n` | List clipboard file names and relative paths, one per line (pipe-friendly: no sizes, headers or colors) |
| `--preview` | | Preview files in an LLM bundle (names, sizes, first lines) |
| `--b64` | `--b` | Write the clipboard image as a Base64 text file |
| `--data` | `--d` | Write the clipboard image as an HTML Base64 data URI file |
| `--files` | `--f` | Prefer a file-drop paste (ignore clipboard text); warns if there are no copied files |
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
2. **No destination and no mode flag** — `clipout` only *shows* what is on the clipboard and writes nothing:
   - copied files: their names and sizes,
   - an LLM bundle: the file names, sizes and first lines,
   - plain text: the text,
   - an image: a one-line notice,
   - followed by a hint showing the exact command that would save it.
3. **A destination or an explicit mode flag** — `clipout` writes, using the historical precedence:
   - **Copied files (`CF_HDROP`)** — pasted into the destination directory. Works for files copied in Explorer *and* anything `clipin` put on the clipboard, including `clipin --summary` (whose text is only a 128-byte preview). No `clipin` step required.
   - **Image** — written to a given file name, or to `clipboard.png` (`clipboard.b64.txt` / `clipboard.data.txt`) inside a directory destination.
   - **Text → file** — clipboard text written to a named file.
   - **Text → console** — text with a bare directory destination is echoed, never written to an implicit file name.
   - **LLM bundle** — only extracted when `--llm` is passed (into the destination, else the current directory).

### Examples

```powershell
clipout                         # Show the clipboard: file names, bundle preview, text, or image notice
clipout --names                 # Relative paths of clipboard files, one per line
clipout --preview               # Show names, sizes and previews of an LLM bundle's files
clipout .\out\                  # Paste copied files into .\out\
clipout --files --dry-run       # Preview a file-drop paste without writing anything
clipout --llm                   # Extract every fenced file from an LLM bundle into cwd
clipout --llm .\out\ --fence:~~~
clipout shot.png                # Save a clipboard screenshot
clipout shot.jpg --fmt:jpg      # Save, converting the format
clipout diagram.png --b64       # Write the image as a Base64 string
clipout diagram.png --data      # Write the image as an HTML data URI
clipout notes.txt               # Write clipboard text to a file
clipout --diff notes.txt        # Diff clipboard text against notes.txt
```

### Destination rules

- **No destination** with no mode flag = show only; nothing is written. Files, bundles and images are only saved when you name a destination or pass `--files`, `--llm`, `--image`, `--b64` or `--data`.
- Trailing `\` or `/` (or an existing directory): always treated as a destination directory, created if needed. Trailing separators are normalized, so `out\`, `out/` and `out\` all mean the same directory.
- Any other path: treated as a file path for text/images. When pasting copied files and the destination looks like a file, the copy goes into that file's parent directory (with a note), matching the original CLI.
- `.` and `..` are normalized along with `.`-components and duplicate separators, so `clipout .\test.txt` never reports paths like `C:\dev\test\.\test.txt`.
- Every paste prints the destination up front (`Pasting 6 item(s) from the clipboard into C:\dev\test`), and nested clipboard entries such as `src\main.rs` or `.termed\settings.json` get their subdirectories created before the copy.
- `--skip-existing` protects existing files; duplicate filenames within a single paste are disambiguated with ` (2)`, ` (3)`, etc.
- Copied folders are copied recursively, and a source file is never copied onto itself.
- A file that vanished from disk after being copied is reported as `source no longer exists`, and copy failures always show both sides (`'<source>' -> '<destination>': <error>`), so it is never ambiguous which folder clipout wrote to.

## Behavior notes

- **Round-trips with clipin.** A bundle produced by `clipin *.rs --llm` is extracted by `clipout --llm`; matching `--fence:` markers keeps custom fences intact. `clipin` bundles with a manifest, `symbols:` lines, longer backtick fences, and `base64` blocks for images/PDFs/binary files are all supported — base64 blocks are decoded back into real bytes. Extensionless file names (`LICENSE`, `NOTICE`, `COPYING`, `Makefile`, `Dockerfile`, …) are recognised as names, so they extract as themselves instead of becoming unnamed `file_?.txt` blocks.
- **Truncated previews.** `clipin --summary` puts a 128-byte text preview *and* the full `CF_HDROP` file list on the clipboard. A bare `clipout` lists the real file names; when you give it a destination it pastes the real files, and it refuses to write the truncated text over a file if no file-drop is present.
- **Encoding.** Text files are written as clean UTF-8 (no byte-order mark). Line endings in extracted bundle text files are normalized to CRLF.
- **Bundle names vs. `CF_HDROP`.** `clipin` writes only the bare file name when a file is outside the directory it was run from, so a bundle can say `main.rs` while the clipboard also holds the real layout (`src\main.rs`). `clipout` reconciles the two from `CF_HDROP`, so `--names`, `/diff` and `--llm` extraction all use the folder-qualified path; a name that already carries its folder is never downgraded, and duplicate basenames are paired by position.
- **`/diff` output.** Headers use repo-style paths with forward slashes (`--- a/src/main.rs`), context lines show the real disk lines, `--no-color` (or a non-TTY) emits plain text, and `/diff` accepts targets that start with `/` (POSIX-style absolute paths are no longer mistaken for flags).
- **`--names` output.** One relative path per line and nothing else — no byte counts, headers or escape codes — so it pipes cleanly (`clipout --names | ForEach-Object { ... }`). Paths are relative to the files' common folder (`src/main.rs`, `docs/guide.md`), falling back to the file name when no shared root exists; untitled fenced blocks are skipped. When the clipboard holds no files, a note goes to stderr and stdout stays empty.
- **Pipe safety.** Writing to a closed pipe (`clipout --names | head -1`) exits quietly instead of panicking.
- **Errors & diagnostics.** Every flag form from the original CLI is still accepted (including `/merge*`, `-l`, `--v`, `/?`); unrecognized arguments produce a warning instead of a hard failure. Binary files are not diffed as text, unsafe bundle paths (`..\`, drive letters, `CON`/`NUL`) are skipped, and `--trace` shows detected clipboard formats and mode decisions.

## Testing

```powershell
cargo test                 # 23 unit tests (bundle parser, paths, config, clipboard helpers)
cargo clippy -- -D warnings
```

On a non-Windows host, run `scripts/verify-linux.sh` instead; it fetches a
matching Rust toolchain from npm if needed and runs the same tests against
Win32 stubs.

## Compatibility

Windows only. Clipboard access is implemented directly against the Win32 API (`OpenClipboard`, `GetClipboardData`, `DragQueryFileW` for file-drops), with a short retry on clipboard lock contention and `CF_TEXT` (Windows-1252) fallback. Clipboard-image extraction shells out to PowerShell's `System.Windows.Forms.Clipboard` for bitmap decoding; the text, file-drop, and bundle paths are fully native.

## License

MIT — see [LICENSE](LICENSE).
