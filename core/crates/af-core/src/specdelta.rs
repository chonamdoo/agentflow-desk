//! The SPEC delta (design §5 `spec.observed`·§6 `spec confirm`, R11 midrun
//! r1 §4.1·§4.2·§5.2; §20.2 PR 13) — pure functions of SPEC items and
//! ledger records.
//!
//! - [`delta`]: the artifact's items against the latest rev's items —
//!   `added`·`modified`·`deleted`, ordered by `spec_id`;
//! - [`delta_digest`]: `sha256(canonical items)`, `None` for no change;
//! - [`item_digest`]: the content digest a `manual` approval is bound to
//!   (`approval.spec_item.item_digest`: valid while the item is unchanged);
//! - [`pending`]: the latest `spec.observed` whose delta no
//!   `spec.delta_confirmed` carries — the run-scope `wait` (§14.1 대기 행).

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;

use crate::ledger::{Record, canonical, sha256_hex};
use crate::record::{DeltaKind, Payload, Seq, SpecDeltaItem, SpecItem, SpecObserved};

/// G-P6 field limit (잠정 §31): a requirement is at most 1 KiB (bytes).
pub const REQUIREMENT_MAX_BYTES: usize = 1024;
/// G-P6 item-count limit (잠정 §31): a SPEC rev holds at most 200 items.
pub const ITEMS_MAX: usize = 200;

pub enum ConfirmationLimit {
    Items(usize),
    Requirement(usize),
}

pub fn validate_confirmation_limits(
    latest: &[SpecItem],
    changes: &[SpecDeltaItem],
) -> Result<(), ConfirmationLimit> {
    let mut ids: BTreeSet<&str> =
        crate::sort::btree_set(latest.iter().map(|item| item.spec_id.as_str()));
    for change in changes {
        if change.kind == DeltaKind::Deleted {
            ids.remove(change.spec_id.as_str());
        } else {
            ids.insert(change.spec_id.as_str());
        }
    }
    if ids.len() > ITEMS_MAX {
        return Err(ConfirmationLimit::Items(ids.len()));
    }
    if let Some(index) = changes.iter().position(|change| {
        change
            .requirement_after
            .as_ref()
            .is_some_and(|requirement| requirement.len() > REQUIREMENT_MAX_BYTES)
    }) {
        return Err(ConfirmationLimit::Requirement(index));
    }
    Ok(())
}

/// The content digest of one item: `sha256(canonical {spec_id,
/// requirement, verifier})`.
pub fn item_digest(item: &SpecItem) -> String {
    crate::next::item_digest(item)
}

/// The delta of `artifact` against `latest`, ordered by `spec_id`.
pub fn delta(latest: &[SpecItem], artifact: &[SpecItem]) -> Vec<SpecDeltaItem> {
    let mut out = Vec::new();
    for item in artifact {
        match latest.iter().find(|l| l.spec_id == item.spec_id) {
            None => out.push(SpecDeltaItem {
                kind: DeltaKind::Added,
                spec_id: item.spec_id.clone(),
                requirement_before: None,
                requirement_after: Some(item.requirement.clone()),
                verifier: item.verifier.clone(),
            }),
            Some(before) if before != item => out.push(SpecDeltaItem {
                kind: DeltaKind::Modified,
                spec_id: item.spec_id.clone(),
                requirement_before: Some(before.requirement.clone()),
                requirement_after: Some(item.requirement.clone()),
                verifier: item.verifier.clone(),
            }),
            Some(_) => {}
        }
    }
    for before in latest {
        if !artifact.iter().any(|a| a.spec_id == before.spec_id) {
            out.push(SpecDeltaItem {
                kind: DeltaKind::Deleted,
                spec_id: before.spec_id.clone(),
                requirement_before: Some(before.requirement.clone()),
                requirement_after: None,
                verifier: before.verifier.clone(),
            });
        }
    }
    crate::sort::by(&mut out, &mut |a, b| a.spec_id.cmp(&b.spec_id));
    out
}

/// `sha256(canonical items)`; `None` when nothing changed.
pub fn delta_digest(items: &[SpecDeltaItem]) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let value = serde_json::to_value(items).expect("delta items serialise");
    Some(sha256_hex(&canonical(&value)))
}

/// The latest `spec.observed` with its seq.
pub fn latest_observed(records: &[Record]) -> Option<(Seq, &SpecObserved)> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::SpecObserved(o) => Some((r.seq, o)),
        _ => None,
    })
}

/// The pending observation: the latest `spec.observed` has a delta and no
/// `spec.delta_confirmed` **after it** carries that digest (R11 §5.2: a
/// confirmation binds to the observation it confirms — an earlier
/// confirmation of an equal delta does not settle a new observation).
pub fn pending(records: &[Record]) -> Option<(Seq, &SpecObserved)> {
    let (seq, observed) = latest_observed(records)?;
    let digest = observed.delta_digest.as_deref()?;
    let confirmed = records.iter().any(|r| {
        r.seq > seq
            && matches!(&r.payload, Payload::SpecDeltaConfirmed(d) if d.delta_digest == digest)
    });
    (!confirmed).then_some((seq, observed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Verifier, VerifierKind};

    fn item(id: &str, text: &str) -> SpecItem {
        SpecItem {
            spec_id: id.into(),
            requirement: text.into(),
            verifier: Verifier {
                kind: VerifierKind::Manual,
                target: None,
            },
        }
    }

    #[test]
    fn delta_is_ordered_and_digest_is_none_without_change() {
        let latest = [item("S2", "b"), item("S1", "a")];
        assert!(delta(&latest, &[item("S1", "a"), item("S2", "b")]).is_empty());
        assert_eq!(delta_digest(&[]), None);
        let d = delta(&latest, &[item("S3", "c"), item("S1", "a2")]);
        let kinds: Vec<_> = d.iter().map(|i| (i.spec_id.as_str(), i.kind)).collect();
        assert_eq!(
            kinds,
            [
                ("S1", DeltaKind::Modified),
                ("S2", DeltaKind::Deleted),
                ("S3", DeltaKind::Added)
            ]
        );
        // The digest is a function of the items only (order is canonical).
        let again = delta(
            &[item("S1", "a"), item("S2", "b")],
            &[item("S1", "a2"), item("S3", "c")],
        );
        assert_eq!(delta_digest(&d), delta_digest(&again));
    }

    #[test]
    fn item_digest_changes_with_the_text_only() {
        assert_eq!(item_digest(&item("S1", "a")), item_digest(&item("S1", "a")));
        assert_ne!(item_digest(&item("S1", "a")), item_digest(&item("S1", "b")));
    }
}
