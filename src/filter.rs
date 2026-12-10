//! Filtering of normalized diagnostics.
//!
//! All filtering operates on the normalized [`Diagnostic`] from T001-A, so it is
//! producer-agnostic. Filter *types* combine with AND (a diagnostic must satisfy
//! every active filter type); *values within a type* combine with OR.
//!
//! [`--package`]/[`--target`] are intentionally **not** implemented here; they
//! require envelope fields T001-A did not retain (deferred).

use std::path::{Component, Path, PathBuf};

use regex::Regex;
use crate::model::Diagnostic;
use crate::testcollector::TestRecord;

/// A predicate deciding whether a single diagnostic is kept.
pub type Predicate = Box<dyn Fn(&Diagnostic) -> bool>;

/// Which diagnostic levels to keep. Errors are kept by default and warnings are
/// opt-in, so the default output is the errors ("noise reduction by default").
///
/// Only errors (including internal compiler errors) and warnings are ever
/// retained upstream, so this is a pair of independent toggles rather than an
/// open-ended level list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelSelection {
    /// Keep errors (and internal compiler errors). Default: on.
    pub errors: bool,
    /// Keep warnings. Default: off.
    pub warnings: bool,
}

impl Default for LevelSelection {
    fn default() -> Self {
        LevelSelection {
            errors: true,
            warnings: false,
        }
    }
}

impl LevelSelection {
    /// Keep errors only (the default).
    pub fn errors_only() -> Self {
        LevelSelection {
            errors: true,
            warnings: false,
        }
    }

    /// Keep warnings only (`--no-errors --warnings`).
    pub fn warnings_only() -> Self {
        LevelSelection {
            errors: false,
            warnings: true,
        }
    }

    /// Keep everything retained (`--warnings`).
    pub fn all() -> Self {
        LevelSelection {
            errors: true,
            warnings: true,
        }
    }

    /// Keep nothing (`--no-errors` without `--warnings`).
    pub fn none() -> Self {
        LevelSelection {
            errors: false,
            warnings: false,
        }
    }

    /// Does this selection keep a diagnostic with the given normalized level?
    ///
    /// Any non-warning level is treated as an error, matching
    /// `Diagnostic::is_error` / `is_warning` (the collector retains only these
    /// two levels).
    pub fn keeps(&self, level: &str) -> bool {
        if level == "warning" {
            self.warnings
        } else {
            self.errors
        }
    }
}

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
    /// Which levels to keep (errors on by default; warnings opt-in).
    pub levels: LevelSelection,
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
            levels: LevelSelection::default(),
            workspace_root: None,
        }
    }
}

