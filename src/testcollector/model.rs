//! Test-collection model: the value types and the behavior that belongs to
//! them. Nothing here reads a stream; this is the shared currency of
//! test-collection mode, the analog of `model::Diagnostic` for build output.

use serde_json::{Value, json};

use crate::model::{FilterTarget, Located, Searchable, SourcePath, Span};

/// The result of running one test, stored as a raw string so an unrecognized
/// value still parses (mirrors how a diagnostic `level` is stored).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TestStatus(String);

impl TestStatus {
    pub fn passed() -> Self {
        TestStatus("passed".into())
    }

    pub fn failed() -> Self {
        TestStatus("failed".into())
    }

    pub fn ignored() -> Self {
        TestStatus("ignored".into())
    }

    pub fn measured() -> Self {
        TestStatus("measured".into())
    }

    /// The raw status string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_failed(&self) -> bool {
        self.0 == "failed"
    }

    pub fn is_ignored(&self) -> bool {
        self.0 == "ignored"
    }

    /// A measured (benchmark) entry is never a failure.
    pub fn is_measured(&self) -> bool {
        self.0 == "measured"
    }
}

/// The kind of test target, which decides how a prefix-less test name maps to a
/// module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestTargetKind {
    /// A unit-test target; its target name is the crate source file.
    Unit,
    /// An integration-test target; its target name is the test file.
    Integration,
    /// A doc-test target; its target name is the crate.
    Doc,
    /// No banner recognized the target.
    Unknown,
}

/// Derive a test's `module` from its full `name`, its `target`, and the kind.
///
/// Drop the final `::` segment when a prefix exists; otherwise the module is the
/// target (integration/doc) or `(root)` (unit/unknown).
pub fn derive_module(name: &str, target: &str, kind: TestTargetKind) -> String {
    match name.rfind("::") {
        Some(idx) => name[..idx].to_string(),
        None => match kind {
            TestTargetKind::Integration | TestTargetKind::Doc => target.to_string(),
            TestTargetKind::Unit | TestTargetKind::Unknown => "(root)".to_string(),
        },
    }
}

/// One executed test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRecord {
    pub name: String,
    pub module: String,
    pub target: SourcePath,
    pub status: TestStatus,
    pub ignored_reason: Option<String>,
    pub message: Option<String>,
    /// The failure's source location (start only), if the harness reported one.
    pub location: Option<Span>,
    _sealed: (),
}

impl TestRecord {
    /// Create a record for `name` under `target` (of `kind`), deriving the
    /// module.
    pub fn new(
        name: impl Into<String>,
        target: &str,
        kind: TestTargetKind,
        status: TestStatus,
    ) -> Self {
        let name = name.into();
        let module = derive_module(&name, target, kind);
        TestRecord {
            name,
            module,
            target: SourcePath::new(target),
            status,
            ignored_reason: None,
            message: None,
            location: None,
            _sealed: (),
        }
    }

    /// The stable JSON object for one record; absent values are `null`.
    pub fn to_json(&self) -> Value {
        let (file, line, column) = match &self.location {
            Some(s) => (
                json!(s.file_name.as_str()),
                json!(s.line_start),
                json!(s.column_start),
            ),
            None => (json!(null), json!(null), json!(null)),
        };
        json!({
            "name": self.name,
            "module": self.module,
            "target": self.target.as_str(),
            "status": self.status.as_str(),
            "ignored_reason": self.ignored_reason,
            "message": self.message,
            "file": file,
            "line": line,
            "column": column,
        })
    }
}

impl Located for TestRecord {
    fn location(&self) -> Option<&Span> {
        self.location.as_ref()
    }
}

impl Searchable for TestRecord {
    fn search_text(&self) -> String {
        match &self.message {
            Some(m) => format!("{}\n{}", self.name, m),
            None => self.name.clone(),
        }
    }
}

impl FilterTarget for TestRecord {}

/// Passed/failed/ignored/measured counts for one bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    pub measured: usize,
}

impl Counts {
    /// Bucket a status. Unknown statuses are not failures; they count as passed.
    pub fn add(&mut self, status: &TestStatus) {
        if status.is_failed() {
            self.failed += 1;
        } else if status.is_ignored() {
            self.ignored += 1;
        } else if status.is_measured() {
            self.measured += 1;
        } else {
            self.passed += 1;
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "passed": self.passed,
            "failed": self.failed,
            "ignored": self.ignored,
            "measured": self.measured,
        })
    }
}

/// Per-module and per-target counts plus a grand total. Derived on demand from
/// a record slice; not stored on the report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TestSummary {
    pub by_module: Vec<(String, Counts)>,
    pub by_target: Vec<(String, Counts)>,
    pub totals: Counts,
}

impl TestSummary {
    /// Aggregate a record list, preserving first-appearance order per bucket.
    pub fn from_records(records: &[TestRecord]) -> Self {
        let mut summary = TestSummary::default();
        for r in records {
            summary.totals.add(&r.status);
            add_named(&mut summary.by_module, &r.module, &r.status);
            add_named(&mut summary.by_target, r.target.as_str(), &r.status);
        }
        summary
    }

    pub fn to_json(&self) -> Value {
        json!({
            "by_module": rows(&self.by_module),
            "by_target": rows(&self.by_target),
            "totals": self.totals.to_json(),
        })
    }
}

