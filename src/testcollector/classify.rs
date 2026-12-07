//! Classification of the human test-harness text that shares the compiler's
//! NDJSON stream. Every function here reads text (`&str` lines, or a panic
//! block's `&[String]`) and yields values; nothing here drives a stream.
//!
//! This never fails: blank, malformed, and unknown lines return `None`.

use crate::testcollector::model::{TestTargetKind, TestStatus};

/// A recognized human test-harness line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestLine {
    /// A cargo banner naming the running target
    /// (`Running unittests src/lib.rs (...)`).
    TargetBanner { target: String, kind: TestTargetKind },
    /// The harness `running N tests` marker.
    Running,
    /// A per-test result line (`test <name> ... ok`).
    Result {
        name: String,
        status: TestStatus,
        ignored_reason: Option<String>,
    },
    /// A panic-block header (`---- <name> stdout ----`).
    PanicHeader(String),
    /// The terminal `test result:` line for the active target.
    TargetResult,
}

/// Classify one non-JSON line as a recognized harness event, or `None`.
pub fn classify_test_line(line: &str) -> Option<TestLine> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    if let Some((target, kind)) = parse_banner(t) {
        return Some(TestLine::TargetBanner { target, kind });
    }
    if parse_running(t).is_some() {
        return Some(TestLine::Running);
    }
    if let Some(name) = parse_panic_header(t) {
        return Some(TestLine::PanicHeader(name));
    }
    if t.starts_with("test result:") {
        return Some(TestLine::TargetResult);
    }
    if let Some((name, status, ignored_reason)) = parse_result(t) {
        return Some(TestLine::Result {
            name,
            status,
            ignored_reason,
        });
    }
    None
}

/// Parse a cargo target banner: `Running unittests src/lib.rs (<bin>)`,
/// `Running tests/it_foo.rs (<bin>)`, or `Doc-tests <crate>`.
fn parse_banner(t: &str) -> Option<(String, TestTargetKind)> {
    if let Some(rest) = t.strip_prefix("Doc-tests ") {
        let name = strip_trailing_paren(rest).trim();
        if name.is_empty() {
            return None;
        }
        return Some((name.to_string(), TestTargetKind::Doc));
    }

    let rest = t.strip_prefix("Running ")?;
    let descriptor = strip_trailing_paren(rest).trim();
    if descriptor.is_empty() {
        return None;
    }
    if let Some(path) = descriptor.strip_prefix("unittests ") {
        let path = path.trim();
        if path.is_empty() {
            return None;
        }
        return Some((path.to_string(), TestTargetKind::Unit));
    }
    Some((descriptor.to_string(), TestTargetKind::Integration))
}

/// Drop a trailing ` (<binary>)` group from a banner remainder.
fn strip_trailing_paren(s: &str) -> &str {
    let s = s.trim();
    let Some(open) = s.rfind(" (") else {
        return s;
    };
    if s.ends_with(')') && open + 2 < s.len() {
        s[..open].trim_end()
    } else {
        s
    }
}

/// Parse `running <N> tests` / `running <N> test`.
fn parse_running(t: &str) -> Option<usize> {
    let rest = t.strip_prefix("running ")?;
    if !rest.ends_with("test") && !rest.ends_with("tests") {
        return None;
    }
    let num = rest.split_whitespace().next()?;
    num.parse::<usize>().ok()
}

