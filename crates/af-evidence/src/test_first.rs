//! The RED/GREEN binding of `evidence.test_first` (design §9 r2 G3).
//!
//! Every input is a controller observation: the baseline verify of the
//! task's `base_oid`, the clean-checkout verify receipts of the RED and
//! GREEN candidates, their first-parent ancestry and diffs, and the
//! `test_closure` blobs. A worker's description — a "behavior-preserving"
//! declaration, a commit message, a spool line naming a RED commit — is not
//! an input (#255): the only worker hint (`red_candidate`) chooses which sha
//! to probe, never whether RED holds.

use crate::glob;
use crate::junit::{Case, CaseOutcome};

/// `test_closure = test_paths[] ∪ test_config_paths[]`; the default config
/// paths are `conftest.py` (any depth), `pytest.ini`, `pyproject.toml`,
/// `setup.cfg`, `tox.ini`.
pub const DEFAULT_CONFIG_PATHS: [&str; 5] = [
    "**/conftest.py",
    "pytest.ini",
    "pyproject.toml",
    "setup.cfg",
    "tox.ini",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// New tests: absent at the baseline.
    New,
    /// Repair: the tests fail at the baseline.
    Repair,
}

/// Why the binding is not met (`produces` unmet; never an integrity flag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    Baseline,
    RedNotInRange,
    RedTouchesOutsideClosure(Vec<String>),
    RedNotFailing,
    GreenNotPassing,
    ClosureChanged(Vec<String>),
    NothingOutsideClosure,
}

/// One controller verify run of a candidate sha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// The run ended normally (no timeout, no `unavailable`).
    pub normal_exit: bool,
    pub exit_code: Option<i32>,
    pub cases: Vec<Case>,
}

fn outcome_of<'a>(cases: &'a [Case], id: &str) -> Vec<&'a CaseOutcome> {
    cases
        .iter()
        .filter(|c| {
            c.name == id
                || format!("{}.{}", c.classname, c.name) == id
                || format!("{}::{}", c.classname, c.name) == id
        })
        .map(|c| &c.outcome)
        .collect()
}

/// The baseline condition: `new` → every test id absent; `repair` → every
/// test id failing.
pub fn baseline(kind: Kind, test_ids: &[String], base: &Run) -> Result<(), Missing> {
    let ok = test_ids.iter().all(|id| {
        let seen = outcome_of(&base.cases, id);
        match kind {
            Kind::New => seen.is_empty(),
            Kind::Repair => {
                !seen.is_empty()
                    && seen
                        .iter()
                        .all(|o| matches!(o, CaseOutcome::Failed | CaseOutcome::Error))
            }
        }
    });
    if ok { Ok(()) } else { Err(Missing::Baseline) }
}

/// RED (`new`): the candidate is in `base_oid..HEAD` (first-parent), its
/// diff from the base stays inside the closure, and its clean-checkout run
/// ended normally with exit ≠ 0, ≥ 1 test run and every test id failed.
pub fn red(
    in_range: bool,
    diff_from_base: &[String],
    closure: &[String],
    run: &Run,
    test_ids: &[String],
) -> Result<(), Missing> {
    if !in_range {
        return Err(Missing::RedNotInRange);
    }
    let outside: Vec<String> = diff_from_base
        .iter()
        .filter(|p| !glob::any(closure, p))
        .cloned()
        .collect();
    if !outside.is_empty() {
        return Err(Missing::RedTouchesOutsideClosure(outside));
    }
    let failing = run.normal_exit
        && run.exit_code.is_some_and(|c| c != 0)
        && !run.cases.is_empty()
        && test_ids.iter().all(|id| {
            let seen = outcome_of(&run.cases, id);
            !seen.is_empty()
                && seen
                    .iter()
                    .all(|o| matches!(o, CaseOutcome::Failed | CaseOutcome::Error))
        });
    if failing {
        Ok(())
    } else {
        Err(Missing::RedNotFailing)
    }
}

