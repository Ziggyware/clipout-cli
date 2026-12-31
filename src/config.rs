#[derive(Default, Debug)]
pub struct Cfg {
    pub force_image: bool,
    pub force_files: bool,
    pub force_text: bool,
    pub as_b64: bool,
    pub as_data: bool,
    pub from_llm: bool,
    pub include_unnamed: bool,
    pub names: bool,
    pub preview: bool,
    pub skip_existing: bool,
    pub dry_run: bool,
    pub no_color: bool,
    pub trace: bool,
    pub help: bool,
    pub fmt: Option<String>,
    pub fence: String,
    pub positional: Option<String>,
    pub diff: bool,
    pub diff_target: Option<String>,
    pub view: bool,
    pub unknown: Vec<String>,
}

impl Cfg {
    pub fn color(&self) -> bool {
        !self.no_color && atty::is(atty::Stream::Stdout)
    }
}

fn flag_value<'a>(s: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|p| s.strip_prefix(p))
}

/// True for a token that is a switch rather than a path. On Windows a `/diff`
/// style flag looks like a POSIX absolute path, so a `/`-prefixed token is only
/// a switch when it has no further separators (`/i`, `/diff`, `/fmt:jpg`).
fn looks_like_switch(s: &str) -> bool {
    if s.starts_with("--") {
        return true;
    }
    if let Some(rest) = s.strip_prefix('/') {
        return !rest.contains('/') && !rest.contains('\\');
    }
    s.starts_with('-') && s.len() > 1
}

pub fn parse() -> Cfg {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    parse_argv(&argv)
}

pub fn parse_argv(argv: &[String]) -> Cfg {
    let mut c = Cfg {
        fence: "```".into(),
        ..Default::default()
    };

    let mut i = 0usize;
    while i < argv.len() {
        let a = argv[i].as_str();
        match a {
            "/diff" | "--diff" => {
                c.diff = true;
                if let Some(target) = argv.get(i + 1) {
                    if !looks_like_switch(target) {
                        c.diff_target = Some(target.clone());
                        i += 1;
                    }
                }
            }
            "/image" | "/i" | "--i" | "-i" | "--image" => c.force_image = true,
            "/b64" | "/b" | "--b64" | "-b" | "--b" => c.as_b64 = true,
            "/data" | "/d" | "--data" | "-d" | "--d" => c.as_data = true,
            "/files" | "/file" | "/f" | "--files" | "--file" | "-f" | "--f" | "-files" => {
                c.force_files = true;
            }
            "/text" | "--text" | "-text" | "--text-only" => c.force_text = true,
            "/llm" | "/l" | "--llm" | "--l" | "-llm" | "-l" => c.from_llm = true,
            "/unnamed" | "/u" | "--unnamed" | "--u" | "-unnamed" | "-u" | "/all" | "--all" | "-a" => {
                c.include_unnamed = true;
            }
            "/names" | "/n" | "--names" | "--name" | "--list" | "--n" | "-names" | "-n" => {
                c.names = true;
            }
            "/preview" | "--preview" | "-preview" => c.preview = true,
            "/trace" | "/t" | "--t" | "--trace" | "-t" => c.trace = true,
            "/help" | "/h" | "/?" | "--h" | "--help" | "-h" | "-?" | "?" => c.help = true,
            "/view" | "/v" | "-view" | "--view" | "-v" | "--v" => c.view = true,
            "--skip-existing" | "--no-overwrite" | "--no-clobber" | "/skip-existing" => {
                c.skip_existing = true;
            }
            "--dry-run" | "--what-if" | "/dry-run" => c.dry_run = true,
            "--no-color" | "/no-color" => c.no_color = true,
            // Accepted for compatibility: the original parser took these flags
            // (they were never acted on). Ignoring them beats erroring out.
            "/merge" | "--merge" | "/merge:ours" | "--merge:ours" | "/merge:theirs"
            | "--merge:theirs" | "/merge:both" | "--merge:both" => {}
            _ => {
                if let Some(v) = flag_value(a, &["--fmt:", "--fmt=", "/fmt:"]) {
                    c.fmt = Some(v.to_lowercase());
                } else if let Some(v) = flag_value(a, &["--fence:", "--fence=", "/fence:"]) {
                    c.fence = v.to_string();
                } else if a.starts_with("--")
                    || a.starts_with('/')
                    || (a.starts_with('-') && a.len() > 1)
                {
                    c.unknown.push(a.to_string());
                } else if c.positional.is_none() {
                    c.positional = Some(a.to_string());
                } else {
                    // Only one destination is supported; the original parser
                    // ignored extras, so report rather than fail.
                    c.unknown.push(a.to_string());
                }
            }
        }
        i += 1;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_flags_and_values() {
        let c = parse_argv(&args(&["out\\", "--files", "--fmt=JPG", "--skip-existing"]));
        assert!(c.force_files);
        assert!(c.skip_existing);
        assert_eq!(c.fmt.as_deref(), Some("jpg"));
        assert_eq!(c.positional.as_deref(), Some("out\\"));
        assert!(c.unknown.is_empty());
    }

    #[test]
    fn reports_unknown_flags() {
        let c = parse_argv(&args(&["--llmm", "--fenc:~~~"]));
        assert_eq!(c.unknown.len(), 2);
    }

    #[test]
    fn accepts_legacy_aliases_from_the_original_cli() {
        let c = parse_argv(&args(&[
            "/merge:ours", "--file", "-l", "--v", "/?", "-unnamed",
        ]));
        assert!(c.unknown.is_empty());
        assert!(c.force_files);
        assert!(c.from_llm);
        assert!(c.view);
        assert!(c.help);
        assert!(c.include_unnamed);
    }

    #[test]
    fn only_the_first_positional_is_a_destination() {
        let c = parse_argv(&args(&["out\\", "extra.txt"]));
        assert_eq!(c.positional.as_deref(), Some("out\\"));
        assert_eq!(c.unknown, vec!["extra.txt".to_string()]);
    }

    #[test]
    fn diff_accepts_absolute_and_relative_targets() {
        let c = parse_argv(&args(&["/diff", "/tmp/repo"]));
        assert!(c.diff);
        assert_eq!(c.diff_target.as_deref(), Some("/tmp/repo"));

        let c = parse_argv(&args(&["/diff", "C:\\dev\\repo"]));
        assert_eq!(c.diff_target.as_deref(), Some("C:\\dev\\repo"));

        let c = parse_argv(&args(&["/diff", "/i"]));
        assert!(c.diff);
        assert_eq!(c.diff_target, None, "/i is a switch, not a target");
        assert!(c.force_image);
    }

    #[test]
    fn accepts_fence_equals_and_custom_fence() {
        let c = parse_argv(&args(&["--llm", "--fence=~~~"]));
        assert!(c.from_llm);
        assert_eq!(c.fence, "~~~");
    }
}
