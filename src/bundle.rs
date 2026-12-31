//! Parsing of LLM fenced-block bundles (clipin / clipout / chat assistants).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rec {
    pub name: String,
    pub content: String,
    pub unnamed: bool,
    /// Decoded bytes for ` ```base64 ` blocks (images, PDFs, binary files).
    pub binary: Option<Vec<u8>>,
}

pub fn filter_items(items: Vec<Rec>, include_unnamed: bool) -> Vec<Rec> {
    if include_unnamed {
        return items;
    }
    items.into_iter().filter(|it| !it.unnamed).collect()
}

fn marker_trim(s: &str) -> &str {
    s.trim_matches(|c| {
        matches!(c, '*' | '_' | '(' | ')' | '-' | '+' | '~' | '[' | ']' | '`' | ':')
    })
    .trim()
}

fn strip_number_prefix(s: &str) -> &str {
    let mut out = s.trim_start();
    loop {
        let digits = out.len() - out.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 {
            break;
        }
        let rest = &out[digits..];
        let after = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')'));
        match after {
            Some(r) if r.starts_with(|c: char| c.is_whitespace()) => {
                out = r.trim_start();
            }
            _ => break,
        }
    }
    out
}

/// Common files that legitimately have no extension. `clipin` writes the bare
/// file name on its own line before the fence (`LICENSE` + "```txt"), so these
/// must be recognised as names rather than treated as prose.
const EXTENSIONLESS_NAMES: &[&str] = &[
    "license", "licence", "licenses", "copying", "copyright", "notice", "readme",
    "changelog", "changes", "history", "authors", "contributors", "maintainers",
    "install", "version", "todo", "dockerfile", "makefile", "jenkinsfile",
    "gemfile", "rakefile", "procfile", "vagrantfile", "justfile", "brewfile",
    "cmakelists", "build", "workspace", "codeowners", "editorconfig", "nvmrc",
    "gitignore", "gitattributes", "gitmodules", "npmignore", "dockerignore",
    "env", "flaskenv", "htaccess",
];

/// True for a bare token that is a plausible extensionless file name: either one
/// of the well-known names above, or an all-caps token such as `LICENSE`,
/// `NOTICE`, `COPYING` or `THIRD-PARTY-NOTICES`.
fn is_extensionless_filename(part: &str) -> bool {
    if part.is_empty() || part.len() > 64 {
        return false;
    }
    if !part
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return false;
    }
    let lower = part.to_ascii_lowercase();
    if EXTENSIONLESS_NAMES.contains(&lower.as_str()) {
        return true;
    }
    // Upper-case shouty names (LICENSE, NOTICE, THIRD-PARTY-NOTICES); require at
    // least one letter so bare counts/numbers are not treated as file names.
    part.len() >= 3
        && part.chars().any(|c| c.is_ascii_uppercase())
        && part
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

