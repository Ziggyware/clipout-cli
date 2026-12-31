//! Destination resolution, safe relative paths, and recursive file copying.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    Dir(PathBuf),
    File(PathBuf),
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CopyStats {
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
    pub skipped: usize,
    pub failures: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyResult {
    File(u64),
    Dir,
    SkippedExists,
    SkippedSelf,
}

pub fn is_dir_hint(s: &str) -> bool {
    s.ends_with('/') || s.ends_with('\\')
}

/// Drop trailing separators so `out\`, `out/` and `out` all name the same
/// directory. Roots (`/`, `\\`, `C:\`) are returned unchanged.
/// Remove `.` components, collapse `..` lexically, and drop trailing
/// separators, so `C:\dev\test\.\test.txt` prints as
/// `C:\dev\test\test.txt`. Roots (`/`, `\`, `C:\`) are preserved.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    let mut has_root = false;
    for c in path.components() {
        match c {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => {
                has_root = true;
                out.push(Component::RootDir.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() && !has_root {
                    out.push("..");
                }
            }
            Component::Normal(n) => out.push(n),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

pub fn trim_trailing_separators(raw: &str) -> &str {
    let trimmed = raw.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed.ends_with(':') {
        raw
    } else {
        trimmed
    }
}

/// A trailing separator or an existing directory means "paste into directory";
/// a missing path without a separator is treated as a file path.
pub fn resolve_destination(positional: Option<&str>, cwd: &Path) -> Destination {
    match positional {
        None => Destination::Dir(normalize_path(cwd)),
        Some(raw) => {
            let cleaned = trim_trailing_separators(raw);
            let p = PathBuf::from(cleaned);
            let abs = normalize_path(&if p.is_absolute() { p } else { cwd.join(p) });
            if is_dir_hint(raw) || raw == "." || raw == ".." || abs.is_dir() {
                Destination::Dir(abs)
            } else {
                Destination::File(abs)
            }
        }
    }
}

pub fn ensure_parent(path: &Path) {
    if let Some(p) = path.parent() {
        if !p.as_os_str().is_empty() && !p.is_dir() {
            let _ = fs::create_dir_all(p);
        }
    }
}

fn is_reserved_name(part: &str) -> bool {
    let upper = part.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    if matches!(stem, "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit()
}

/// Validate a filename (possibly with subdirectories) coming from clipboard
/// text. Returns None for absolute paths, `..` traversal, drive letters,
/// invalid Windows characters, and reserved device names.
pub fn safe_relative_path(name: &str) -> Option<PathBuf> {
    let normalized = name.replace('\\', "/");
    if normalized.is_empty() || normalized.len() > 4096 {
        return None;
    }
    if normalized.starts_with('/') || normalized.contains('\0') || normalized.contains(':') {
        return None;
    }
    if normalized
        .chars()
        .any(|c| (c as u32) < 0x20 || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return None;
    }

    let mut out = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        let cleaned = part.trim_end_matches(['.', ' ']);
        if cleaned.is_empty() || is_reserved_name(cleaned) {
            return None;
        }
        out.push(cleaned);
    }
    Some(out)
}

/// Longest common directory prefix of a set of paths, used to keep a sensible
/// folder layout when copying multi-directory file-drops.
pub fn common_ancestor(paths: &[PathBuf]) -> Option<PathBuf> {
    let first = paths.first()?;
    let mut base: Vec<OsString> = first
        .components()
        .map(|c| c.as_os_str().to_os_string())
        .collect();

    for p in &paths[1..] {
        let mut keep = 0usize;
        for (a, b) in base.iter().zip(p.components()) {
            if a != b.as_os_str() {
                break;
            }
            keep += 1;
        }
        base.truncate(keep);
        if base.is_empty() {
            return None;
        }
    }
    if base.is_empty() {
        None
    } else {
        let mut out = PathBuf::new();
        for c in base {
            out.push(c);
        }
        Some(out)
    }
}

/// Path to display relative to `base`; falls back to the bare file name so an
/// absolute source path can never be joined onto a destination directory.
pub fn display_relative(path: &Path, base: Option<&Path>) -> PathBuf {
    base.and_then(|b| path.strip_prefix(b).ok())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            PathBuf::from(path.file_name().unwrap_or_else(|| path.as_os_str()))
        })
}

/// Resolve duplicate output paths within a single operation by adding " (2)",
/// " (3)", ... before the extension.
pub fn unique_dest(dir: &Path, rel: &Path, used: &mut HashSet<PathBuf>) -> PathBuf {
    let candidate = dir.join(rel);
    if used.insert(candidate.clone()) {
        return candidate;
    }
    for n in 2..10_000 {
        let renamed = match rel.file_name().and_then(|f| f.to_str()) {
            Some(name) => {
                let p = Path::new(name);
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
                let ext = p.extension().and_then(|s| s.to_str());
                let file_name = match ext {
                    Some(e) => format!("{} ({}).{}", stem, n, e),
                    None => format!("{} ({})", stem, n),
                };
                match rel.parent() {
                    Some(par) if !par.as_os_str().is_empty() => par.join(file_name),
                    _ => PathBuf::from(file_name),
                }
            }
            None => continue,
        };
        let c = dir.join(renamed);
        if used.insert(c.clone()) {
            return c;
        }
    }
    candidate
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Copy a file or directory tree, never copying a path onto itself or
/// recursing into a destination located inside the source tree.
pub fn copy_path(
    src: &Path,
    out: &Path,
    skip_existing: bool,
    dry_run: bool,
    stats: &mut CopyStats,
) -> Result<CopyResult, String> {
    if same_file(src, out) {
        stats.skipped += 1;
        return Ok(CopyResult::SkippedSelf);
    }
    if out.exists() && skip_existing {
        stats.skipped += 1;
        return Ok(CopyResult::SkippedExists);
    }

    if src.is_dir() {
        if let Ok(csrc) = fs::canonicalize(src) {
            if let Some(parent) = out.parent() {
                if let Ok(cpar) = fs::canonicalize(parent) {
                    if cpar.starts_with(&csrc) {
                        return Err("destination is inside the source directory".into());
                    }
                }
            }
        }
        if !dry_run {
            fs::create_dir_all(out).map_err(|e| format!("create directory: {}", e))?;
        }
        stats.dirs += 1;
        let entries = fs::read_dir(src).map_err(|e| format!("read directory: {}", e))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("read directory entry: {}", e))?;
            copy_path(
                &entry.path(),
                &out.join(entry.file_name()),
                skip_existing,
                dry_run,
                stats,
            )?;
        }
        Ok(CopyResult::Dir)
    } else {
        if !src.exists() {
            return Err("source no longer exists (was it moved or deleted since it was copied?)".into());
        }
        let bytes = if dry_run {
            fs::metadata(src).map(|m| m.len()).unwrap_or(0)
        } else {
            // Nested clipboard entries (e.g. `src\main.rs`) need their parent
            // directory created before the copy, otherwise fs::copy fails with
            // "The system cannot find the path specified" (os error 3).
            ensure_parent(out);
            fs::copy(src, out).map_err(|e| format!("copy: {}", e))?
        };
        stats.files += 1;
        stats.bytes += bytes;
        Ok(CopyResult::File(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_relative_path_accepts_normal_paths() {
        assert_eq!(safe_relative_path("src/main.rs"), Some(PathBuf::from("src/main.rs")));
        assert_eq!(safe_relative_path("dir\\sub\\file.txt"), Some(PathBuf::from("dir/sub/file.txt")));
        assert_eq!(safe_relative_path(".gitignore"), Some(PathBuf::from(".gitignore")));
    }

    #[test]
    fn safe_relative_path_rejects_traversal_and_device_names() {
        assert_eq!(safe_relative_path("../secret.txt"), None);
        assert_eq!(safe_relative_path("..\\secret.txt"), None);
        assert_eq!(safe_relative_path("a/../b.txt"), None);
        assert_eq!(safe_relative_path("/etc/passwd"), None);
        assert_eq!(safe_relative_path("C:\\Windows\\win.ini"), None);
        assert_eq!(safe_relative_path("CON"), None);
        assert_eq!(safe_relative_path("src/NUL.txt"), None);
        assert_eq!(safe_relative_path("a:b.txt"), None);
    }

    #[test]
    fn normalizes_dot_and_parent_components() {
        // Backslashes are ordinary characters on Unix hosts, so the
        // Windows-style assertion only runs there.
        #[cfg(windows)]
        assert_eq!(
            normalize_path(Path::new("C:\\dev\\test\\.\\test.txt")),
            PathBuf::from("C:\\dev\\test\\test.txt")
        );
        assert_eq!(
            normalize_path(Path::new("/tmp/work/./out/../out/x")),
            PathBuf::from("/tmp/work/out/x")
        );
        assert_eq!(normalize_path(Path::new("/")), PathBuf::from("/"));
        assert_eq!(normalize_path(Path::new(".")), PathBuf::from("."));

        let cwd = Path::new("/tmp/work");
        assert_eq!(
            resolve_destination(Some("."), cwd),
            Destination::Dir(PathBuf::from("/tmp/work"))
        );
        assert_eq!(
            resolve_destination(Some(".."), cwd),
            Destination::Dir(PathBuf::from("/tmp"))
        );
        assert_eq!(
            resolve_destination(Some("./test.txt"), cwd),
            Destination::File(PathBuf::from("/tmp/work/test.txt"))
        );
    }

    #[test]
    fn nested_entries_get_their_parent_directories_created() {
        let root = std::env::temp_dir().join(format!("clipout-copy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let src = root.join("src-tree");
        fs::create_dir_all(src.join("src")).unwrap();
        fs::create_dir_all(src.join(".termed")).unwrap();
        fs::write(src.join("Cargo.lock"), b"lock").unwrap();
        fs::write(src.join("src").join("main.rs"), b"fn main() {}").unwrap();
        fs::write(src.join(".termed").join("settings.json"), b"{}").unwrap();

        let dest = root.join("dest");
        fs::create_dir_all(&dest).unwrap();

        let files = vec![
            src.join("Cargo.lock"),
            src.join("src").join("main.rs"),
            src.join(".termed").join("settings.json"),
        ];
        let base = common_ancestor(&files).unwrap();
        assert_eq!(base, src);

        let mut stats = CopyStats::default();
        let mut used = HashSet::new();
        for f in &files {
            let rel = display_relative(f, Some(&base));
            let out = unique_dest(&dest, &rel, &mut used);
            copy_path(f, &out, false, false, &mut stats).expect("nested copy should succeed");
        }

        assert_eq!(stats.failures, 0);
        assert_eq!(stats.files, 3);
        assert_eq!(fs::read(dest.join("src").join("main.rs")).unwrap(), b"fn main() {}");
        assert_eq!(
            fs::read(dest.join(".termed").join("settings.json")).unwrap(),
            b"{}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_source_reports_a_clear_error() {
        let mut stats = CopyStats::default();
        let err = copy_path(
            Path::new("/nonexistent/definitely-missing-file"),
            Path::new("/tmp/clipout-missing-dest-file"),
            false,
            false,
            &mut stats,
        )
        .unwrap_err();
        assert!(err.contains("no longer exists"), "unexpected error: {}", err);
    }

    #[test]
    fn trailing_separators_collapse_to_one_directory() {
        assert_eq!(trim_trailing_separators("out\\"), "out");
        assert_eq!(trim_trailing_separators("out/"), "out");
        assert_eq!(trim_trailing_separators("C:\\out\\"), "C:\\out");
        assert_eq!(trim_trailing_separators("/"), "/");
        assert_eq!(trim_trailing_separators("C:\\"), "C:\\");

        let cwd = Path::new("/tmp/work");
        assert_eq!(
            resolve_destination(Some("out\\"), cwd),
            Destination::Dir(PathBuf::from("/tmp/work/out"))
        );
        assert_eq!(
            resolve_destination(Some("out"), cwd),
            Destination::File(PathBuf::from("/tmp/work/out"))
        );
    }

    #[test]
    fn common_ancestor_handles_different_folders() {
        let a = PathBuf::from("work").join("proj").join("src").join("main.rs");
        let b = PathBuf::from("work").join("proj").join("README.md");
        let c = PathBuf::from("work").join("other").join("notes.txt");
        assert_eq!(common_ancestor(&[a.clone(), b.clone()]), Some(PathBuf::from("work").join("proj")));
        assert_eq!(common_ancestor(&[a, c]), Some(PathBuf::from("work")));
    }

    #[test]
    fn unique_dest_disambiguates_duplicates() {
        let mut used = HashSet::new();
        let dir = PathBuf::from("out");
        let rel = PathBuf::from("a.txt");
        assert_eq!(unique_dest(&dir, &rel, &mut used), PathBuf::from("out/a.txt"));
        assert_eq!(unique_dest(&dir, &rel, &mut used), PathBuf::from("out/a (2).txt"));
        assert_eq!(unique_dest(&dir, &rel, &mut used), PathBuf::from("out/a (3).txt"));
    }

    #[test]
    fn destination_respects_trailing_separator() {
        let cwd = PathBuf::from("work");
        let expected = cwd.join("out").to_string_lossy().into_owned();
        for hint in &["out/", "out\\"] {
            match resolve_destination(Some(hint), &cwd) {
                Destination::Dir(d) => {
                    assert_eq!(d.to_string_lossy().trim_end_matches(['/', '\\']), expected);
                }
                other => panic!("expected directory for {:?}, got {:?}", hint, other),
            }
        }
        assert_eq!(
            resolve_destination(Some("notes.txt"), &cwd),
            Destination::File(cwd.join("notes.txt"))
        );
    }
}
