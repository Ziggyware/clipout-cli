//! clipout — paste clipboard contents to disk.
//!
//! Mode selection is intentionally simple and predictable:
//!   1. Inspection flags (`--help`, `--names`, `--view`, `--preview`, `/diff`)
//!   2. No destination and no explicit mode -> *show* the clipboard, never write.
//!   3. Explicit mode flags (`--files`, `--image`/`--b64`/`--data`, `--llm`,
//!      `--text`) or a destination -> write, using the historical precedence:
//!      copied files -> image -> text (bundles only extract with `--llm`).
//!
//! `clipin` writes both `CF_HDROP` and `CF_UNICODETEXT` for most modes, so both
//! are read from a single clipboard snapshot and a bare `clipout` reports the
//! file names instead of silently copying over files in the current directory.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command};

mod bundle;
mod clipboard;
mod config;
mod diff;
mod imgutil;
mod paths;

use config::Cfg;
use paths::Destination;

/// `println!` panics when stdout is closed early (e.g. `clipout --names | head`).
/// This variant ignores write errors so piping works like any other CLI tool.
macro_rules! outln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let stdout = std::io::stdout();
        let mut lock = stdout.lock();
        let _ = writeln!(lock, $($arg)*);
    }};
}

fn add_commas(n: i64) -> String {
    let neg = n < 0;
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let result: String = out.chars().rev().collect();
    if neg { format!("-{result}") } else { result }
}

fn color_pair(cfg: &Cfg) -> (&'static str, &'static str, &'static str) {
    if cfg.color() {
        ("\x1b[1;36m", "\x1b[2;37m", "\x1b[0m")
    } else {
        ("", "", "")
    }
}