/// GREEN: every test id passed in the candidate's run, every closure blob
/// is the reference's (RED for `new`, base for `repair`), and something
/// outside the closure changed.
pub fn green(
    run: &Run,
    test_ids: &[String],
    closure_blobs: &[(String, String)],
    reference_blobs: &[(String, String)],
    changed_outside_closure: usize,
) -> Result<(), Missing> {
    let passing = test_ids.iter().all(|id| {
        let seen = outcome_of(&run.cases, id);
        !seen.is_empty() && seen.iter().all(|o| **o == CaseOutcome::Passed)
    });
    if !passing {
        return Err(Missing::GreenNotPassing);
    }
    let mut changed: Vec<String> = closure_blobs
        .iter()
        .filter(|entry| !reference_blobs.contains(entry))
        .map(|(p, _)| p.clone())
        .collect();
    changed.extend(
        reference_blobs
            .iter()
            .filter(|(p, _)| !closure_blobs.iter().any(|(q, _)| q == p))
            .map(|(p, _)| p.clone()),
    );
    af_core::sort::ord(&mut changed);
    changed.dedup();
    if !changed.is_empty() {
        return Err(Missing::ClosureChanged(changed));
    }
    if changed_outside_closure == 0 {
        return Err(Missing::NothingOutsideClosure);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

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

    #[test]
    fn red_requires_a_closure_only_diff_and_real_failures() {
        let closure = ids(&["tests/**", "**/conftest.py"]);
        let t = ids(&["test_flag"]);
        let failing = run(1, &[("test_flag", CaseOutcome::Failed)]);
        assert_eq!(
            red(true, &ids(&["tests/test_x.py"]), &closure, &failing, &t),
            Ok(())
        );
        assert_eq!(
            red(
                true,
                &ids(&["tests/test_x.py", "src/a.py"]),
                &closure,
                &failing,
                &t
            ),
            Err(Missing::RedTouchesOutsideClosure(ids(&["src/a.py"])))
        );
        assert_eq!(
            red(false, &ids(&["tests/t.py"]), &closure, &failing, &t),
            Err(Missing::RedNotInRange)
        );
        // Exit ≠ 0 without the test failing (collection emptied) is not RED.
        let emptied = run(1, &[("other", CaseOutcome::Failed)]);
        assert_eq!(
            red(true, &ids(&["tests/t.py"]), &closure, &emptied, &t),
            Err(Missing::RedNotFailing)
        );
        assert_eq!(
            red(true, &ids(&["tests/t.py"]), &closure, &run(1, &[]), &t),
            Err(Missing::RedNotFailing)
        );
    }

    #[test]
    fn green_requires_passing_tests_an_unchanged_closure_and_a_real_change() {
        let t = ids(&["test_flag"]);
        let pass = run(0, &[("test_flag", CaseOutcome::Passed)]);
        let blobs = vec![("tests/test_x.py".to_owned(), "b1".to_owned())];
        assert_eq!(green(&pass, &t, &blobs, &blobs, 1), Ok(()));
        let edited = vec![("tests/test_x.py".to_owned(), "b2".to_owned())];
        assert_eq!(
            green(&pass, &t, &edited, &blobs, 1),
            Err(Missing::ClosureChanged(ids(&["tests/test_x.py"])))
        );
        assert_eq!(
            green(&pass, &t, &blobs, &blobs, 0),
            Err(Missing::NothingOutsideClosure)
        );
        let fail = run(1, &[("test_flag", CaseOutcome::Failed)]);
        assert_eq!(
            green(&fail, &t, &blobs, &blobs, 1),
            Err(Missing::GreenNotPassing)
        );
    }

    #[test]
    fn baselines_and_no_self_declared_bypass() {
        let t = ids(&["test_flag"]);
        let absent = run(0, &[("test_other", CaseOutcome::Passed)]);
        let failing = run(1, &[("test_flag", CaseOutcome::Failed)]);
        assert_eq!(baseline(Kind::New, &t, &absent), Ok(()));
        assert_eq!(baseline(Kind::New, &t, &failing), Err(Missing::Baseline));
        assert_eq!(baseline(Kind::Repair, &t, &failing), Ok(()));
        assert_eq!(baseline(Kind::Repair, &t, &absent), Err(Missing::Baseline));
    }

    /// 원장 #255 — 유지: a "behavior-preserving" self-declaration has no
    /// input here. GREEN without a RED observation is never derivable:
    /// `red()` needs a failing controller run, whatever the worker says.
    #[test]
    fn test_self_declared_behavior_preserving_never_skips_test_first() {
        let closure = ids(&["tests/**"]);
        let t = ids(&["test_flag"]);
        let passing_now = run(0, &[("test_flag", CaseOutcome::Passed)]);
        assert_eq!(
            red(true, &ids(&["tests/test_x.py"]), &closure, &passing_now, &t),
            Err(Missing::RedNotFailing)
        );
    }
}