fn is_valid_path_token(s: &str) -> bool {
    if s.is_empty() || s.len() > 160 || s.contains(char::is_whitespace) {
        return false;
    }
    if s.contains("://") || s.starts_with("--") {
        return false;
    }
    if s.chars().any(|c| {
        matches!(
            c,
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '`' | '\'' | ';' | ',' | '!' | '[' | ']' | '(' | ')' | '{' | '}'
        )
    }) {
        return false;
    }
    if s.ends_with('.') || s.ends_with('/') || s.ends_with('\\') {
        return false;
    }

    let has_sep = s.contains('/') || s.contains('\\');
    let file_part = s.rsplit(['/', '\\']).next().unwrap_or(s);

    if let Some(dot_pos) = file_part.rfind('.') {
        let ext = &file_part[dot_pos + 1..];
        let valid_ext = !ext.is_empty()
            && ext.len() <= 12
            && ext
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'));
        if !valid_ext {
            return false;
        }
        let stem = &file_part[..dot_pos];
        if stem.is_empty() && !file_part.starts_with('.') {
            return false;
        }
        true
    } else {
        is_extensionless_filename(file_part)
            || (has_sep
                && file_part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
    }
}

/// A bare filename/path line with spaces (e.g. `my folder/my file.txt`),
/// distinguished from prose by requiring a plausible file extension and no
/// punctuation that signals a description.
fn is_valid_spaced_path(s: &str) -> bool {
    if s.is_empty() || s.len() > 160 || !s.contains(char::is_whitespace) {
        return false;
    }
    if s.contains("://") || s.starts_with("--") || s.ends_with(['.', '/', '\\', ' ']) {
        return false;
    }
    if s.chars().any(|c| {
        matches!(
            c,
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '`' | '\'' | ';' | ',' | '!' | '[' | ']' | '(' | ')' | '{' | '}'
        )
    }) {
        return false;
    }
    let file_part = s.rsplit(['/', '\\']).next().unwrap_or(s);
    match file_part.rfind('.') {
        Some(dot) if dot > 0 => {
            let ext = &file_part[dot + 1..];
            !ext.is_empty()
                && ext.len() <= 12
                && ext.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
        }
        _ => {
            let has_sep = s.contains('/') || s.contains('\\');
            let prefix = &s[..s.len() - file_part.len()];
            has_sep && !prefix.trim().is_empty() && is_extensionless_filename(file_part)
        }
    }
}

fn extract_filename_from_line(raw_line: &str) -> Option<String> {
    let mut cleaned = raw_line.trim();
    if cleaned.is_empty() || cleaned.starts_with("symbols:") || cleaned.starts_with("- ") {
        return None;
    }

    if cleaned.chars().all(|c| matches!(c, '-' | '*' | '_' | ' ')) && cleaned.len() >= 3 {
        return None;
    }

    loop {
        let prev = cleaned;
        cleaned = cleaned
            .trim_start_matches('#')
            .trim_start_matches("//")
            .trim_start_matches("<!--")
            .trim_start_matches("/*")
            .trim_end_matches("-->")
            .trim_end_matches("*/")
            .trim();

        let lower = cleaned.to_ascii_lowercase();
        if lower.starts_with("file:") {
            cleaned = cleaned[5..].trim_start_matches(':').trim();
        }

        if cleaned == prev {
            break;
        }
    }

    if let Some((lhs, rhs)) = cleaned.split_once(':') {
        let rhs_clean = marker_trim(strip_number_prefix(marker_trim(rhs)));
        if !rhs_clean.is_empty() && is_valid_path_token(rhs_clean) {
            return Some(rhs_clean.to_string());
        }
        let lhs_clean = marker_trim(strip_number_prefix(marker_trim(lhs)));
        if rhs.trim().is_empty() && is_valid_path_token(lhs_clean) {
            return Some(lhs_clean.to_string());
        }
    }

    let cleaned = marker_trim(cleaned);
    let cleaned = marker_trim(strip_number_prefix(cleaned));

    if is_valid_spaced_path(cleaned) {
        return Some(cleaned.to_string());
    }
    for sep in [" - ", " — ", " – ", " ("] {
        if let Some((left, _)) = cleaned.split_once(sep) {
            if is_valid_spaced_path(left.trim()) {
                return Some(left.trim().to_string());
            }
        }
    }

    if !cleaned.contains(char::is_whitespace) {
        if is_valid_path_token(cleaned) {
            return Some(cleaned.to_string());
        }
        return None;
    }

    if let Some(space_idx) = cleaned.find(char::is_whitespace) {
        let first_word = marker_trim(&cleaned[..space_idx]);
        let rest = cleaned[space_idx..].trim_start();

        let has_desc_separator = rest.starts_with('-')
            || rest.starts_with('—')
            || rest.starts_with('–')
            || rest.starts_with('(')
            || rest.starts_with(':');

        if has_desc_separator && is_valid_path_token(first_word) {
            return Some(first_word.to_string());
        }
    }

    None
}

/// Manifest rows, symbol indexes, headings and comments sit between the
/// filename and the opening fence in `clipin` bundles — skip them when walking
/// backwards to find the file's name.
fn skip_pre_fence_line(raw: &str) -> bool {
    let t = raw.trim();
    t.is_empty()
        || t.starts_with("symbols:")
        || t.starts_with("# clipin bundle")
        || t.starts_with("## omitted")
        || t.starts_with("files:")
        || t.starts_with("- ")
        || t.starts_with("```")
        || t.starts_with("~~~")
}

pub fn find_filename_before_block(lines: &[&str], fence_index: usize) -> Option<String> {
    let mut k = fence_index;
    while k > 0 {
        k -= 1;
        let raw = lines[k].trim();
        if raw.starts_with("```") || raw.starts_with("~~~") {
            break;
        }
        if skip_pre_fence_line(raw) {
            continue;
        }
        return extract_filename_from_line(raw);
    }
    None
}

/// Split a line into the leading run of `ch` and the remainder, using char
/// counts so multi-byte custom fence characters cannot panic on slicing.
fn split_fence_run(line: &str, ch: char) -> (usize, &str) {
    let mut it = line.chars();
    let mut n = 0usize;
    for c in it.by_ref() {
        if c == ch {
            n += 1;
        } else {
            break;
        }
    }
    (n, it.as_str().trim())
}

fn b64_val(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some((c - b'A') as u32),
        b'a'..=b'z' => Some((c - b'a') as u32 + 26),
        b'0'..=b'9' => Some((c - b'0') as u32 + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let cleaned: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Some(Vec::new());
    }
    if cleaned.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(cleaned.len() / 4 * 3);
    let mut i = 0usize;
    while i < cleaned.len() {
        let a = b64_val(cleaned[i])?;
        let b = b64_val(cleaned[i + 1])?;
        let c_padded = cleaned[i + 2] == b'=';
        let d_padded = cleaned[i + 3] == b'=';
        if (c_padded && !d_padded) || (d_padded && i + 4 != cleaned.len()) {
            return None;
        }
        let c = if c_padded { 0 } else { b64_val(cleaned[i + 2])? };
        let d = if d_padded { 0 } else { b64_val(cleaned[i + 3])? };
        let triple = (a << 18) | (b << 12) | (c << 6) | d;
        out.push((triple >> 16) as u8);
        if !c_padded {
            out.push((triple >> 8) as u8);
        }
        if !d_padded {
            out.push(triple as u8);
        }
        i += 4;
    }
    Some(out)
}

pub fn parse_fence(text: &str, fence: &str) -> Vec<Rec> {
    if fence.is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();

    let fence_char = fence.chars().next().unwrap_or('`');

    let mut items = Vec::new();
    let mut in_block = false;
    let mut start = 0usize;
    let mut name = String::new();
    let mut is_unnamed = false;
    let mut is_b64 = false;
    let mut b64_marker = false;
    let mut open_len = 0usize;
    let mut i = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();

        if !in_block && trimmed.starts_with(fence) {
            let (run, info_str) = split_fence_run(trimmed, fence_char);
            in_block = true;
            open_len = run;
            is_b64 = info_str
                .split_whitespace()
                .next()
                .map_or(false, |w| w.eq_ignore_ascii_case("base64"));

            let info_filename = info_str
                .split_once(':')
                .map(|(_, rhs)| rhs.trim())
                .or_else(|| {
                    info_str
                        .split_whitespace()
                        .find(|t| t.contains('/') || t.contains('\\') || t.contains('.'))
                })
                .and_then(extract_filename_from_line);

            let filename = info_filename.or_else(|| find_filename_before_block(&lines, i));
            let mut n = filename.unwrap_or_default();
            let default_ext = if is_b64 { "bin" } else { "txt" };

            if n.is_empty() {
                if i + 1 < lines.len() {
                    let mut can = lines[i + 1].trim().to_string();
                    can = can
                        .trim_start_matches("//")
                        .trim_start_matches('#')
                        .trim()
                        .replace('`', "")
                        .trim_end_matches(':')
                        .trim()
                        .to_string();
                    can = strip_number_prefix(&can).trim().to_string();

                    if is_valid_path_token(&can) {
                        n = can;
                        is_unnamed = false;
                        start = i + 2;
                    } else {
                        n = format!("file_{}.{}", items.len(), default_ext);
                        is_unnamed = true;
                        start = i + 1;
                    }
                } else {
                    n = format!("file_{}.{}", items.len(), default_ext);
                    is_unnamed = true;
                    start = i + 1;
                }
            } else {
                is_unnamed = false;
                start = i + 1;
            }

            // clipin emits "base64" on its own line after the opening fence.
            if start < lines.len() && lines[start].trim().eq_ignore_ascii_case("base64") {
                is_b64 = true;
                b64_marker = true;
                start += 1;
            }

            name = n;
            i += 1;
            continue;
        }

        if in_block {
            let (run, rest) = split_fence_run(trimmed, fence_char);
            let is_pure_close = run > 0 && run >= open_len && rest.is_empty();
            if is_pure_close {
                let body = lines[start..i].join("\r\n");
                let raw_content = if b64_marker {
                    format!("base64\r\n{}", body)
                } else {
                    body.clone()
                };
                let (content, binary) = if is_b64 {
                    match decode_base64(&body) {
                        Some(bytes) => (String::new(), Some(bytes)),
                        None => (raw_content, None),
                    }
                } else {
                    (raw_content, None)
                };
                items.push(Rec {
                    name: name.clone(),
                    content,
                    unnamed: is_unnamed,
                    binary,
                });
                in_block = false;
            }
        }

        i += 1;
    }

    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_numbered_list_prefixes() {
        assert_eq!(strip_number_prefix("1. path/filename"), "path/filename");
        assert_eq!(strip_number_prefix("2) path/filename.rs"), "path/filename.rs");
        assert_eq!(strip_number_prefix("12. src/main.rs"), "src/main.rs");
        assert_eq!(strip_number_prefix("1. 2. nested/path.rs"), "nested/path.rs");
    }

    #[test]
    fn keeps_paths_that_look_like_numbers() {
        assert_eq!(strip_number_prefix("3.14/pi.txt"), "3.14/pi.txt");
        assert_eq!(strip_number_prefix("2024/report.pdf"), "2024/report.pdf");
        assert_eq!(strip_number_prefix("1.5 release notes.md"), "1.5 release notes.md");
    }

    fn parse(text: &str) -> Vec<Rec> {
        parse_fence(text, "```")
    }

    #[test]
    fn numbered_filename_line_before_fence() {
        let text = "1. path/filename.rs\n```rust\nfn main() {}\n```\n";
        let items = parse(text);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "path/filename.rs");
        assert_eq!(items[0].content, "fn main() {}");
        assert!(!items[0].unnamed);
    }

    #[test]
    fn filter_items_drops_unnamed_by_default_and_keeps_when_forced() {
        let text = "Cargo.toml\n```toml\n[package]\n```\n\nBuild and run:\n```powershell\ncargo build\n```\n";
        let raw = parse(text);
        assert_eq!(raw.len(), 2);
        assert!(!raw[0].unnamed);
        assert!(raw[1].unnamed);

        let default_filtered = filter_items(raw.clone(), false);
        assert_eq!(default_filtered.len(), 1);
        assert_eq!(default_filtered[0].name, "Cargo.toml");

        let forced = filter_items(raw, true);
        assert_eq!(forced.len(), 2);
        assert_eq!(forced[0].name, "Cargo.toml");
        assert_eq!(forced[1].name, "file_1.txt");
    }

    #[test]
    fn parses_clipin_manifest_and_symbols_metadata() {
        let text = concat!(
            "# clipin bundle\n",
            "files: 1 included, 0 omitted | 12 bytes\n",
            "- src/main.rs (rs, 1 lines, 12 bytes, ~3 tokens, sha256:abcdef012345)\n",
            "\n",
            "src/main.rs\n",
            "symbols: fn main | struct App\n",
            "````rust\n",
            "fn main() {}\n",
            "````\n"
        );
        let items = parse(text);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "src/main.rs");
        assert_eq!(items[0].content, "fn main() {}");
        assert!(!items[0].unnamed);
        assert!(items[0].binary.is_none());
    }

    #[test]
    fn decodes_base64_blocks_as_binary() {
        // "Hi!" => SGkh
        let text = "logo.png\n```\nbase64\nSGkh\n```\n";
        let items = parse(text);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "logo.png");
        assert_eq!(items[0].binary, Some(b"Hi!".to_vec()));
    }

    #[test]
    fn custom_fence_and_multibyte_fence_char() {
        let text = "notes.txt\n~~~md\nhello\n~~~\n";
        let items = parse_fence(text, "~~~");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "notes.txt");
        assert_eq!(items[0].content, "hello");

        let text = "notes.txt\n≈≈≈\nhello\n≈≈≈\n";
        let items = parse_fence(text, "≈≈≈");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].content, "hello");
    }

    #[test]
    fn decode_base64_rejects_bad_padding() {
        assert_eq!(decode_base64("SGk="), Some(b"Hi".to_vec()));
        assert_eq!(decode_base64("SGk=AAAA"), None);
    }

    #[test]
    fn parses_extensionless_filenames() {
        // What `clipin LICENSE` puts on the clipboard: the bare name, then a fence.
        let text = "# clipin bundle\nfiles: 1 included, 0 omitted | 42 bytes | ~9 tokens\n\nLICENSE\n```txt\nMIT License\n\nCopyright (c) 2026\n```\n";
        let items = parse(text);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "LICENSE");
        assert!(items[0].content.contains("MIT License"));

        for name in ["NOTICE", "COPYING", "README", "Makefile", "Dockerfile", "THIRD-PARTY-NOTICES"] {
            let bundle = format!("{}\n```\ncontent\n```\n", name);
            let items = parse(&bundle);
            assert_eq!(items.len(), 1, "missing item for {}", name);
            assert_eq!(items[0].name, name);
            assert!(!items[0].unnamed, "{} should be a named file", name);
        }
    }

    #[test]
    fn parses_extensionless_filename_inside_a_folder() {
        let text = "my folder/LICENSE\n```\nMIT\n```\n";
        let items = parse(text);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "my folder/LICENSE");
    }

    #[test]
    fn prose_before_a_fence_is_not_a_filename() {
        for line in ["Here is the code:", "Some notes about this", "the end", "42"] {
            let text = format!("{}\n```\nbody\n```\n", line);
            let items = parse(&text);
            assert!(
                items.is_empty() || items[0].unnamed,
                "{:?} should not be treated as a file name (got {:?})",
                line,
                items.first().map(|i| i.name.clone())
            );
        }
    }

    #[test]
    fn filename_with_spaces() {
        let text = "my folder/my file.txt\n```\nhello\n```\n";
        let items = parse(text);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "my folder/my file.txt");
    }
}