/// Parse `---- <name> stdout ----` (or `stderr`).
fn parse_panic_header(t: &str) -> Option<String> {
    let rest = t.strip_prefix("---- ")?;
    let name = rest
        .strip_suffix(" stdout ----")
        .or_else(|| rest.strip_suffix(" stderr ----"))?;
    let name = name.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Parse `test <name> ... ok|FAILED|ignored|measured` (with optional ignore
/// reason).
fn parse_result(t: &str) -> Option<(String, TestStatus, Option<String>)> {
    let rest = t.strip_prefix("test ")?;
    let idx = rest.find(" ... ")?;
    let name = rest[..idx].trim();
    if name.is_empty() {
        return None;
    }
    let tail = rest[idx + " ... ".len()..].trim();

    // The status token is the first whitespace-delimited word, with a trailing
    // `,`/`:` stripped (`bench:` reads as `bench`).
    let first_ws = tail.find(char::is_whitespace).unwrap_or(tail.len());
    let token = tail[..first_ws].trim_end_matches([',', ':']);
    let remainder = tail[first_ws..].trim();

    let status = match token {
        "ok" => TestStatus::passed(),
        "FAILED" => TestStatus::failed(),
        "ignored" => TestStatus::ignored(),
        "measured" | "bench" => TestStatus::measured(),
        _ => return None,
    };

    let ignored_reason = if status.is_ignored() {
        clean_reason(remainder)
    } else {
        None
    };

    Some((name.to_string(), status, ignored_reason))
}

/// Clean an inline ignore reason: strip separators and an optional `reason:`
/// prefix; `None` when there is nothing left.
fn clean_reason(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    s = s.trim_start_matches([',', '(', ' ', '-']).trim();
    s = s.strip_prefix("reason:").unwrap_or(s).trim();
    if let Some(stripped) = s.strip_suffix(')') {
        s = stripped.trim();
    }
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

/// Parse the panic location (`file`, `line`, `column`) out of a
/// `... panicked at ...` line, supporting both the modern
/// `panicked at file:line:col:` and the legacy
/// `panicked at 'msg', file:line:col` forms.
pub fn parse_panic_location(line: &str) -> (Option<String>, Option<u32>, Option<u32>) {
    let Some(pos) = line.find("panicked at ") else {
        return (None, None, None);
    };
    let after = &line[pos + "panicked at ".len()..];

    // Legacy form: `'<message>', <file>:<line>:<col>`.
    let loc_str = if let Some(stripped) = after.strip_prefix('\'') {
        match stripped.find("', ") {
            Some(end) => &stripped[end + 3..],
            None => stripped,
        }
    } else {
        after
    };

    let loc_str = loc_str.trim().trim_end_matches(':');
    let mut parts = loc_str.rsplitn(3, ':');
    let col = parts.next();
    let line = parts.next();
    let file = parts.next();

    let (Some(col), Some(line), Some(file)) = (col, line, file) else {
        return (None, None, None);
    };
    let file = file.trim();
    if file.is_empty() {
        return (None, None, None);
    }
    let Ok(line) = line.trim().parse::<u32>() else {
        return (None, None, None);
    };
    let Ok(col) = col.trim().parse::<u32>() else {
        return (None, None, None);
    };
    (Some(file.to_string()), Some(line), Some(col))
}

/// Extract the panic message from a block: the legacy quoted message, else the
/// lines following the location line; `None` when there is no text.
pub fn parse_panic_message(lines: &[String], loc_idx: Option<usize>) -> Option<String> {
    if let Some(i) = loc_idx {
        let loc = &lines[i];
        let after = loc
            .find("panicked at ")
            .map(|p| &loc[p + "panicked at ".len()..])
            .unwrap_or("");
        if let Some(stripped) = after.strip_prefix('\'') {
            if let Some(end) = stripped.find("', ") {
                let msg = stripped[..end].trim();
                if !msg.is_empty() {
                    return Some(msg.to_string());
                }
            }
        }
        let rest = lines[i + 1..].join("\n");
        let rest = rest.trim();
        if !rest.is_empty() {
            return Some(rest.to_string());
        }
    }
    let all = lines.join("\n");
    let all = all.trim();
    if all.is_empty() {
        None
    } else {
        Some(all.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &str) -> TestLine {
        classify_test_line(s).unwrap_or_else(|| panic!("expected a harness line: {s:?}"))
    }

    #[test]
    fn classifies_result_lines() {
        assert_eq!(
            line("test tests::a ... ok"),
            TestLine::Result {
                name: "tests::a".into(),
                status: TestStatus::passed(),
                ignored_reason: None,
            }
        );
        assert_eq!(
            line("test tests::b ... FAILED"),
            TestLine::Result {
                name: "tests::b".into(),
                status: TestStatus::failed(),
                ignored_reason: None,
            }
        );
        match line("test tests::c ... ignored, reason: needs a file") {
            TestLine::Result {
                status,
                ignored_reason,
                ..
            } => {
                assert!(status.is_ignored());
                assert_eq!(ignored_reason.as_deref(), Some("needs a file"));
            }
            other => panic!("expected ignored result, got {other:?}"),
        }
    }

    #[test]
    fn classifies_banners_running_and_terminators() {
        assert_eq!(
            line("     Running unittests src/lib.rs (target/debug/deps/foo-abc)"),
            TestLine::TargetBanner {
                target: "src/lib.rs".into(),
                kind: TestTargetKind::Unit
            }
        );
        assert_eq!(
            line("     Running tests/it_foo.rs (target/debug/deps/it_foo-abc)"),
            TestLine::TargetBanner {
                target: "tests/it_foo.rs".into(),
                kind: TestTargetKind::Integration
            }
        );
        assert_eq!(
            line("   Doc-tests foo"),
            TestLine::TargetBanner {
                target: "foo".into(),
                kind: TestTargetKind::Doc
            }
        );
        assert_eq!(line("running 44 tests"), TestLine::Running);
        assert_eq!(line("running 0 tests"), TestLine::Running);
        assert_eq!(line("---- tests::b stdout ----"), TestLine::PanicHeader("tests::b".into()));
        assert_eq!(line("test result: FAILED. 1 passed; 1 failed;"), TestLine::TargetResult);
    }

    #[test]
    fn unrecognized_is_none_never_fatal() {
        assert!(classify_test_line("").is_none());
        assert!(classify_test_line("   ").is_none());
        assert!(classify_test_line("Compiling foo v0.1.0").is_none());
        assert!(classify_test_line("{ not json").is_none());
        assert!(classify_test_line("failures:").is_none());
        assert!(classify_test_line("thread 'x' panicked at x.rs:1:1:").is_none());
    }

    #[test]
    fn parses_both_panic_location_forms() {
        let modern = "thread 'tests::b' (669) panicked at src/lib.rs:10:5:";
        assert_eq!(
            parse_panic_location(modern),
            (Some("src/lib.rs".into()), Some(10), Some(5))
        );
        let legacy = "thread 'tests::b' panicked at 'boom', src/lib.rs:10:5";
        assert_eq!(
            parse_panic_location(legacy),
            (Some("src/lib.rs".into()), Some(10), Some(5))
        );
    }

    #[test]
    fn bench_is_measured() {
        match line("test b ... bench: 12 ns/iter (+/- 1)") {
            TestLine::Result { status, .. } => assert!(status.is_measured()),
            other => panic!("expected a measured result, got {other:?}"),
        }
    }

    #[test]
    fn unknown_status_is_not_a_result() {
        assert!(classify_test_line("test x ... weird").is_none());
    }

    #[test]
    fn stderr_panic_header_is_recognized() {
        assert_eq!(
            line("---- tests::b stderr ----"),
            TestLine::PanicHeader("tests::b".into())
        );
    }

    #[test]
    fn ignored_parenthesized_reason() {
        match line("test x ... ignored (because slow)") {
            TestLine::Result { ignored_reason, .. } => {
                assert_eq!(ignored_reason.as_deref(), Some("because slow"))
            }
            other => panic!("expected ignored result, got {other:?}"),
        }
    }

    #[test]
    fn legacy_panic_message_is_extracted_from_the_location_line() {
        let lines = vec![
            "thread 'tests::b' panicked at 'boom happened', src/lib.rs:10:5".to_string(),
        ];
        assert_eq!(
            parse_panic_message(&lines, Some(0)).as_deref(),
            Some("boom happened")
        );
        assert_eq!(
            parse_panic_location(&lines[0]),
            (Some("src/lib.rs".into()), Some(10), Some(5))
        );
    }
}
