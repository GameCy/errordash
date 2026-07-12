//! Filtering of normalized diagnostics.
//!
//! All filtering operates on the normalized [`Diagnostic`] from T001-A, so it is
//! producer-agnostic. Filter *types* combine with AND (a diagnostic must satisfy
//! every active filter type); *values within a type* combine with OR.
//!
//! [`--package`]/[`--target`] are intentionally **not** implemented here; they
//! require envelope fields T001-A did not retain (deferred).

use std::path::{Path, PathBuf};

use regex::Regex;
use crate::model::Diagnostic;

/// A predicate deciding whether a single diagnostic is kept.
pub type Predicate = Box<dyn Fn(&Diagnostic) -> bool>;

/// Resolved filter configuration.
pub struct FilterConfig {
    /// Codes to keep (OR). Empty = no code restriction.
    pub codes: Vec<String>,
    /// Codes to exclude (OR). Empty = nothing excluded.
    pub exclude_codes: Vec<String>,
    /// File globs/substrings to keep (OR). Empty = no file restriction.
    pub files: Vec<String>,
    /// Substrings to match in message/rendered (OR). Empty = no match restriction.
    pub matches: Vec<String>,
    /// Require *all* `matches` substrings (vs. any). Default false (OR).
    pub match_all: bool,
    /// Regexes to match in message/rendered (OR). Empty = none.
    pub match_res: Vec<Regex>,
    /// Levels to keep (exact string match, OR). Empty = keep all levels.
    pub levels: Vec<String>,
    /// If set, keep only diagnostics whose primary span is inside this root.
    pub workspace_root: Option<PathBuf>,
}

impl Default for FilterConfig {
    fn default() -> Self {
        FilterConfig {
            codes: Vec::new(),
            exclude_codes: Vec::new(),
            files: Vec::new(),
            matches: Vec::new(),
            match_all: false,
            match_res: Vec::new(),
            levels: Vec::new(),
            workspace_root: None,
        }
    }
}

impl FilterConfig {
    /// Does any filter type restrict the output? Used to decide whether a filter
    /// is active at all.
    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
            && self.exclude_codes.is_empty()
            && self.files.is_empty()
            && self.matches.is_empty()
            && self.match_res.is_empty()
            && self.levels.is_empty()
            && self.workspace_root.is_none()
    }

    /// Build the combined predicate. Different types AND; values within a type OR.
    pub fn predicate(&self) -> Predicate {
        let codes = self.codes.clone();
        let exclude_codes = self.exclude_codes.clone();
        let files = self.files.clone();
        let matches = self.matches.clone();
        let match_all = self.match_all;
        let match_res = self.match_res.clone();
        let levels = self.levels.clone();
        let root = self.workspace_root.clone();

        Box::new(move |d: &Diagnostic| -> bool {
            // --exclude-code (OR within type; a hit excludes)
            if !exclude_codes.is_empty() {
                if let Some(code) = &d.code {
                    if exclude_codes.iter().any(|c| code == c) {
                        return false;
                    }
                }
            }

            // --code (OR within type)
            if !codes.is_empty() {
                match &d.code {
                    Some(code) if codes.iter().any(|c| c == code) => {}
                    _ => return false,
                }
            }

            // --file (glob OR substring, OR within type)
            if !files.is_empty() {
                let keep = match &d.primary_span {
                    Some(s) => files.iter().any(|f| file_matches(f, &s.file_name)),
                    None => false,
                };
                if !keep {
                    return false;
                }
            }

            // --level (exact OR)
            if !levels.is_empty() && !levels.iter().any(|l| l == &d.level) {
                return false;
            }

            // --workspace-only
            if let Some(root) = &root {
                match &d.primary_span {
                    Some(s) if path_in_root(&s.file_name, root) => {}
                    _ => return false,
                }
            }

            // --match / --match-all / --match-re (on message; fall back to rendered)
            if !matches.is_empty() || !match_res.is_empty() {
                let text = match_text(d);
                let re_ok = match_res.iter().any(|re| re.is_match(&text));
                let sub_ok = if match_all {
                    // AND: every substring must be present
                    matches.iter().all(|m| text.contains(m))
                } else {
                    // OR: any substring present
                    matches.iter().any(|m| text.contains(m))
                };
                if !(re_ok || sub_ok) {
                    return false;
                }
            }

            true
        })
    }

    /// Apply this filter to a list of diagnostics, preserving order.
    pub fn apply(&self, diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
        if self.is_empty() {
            return diagnostics;
        }
        let p = self.predicate();
        diagnostics.into_iter().filter(|d| p(d)).collect()
    }
}

