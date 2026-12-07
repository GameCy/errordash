//! The test-collector state machine.
//!
//! `TestCollector` consumes already-classified *text* lines (the router filters
//! out the JSON diagnostics) and accumulates the ordered record list, tracking
//! the active target and any open panic block. It does not read a stream and
//! does not count diagnostic lines; `stream::drive` owns the loop and calls
//! [`TestCollector::observe`] per text line and [`TestCollector::finish`] at
//! end-of-stream.

use crate::testcollector::classify::{
    TestLine, classify_test_line, parse_panic_location, parse_panic_message,
};
use crate::testcollector::{TestTargetKind, TestRecord};

/// Whether a line handed to [`TestCollector::observe`] was recognized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consumed {
    /// The line was a test event (or panic-block body) and was absorbed.
    Yes,
    /// The line was not part of the test harness.
    No,
}

/// A target that has started running, tracking whether its terminal result line
/// has been seen.
struct ActiveTarget {
    name: String,
    kind: TestTargetKind,
    complete: bool,
}

/// A panic block being accumulated for `name`.
struct PanicBlock {
    name: String,
    lines: Vec<String>,
}

/// Accumulates test records and target completion state from text lines.
pub struct TestCollector {
    records: Vec<TestRecord>,
    started: Vec<ActiveTarget>,
    active: Option<usize>,
    panic: Option<PanicBlock>,
    incomplete: Vec<String>,
    finished: bool,
}

impl TestCollector {
    pub fn new() -> Self {
        TestCollector {
            records: Vec::new(),
            started: Vec::new(),
            active: None,
            panic: None,
            incomplete: Vec::new(),
            finished: false,
        }
    }

    /// Feed one non-empty text line. Returns whether it was recognized.
    pub fn observe(&mut self, line: &str) -> Consumed {
        let t = line.trim();

        // Inside a panic block, accumulate until a terminator.
        if let Some(mut block) = self.panic.take() {
            if t == "failures:" || t.starts_with("test result:") || t.starts_with("---- ") {
                self.finalize_panic(block);
                // fall through to classify the terminator line normally
            } else {
                block.lines.push(line.to_string());
                self.panic = Some(block);
                return Consumed::Yes;
            }
        }

        match classify_test_line(line) {
            Some(event) => {
                self.apply(event);
                Consumed::Yes
            }
            None => Consumed::No,
        }
    }

    /// End-of-stream flush: finalize any open panic block and compute the
    /// targets that never emitted a terminal result line. Idempotent.
    pub fn finish(&mut self) {
        if self.finished {
            return;
        }
        if let Some(block) = self.panic.take() {
            self.finalize_panic(block);
        }
        self.incomplete = collect_incomplete(&self.started);
        self.finished = true;
    }

    /// The records collected so far, in stream order.
    pub fn records(&self) -> &[TestRecord] {
        &self.records
    }

    /// The targets that started but never finished (populated by [`finish`]).
    pub fn incomplete_targets(&self) -> &[String] {
        &self.incomplete
    }

    fn apply(&mut self, event: TestLine) {
        match event {
            TestLine::TargetBanner { target, kind } => {
                let idx = self.started.len();
                self.started.push(ActiveTarget {
                    name: target,
                    kind,
                    complete: false,
                });
                self.active = Some(idx);
            }
            TestLine::Running => {
                let reuse = matches!(self.active, Some(i) if !self.started[i].complete);
                if !reuse {
                    let idx = self.started.len();
                    self.started.push(ActiveTarget {
                        name: "unknown".to_string(),
                        kind: TestTargetKind::Unknown,
                        complete: false,
                    });
                    self.active = Some(idx);
                }
            }
            TestLine::Result {
                name,
                status,
                ignored_reason,
            } => {
                let (target, kind) = self.active_target();
                let mut record = TestRecord::new(name, &target, kind, status);
                record.ignored_reason = ignored_reason;
                self.records.push(record);
            }
            TestLine::PanicHeader(name) => {
                self.panic = Some(PanicBlock {
                    name,
                    lines: Vec::new(),
                });
            }
            TestLine::TargetResult => {
                if let Some(i) = self.active {
                    self.started[i].complete = true;
                }
            }
        }
    }

    fn active_target(&self) -> (String, TestTargetKind) {
        match self.active {
            Some(i) => (self.started[i].name.clone(), self.started[i].kind),
            None => ("unknown".to_string(), TestTargetKind::Unknown),
        }
    }

    /// Attach a finalized panic block to the most recent record with the same
    /// name.
    fn finalize_panic(&mut self, block: PanicBlock) {
        let Some(idx) = self.records.iter().rposition(|r| r.name == block.name) else {
            return;
        };
        let loc_idx = block.lines.iter().position(|l| l.contains("panicked at "));
        if let Some(i) = loc_idx {
            let (file, line, column) = parse_panic_location(&block.lines[i]);
            self.records[idx].file = file;
            self.records[idx].line = line;
            self.records[idx].column = column;
        }
        self.records[idx].message = parse_panic_message(&block.lines, loc_idx);
    }
}