fn help_text(color: bool) -> String {
    let (b, d, f, r) = if color {
        ("\x1b[1;36m", "\x1b[0;34m", "\x1b[0;33m", "\x1b[0m")
    } else {
        ("", "", "", "")
    };
    format!(
        "{b}clipout{r} — paste clipboard contents to disk
  {d}USAGE{r}
    clipout [destination] [flags]
    With no destination and no mode flag, clipout only *shows* the clipboard.
  {d}FLAGS{r}
    {f}--h --help{r}          Show this message
    {f}--t --trace{r}         Verbose diagnostics + written-file summary
    {f}--i --image{r}         Treat clipboard as an image
    {f}--view{r}              View full clipboard text
    {f}--names --list{r}      List clipboard file names + relative paths, one per line
    {f}--preview{r}           Preview files in an LLM bundle (names, sizes, first lines)
    {f}--b64{r}               Write clipboard image as a Base64 text file
    {f}--data{r}              Write clipboard image as an HTML Base64 data URI file
    {f}--files{r}             Paste copied files (CF_HDROP), ignoring clipboard text
    {f}--text{r}              Write clipboard text to a file, ignoring files/image
    {f}--llm{r}               Extract an LLM fenced-block bundle to disk
    {f}--u --unnamed{r}       Include unnamed file_?.txt fenced blocks
    {f}--skip-existing{r}     Do not overwrite existing files
    {f}--dry-run{r}           Show what would be written without changing disk
    {f}--no-color{r}          Disable ANSI colors
    {f}--fmt:<ext>{r}         Output image format (png | jpg | bmp | gif | tif)
    {f}--fence:<chars>{r}     Fence marker for --llm (default: ```)
    {f}/diff [target]{r}      Diff clipboard against disk

  {d}EXAMPLES{r}
    clipout                    # Show the clipboard (files, bundle, image, or text)
    clipout --names            # Relative paths of clipboard files, one per line
    clipout --preview          # Show files inside an LLM clipboard bundle
    clipout .\\out\\             # Paste copied files into .\\out\\ (subfolders recreated)
    clipout --files --dry-run  # Preview a file-drop paste
    clipout --llm              # Extract every file from an LLM bundle into cwd
    clipout shot.png           # Save a clipboard screenshot
    clipout notes.txt          # Write clipboard text to a file
",
        b = b,
        d = d,
        f = f,
        r = r
    )
}

fn preview_llm_items(cfg: &Cfg, items: &[bundle::Rec]) {
    const MAX_LINES: usize = 3;
    const MAX_CHARS: usize = 120;

    let (named, unnamed, tag_unnamed, line, reset, dim, dim_desc) = if cfg.color() {
        (
            "\x1b[1;36m",
            "\x1b[1;33m",
            "\x1b[2;33m",
            "\x1b[0;37m",
            "\x1b[0m",
            "\x1b[2;37m",
            "\x1b[2;36m",
        )
    } else {
        ("", "", "", "", "", "", "")
    };

    let stdout = io::stdout();
    let mut out = stdout.lock();
    if writeln!(out).is_err() {
        return;
    }

    for it in items {
        let (file_color, tag) = if it.unnamed {
            (unnamed, format!(" {}[unnamed]{}", tag_unnamed, reset))
        } else {
            (named, String::new())
        };

        let bytes = it
            .binary
            .as_ref()
            .map(|b| b.len())
            .unwrap_or_else(|| it.content.len());
        let lines = if it.binary.is_some() {
            0
        } else {
            it.content.lines().count()
        };

        let header = writeln!(
            out,
            "{}{}{}{} {}{} {}bytes{} {}{} {}lines{}",
            file_color,
            it.name,
            tag,
            reset,
            dim,
            add_commas(bytes as i64),
            dim_desc,
            reset,
            dim,
            add_commas(lines as i64),
            dim_desc,
            reset
        );
        if header.is_err() {
            return;
        }

        if let Some(b) = &it.binary {
            let note = writeln!(
                out,
                "  {}{}<binary: {} bytes>{}",
                line,
                dim,
                add_commas(b.len() as i64),
                reset
            );
            if note.is_err() {
                return;
            }
        } else {
            let lines: Vec<&str> = it
                .content
                .split('\n')
                .map(|l| l.strip_suffix('\r').unwrap_or(l))
                .collect();
            for raw in lines.iter().take(MAX_LINES) {
                let mut s = raw.to_string();
                if s.chars().count() > MAX_CHARS {
                    s = s.chars().take(MAX_CHARS).collect();
                    s.push('…');
                }
                if writeln!(out, "  {}{}{}", line, s, reset).is_err() {
                    return;
                }
            }
        }
        if writeln!(out).is_err() {
            return;
        }
    }
}

/// Names for `--names`: the relative path (when known) and file name of every
/// file on the clipboard, deduplicated, in clipboard order. No sizes, headers,
/// colors or synthetic `file_?.txt` names — this is meant to be piped.
fn clipboard_name_list(cfg: &Cfg, text: &str, files: &[PathBuf]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();

    if !cfg.from_llm && !files.is_empty() {
        let base = paths::common_ancestor(files);
        for f in files {
            let rel = paths::display_relative(f, base.as_deref());
            add_name(&mut names, rel.display().to_string());
        }
    }

    for it in bundle::filter_items(bundle::parse_fence(text, &cfg.fence), true) {
        // Untitled fenced blocks have generated names (file_0.txt); they are not
        // file names that exist anywhere, so they are not listed.
        if it.unnamed {
            continue;
        }
        add_name(&mut names, it.name.replace('\\', "/"));
    }

    names
}

/// Append a name unless it duplicates one already listed. A bare file name and a
/// folder-qualified version of the same file collapse into the qualified one, so
/// a `CF_HDROP` basename never hides the bundle's `src/main.rs`.
fn add_name(names: &mut Vec<String>, candidate: String) {
    let norm = candidate.replace('\\', "/");
    for existing in names.iter_mut() {
        let cur = existing.replace('\\', "/");
        if cur == norm {
            return;
        }
        let (short, long) = if cur.len() < norm.len() {
            (cur.clone(), norm.clone())
        } else {
            (norm.clone(), cur.clone())
        };
        if !short.contains('/') && long.ends_with(&format!("/{}", short)) {
            if long == norm {
                *existing = candidate.clone();
            }
            return;
        }
    }
    names.push(candidate);
}

fn print_clipboard_names(cfg: &Cfg, text: &str, files: &[PathBuf]) -> i32 {
    let names = clipboard_name_list(cfg, text, files);
    if names.is_empty() {
        // Keep stdout clean for piping; explain on stderr instead.
        if clipboard::has_image() {
            eprintln!("clipout: --names: clipboard contains an image, not files.");
        } else if !text.trim().is_empty() {
            eprintln!("clipout: --names: clipboard contains plain text, not files.");
        } else {
            eprintln!("clipout: --names: clipboard is empty.");
        }
        return 0;
    }
    let mut out = io::stdout().lock();
    for name in names {
        let _ = writeln!(out, "{}", name);
    }
    0
}

pub fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn resolve_abs(p: &str) -> PathBuf {
    let pb = PathBuf::from(p);
    if pb.is_absolute() { pb } else { cwd().join(pb) }
}

fn write_text(path: &Path, content: &str) -> io::Result<()> {
    if clipboard::is_truncated_preview(content) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "refusing to write truncated clipboard preview (first 128 bytes only) over a file",
        ));
    }
    paths::ensure_parent(path);
    fs::write(path, content.as_bytes())
}

fn write_binary(path: &Path, bytes: &[u8]) -> io::Result<()> {
    paths::ensure_parent(path);
    fs::write(path, bytes)
}

enum ImgMode {
    Raw,
    Base64,
    DataUri,
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

fn run_ps(cmd: &str) -> Result<(), String> {
    match Command::new("powershell")
        .args(["-STA", "-NoProfile", "-NonInteractive", "-Command", cmd])
        .status()
    {
        Ok(s) if s.success() => Ok(()),
        Ok(s) if s.code() == Some(3) => Err("Clipboard does not contain an image.".into()),
        Ok(s) => Err(format!("PowerShell image step failed (exit {:?}).", s.code())),
        Err(e) => Err(format!("PowerShell unavailable: {}", e)),
    }
}

fn shim_clipboard_image(mode: ImgMode, dest: &str, ps_fmt: &str, mime: &str) -> Result<(), String> {
    let d = ps_escape(dest);
    let body = match mode {
        ImgMode::Raw => format!(
            "$i.Save('{}',[System.Drawing.Imaging.ImageFormat]::{});$i.Dispose()",
            d, ps_fmt
        ),
        ImgMode::Base64 => format!(
            "$m=New-Object System.IO.MemoryStream;\
             $i.Save($m,[System.Drawing.Imaging.ImageFormat]::{});\
             [System.IO.File]::WriteAllText('{}',[Convert]::ToBase64String($m.ToArray()));\
             $m.Dispose();$i.Dispose()",
            ps_fmt, d
        ),
        ImgMode::DataUri => format!(
            "$m=New-Object System.IO.MemoryStream;\
             $i.Save($m,[System.Drawing.Imaging.ImageFormat]::{});\
             [System.IO.File]::WriteAllText('{}','data:{};base64,'+[Convert]::ToBase64String($m.ToArray()));\
             $m.Dispose();$i.Dispose()",
            ps_fmt, d, mime
        ),
    };
    let cmd = format!(
        "$ErrorActionPreference='Stop';\
         Add-Type -AssemblyName System.Drawing,System.Windows.Forms;\
         $i=[System.Windows.Forms.Clipboard]::GetImage();\
         if($null -eq$i){{exit 3}};{}",
        body
    );
    run_ps(&cmd)
}

fn trace_summary(cfg: &Cfg, files: &[PathBuf]) {
    if !cfg.trace || files.is_empty() {
        return;
    }
    eprintln!("  [SUMMARY] {} file(s):", files.len());
    for f in files {
        eprintln!("    {}", f.display());
        let bytes = match fs::read(f) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("      <read failed: {}>", e);
                continue;
            }
        };
        if imgutil::looks_binary(&bytes) || bytes.len() > 100_000 {
            eprintln!("      <binary/large: {} bytes>", add_commas(bytes.len() as i64));
            continue;
        }
        let s = String::from_utf8_lossy(&bytes);
        let mut preview: String = s.lines().take(10).collect::<Vec<_>>().join("\n");
        if preview.chars().count() > 600 {
            preview = preview.chars().take(600).collect();
        }
        for line in preview.lines() {
            eprintln!("      {}", line);
        }
    }
}

fn dest_path(dest: &Destination) -> &Path {
    match dest {
        Destination::Dir(p) | Destination::File(p) => p,
    }
}

fn trace_diagnostics(
    cfg: &Cfg,
    text: &str,
    files: &[PathBuf],
    has_img: bool,
    dest: &Destination,
    items: usize,
) {
    eprintln!(
        "clipout [trace] formats: CF_HDROP={}, CF_UNICODETEXT={}, image={}",
        !files.is_empty(),
        !text.is_empty(),
        has_img
    );
    eprintln!(
        "clipout [trace] clipboard: {} text byte(s), {} file(s), {} fenced block(s), truncated_preview={}",
        add_commas(text.len() as i64),
        files.len(),
        items,
        clipboard::is_truncated_preview(text)
    );
    eprintln!(
        "clipout [trace] destination: {} (directory={})",
        dest_path(dest).display(),
        matches!(dest, Destination::Dir(_))
    );
    eprintln!(
        "clipout [trace] flags: --files={} --llm={} --image={} --b64={} --data={} --text={} --names={} --skip-existing={} --dry-run={}",
        cfg.force_files,
        cfg.from_llm,
        cfg.force_image,
        cfg.as_b64,
        cfg.as_data,
        cfg.force_text,
        cfg.names,
        cfg.skip_existing,
        cfg.dry_run
    );
}

fn do_file_drop(cfg: &Cfg, files: &[PathBuf], dest: &Destination) -> i32 {
    // Historical behavior: a file-looking destination is treated as a place to
    // put the copy, so its parent directory is used (cwd when there is none).
    let dest_dir = match dest {
        Destination::Dir(d) => d.clone(),
        Destination::File(f) => {
            let parent = f
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(cwd);
            eprintln!(
                "clipout: '{}' is a file name; pasting into '{}' instead.",
                f.display(),
                parent.display()
            );
            parent
        }
    };
    if !cfg.dry_run {
        if let Err(e) = fs::create_dir_all(&dest_dir) {
            eprintln!("clipout: cannot create '{}': {}", dest_dir.display(), e);
            return 1;
        }
    }

    let base = paths::common_ancestor(files);
    let mut used = HashSet::new();
    let mut stats = paths::CopyStats::default();
    let prefix = if cfg.dry_run { "[dry-run] " } else { "" };
    let (cyan, dim, reset) = color_pair(cfg);
    outln!(
        "{}{} {} item(s) from the clipboard into {}{}",
        dim,
        if cfg.dry_run { "Would paste" } else { "Pasting" },
        files.len(),
        dest_dir.display(),
        reset
    );

    for src in files {
        let rel = paths::display_relative(src, base.as_deref());
        let out = paths::unique_dest(&dest_dir, &rel, &mut used);
        let shown = out.strip_prefix(&dest_dir).unwrap_or(&out);
        match paths::copy_path(src, &out, cfg.skip_existing, cfg.dry_run, &mut stats) {
            Ok(paths::CopyResult::File(bytes)) => {
                outln!(
                    "{}{}{}{} {}({} bytes){}",
                    prefix, cyan, shown.display(), reset, dim, add_commas(bytes as i64), reset
                );
            }
            Ok(paths::CopyResult::Dir) => {
                outln!("{}{}{}{}/", prefix, cyan, shown.display(), reset);
            }
            Ok(paths::CopyResult::SkippedExists) => {
                outln!("skipped (exists): {}", shown.display());
            }
            Ok(paths::CopyResult::SkippedSelf) => {
                outln!("skipped (same file): {}", shown.display());
            }
            Err(e) => {
                // Name both sides: the old message showed only the source, which
                // made it look like clipout was writing into the source folder.
                eprintln!(
                    "clipout: failed to copy '{}' -> '{}': {}",
                    src.display(),
                    out.display(),
                    e
                );
                stats.failures += 1;
            }
        }
    }

    let verb = if cfg.dry_run { "Would copy" } else { "Copied" };
    outln!(
        "{}{} {} file(s), {} dir(s), {} bytes ({} skipped){}",
        dim,
        verb,
        stats.files,
        stats.dirs,
        add_commas(stats.bytes as i64),
        stats.skipped,
        reset
    );
    if stats.failures > 0 { 1 } else { 0 }
}

fn do_llm_extract(cfg: &Cfg, items: &[bundle::Rec], dest: &Destination) -> i32 {
    let base_dir = match dest {
        Destination::Dir(d) => d.clone(),
        Destination::File(f) => f
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(cwd),
    };
    if !cfg.dry_run {
        if let Err(e) = fs::create_dir_all(&base_dir) {
            eprintln!("clipout: cannot create '{}': {}", base_dir.display(), e);
            return 1;
        }
    }

    let mut used = HashSet::new();
    let mut written = Vec::new();
    let mut failures = 0usize;
    let mut skipped = 0usize;
    let (_, dim, reset) = color_pair(cfg);

    for it in items {
        let rel = match paths::safe_relative_path(&it.name) {
            Some(r) => r,
            None => {
                eprintln!("clipout: skipping unsafe file name '{}'", it.name);
                skipped += 1;
                continue;
            }
        };
        let out = paths::unique_dest(&base_dir, &rel, &mut used);
        if cfg.skip_existing && out.exists() {
            outln!("skipped (exists): {}", out.display());
            skipped += 1;
            continue;
        }
        if cfg.dry_run {
            outln!("[dry-run] {}", out.display());
            continue;
        }
        let res = match &it.binary {
            Some(bytes) => write_binary(&out, bytes),
            None => write_text(&out, &it.content),
        };
        match res {
            Ok(()) => {
                outln!("{}", out.display());
                written.push(out);
            }
            Err(e) => {
                eprintln!("clipout: {}: {}", out.display(), e);
                failures += 1;
            }
        }
    }

    let verb = if cfg.dry_run {
        "Would write"
    } else {
        "file(s) written"
    };
    outln!(
        "{}{} {} ({} skipped){}",
        dim,
        verb,
        if cfg.dry_run { items.len() - skipped } else { written.len() },
        skipped,
        reset
    );
    trace_summary(cfg, &written);
    if failures > 0 { 1 } else { 0 }
}

fn do_image(cfg: &Cfg, dest: &Destination) -> i32 {
    if cfg.as_b64 && cfg.as_data {
        eprintln!("clipout: choose either --b64 or --data, not both.");
        return 2;
    }
    if let Some(ref fmt) = cfg.fmt {
        if !imgutil::is_supported_fmt(fmt) {
            eprintln!(
                "clipout: unsupported image format '{}' (expected png, jpg, bmp, gif or tif).",
                fmt
            );
            return 2;
        }
    }

    let path = match dest {
        Destination::File(f) => f.clone(),
        Destination::Dir(d) => {
            let name = if cfg.as_b64 {
                "clipboard.b64.txt".to_string()
            } else if cfg.as_data {
                "clipboard.data.txt".to_string()
            } else {
                format!("clipboard.{}", cfg.fmt.as_deref().unwrap_or("png"))
            };
            d.join(name)
        }
    };
    if cfg.skip_existing && path.exists() {
        outln!("skipped (exists): {}", path.display());
        return 0;
    }

    let mode = if cfg.as_b64 {
        ImgMode::Base64
    } else if cfg.as_data {
        ImgMode::DataUri
    } else {
        ImgMode::Raw
    };
    let (ps_fmt, mime, ext) = imgutil::resolve_format(&path.to_string_lossy(), cfg.fmt.as_deref());
    if cfg.dry_run {
        outln!("[dry-run] Image ({}) -> {}", ext.to_uppercase(), path.display());
        return 0;
    }
    paths::ensure_parent(&path);
    match shim_clipboard_image(mode, &path.to_string_lossy(), ps_fmt, &mime) {
        Ok(()) => {
            outln!("Image written ({}) {}", ext.to_uppercase(), path.display());
            0
        }
        Err(e) => {
            eprintln!("clipout: {}", e);
            1
        }
    }
}

fn do_text(cfg: &Cfg, text: &str, dest: &Destination, truncated: bool) -> i32 {
    match dest {
        Destination::File(f) => {
            if truncated {
                eprintln!(
                    "clipout: refusing to write {}: clipboard is a truncated preview (first 128 bytes only).",
                    f.display()
                );
                return 1;
            }
            if cfg.skip_existing && f.exists() {
                outln!("skipped (exists): {}", f.display());
                return 0;
            }
            if cfg.dry_run {
                outln!("[dry-run] Text -> {}", f.display());
                return 0;
            }
            match write_text(f, text) {
                Ok(()) => {
                    outln!("Text written {}", f.display());
                    0
                }
                Err(e) => {
                    eprintln!("clipout: failed to write {}: {}", f.display(), e);
                    1
                }
            }
        }
        Destination::Dir(_) => {
            // Historical contract: text with a directory destination is echoed
            // to the console instead of being written to an implicit file name.
            if cfg.dry_run {
                outln!("[dry-run] Text -> console ({} bytes)", text.len());
                return 0;
            }
            outln!("\n{}\n", text);
            0
        }
    }
}

/// Show the clipboard without touching the disk.
///
/// This is what a bare `clipout` (no destination, no mode flag) does: list the
/// copied file names, preview an LLM bundle, print plain text, or describe an
/// image. Writing always requires a destination or an explicit mode flag.
fn do_show(cfg: &Cfg, text: &str, files: &[PathBuf], has_img: bool, items: &[bundle::Rec], truncated: bool) -> i32 {
    let (cyan, dim, reset) = color_pair(cfg);
    let mut shown = false;

    if !files.is_empty() {
        let base = paths::common_ancestor(files);
        outln!(
            "{}{} copied file(s) on the clipboard:{}",
            cyan,
            files.len(),
            reset
        );
        for f in files {
            let rel = paths::display_relative(f, base.as_deref());
            let meta = fs::metadata(f);
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let kind = if meta.as_ref().map(|m| m.is_dir()).unwrap_or(false) {
                "dir".to_string()
            } else {
                format!("{} bytes", add_commas(size as i64))
            };
            outln!(
                "  {}{}{} {}({}){}",
                cyan,
                rel.display(),
                reset,
                dim,
                kind,
                reset
            );
        }
        shown = true;
        if !items.is_empty() {
            outln!();
        }
    }

    if !items.is_empty() {
        if files.is_empty() {
            outln!(
                "{}LLM bundle on the clipboard ({} file(s)):{}",
                cyan,
                items.len(),
                reset
            );
        }
        preview_llm_items(cfg, items);
        shown = true;
    } else if files.is_empty() && !text.trim().is_empty() {
        if truncated {
            outln!(
                "{}clipboard holds only a truncated 128-byte preview — no files were attached.{}",
                dim, reset
            );
        }
        outln!("{}", text);
        shown = true;
    }

    if has_img {
        if shown {
            outln!("{}clipboard also contains an image.{}", dim, reset);
        } else {
            outln!("{}clipboard contains an image (no text or files).{}", dim, reset);
            shown = true;
        }
    }

    if !shown {
        eprintln!("clipout: clipboard is empty or contains an unsupported format. Run 'clipout --help'.");
        return 1;
    }

    // Non-destructive hints for the next step.
    outln!();
    if !files.is_empty() {
        outln!(
            "{}nothing was written.{}  Paste these files with {}clipout .\\{} (add --dry-run to preview).",
            dim, reset, cyan, reset
        );
    }
    if !items.is_empty() {
        outln!(
            "{}nothing was written.{}  Extract this bundle with {}clipout --llm{} (or {}clipout --names{} to just list it).",
            dim, reset, cyan, reset, cyan, reset
        );
    }
    if has_img {
        outln!(
            "{}nothing was written.{}  Save the image with {}clipout clipboard.png{}.",
            dim, reset, cyan, reset
        );
    }
    0
}

/// `clipin` only writes the bare file name into a bundle when the file is not
/// under the directory it was run from (`get_relative_name` falls back to
/// `file_name()`), so a bundle can say `main.rs` while `CF_HDROP` still holds
/// the real layout, `src\main.rs`. Reconcile the two so diffs, previews and
/// extraction all see the same relative paths as `--names`.
fn reconcile_bundle_names(mut items: Vec<bundle::Rec>, files: &[PathBuf]) -> Vec<bundle::Rec> {
    if items.is_empty() || files.is_empty() {
        return items;
    }
    let base = paths::common_ancestor(files);
    let candidates: Vec<String> = files
        .iter()
        .map(|f| {
            paths::display_relative(f, base.as_deref())
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    let same_len = candidates.len() == items.len();

    for (idx, it) in items.iter_mut().enumerate() {
        if it.unnamed {
            continue;
        }
        let name = it.name.replace('\\', "/");
        // Only fill in detail that the bundle lost: never downgrade a name that
        // already carries its folder, and never replace with a bare basename.
        if name.contains('/') || candidates.iter().any(|c| *c == name) {
            continue;
        }
        let base_name = name.rsplit('/').next().unwrap_or(&name);
        let matches: Vec<&String> = candidates
            .iter()
            .filter(|c| c.rsplit('/').next() == Some(base_name))
            .collect();
        let chosen = match matches.len() {
            1 => Some(matches[0].clone()),
            // Duplicate basenames: clipin emits in the same order as the file
            // list, so fall back to pairing by position.
            _ if matches.len() > 1 && same_len => candidates.get(idx).cloned(),
            _ => None,
        };
        if let Some(chosen) = chosen {
            if chosen.contains('/') {
                it.name = chosen;
            }
        }
    }
    items
}

fn do_diff(cfg: &Cfg, text: &str, files: &[PathBuf]) -> i32 {
    let items = reconcile_bundle_names(
        bundle::filter_items(bundle::parse_fence(text, &cfg.fence), cfg.include_unnamed),
        files,
    );

    // A copied file on CF_HDROP can be diffed straight against a disk target.
    if items.is_empty() && !files.is_empty() {
        let src = &files[0];
        let bytes = match fs::read(src) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("clipout: cannot read clipboard file '{}': {}", src.display(), e);
                return 1;
            }
        };
        let clip = String::from_utf8_lossy(&bytes).into_owned();
        let target = match &cfg.diff_target {
            Some(p) => resolve_abs(p),
            None => cwd().join(src.file_name().unwrap_or_default()),
        };
        let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
        diff::unified_diff(cfg, &name, false, &clip, &target, 100);
        return 0;
    }

    let target_is_file = match &cfg.diff_target {
        Some(p) => !paths::is_dir_hint(p) && !resolve_abs(p).is_dir(),
        None => false,
    };

    if target_is_file {
        let p = cfg.diff_target.as_ref().unwrap();
        let target = resolve_abs(p);
        let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
        diff::unified_diff(cfg, &name, false, text, &target, 100);
        return 0;
    }

    let base_dir: PathBuf = match &cfg.diff_target {
        Some(p) => {
            let pb = resolve_abs(p);
            if pb.is_dir() {
                pb
            } else {
                match pb.parent() {
                    Some(par) if !par.as_os_str().is_empty() => par.to_path_buf(),
                    _ => cwd(),
                }
            }
        }
        None => cwd(),
    };

    let mut diffed = 0usize;
    for (idx, it) in items.iter().enumerate() {
        let rel = match paths::safe_relative_path(&it.name) {
            Some(r) => r,
            None => continue,
        };
        let disk_path = base_dir.join(&rel);
        let clip = match &it.binary {
            Some(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            None => it.content.clone(),
        };
        if idx > 0 {
            outln!();
        }
        // Diff headers use forward slashes, like git.
        let shown = rel.to_string_lossy().replace('\\', "/");
        diff::unified_diff(cfg, &shown, it.unnamed, &clip, &disk_path, 100);
        diffed += 1;
    }
    if diffed > 0 {
        0
    } else {
        eprintln!("clipout /diff requires a target file when clipboard is plain text.");
        1
    }
}

fn run() -> i32 {
    let cfg = config::parse();

    if cfg.help {
        print!("{}", help_text(cfg.color()));
        return 0;
    }
    if !cfg.unknown.is_empty() {
        // The original parser ignored unknown arguments; warn instead of
        // failing so existing scripts keep working.
        eprintln!(
            "clipout: ignoring unrecognized argument(s): {} (see 'clipout --help')",
            cfg.unknown.join(", ")
        );
    }
    if cfg.fence.is_empty() {
        eprintln!("clipout: --fence: cannot be empty.");
        return 2;
    }

    // One clipboard session for both text and files so dual-format payloads
    // from clipin are always consistent.
    let (text, files) = clipboard::snapshot();
    let has_img = clipboard::has_image();
    let truncated = clipboard::is_truncated_preview(&text);
    let cwd = cwd();
    let dest = paths::resolve_destination(cfg.positional.as_deref(), &cwd);
    let items = reconcile_bundle_names(
        bundle::filter_items(bundle::parse_fence(&text, &cfg.fence), cfg.include_unnamed),
        &files,
    );

    if cfg.trace {
        trace_diagnostics(&cfg, &text, &files, has_img, &dest, items.len());
    }

    if cfg.names {
        return print_clipboard_names(&cfg, &text, &files);
    }
    if cfg.preview {
        let all = bundle::filter_items(bundle::parse_fence(&text, &cfg.fence), true);
        if all.is_empty() {
            eprintln!("clipout: --preview: no fenced file blocks found in clipboard text.");
            return 1;
        }
        preview_llm_items(&cfg, &all);
        return 0;
    }
    if cfg.view {
        if !text.trim().is_empty() {
            outln!("{}", text);
        } else if !files.is_empty() {
            return print_clipboard_names(&cfg, &text, &files);
        } else if has_img {
            outln!("(clipboard image — no text)");
        } else {
            outln!("(clipboard is empty)");
        }
        return 0;
    }
    if cfg.diff {
        return do_diff(&cfg, &text, &files);
    }

    let explicit_mode = cfg.force_files
        || cfg.force_image
        || cfg.as_b64
        || cfg.as_data
        || cfg.from_llm
        || cfg.force_text;
    let wants_write = cfg.positional.is_some() || explicit_mode;

    if cfg.force_files {
        if files.is_empty() {
            eprintln!("clipout: --files: clipboard contains no copied files; ignoring the flag.");
        } else {
            return do_file_drop(&cfg, &files, &dest);
        }
    }
    if cfg.force_image || cfg.as_b64 || cfg.as_data {
        if !has_img {
            eprintln!("clipout: clipboard does not contain an image.");
            return 1;
        }
        return do_image(&cfg, &dest);
    }
    if cfg.from_llm {
        if truncated && files.is_empty() {
            eprintln!(
                "clipout: refusing to extract a truncated 128-byte preview; the full files are not on the clipboard."
            );
            return 1;
        }
        if truncated && !files.is_empty() {
            eprintln!(
                "clipout: clipboard text is a truncated preview; use 'clipout .\\' or --files to paste the full copied files."
            );
            return 1;
        }
        if items.is_empty() {
            eprintln!("clipout: --llm: no fenced file blocks found in clipboard text.");
            return 1;
        }
        if matches!(dest, Destination::Dir(_)) {
            outln!(
                "{}Extracting {} file(s) from the LLM bundle into {}{}",
                color_pair(&cfg).1,
                items.len(),
                dest_path(&dest).display(),
                color_pair(&cfg).2
            );
        }
        return do_llm_extract(&cfg, &items, &dest);
    }
    if cfg.force_text {
        if text.trim().is_empty() {
            eprintln!("clipout: --text: clipboard contains no text.");
            return 1;
        }
        return do_text(&cfg, &text, &dest, truncated);
    }

    // No destination and no explicit mode: show the clipboard, never write.
    if !wants_write {
        return do_show(&cfg, &text, &files, has_img, &items, truncated);
    }

    // A destination or an explicit mode was given, so writing is expected.
    // Precedence follows the historical contract: copied files first, then an
    // image for image destinations, then text (bundles need --llm to extract).
    if !files.is_empty() {
        return do_file_drop(&cfg, &files, &dest);
    }
    if has_img && matches!(dest, Destination::File(_)) {
        return do_image(&cfg, &dest);
    }
    if !text.trim().is_empty() {
        return do_text(&cfg, &text, &dest, truncated);
    }
    if has_img {
        // Directory destination: synthesize clipboard.png, as documented.
        return do_image(&cfg, &dest);
    }

    eprintln!("clipout: clipboard is empty or contains an unsupported format. Run 'clipout --help'.");
    1
}

fn main() {
    process::exit(run());
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::parse_argv;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn names_list_is_paths_only_without_sizes() {
        let cfg = parse_argv(&args(&["--names"]));
        let files = vec![
            PathBuf::from("/repo/src/main.rs"),
            PathBuf::from("/repo/LICENSE"),
        ];
        let bundle = "src/main.rs\n```rust\nfn main() {}\n```\n\ndocs/guide.md\n```md\n# hi\n```\n";
        let names = clipboard_name_list(&cfg, bundle, &files);
        assert_eq!(names, vec!["src/main.rs", "LICENSE", "docs/guide.md"]);
        // Nothing but the path itself: no byte counts, no headers, no markers.
        for n in &names {
            assert!(!n.contains("bytes"), "unexpected annotation in {:?}", n);
            assert!(!n.contains('('), "unexpected annotation in {:?}", n);
        }
    }

    fn rec(name: &str) -> bundle::Rec {
        bundle::Rec {
            name: name.to_string(),
            content: String::new(),
            unnamed: false,
            binary: None,
        }
    }

    #[test]
    fn bundle_names_recover_the_real_layout_from_the_file_drop() {
        // clipin emits `main.rs` when it runs outside the repo, but CF_HDROP
        // still knows the file lived in `src/`.
        let files = vec![
            PathBuf::from("/repo/Cargo.lock"),
            PathBuf::from("/repo/src/main.rs"),
        ];
        let items = reconcile_bundle_names(vec![rec("main.rs"), rec("Cargo.lock")], &files);
        assert_eq!(items[0].name, "src/main.rs");
        assert_eq!(items[1].name, "Cargo.lock");
    }

    #[test]
    fn bundle_names_already_correct_are_left_alone() {
        let files = vec![PathBuf::from("/repo/src/main.rs")];
        let items = reconcile_bundle_names(vec![rec("src/main.rs")], &files);
        assert_eq!(items[0].name, "src/main.rs");
        // No file-drop (plain LLM reply): nothing to recover.
        let items = reconcile_bundle_names(vec![rec("main.rs")], &[]);
        assert_eq!(items[0].name, "main.rs");
    }

    #[test]
    fn duplicate_basenames_pair_by_position() {
        let files = vec![
            PathBuf::from("/repo/a/main.rs"),
            PathBuf::from("/repo/b/main.rs"),
        ];
        let items = reconcile_bundle_names(vec![rec("main.rs"), rec("main.rs")], &files);
        assert_eq!(items[0].name, "a/main.rs");
        assert_eq!(items[1].name, "b/main.rs");
    }

    #[test]
    fn names_list_prefers_the_folder_qualified_name() {
        let cfg = parse_argv(&args(&["--names"]));
        // A single dropped file only yields its basename, but the bundle knows
        // it lived in src/.
        let files = vec![PathBuf::from("/repo/src/main.rs")];
        let names = clipboard_name_list(&cfg, "src/main.rs\n```rust\nfn main() {}\n```\n", &files);
        assert_eq!(names, vec!["src/main.rs"]);
    }

    #[test]
    fn names_list_skips_untitled_blocks() {
        let cfg = parse_argv(&args(&["--names"]));
        let names = clipboard_name_list(&cfg, "```\nnot a file\n```\n", &[]);
        assert!(names.is_empty(), "untitled block should not be listed: {:?}", names);
    }
}
