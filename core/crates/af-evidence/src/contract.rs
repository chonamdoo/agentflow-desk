//! The refactor contract of `evidence.contract` (proposal
//! `docs/design/proposals/refactor-contract-graph.md` §3.2).
//!
//! Every input is a controller observation: the clean-checkout verify runs
//! of the task's `base_oid` and of HEAD (the same pinned gates), the
//! `test_closure` blobs at both shas and the diff between them. A worker's
//! description ("behavior-preserving", a commit message) is not an input.
//!
//! The contract is the whole existing test set: the base is green, HEAD is
//! green, the closure is unchanged, every case that passed at the base
//! passed at HEAD (none removed, skipped or now failing), at least one case
//! passed at the base, and something outside the closure changed.

use crate::junit::{Case, CaseOutcome};
use crate::test_first::Run;

/// Why the contract does not hold (each is a rework reason, never an
/// integrity flag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Broken {
    /// The base is not green on the required gates: a refactor contract
    /// needs a green starting point.
    BaseNotGreen,
    /// HEAD is not green on the required gates.
    HeadNotGreen,
    /// No case passed at the base: an empty contract fixes nothing.
    NoBaseCases,
    /// `classname::name` of base-passing cases that did not pass at HEAD
    /// (removed, skipped or failing).
    CasesLost(Vec<String>),
    /// Closure paths whose blob differs between the base and HEAD.
    ClosureChanged(Vec<String>),
    /// Nothing outside the closure changed.
    NothingOutsideClosure,
}

impl Broken {
    /// The reason code a record and the worker's render carry.
    pub fn code(&self) -> &'static str {
        match self {
            Broken::BaseNotGreen => "base_not_green",
            Broken::HeadNotGreen => "head_not_green",
            Broken::NoBaseCases => "no_base_cases",
            Broken::CasesLost(_) => "cases_lost",
            Broken::ClosureChanged(_) => "closure_changed",
            Broken::NothingOutsideClosure => "nothing_outside_closure",
        }
    }
}

/// A run is green when it ended normally with exit 0 (every pinned stack's
/// required gates green).
pub fn green(run: &Run) -> bool {
    run.normal_exit && run.exit_code == Some(0)
}

fn id(c: &Case) -> String {
    format!("{}::{}", c.classname, c.name)
}

/// The ids (`classname::name`) of the cases that passed in `run`: every
/// report of the id passed.
pub fn passed(run: &Run) -> Vec<String> {
    let mut out: Vec<String> = run
        .cases
        .iter()
        .filter(|c| {
            run.cases
                .iter()
                .filter(|d| d.classname == c.classname && d.name == c.name)
                .all(|d| d.outcome == CaseOutcome::Passed)
        })
        .map(id)
        .collect();
    af_core::sort::ord(&mut out);
    out.dedup();
    out
}

/// Every base-passing case passed at HEAD, and at least one exists.
pub fn cases_kept(base: &Run, head: &Run) -> Result<(), Broken> {
    let before = passed(base);
    if before.is_empty() {
        return Err(Broken::NoBaseCases);
    }
    let after = passed(head);
    let lost: Vec<String> = before.into_iter().filter(|c| !after.contains(c)).collect();
    if lost.is_empty() {
        Ok(())
    } else {
        Err(Broken::CasesLost(lost))
    }
}

/// The closure blobs `(path, blob)` at the base and at HEAD are the same.
pub fn closure_unchanged(
    base_blobs: &[(String, String)],
    head_blobs: &[(String, String)],
) -> Result<(), Broken> {
    let mut changed: Vec<String> = head_blobs
        .iter()
        .filter(|entry| !base_blobs.contains(entry))
        .map(|(p, _)| p.clone())
        .collect();
    changed.extend(
        base_blobs
            .iter()
            .filter(|entry| !head_blobs.contains(entry))
            .map(|(p, _)| p.clone()),
    );
    af_core::sort::ord(&mut changed);
    changed.dedup();
    if changed.is_empty() {
        Ok(())
    } else {
        Err(Broken::ClosureChanged(changed))
    }
}