/// Targets that started but never produced a terminal result line, deduplicated
/// while preserving first-appearance order.
fn collect_incomplete(started: &[ActiveTarget]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in started {
        if !a.complete && !out.iter().any(|n| n == &a.name) {
            out.push(a.name.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testcollector::TestReport;

    /// Build the report from the collector's finished parts.
    fn build_report(c: &TestCollector) -> TestReport {
        TestReport::from_records(c.records().to_vec(), c.incomplete_targets().to_vec())
    }

    fn feed(collector: &mut TestCollector, lines: &[&str]) {
        for l in lines {
            if !l.trim().is_empty() {
                collector.observe(l);
            }
        }
        collector.finish();
    }

    fn mixed() -> TestCollector {
        let mut c = TestCollector::new();
        feed(
            &mut c,
            &[
                "     Running unittests src/lib.rs (target/debug/deps/foo-abc)",
                "running 3 tests",
                "test tests::a ... ok",
                "test tests::b ... FAILED",
                "test tests::c ... ignored, reason: slow",
                "failures:",
                "---- tests::b stdout ----",
                "thread 'tests::b' (42) panicked at src/lib.rs:10:5:",
                "assertion `left == right` failed",
                "  left: 1",
                " right: 2",
                "failures:",
                "    tests::b",
                "test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured;",
                "     Running tests/it_foo.rs (target/debug/deps/it_foo-abc)",
                "running 1 test",
                "test it_works ... ok",
                "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;",
            ],
        );
        c
    }

    #[test]
    fn collects_in_order_with_attribution() {
        let c = mixed();
        let names: Vec<&str> = c.records().iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["tests::a", "tests::b", "tests::c", "it_works"]);

        let b = &c.records()[1];
        assert_eq!(b.module, "tests");
        assert_eq!(b.target, "src/lib.rs");
        assert!(b.status.is_failed());
        assert_eq!(b.file.as_deref(), Some("src/lib.rs"));
        assert_eq!(b.line, Some(10));
        assert_eq!(b.column, Some(5));
        assert!(b.message.as_deref().unwrap().contains("assertion"));

        let it = &c.records()[3];
        assert_eq!(it.target, "tests/it_foo.rs");
        assert_eq!(it.module, "tests/it_foo.rs");
        assert!(c.incomplete_targets().is_empty());
    }

    #[test]
    fn same_name_two_targets_two_records() {
        let mut c = TestCollector::new();
        feed(
            &mut c,
            &[
                "Running unittests src/lib.rs (bin)",
                "running 1 test",
                "test foo ... ok",
                "test result: ok. 1 passed;",
                "Running tests/it_foo.rs (bin)",
                "running 1 test",
                "test foo ... ok",
                "test result: ok. 1 passed;",
            ],
        );
        assert_eq!(c.records().len(), 2);
        assert_eq!(c.records()[0].target, "src/lib.rs");
        assert_eq!(c.records()[1].target, "tests/it_foo.rs");
    }

    #[test]
    fn incomplete_target_forces_failure() {
        let mut c = TestCollector::new();
        feed(
            &mut c,
            &[
                "Running tests/it_bar.rs (bin)",
                "running 1 test",
                "test it_works ... ok",
            ],
        );
        assert_eq!(c.incomplete_targets(), ["tests/it_bar.rs"]);
        assert!(!build_report(&c).success());
    }

    #[test]
    fn unconsumed_line_reports_no() {
        let mut c = TestCollector::new();
        assert_eq!(c.observe("totally bogus line"), Consumed::No);
        assert_eq!(c.observe("test a ... ok"), Consumed::Yes);
    }

    #[test]
    fn measured_is_not_a_failure() {
        let mut c = TestCollector::new();
        feed(
            &mut c,
            &[
                "Running unittests src/lib.rs (bin)",
                "running 1 test",
                "test benches::b ... measured",
                "test result: ok. 0 passed; 0 failed; 0 ignored; 1 measured;",
            ],
        );
        let report = build_report(&c);
        assert!(report.success());
        assert_eq!(report.to_json()["summary"]["totals"]["measured"], 1);
    }

    #[test]
    fn doc_test_is_attributed_to_the_crate() {
        let mut c = TestCollector::new();
        feed(
            &mut c,
            &[
                "   Doc-tests foo",
                "running 1 test",
                "test src/lib.rs - add (line 5) ... ok",
                "test result: ok. 1 passed; 0 failed;",
            ],
        );
        let r = &c.records()[0];
        assert_eq!(r.name, "src/lib.rs - add (line 5)");
        assert_eq!(r.target, "foo");
        assert_eq!(r.module, "foo");
    }

    #[test]
    fn unparseable_panic_location_still_yields_a_failed_record() {
        let mut c = TestCollector::new();
        feed(
            &mut c,
            &[
                "Running unittests src/lib.rs (bin)",
                "running 1 test",
                "test t ... FAILED",
                "failures:",
                "---- t stdout ----",
                "thread 't' panicked at somewhere odd",
                "boom",
                "failures:",
                "    t",
                "test result: FAILED. 0 passed; 1 failed;",
            ],
        );
        let r = &c.records()[0];
        assert!(r.status.is_failed());
        assert_eq!(r.file, None);
        assert_eq!(r.line, None);
        assert_eq!(r.column, None);
        assert!(r.message.as_deref().unwrap().contains("boom"));
    }

    #[test]
    fn a_completed_target_does_not_hide_a_later_incomplete_one() {
        let mut c = TestCollector::new();
        feed(
            &mut c,
            &[
                "Running unittests src/lib.rs (bin)",
                "running 1 test",
                "test a ... ok",
                "test result: ok. 1 passed;",
                "Running tests/it_foo.rs (bin)",
                "running 1 test",
                "test b ... ok",
                // no terminal result line for this target
            ],
        );
        assert_eq!(c.incomplete_targets(), ["tests/it_foo.rs"]);
        assert_eq!(c.records().len(), 2);
    }
}