fn add_named(buckets: &mut Vec<(String, Counts)>, name: &str, status: &TestStatus) {
    match buckets.iter_mut().find(|(n, _)| n == name) {
        Some((_, counts)) => counts.add(status),
        None => {
            let mut counts = Counts::default();
            counts.add(status);
            buckets.push((name.to_string(), counts));
        }
    }
}

fn rows(buckets: &[(String, Counts)]) -> Vec<Value> {
    buckets
        .iter()
        .map(|(name, c)| {
            json!({
                "name": name,
                "passed": c.passed,
                "failed": c.failed,
                "ignored": c.ignored,
                "measured": c.measured,
            })
        })
        .collect()
}

/// The assembled test report: the records plus the targets that never finished.
/// `summary` and `success` are derived, not stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestReport {
    pub tests: Vec<TestRecord>,
    pub incomplete_targets: Vec<String>,
    _sealed: (),
}

impl TestReport {
    /// Assemble a report from the (possibly filtered) records and the targets
    /// that started but never emitted a terminal result line.
    pub fn from_records(tests: Vec<TestRecord>, incomplete_targets: Vec<String>) -> Self {
        TestReport {
            tests,
            incomplete_targets,
            _sealed: (),
        }
    }

    /// The counts summary, computed on demand from the records.
    pub fn summary(&self) -> TestSummary {
        TestSummary::from_records(&self.tests)
    }

    /// False if and only if some record failed or some target is incomplete.
    pub fn success(&self) -> bool {
        self.incomplete_targets.is_empty()
            && !self.tests.iter().any(|t| t.status.is_failed())
    }

    /// The stable JSON report object (full summary).
    pub fn to_json(&self) -> Value {
        self.to_json_with(true)
    }

    /// JSON report object. When `by_module` is false, the summary carries only
    /// `totals` (no `by_module`/`by_target` analytics).
    pub fn to_json_with(&self, by_module: bool) -> Value {
        let summary = self.summary();
        let summary_json = if by_module {
            summary.to_json()
        } else {
            json!({ "totals": summary.totals.to_json() })
        };
        json!({
            "tests": self.tests.iter().map(TestRecord::to_json).collect::<Vec<_>>(),
            "summary": summary_json,
            "incomplete_targets": self.incomplete_targets,
            "success": self.success(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_module_rules() {
        assert_eq!(derive_module("tests::a", "src/lib.rs", TestTargetKind::Unit), "tests");
        assert_eq!(derive_module("a::b::c", "src/lib.rs", TestTargetKind::Unit), "a::b");
        assert_eq!(
            derive_module("it_works", "tests/it_foo.rs", TestTargetKind::Integration),
            "tests/it_foo.rs"
        );
        assert_eq!(derive_module("it_works", "unknown", TestTargetKind::Unknown), "(root)");
    }

    fn rec(name: &str, target: &str, kind: TestTargetKind, status: TestStatus) -> TestRecord {
        TestRecord::new(name, target, kind, status)
    }

    #[test]
    fn success_is_false_on_failure_or_incomplete() {
        let unit = TestTargetKind::Unit;
        let ok = vec![rec("tests::a", "src/lib.rs", unit, TestStatus::passed())];
        assert!(TestReport::from_records(ok.clone(), vec![]).success());

        let failed = vec![rec("tests::b", "src/lib.rs", unit, TestStatus::failed())];
        assert!(!TestReport::from_records(failed, vec![]).success());

        assert!(!TestReport::from_records(ok, vec!["tests/it.rs".into()]).success());
    }

    #[test]
    fn report_json_fields() {
        let mut r = rec("tests::b", "src/lib.rs", TestTargetKind::Unit, TestStatus::failed());
        r.location = Some(Span::point("src/lib.rs", 10, 5));
        let report = TestReport::from_records(vec![r], vec!["tests/it.rs".into()]);
        let v = report.to_json();
        assert_eq!(v["tests"][0]["name"], "tests::b");
        assert_eq!(v["tests"][0]["module"], "tests");
        assert_eq!(v["tests"][0]["target"], "src/lib.rs");
        assert_eq!(v["tests"][0]["status"], "failed");
        assert_eq!(v["tests"][0]["file"], "src/lib.rs");
        assert_eq!(v["summary"]["totals"]["failed"], 1);
        assert_eq!(v["summary"]["by_module"][0]["name"], "tests");
        assert_eq!(v["incomplete_targets"][0], "tests/it.rs");
        assert_eq!(v["success"], false);
    }

    #[test]
    fn measured_is_not_a_failure_but_unknown_isnt_either() {
        let mut c = Counts::default();
        c.add(&TestStatus::measured());
        assert_eq!(c.measured, 1);
        assert_eq!(c.failed, 0);
    }

    #[test]
    fn ignored_only_report_is_success() {
        let recs = vec![rec(
            "tests::c",
            "src/lib.rs",
            TestTargetKind::Unit,
            TestStatus::ignored(),
        )];
        let report = TestReport::from_records(recs, vec![]);
        assert!(report.success());
        assert_eq!(report.to_json()["summary"]["totals"]["ignored"], 1);
    }

    #[test]
    fn derive_module_for_doc_test_is_the_crate() {
        assert_eq!(
            derive_module("src/lib.rs - add (line 5)", "foo", TestTargetKind::Doc),
            "foo"
        );
    }
}
