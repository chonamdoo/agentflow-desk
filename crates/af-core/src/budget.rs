//! Pure controller-spawned launch admission (§16.3). Not a billing cap.
use alloc::vec::Vec;

use crate::decision::Blocked;
use crate::ledger::Record;
use crate::policy::ControllerBudget;
use crate::record::{CostCall, CostKind, CostStatus, Payload};

const SCALE: f64 = 1_000_000.0;

/// Caps round down; measured debits round up. No binary floating sum is
/// used for admission. The stored cost estimate itself remains unchanged.
pub fn cap_micros(usd: f64) -> Option<u64> {
    let scaled = usd * SCALE;
    (usd.is_finite() && usd >= 0.0 && scaled < u64::MAX as f64).then_some(scaled as u64)
}

fn debit_micros(usd: f64) -> Option<u64> {
    let floor = cap_micros(usd)?;
    if (floor as f64) < usd * SCALE {
        floor.checked_add(1)
    } else {
        Some(floor)
    }
}

/// The USD value recorded in a reservation (at micro-USD precision).
pub fn reservation_usd(budget: &ControllerBudget) -> Option<f64> {
    let n = cap_micros(budget.call_usd)?;
    (n > 0).then_some(n as f64 / SCALE)
}

type CallRow<'a> = (&'a str, &'a CostCall, Option<f64>);

fn calls(records: &[Record]) -> Result<Vec<CallRow<'_>>, Blocked> {
    let mut latest: Vec<CallRow<'_>> = Vec::new();
    for record in records {
        let Payload::CostCall(call) = &record.payload else {
            continue;
        };
        if call.kind == CostKind::Worker
            && call.status == CostStatus::Incomplete
            && let (Some(task), Some(attempt)) = (record.task.as_deref(), record.attempt)
            && crate::next::managed_unstarted_retired(records, task, attempt)
        {
            continue;
        }
        let pos = latest
            .iter()
            .position(|(id, _, _)| *id == call.call_id.as_str());
        let previous = pos.map(|i| (latest[i].1, latest[i].2));
        if previous.is_some_and(|(p, r)| {
            p.kind != call.kind
                || (r.is_some() && call.reserved_usd.is_some() && r != call.reserved_usd)
        }) {
            return Err(Blocked::BudgetUnknown);
        }
        let reservation = call.reserved_usd.or_else(|| previous.and_then(|(_, r)| r));
        if let Some(i) = pos {
            latest[i] = (call.call_id.as_str(), call, reservation);
        } else {
            latest.push((call.call_id.as_str(), call, reservation));
        }
    }
    Ok(latest)
}

/// Pending calls of this invocation are already admitted. A Review
/// decision may collect or wait for them; it is not permission to reserve
/// another batch. The IO controller still verifies live job ownership.
pub fn pending_review(records: &[Record], invocation: &str) -> bool {
    calls(records).is_ok_and(|calls| {
        calls.iter().any(|(_, c, _)| {
            c.kind == CostKind::Reviewer
                && c.status == CostStatus::Incomplete
                && c.node_invocation.as_deref() == Some(invocation)
        })
    })
}

/// Check a *new* batch under the caller's existing run lock before spawn.
/// Host-session usage is intentionally outside this controller allowance.
pub fn admission(
    records: &[Record],
    budget: Option<&ControllerBudget>,
    new_calls: u64,
) -> Result<(), Blocked> {
    let Some(budget) = budget else { return Ok(()) };
    let mut cap = cap_micros(budget.run_usd).ok_or(Blocked::BudgetUnknown)?;
    if let Some(job) = budget.job_ceiling_usd {
        cap = cap.min(cap_micros(job).ok_or(Blocked::BudgetUnknown)?);
    }
    let each = cap_micros(budget.call_usd)
        .filter(|n| *n > 0)
        .ok_or(Blocked::BudgetUnknown)?;
    let mut debit = 0u64;
    let mut unknown = false;
    for (_, call, reservation) in calls(records)? {
        if call.kind == CostKind::Host {
            continue;
        }
        let observed = matches!(
            call.status,
            CostStatus::Observed | CostStatus::ObservedFromTranscript
        );
        let charged = if observed {
            call.usd.or(reservation)
        } else {
            reservation
        };
        match charged.and_then(debit_micros) {
            Some(n) => debit = debit.checked_add(n).ok_or(Blocked::Budget)?,
            None => unknown = true,
        }
    }
    if debit > cap {
        return Err(Blocked::Budget);
    }
    if unknown {
        return Err(Blocked::BudgetUnknown);
    }
    let reserved = each.checked_mul(new_calls).ok_or(Blocked::Budget)?;
    if reserved > cap - debit {
        Err(Blocked::Budget)
    } else {
        Ok(())
    }
}
