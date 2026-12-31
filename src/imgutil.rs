use std::path::Path;

pub fn ext_of(path: &str) -> Option<String> {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .filter(|s| !s.is_empty())
}

pub fn is_supported_fmt(ext: &str) -> bool {
    map(&ext.to_lowercase()).is_some()
}

fn map(ext: &str) -> Option<(&'static str, &'static str)> {
    match ext {
        "png" => Some(("Png", "image/png")),
        "jpg" | "jpeg" => Some(("Jpeg", "image/jpeg")),
        "bmp" => Some(("Bmp", "image/bmp")),
        "gif" => Some(("Gif", "image/gif")),
        "tif" | "tiff" => Some(("Tiff", "image/tiff")),
        _ => None,
    }
}

pub fn resolve_format(path: &str, fmt_override: Option<&str>) -> (&'static str, String, String) {
    if let Some(o) = fmt_override {
        let o = o.to_lowercase();
        if let Some(t) = map(&o) {
            return (t.0, t.1.to_string(), o);
        }
    }
    if let Some(e) = ext_of(path) {
        if let Some(t) = map(&e) {
            return (t.0, t.1.to_string(), e);
        }
    }
    ("Png", "image/png".to_string(), "png".to_string())
}

/// Cheap heuristic for deciding whether a file's bytes are binary (for diff
/// and trace previews).
pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_supported_formats() {
        assert!(is_supported_fmt("png"));
        assert!(is_supported_fmt("JPEG"));
        assert!(is_supported_fmt("tiff"));
        assert!(!is_supported_fmt("webp"));
        assert_eq!(ext_of("notes.txt").as_deref(), Some("txt"));
        assert_eq!(ext_of("shot.PNG").as_deref(), Some("png"));
    }
}