/// Every condition of the contract; an empty result is `held`.
pub fn judge(
    base: &Run,
    head: &Run,
    base_blobs: &[(String, String)],
    head_blobs: &[(String, String)],
    changed_outside_closure: usize,
) -> Vec<Broken> {
    let mut out = Vec::new();
    if !green(base) {
        out.push(Broken::BaseNotGreen);
    }
    if !green(head) {
        out.push(Broken::HeadNotGreen);
    }
    if let Err(b) = cases_kept(base, head) {
        out.push(b);
    }
    if let Err(b) = closure_unchanged(base_blobs, head_blobs) {
        out.push(b);
    }
    if changed_outside_closure == 0 {
        out.push(Broken::NothingOutsideClosure);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(code: i32, cases: &[(&str, CaseOutcome)]) -> Run {
        Run {
            normal_exit: true,
            exit_code: Some(code),
            cases: cases
                .iter()
                .map(|(n, o)| Case {
                    name: (*n).into(),
                    classname: "t".into(),
                    outcome: *o,
                })
                .collect(),
        }
    }

    fn blobs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(p, b)| ((*p).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn a_green_base_and_head_with_the_same_tests_and_a_real_change_hold() {
        let both = run(0, &[("a", CaseOutcome::Passed), ("b", CaseOutcome::Passed)]);
        let closure = blobs(&[("tests/t.py", "b1")]);
        assert_eq!(judge(&both, &both, &closure, &closure, 1), vec![]);
        // A new passing case at HEAD keeps the contract.
        let more = run(
            0,
            &[
                ("a", CaseOutcome::Passed),
                ("b", CaseOutcome::Passed),
                ("c", CaseOutcome::Passed),
            ],
        );
        assert_eq!(judge(&both, &more, &closure, &closure, 1), vec![]);
    }

    #[test]
    fn green_requires_a_normal_exit_zero() {
        assert!(green(&run(0, &[])));
        assert!(!green(&run(1, &[("a", CaseOutcome::Passed)])));
        let mut abnormal = run(0, &[]);
        abnormal.normal_exit = false;
        assert!(!green(&abnormal));
    }

    #[test]
    fn a_red_base_is_base_not_green() {
        let base = run(1, &[("a", CaseOutcome::Passed), ("e", CaseOutcome::Failed)]);
        let head = run(0, &[("a", CaseOutcome::Passed)]);
        let c = blobs(&[]);
        assert_eq!(judge(&base, &head, &c, &c, 1), vec![Broken::BaseNotGreen]);
    }

    #[test]
    fn a_red_head_is_head_not_green() {
        let base = run(0, &[("a", CaseOutcome::Passed)]);
        let head = run(1, &[("a", CaseOutcome::Passed), ("n", CaseOutcome::Failed)]);
        let c = blobs(&[]);
        assert_eq!(judge(&base, &head, &c, &c, 1), vec![Broken::HeadNotGreen]);
    }

    #[test]
    fn a_base_passing_case_removed_skipped_or_failing_is_lost() {
        let base = run(0, &[("a", CaseOutcome::Passed), ("b", CaseOutcome::Passed)]);
        let removed = run(0, &[("a", CaseOutcome::Passed)]);
        let skipped = run(
            0,
            &[("a", CaseOutcome::Passed), ("b", CaseOutcome::Skipped)],
        );
        let failing = run(1, &[("a", CaseOutcome::Passed), ("b", CaseOutcome::Failed)]);
        let lost = Err(Broken::CasesLost(vec!["t::b".to_owned()]));
        assert_eq!(cases_kept(&base, &removed), lost);
        assert_eq!(cases_kept(&base, &skipped), lost);
        assert_eq!(cases_kept(&base, &failing), lost);
        // The same name under another class is another case.
        let mut moved = removed.clone();
        moved.cases.push(Case {
            name: "b".into(),
            classname: "u".into(),
            outcome: CaseOutcome::Passed,
        });
        assert_eq!(cases_kept(&base, &moved), lost);
        assert_eq!(cases_kept(&base, &base), Ok(()));
        // Through the judge: a skipped case breaks the contract even with
        // every gate green.
        let c = blobs(&[]);
        assert_eq!(
            judge(&base, &skipped, &c, &c, 1),
            vec![Broken::CasesLost(vec!["t::b".to_owned()])]
        );
    }

    #[test]
    fn no_base_passing_case_is_no_contract() {
        let none = run(0, &[]);
        let skipped = run(0, &[("a", CaseOutcome::Skipped)]);
        assert_eq!(cases_kept(&none, &none), Err(Broken::NoBaseCases));
        assert_eq!(cases_kept(&skipped, &skipped), Err(Broken::NoBaseCases));
    }

    #[test]
    fn an_edited_added_or_removed_closure_file_is_closure_changed() {
        let base = blobs(&[("tests/t.py", "b1"), ("pytest.ini", "c1")]);
        assert_eq!(closure_unchanged(&base, &base), Ok(()));
        let edited = blobs(&[("tests/t.py", "b2"), ("pytest.ini", "c1")]);
        assert_eq!(
            closure_unchanged(&base, &edited),
            Err(Broken::ClosureChanged(vec!["tests/t.py".to_owned()]))
        );
        let added = blobs(&[
            ("tests/t.py", "b1"),
            ("pytest.ini", "c1"),
            ("conftest.py", "x"),
        ]);
        assert_eq!(
            closure_unchanged(&base, &added),
            Err(Broken::ClosureChanged(vec!["conftest.py".to_owned()]))
        );
        let removed = blobs(&[("tests/t.py", "b1")]);
        assert_eq!(
            closure_unchanged(&base, &removed),
            Err(Broken::ClosureChanged(vec!["pytest.ini".to_owned()]))
        );
    }

    #[test]
    fn nothing_changed_outside_the_closure_is_no_refactor() {
        let r = run(0, &[("a", CaseOutcome::Passed)]);
        let c = blobs(&[("tests/t.py", "b1")]);
        assert_eq!(
            judge(&r, &r, &c, &c, 0),
            vec![Broken::NothingOutsideClosure]
        );
        assert_eq!(judge(&r, &r, &c, &c, 2), vec![]);
    }

    /// 원장 #255 — 유지: a self-declared "behavior-preserving" change has no
    /// input here; a test edit that keeps every case green is still a
    /// closure change.
    #[test]
    fn a_test_edit_that_keeps_the_suite_green_is_still_broken() {
        let r = run(0, &[("a", CaseOutcome::Passed)]);
        let base = blobs(&[("tests/t.py", "b1")]);
        let head = blobs(&[("tests/t.py", "weakened")]);
        assert_eq!(
            judge(&r, &r, &base, &head, 1),
            vec![Broken::ClosureChanged(vec!["tests/t.py".to_owned()])]
        );
    }
}