/// Text used for message/regex matching: the message, plus rendered if present.
fn match_text(d: &Diagnostic) -> String {
    match &d.rendered {
        Some(r) => format!("{}\n{}", d.message, r),
        None => d.message.clone(),
    }
}

/// Match a `--file` pattern against a file name / path.
///
/// A pattern containing a glob metacharacter is treated as a glob; otherwise it
/// is a case-sensitive substring match.
pub fn file_matches(pattern: &str, file_name: &str) -> bool {
    let has_glob = pattern.chars().any(|c| matches!(c, '*' | '?' | '[' | ']'));
    if has_glob {
        if let Ok(pat) = glob::Pattern::new(pattern) {
            return pat.matches(file_name);
        }
        false
    } else {
        file_name.contains(pattern)
    }
}

/// Is `file` located inside `root`? Best-effort, tolerant of missing/absent
/// paths (returns false rather than erroring).
pub fn path_in_root(file: &str, root: &Path) -> bool {
    let file = Path::new(file);
    if file.is_absolute() && root.is_absolute() {
        if let (Ok(f), Ok(r)) = (std::fs::canonicalize(file), std::fs::canonicalize(root)) {
            return f.starts_with(r);
        }
    }
    path_has_prefix(file, root)
}

/// True if `file` is `prefix` itself or a path *strictly inside* it, at a
/// directory boundary. Avoids the `/home/projX` ⊂ `/home/proj` byte-prefix trap
/// and the `/home/proj` ⊂ `/home/proj/.cargo` trap.
fn path_has_prefix(file: &Path, prefix: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string();
    let f = norm(file);
    let r = norm(prefix);

    // Exact match (or the prefix is a trailing-slash variant of it).
    if f == r {
        return true;
    }
    // Directory-boundary containment: every component of `prefix` must appear,
    // in order, as a prefix of `file`'s components, and `file` must have at
    // least one component beyond. This avoids every byte-prefix trap.
    let r_comps: Vec<_> = Path::new(&r).components().collect();
    let f_comps: Vec<_> = Path::new(&f).components().collect();
    if f_comps.len() <= r_comps.len() {
        return false;
    }
    r_comps.iter().zip(f_comps.iter()).all(|(a, b)| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Diagnostic, Span};

    fn diag(level: &str, code: Option<&str>, file: &str, msg: &str) -> Diagnostic {
        Diagnostic {
            level: level.to_string(),
            message: msg.to_string(),
            code: code.map(|c| c.to_string()),
            primary_span: Some(Span {
                file_name: file.to_string(),
                line_start: 1,
                line_end: 1,
                column_start: 1,
                column_end: 2,
            }),
            rendered: None,
        }
    }

    #[test]
    fn code_or_values() {
        let mut cfg = FilterConfig::default();
        cfg.codes = vec!["E0308".into(), "E0277".into()];
        let ds = vec![
            diag("error", Some("E0308"), "a.rs", "x"),
            diag("error", Some("E0277"), "a.rs", "x"),
            diag("error", Some("E0599"), "a.rs", "x"),
        ];
        assert_eq!(cfg.apply(ds).len(), 2);
    }

    #[test]
    fn exclude_takes_precedence() {
        let mut cfg = FilterConfig::default();
        cfg.codes = vec!["E0308".into()];
        cfg.exclude_codes = vec!["E0308".into()];
        let ds = vec![diag("error", Some("E0308"), "a.rs", "x")];
        // exclude wins -> nothing kept
        assert_eq!(cfg.apply(ds).len(), 0);
    }

    #[test]
    fn types_combine_with_and() {
        let mut cfg = FilterConfig::default();
        cfg.codes = vec!["E0308".into()];
        cfg.files = vec!["a.rs".into()];
        let ds = vec![
            diag("error", Some("E0308"), "a.rs", "x"),
            diag("error", Some("E0308"), "b.rs", "x"),
            diag("error", Some("E0277"), "a.rs", "x"),
        ];
        assert_eq!(cfg.apply(ds).len(), 1);
    }

    #[test]
    fn file_substring_and_glob() {
        let mut cfg = FilterConfig::default();
        cfg.files = vec!["aggregator".into()];
        assert_eq!(cfg.apply(vec![diag("error", None, "src/aggregator/mod.rs", "x")]).len(), 1);
        assert_eq!(cfg.apply(vec![diag("error", None, "src/other.rs", "x")]).len(), 0);

        let mut cfg2 = FilterConfig::default();
        cfg2.files = vec!["**/agg/*.rs".into()];
        assert_eq!(cfg2.apply(vec![diag("error", None, "src/agg/mod.rs", "x")]).len(), 1);
    }

    #[test]
    fn match_or_vs_all() {
        let mut cfg = FilterConfig::default();
        cfg.matches = vec!["foo".into(), "bar".into()];
        let d = diag("error", None, "a.rs", "foo only");
        assert_eq!(cfg.apply(vec![d]).len(), 1);

        let mut cfg_all = FilterConfig::default();
        cfg_all.matches = vec!["foo".into(), "bar".into()];
        cfg_all.match_all = true;
        assert_eq!(cfg_all.apply(vec![diag("error", None, "a.rs", "foo only")]).len(), 0);
        assert_eq!(cfg_all.apply(vec![diag("error", None, "a.rs", "foo and bar")]).len(), 1);
    }

    #[test]
    fn match_re() {
        let mut cfg = FilterConfig::default();
        cfg.match_res = vec![Regex::new(r"E\d{4}").unwrap()];
        assert_eq!(cfg.apply(vec![diag("error", None, "a.rs", "boom E0308 here")]).len(), 1);
        assert_eq!(cfg.apply(vec![diag("error", None, "a.rs", "plain")]).len(), 0);
    }

    #[test]
    fn level_filter() {
        let mut cfg = FilterConfig::default();
        cfg.levels = vec!["error".into()];
        let ds = vec![
            diag("error", None, "a.rs", "x"),
            diag("warning", None, "a.rs", "x"),
        ];
        assert_eq!(cfg.apply(ds).len(), 1);
    }

    #[test]
    fn workspace_only() {
        let mut cfg = FilterConfig::default();
        cfg.workspace_root = Some(PathBuf::from("/home/proj"));
        let ds = vec![
            diag("error", None, "/home/proj/src/lib.rs", "x"),
            diag("error", None, "/home/proj/src/agg/mod.rs", "x"),
            diag("error", None, "/home/other/x.rs", "x"),
        ];
        assert_eq!(cfg.apply(ds).len(), 2);
    }

    #[test]
    fn path_has_prefix_boundary() {
        assert!(path_has_prefix(
            Path::new("/home/proj/src/lib.rs"),
            Path::new("/home/proj")
        ));
        // (Note: /home/proj/.cargo/registry/... IS inside /home/proj, so it is
        // correctly kept by --workspace-only. Use a genuinely external path to
        // test exclusion.)
        assert!(!path_has_prefix(
            Path::new("/home/other/x.rs"),
            Path::new("/home/proj")
        ));
        assert!(!path_has_prefix(
            Path::new("/home/other/x.rs"),
            Path::new("/home/proj")
        ));
        assert!(!path_has_prefix(
            Path::new("/home/projx/y.rs"),
            Path::new("/home/proj")
        ));
    }

    #[test]
    fn empty_config_passthrough() {
        let cfg = FilterConfig::default();
        let ds = vec![diag("error", None, "a.rs", "x")];
        assert_eq!(cfg.apply(ds).len(), 1);
    }
}