impl FilterConfig {
    /// Is this configuration a complete pass-through (no filter can change the
    /// input)? True only when no code/file/match/workspace filter is set *and*
    /// both levels are kept.
    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
            && self.exclude_codes.is_empty()
            && self.files.is_empty()
            && self.matches.is_empty()
            && self.match_res.is_empty()
            && self.workspace_root.is_none()
            && self.levels.errors
            && self.levels.warnings
    }

    /// Build the combined predicate. Different types AND; values within a type OR.
    pub fn predicate(&self) -> Predicate {
        let codes = self.codes.clone();
        let exclude_codes = self.exclude_codes.clone();
        let files = self.files.clone();
        let matches = self.matches.clone();
        let match_all = self.match_all;
        let match_res = self.match_res.clone();
        let levels = self.levels;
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

            // level selection: errors by default, warnings opt-in
            if !levels.keeps(&d.level) {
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

    /// Apply this filter to a list of diagnostics, preserving order. The level
    /// selection always applies, even when no other filter is set.
    pub fn apply(&self, diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
        let p = self.predicate();
        diagnostics.into_iter().filter(|d| p(d)).collect()
    }

    /// Does any filter meaningful for test records restrict the output?
    ///
    /// Code, level-selection, and workspace filters have no meaning for a record,
    /// so only a file or message/match/regex filter can restrict a record list.
    fn restricts_tests(&self) -> bool {
        !self.files.is_empty() || !self.matches.is_empty() || !self.match_res.is_empty()
    }

    /// Apply file/message matching to test records, preserving order.
    ///
    /// A file filter matches a failure's source `file`; a record without a
    /// `file` cannot satisfy it and is dropped. Message matching uses the record
    /// `message` together with its `name`.
    pub fn apply_tests(&self, records: Vec<TestRecord>) -> Vec<TestRecord> {
        if !self.restricts_tests() {
            return records;
        }
        let files = &self.files;
        let matches = &self.matches;
        let match_all = self.match_all;
        let match_res = &self.match_res;

        records
            .into_iter()
            .filter(|r| {
                if !files.is_empty() {
                    match &r.file {
                        Some(f) if files.iter().any(|p| file_matches(p, f)) => {}
                        _ => return false,
                    }
                }
                if !matches.is_empty() || !match_res.is_empty() {
                    let text = test_match_text(r);
                    let re_ok = match_res.iter().any(|re| re.is_match(&text));
                    let sub_ok = if match_all {
                        matches.iter().all(|m| text.contains(m))
                    } else {
                        matches.iter().any(|m| text.contains(m))
                    };
                    if !(re_ok || sub_ok) {
                        return false;
                    }
                }
                true
            })
            .collect()
    }
}

/// Text used for test-record message/regex matching: the record name plus its
/// panic message (if any), so a match can hit either.
fn test_match_text(r: &TestRecord) -> String {
    match &r.message {
        Some(m) => format!("{}\n{}", r.name, m),
        None => r.name.clone(),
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
///
/// Handles both absolute and relative diagnostic paths:
/// - absolute `file` + absolute `root` → canonicalize both (resolves symlinks and
///   `..`/`/./`) and check the canonical `file` starts with the canonical `root`;
/// - relative `file` (the normal case for `cargo` run from the workspace root) →
///   resolve it against `root` (`root.join(file)`) and check containment with a
///   filesystem-independent normalization that resolves `.` and `..`.
pub fn path_in_root(file: &str, root: &Path) -> bool {
    let file = Path::new(file);
    // Absolute file + absolute root: canonicalize both for symlink/.. resolution.
    if file.is_absolute() && root.is_absolute() {
        if let (Ok(f), Ok(r)) = (std::fs::canonicalize(file), std::fs::canonicalize(root)) {
            return f.starts_with(r);
        }
    }
    // Otherwise anchor the file to `root` (so relative paths resolve against the
    // workspace root) and check containment without touching the filesystem.
    let anchored = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    normalized_starts_with(&anchored, root)
}

/// Normalize `path` into a list of `Component`s with `.` and `..` resolved
/// (filesystem independent — does not touch disk).
fn normalize_components(p: &Path) -> Vec<Component<'_>> {
    let mut out: Vec<Component> = Vec::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// True if `path` is `prefix` itself or a path *strictly inside* it, at a
/// directory boundary, after resolving `.` and `..` components (filesystem
/// independent — does not touch disk). Avoids the `/home/projX` ⊃ `/home/proj`
/// byte-prefix trap and the `/home/proj` ⊃ `/home/proj/.cargo` trap.
fn normalized_starts_with(path: &Path, prefix: &Path) -> bool {
    let pc = normalize_components(path);
    let rc = normalize_components(prefix);
    // `path` must have at least one component beyond `prefix` to be "inside".
    if pc.len() <= rc.len() {
        return false;
    }
    pc.iter().zip(rc.iter()).all(|(a, b)| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Diagnostic, Span};
    use crate::testcollector::model::{TestTargetKind, TestStatus};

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
    fn level_selection_defaults_to_errors_only() {
        let ds = vec![
            diag("error", None, "a.rs", "x"),
            diag("warning", None, "a.rs", "x"),
        ];
        // Default: errors kept, warnings hidden.
        assert_eq!(FilterConfig::default().apply(ds.clone()).len(), 1);

        // --warnings: both kept.
        let mut all = FilterConfig::default();
        all.levels = LevelSelection::all();
        assert_eq!(all.apply(ds.clone()).len(), 2);

        // --no-errors --warnings: warnings only.
        let mut only_warn = FilterConfig::default();
        only_warn.levels = LevelSelection::warnings_only();
        let kept = only_warn.apply(ds.clone());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].level, "warning");

        // --no-errors alone: nothing selected.
        let mut none = FilterConfig::default();
        none.levels = LevelSelection::none();
        assert_eq!(none.apply(ds).len(), 0);

        // Internal compiler errors count as errors.
        assert_eq!(
            FilterConfig::default()
                .apply(vec![diag("error: internal compiler error", None, "a.rs", "x")])
                .len(),
            1
        );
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
    fn workspace_only_relative_path() {
        // `cargo check` from the workspace root emits *relative* file paths.
        // --workspace-only must resolve them against the root, not compare a
        // relative path against an absolute root (the BUG-1 regression).
        let mut cfg = FilterConfig::default();
        cfg.workspace_root = Some(PathBuf::from("/home/proj"));
        let ds = vec![
            diag("error", None, "src/lib.rs", "x"),
            diag("error", None, "sub_rl_tabular/src/main.rs", "x"),
            diag("error", None, "/home/other/x.rs", "x"),
        ];
        // Both relative in-root paths kept; the absolute external path dropped.
        assert_eq!(cfg.apply(ds).len(), 2);
    }

    #[test]
    fn workspace_only_drops_all_when_no_match() {
        let mut cfg = FilterConfig::default();
        cfg.workspace_root = Some(PathBuf::from("/home/proj"));
        let ds = vec![
            diag("error", None, "/home/other/x.rs", "x"),
            diag("warning", None, "/home/elsewhere/y.rs", "x"),
        ];
        assert_eq!(cfg.apply(ds).len(), 0);
    }

    #[test]
    fn normalized_starts_with_boundary() {
        assert!(normalized_starts_with(
            Path::new("/home/proj/src/lib.rs"),
            Path::new("/home/proj")
        ));
        // (Note: /home/proj/.cargo/registry/... IS inside /home/proj, so it is
        // correctly kept by --workspace-only. Use a genuinely external path to
        // test exclusion.)
        assert!(!normalized_starts_with(
            Path::new("/home/other/x.rs"),
            Path::new("/home/proj")
        ));
        assert!(!normalized_starts_with(
            Path::new("/home/projx/y.rs"),
            Path::new("/home/proj")
        ));
        // `..` must be resolved: a relative escape out of the root is excluded.
        assert!(!normalized_starts_with(
            Path::new("/home/proj/../other/x.rs"),
            Path::new("/home/proj")
        ));
        // Relative path resolved against the root is included.
        assert!(normalized_starts_with(
            Path::new("/home/proj/src/agg/mod.rs"),
            Path::new("/home/proj")
        ));
    }

    #[test]
    fn empty_config_still_applies_level_selection() {
        let cfg = FilterConfig::default();
        assert_eq!(cfg.apply(vec![diag("error", None, "a.rs", "x")]).len(), 1);
        // Warnings are dropped even with no other filters set.
        assert_eq!(cfg.apply(vec![diag("warning", None, "a.rs", "x")]).len(), 0);
    }

    fn rec(name: &str, status: TestStatus, file: Option<&str>, msg: Option<&str>) -> TestRecord {
        let mut r = TestRecord::new(name, "src/lib.rs", TestTargetKind::Unit, status);
        r.file = file.map(|f| f.to_string());
        r.message = msg.map(|m| m.to_string());
        r
    }

    #[test]
    fn file_filter_keeps_only_matching_failure() {
        let records = vec![
            rec("tests::a", TestStatus::passed(), None, None),
            rec(
                "tests::b",
                TestStatus::failed(),
                Some("src/lib.rs"),
                Some("boom"),
            ),
            rec(
                "tests::c",
                TestStatus::failed(),
                Some("src/other.rs"),
                Some("boom"),
            ),
        ];
        let mut cfg = FilterConfig::default();
        cfg.files = vec!["lib.rs".into()];
        let kept = cfg.apply_tests(records);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].name, "tests::b");
    }

    #[test]
    fn message_filter_matches_name_or_message() {
        let records = vec![
            rec("tests::alpha", TestStatus::passed(), None, None),
            rec(
                "tests::beta",
                TestStatus::failed(),
                Some("src/lib.rs"),
                Some("assertion failed"),
            ),
        ];
        let mut by_name = FilterConfig::default();
        by_name.matches = vec!["alpha".into()];
        assert_eq!(by_name.apply_tests(records.clone()).len(), 1);

        let mut by_msg = FilterConfig::default();
        by_msg.matches = vec!["assertion".into()];
        let kept = by_msg.apply_tests(records);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].name, "tests::beta");
    }

    #[test]
    fn code_level_and_workspace_filters_do_not_restrict_records() {
        // Code/level/workspace have no meaning for a test record; only file and
        // message filters apply.
        let records = vec![
            rec("tests::a", TestStatus::passed(), None, None),
            rec("tests::b", TestStatus::failed(), Some("src/lib.rs"), Some("boom")),
        ];
        let mut cfg = FilterConfig::default();
        cfg.codes = vec!["E0308".into()];
        cfg.levels = LevelSelection::none();
        cfg.workspace_root = Some(std::path::PathBuf::from("/nonexistent"));
        assert_eq!(cfg.apply_tests(records).len(), 2);
    }
}
