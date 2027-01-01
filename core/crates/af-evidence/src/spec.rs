//! `evidence.spec` for the `test` and `symbol` verifiers (design §9, #118·#134).
//!
//! Each criterion has exactly one verifier. `test`: met only when the
//! controller's re-run receipt (JUnit) has a test of that name that passed
//! and none of that name that did not. `symbol`: met only when an added line
//! of the `base_oid..HEAD` diff contains the target. `manual` is the
//! `approval.spec_item` record's business and is never computed here.
//!
//! The criteria are those of the latest spec revision: rev 1 items
//! (`spec.baselined`) with every `spec.delta_confirmed` applied in order.

use af_core::ledger::Record;
use af_core::record::{DeltaKind, Payload, SpecItem, VerifierKind};

use crate::junit::{Case, CaseOutcome};

/// `(rev, items)` of the latest spec revision, if the run has a SPEC.
pub fn latest(records: &[Record]) -> Option<(u64, Vec<SpecItem>)> {
    let mut current: Option<(u64, Vec<SpecItem>)> = None;
    for record in records {
        match &record.payload {
            Payload::SpecBaselined(b) if current.is_none() => {
                current = Some((b.rev, b.items.clone()));
            }
            Payload::SpecDeltaConfirmed(d) => {
                let Some((rev, items)) = current.as_mut() else {
                    continue;
                };
                for change in &d.items {
                    items.retain(|i| i.spec_id != change.spec_id);
                    if change.kind != DeltaKind::Deleted {
                        items.push(SpecItem {
                            spec_id: change.spec_id.clone(),
                            requirement: change.requirement_after.clone().unwrap_or_default(),
                            verifier: change.verifier.clone(),
                        });
                    }
                }
                *rev = d.rev;
            }
            _ => {}
        }
    }
    current
}

/// The names a `test` target may use for a case: the case name,
/// `classname.name`, `classname::name`, and — freeze sheet G1-a — the
/// `classname` alone (the JVM `--tests FQCN` form), which then covers every
/// case of that class.
fn names(case: &Case) -> [String; 4] {
    [
        case.name.clone(),
        format!("{}.{}", case.classname, case.name),
        format!("{}::{}", case.classname, case.name),
        case.classname.clone(),
    ]
}

/// `kind=test`: at least one case answers to the target and every such case
/// passed (a class target: every case of the class).
pub fn test_met(target: &str, cases: &[Case]) -> bool {
    if target.is_empty() {
        return false;
    }
    let named: Vec<&Case> = cases
        .iter()
        .filter(|c| names(c).iter().any(|n| n == target))
        .collect();
    !named.is_empty() && named.iter().all(|c| c.outcome == CaseOutcome::Passed)
}

/// The added lines of a unified diff: `+` lines inside a hunk (after `@@`,
/// until the next file header), so added content starting with `++` is not
/// mistaken for a `+++` header.
pub fn added_lines(diff: &[u8]) -> Vec<String> {
    let mut in_hunk = false;
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(diff).lines() {
        if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk && let Some(added) = line.strip_prefix('+') {
            out.push(added.to_owned());
        }
    }
    out
}

/// `kind=symbol`: an added line contains the target.
pub fn symbol_met(target: &str, added: &[String]) -> bool {
    !target.is_empty() && added.iter().any(|l| l.contains(target))
}

/// The computable criteria of `items` and whether each is met.
pub fn judge<'a>(
    items: &'a [SpecItem],
    cases: &[Case],
    added: &[String],
) -> Vec<(&'a SpecItem, bool)> {
    items
        .iter()
        .filter_map(|item| {
            let target = item.verifier.target.as_deref().unwrap_or("");
            match item.verifier.kind {
                VerifierKind::Test => Some((item, test_met(target, cases))),
                VerifierKind::Symbol => Some((item, symbol_met(target, added))),
                VerifierKind::Manual => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::record::Verifier;

    fn case(name: &str, outcome: CaseOutcome) -> Case {
        Case {
            name: name.into(),
            classname: "tests.test_cli".into(),
            outcome,
        }
    }

    fn item(id: &str, kind: VerifierKind, target: Option<&str>) -> SpecItem {
        SpecItem {
            spec_id: id.into(),
            requirement: "r".into(),
            verifier: Verifier {
                kind,
                target: target.map(str::to_owned),
            },
        }
    }

    #[test]
    fn a_test_is_met_only_when_every_case_of_its_name_passed() {
        let cases = vec![
            case("test_flag", CaseOutcome::Passed),
            case("test_b", CaseOutcome::Failed),
        ];
        assert!(test_met("test_flag", &cases));
        assert!(test_met("tests.test_cli.test_flag", &cases));
        assert!(test_met("tests.test_cli::test_flag", &cases));
        assert!(!test_met("test_b", &cases));
        assert!(!test_met("test_missing", &cases));
        let mixed = vec![
            case("t", CaseOutcome::Passed),
            case("t", CaseOutcome::Skipped),
        ];
        assert!(!test_met("t", &mixed));
    }

    #[test]
    fn symbols_come_from_added_lines_only() {
        let diff = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-OLD = '--old'\n+NEW = '--flag'\n+++i;\n";
        let added = added_lines(diff);
        assert_eq!(added, vec!["NEW = '--flag'", "++i;"]);
        assert!(symbol_met("--flag", &added));
        assert!(!symbol_met("--old", &added));
        assert!(!symbol_met("", &added));
    }

    #[test]
    fn manual_items_are_not_judged() {
        let items = vec![
            item("S1", VerifierKind::Test, Some("test_flag")),
            item("S2", VerifierKind::Manual, None),
            item("S3", VerifierKind::Symbol, Some("--flag")),
        ];
        let judged = judge(&items, &[case("test_flag", CaseOutcome::Passed)], &[]);
        let got: Vec<(&str, bool)> = judged
            .iter()
            .map(|(i, m)| (i.spec_id.as_str(), *m))
            .collect();
        assert_eq!(got, vec![("S1", true), ("S3", false)]);
    }
}
