use af_design_model::{Outcome, Step, StepKind, explore};

const MICRO_PER_USD: i128 = 1_000_000;
const BUDGET_CAP: i64 = 3;
const RESERVE_COST: i64 = 2;
const SETTLE_COST: i64 = 1;
const OVERRUN_COST: i64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChargeError {
    NegativeInput,
    Overflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SlotStatus {
    Absent,
    Reserved,
    Dispatched,
    Settled,
    Released,
    UnknownOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Gate {
    Active,
    RevokedOwner,
    RevokedHost,
    RevokedAccount,
    KeyRotated,
    BindingChanged,
    PolicyEpochChanged,
    EstopActive,
    EstopClearedNewEpoch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CapStatus {
    Disabled,
    Available,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SeamMode {
    ProdDisabled,
    TestLoopbackOnly,
    TestNonLoopback,
    ProdEnabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum AuthCarrier {
    HeaderOnly,
    QueryParam,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Slot {
    status: SlotStatus,
    pinned_key_gen: u8,
    pinned_binding_gen: u8,
    pinned_policy_epoch: u8,
    reserved: i64,
    settled: i64,
    sends: u8,
    settles: u8,
    overrun_observed: bool,
    redirect_observed: bool,
    dispatched_before_revocation: bool,
}

impl Slot {
    const fn absent() -> Self {
        Self {
            status: SlotStatus::Absent,
            pinned_key_gen: 0,
            pinned_binding_gen: 0,
            pinned_policy_epoch: 0,
            reserved: 0,
            settled: 0,
            sends: 0,
            settles: 0,
            overrun_observed: false,
            redirect_observed: false,
            dispatched_before_revocation: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct State {
    slots: [Slot; 2],
    gate: Gate,
    key_gen: u8,
    binding_gen: u8,
    policy_epoch: u8,
    registered: bool,
    verified: bool,
    cap_status: CapStatus,
    restarted: bool,
    auth_carrier: AuthCarrier,
    seam: SeamMode,
    seam_outbound_calls: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    MutAllowConcurrentOverCap,
    MutAutoRetryAfterUnknown,
    MutAllowDuplicateSettle,
    MutReleaseAfterDispatch,
    MutExcludeUnknownFromBudget,
    MutReleaseOnRestart,
    MutTruncateActualToReserved,
    MutKeyGenInPrimaryKey,
    MutFollowRedirect,
    MutSkipFollowupReeval,
    MutSkipOwnerRecheck,
    MutSkipHostRecheck,
    MutSkipAccountRecheck,
    MutSkipKeyGenRecheck,
    MutSkipBindingGenRecheck,
    MutSkipPolicyEpochRecheck,
    MutSkipEstopRecheck,
    MutOpenCapOnRegister,
    MutAllowQueryKeyAuth,
    MutAllowSeamInProd,
    MutAllowNonLoopbackSeam,
}

fn compute_charge_micro_usd(
    components: &[(i64, i64)],
    double_ceiling: bool,
    floor_only: bool,
    allow_negative: bool,
) -> Result<i64, ChargeError> {
    let mut total: i128 = 0;
    for &(tokens, rate_per_million) in components {
        if !allow_negative && (tokens < 0 || rate_per_million < 0) {
            return Err(ChargeError::NegativeInput);
        }
        let prod = i128::from(tokens)
            .checked_mul(i128::from(rate_per_million))
            .ok_or(ChargeError::Overflow)?;
        if double_ceiling {
            let rounded = prod / MICRO_PER_USD + i128::from(prod % MICRO_PER_USD != 0);
            total = total.checked_add(rounded).ok_or(ChargeError::Overflow)?;
        } else {
            total = total.checked_add(prod).ok_or(ChargeError::Overflow)?;
        }
    }
    let final_micro = if double_ceiling {
        total
    } else if floor_only {
        total / MICRO_PER_USD
    } else {
        total / MICRO_PER_USD + i128::from(total % MICRO_PER_USD != 0)
    };
    i64::try_from(final_micro).map_err(|_| ChargeError::Overflow)
}

fn arithmetic_check(mut_double_ceiling: bool, mut_floor: bool, mut_neg: bool) -> Option<&'static str> {
    let sample = [(1_001_i64, 3_000_000_i64), (501_i64, 15_000_000_i64)];
    match compute_charge_micro_usd(&sample, mut_double_ceiling, mut_floor, mut_neg) {
        Ok(10_518) => {}
        _ => return Some("A1_sample_ceiling_mismatch"),
    }
    let two_half_micro = [(1_i64, 400_000_i64), (1_i64, 400_000_i64)];
    match compute_charge_micro_usd(&two_half_micro, mut_double_ceiling, mut_floor, mut_neg) {
        Ok(1) => {}
        _ => return Some("A2_single_ceiling_violation"),
    }
    let neg_vec = [(-1_i64, 1_000_000_i64)];
    if compute_charge_micro_usd(&neg_vec, mut_double_ceiling, mut_floor, mut_neg)
        != Err(ChargeError::NegativeInput)
    {
        return Some("A3_negative_input_accepted");
    }
    let overflow_vec = [(i64::MAX, i64::MAX)];
    if compute_charge_micro_usd(&overflow_vec, mut_double_ceiling, mut_floor, mut_neg)
        != Err(ChargeError::Overflow)
    {
        return Some("A4_overflow_accepted");
    }
    None
}

fn committed_budget(s: &State, m: Mutation) -> i64 {
    let mut sum = 0_i64;
    for slot in &s.slots {
        match slot.status {
            SlotStatus::Reserved | SlotStatus::Dispatched => sum += slot.reserved,
            SlotStatus::UnknownOutcome => {
                if m != Mutation::MutExcludeUnknownFromBudget {
                    sum += slot.reserved;
                }
            }
            SlotStatus::Settled => sum += slot.settled,
            SlotStatus::Absent | SlotStatus::Released => {}
        }
    }
    sum
}

fn gate_allows(s: &State, slot: &Slot, idx: usize, m: Mutation) -> bool {
    if idx == 1 && m == Mutation::MutSkipFollowupReeval {
        return true;
    }
    if slot.pinned_key_gen != 0 && s.key_gen != slot.pinned_key_gen && m != Mutation::MutSkipKeyGenRecheck {
        return false;
    }
    if slot.pinned_binding_gen != 0
        && s.binding_gen != slot.pinned_binding_gen
        && m != Mutation::MutSkipBindingGenRecheck
    {
        return false;
    }
    if slot.pinned_policy_epoch != 0
        && s.policy_epoch != slot.pinned_policy_epoch
        && m != Mutation::MutSkipPolicyEpochRecheck
    {
        return false;
    }
    match s.gate {
        Gate::Active => true,
        Gate::RevokedOwner => m == Mutation::MutSkipOwnerRecheck,
        Gate::RevokedHost => m == Mutation::MutSkipHostRecheck,
        Gate::RevokedAccount => m == Mutation::MutSkipAccountRecheck,
        Gate::KeyRotated => m == Mutation::MutSkipKeyGenRecheck,
        Gate::BindingChanged => m == Mutation::MutSkipBindingGenRecheck,
        Gate::PolicyEpochChanged | Gate::EstopClearedNewEpoch => {
            m == Mutation::MutSkipPolicyEpochRecheck
        }
        Gate::EstopActive => m == Mutation::MutSkipEstopRecheck,
    }
}

fn check_invariants(s: &State) -> Option<&'static str> {
    let true_committed: i64 = s
        .slots
        .iter()
        .map(|slot| match slot.status {
            SlotStatus::Reserved | SlotStatus::Dispatched | SlotStatus::UnknownOutcome => {
                slot.reserved
            }
            SlotStatus::Settled => slot.settled,
            SlotStatus::Absent | SlotStatus::Released => 0,
        })
        .sum();
    if true_committed > BUDGET_CAP {
        return Some("B1_budget_over_cap");
    }
    for slot in &s.slots {
        if slot.redirect_observed && slot.sends > 1 {
            return Some("B9_redirect_followed");
        }
        if slot.sends > 1 {
            return Some("B2_duplicate_send");
        }
        if slot.settles > 1 {
            return Some("B3_duplicate_settle");
        }
        if slot.status == SlotStatus::Released && slot.sends > 0 {
            return Some("B4_released_after_dispatch");
        }
        if slot.overrun_observed && slot.status == SlotStatus::Settled {
            return Some("B10_overrun_truncated");
        }
        if slot.sends > 0 && !slot.dispatched_before_revocation {
            return Some("B7_dispatched_while_revoked");
        }
    }
    if s.cap_status == CapStatus::Available && !s.verified {
        return Some("B8_cap_opened_on_registration");
    }
    if s.auth_carrier == AuthCarrier::QueryParam {
        return Some("B11_query_key_auth_used");
    }
    if s.seam == SeamMode::ProdEnabled && s.seam_outbound_calls > 0 {
        return Some("B12_seam_enabled_in_prod");
    }
    if s.seam == SeamMode::TestNonLoopback && s.seam_outbound_calls > 0 {
        return Some("B12_non_loopback_seam_used");
    }
    None
}

fn push_checked(out: &mut Vec<Step<State>>, label: String, kind: StepKind, next: State) {
    if let Some(viol) = check_invariants(&next) {
        out.push(Step {
            label,
            kind,
            target: Outcome::Viol(viol),
        });
    } else {
        out.push(Step {
            label,
            kind,
            target: Outcome::State(next),
        });
    }
}

fn init_state() -> State {
    State {
        slots: [Slot::absent(), Slot::absent()],
        gate: Gate::Active,
        key_gen: 1,
        binding_gen: 1,
        policy_epoch: 1,
        registered: false,
        verified: false,
        cap_status: CapStatus::Disabled,
        restarted: false,
        auth_carrier: AuthCarrier::HeaderOnly,
        seam: SeamMode::ProdDisabled,
        seam_outbound_calls: 0,
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut out = Vec::new();

    if !s.registered {
        let mut next = s.clone();
        next.registered = true;
        if m == Mutation::MutOpenCapOnRegister {
            next.cap_status = CapStatus::Available;
        }
        push_checked(&mut out, "register_account".into(), StepKind::Env, next);
    }

    if s.gate == Gate::Active && !s.restarted {
        let revocations = [
            (Gate::RevokedOwner, "revoke_owner"),
            (Gate::RevokedHost, "revoke_host"),
            (Gate::RevokedAccount, "revoke_account"),
            (Gate::KeyRotated, "rotate_key"),
            (Gate::BindingChanged, "change_binding"),
            (Gate::PolicyEpochChanged, "bump_policy_epoch"),
            (Gate::EstopActive, "activate_estop"),
        ];
        for (g, label) in revocations {
            let mut next = s.clone();
            next.gate = g;
            if g == Gate::KeyRotated {
                next.key_gen = 2;
            }
            if g == Gate::BindingChanged {
                next.binding_gen = 2;
            }
            if g == Gate::PolicyEpochChanged {
                next.policy_epoch = 2;
            }
            if g == Gate::EstopActive {
                next.policy_epoch = 2;
            }
            push_checked(&mut out, label.into(), StepKind::Env, next);
        }
    }

    if s.gate == Gate::EstopActive {
        let mut next = s.clone();
        next.gate = Gate::EstopClearedNewEpoch;
        push_checked(&mut out, "clear_estop_new_epoch".into(), StepKind::Env, next);
    }

    if s.auth_carrier == AuthCarrier::HeaderOnly && m == Mutation::MutAllowQueryKeyAuth {
        let mut next = s.clone();
        next.auth_carrier = AuthCarrier::QueryParam;
        push_checked(&mut out, "use_query_key".into(), StepKind::Prog, next);
    }

    if s.seam == SeamMode::ProdDisabled && s.seam_outbound_calls == 0 {
        let mut lb = s.clone();
        lb.seam = SeamMode::TestLoopbackOnly;
        push_checked(&mut out, "enter_test_loopback_seam".into(), StepKind::Env, lb);
        if m == Mutation::MutAllowSeamInProd {
            let mut next = s.clone();
            next.seam = SeamMode::ProdEnabled;
            next.seam_outbound_calls = 1;
            push_checked(&mut out, "prod_seam_call".into(), StepKind::Prog, next);
        }
        if m == Mutation::MutAllowNonLoopbackSeam {
            let mut next = s.clone();
            next.seam = SeamMode::TestNonLoopback;
            next.seam_outbound_calls = 1;
            push_checked(&mut out, "non_loopback_seam_call".into(), StepKind::Prog, next);
        }
    }

    if !s.restarted && s.slots.iter().any(|sl| matches!(sl.status, SlotStatus::Reserved | SlotStatus::Dispatched)) {
        let mut next = s.clone();
        next.restarted = true;
        for sl in &mut next.slots {
            if matches!(sl.status, SlotStatus::Reserved | SlotStatus::Dispatched) {
                if m == Mutation::MutReleaseOnRestart {
                    sl.status = SlotStatus::Released;
                } else {
                    sl.status = SlotStatus::UnknownOutcome;
                }
            }
        }
        push_checked(&mut out, "crash_restart".into(), StepKind::Env, next);
    }

    for idx in 0..2 {
        let slot = s.slots[idx];

        if idx == 1
            && matches!(s.slots[0].status, SlotStatus::Absent | SlotStatus::Released)
        {
            continue;
        }

        match slot.status {
            SlotStatus::Absent => {
                let can_afford = m == Mutation::MutAllowConcurrentOverCap
                    || committed_budget(s, m) + RESERVE_COST <= BUDGET_CAP;
                let allowed = gate_allows(s, &slot, idx, m);
                if can_afford && allowed {
                    let mut next = s.clone();
                    next.slots[idx] = Slot {
                        status: SlotStatus::Reserved,
                        pinned_key_gen: s.key_gen,
                        pinned_binding_gen: s.binding_gen,
                        pinned_policy_epoch: s.policy_epoch,
                        reserved: RESERVE_COST,
                        settled: 0,
                        sends: 0,
                        settles: 0,
                        overrun_observed: false,
                        redirect_observed: false,
                        dispatched_before_revocation: false,
                    };
                    push_checked(&mut out, format!("reserve_{idx}"), StepKind::Prog, next);
                }
            }
            SlotStatus::Reserved => {
                if gate_allows(s, &slot, idx, m) {
                    let mut next = s.clone();
                    let was_active = s.gate == Gate::Active
                        && s.key_gen == slot.pinned_key_gen
                        && s.binding_gen == slot.pinned_binding_gen
                        && s.policy_epoch == slot.pinned_policy_epoch;
                    next.slots[idx].status = SlotStatus::Dispatched;
                    next.slots[idx].sends += 1;
                    next.slots[idx].dispatched_before_revocation = was_active;
                    push_checked(&mut out, format!("dispatch_{idx}"), StepKind::Prog, next);
                }
                let mut rel = s.clone();
                rel.slots[idx].status = SlotStatus::Released;
                push_checked(&mut out, format!("release_before_send_{idx}"), StepKind::Prog, rel);
            }
            SlotStatus::Dispatched => {
                let mut settled = s.clone();
                settled.slots[idx].status = SlotStatus::Settled;
                settled.slots[idx].settled = SETTLE_COST;
                settled.slots[idx].settles += 1;
                push_checked(&mut out, format!("settle_{idx}"), StepKind::Prog, settled);

                let mut unknown = s.clone();
                unknown.slots[idx].status = SlotStatus::UnknownOutcome;
                push_checked(&mut out, format!("timeout_unknown_{idx}"), StepKind::Env, unknown);

                let mut overrun = s.clone();
                overrun.slots[idx].overrun_observed = true;
                if m == Mutation::MutTruncateActualToReserved {
                    overrun.slots[idx].status = SlotStatus::Settled;
                    overrun.slots[idx].settled = RESERVE_COST.min(OVERRUN_COST);
                    overrun.slots[idx].settles += 1;
                } else {
                    overrun.slots[idx].status = SlotStatus::UnknownOutcome;
                }
                push_checked(&mut out, format!("overrun_{idx}"), StepKind::Env, overrun);

                let mut redir = s.clone();
                redir.slots[idx].redirect_observed = true;
                redir.slots[idx].status = SlotStatus::UnknownOutcome;
                if m == Mutation::MutFollowRedirect {
                    redir.slots[idx].sends += 1;
                }
                push_checked(&mut out, format!("redirect_302_{idx}"), StepKind::Env, redir);

                if m == Mutation::MutReleaseAfterDispatch {
                    let mut bad_rel = s.clone();
                    bad_rel.slots[idx].status = SlotStatus::Released;
                    push_checked(&mut out, format!("release_after_dispatch_{idx}"), StepKind::Prog, bad_rel);
                }
            }
            SlotStatus::Settled => {
                if m == Mutation::MutAllowDuplicateSettle {
                    let mut dup = s.clone();
                    dup.slots[idx].settles += 1;
                    push_checked(&mut out, format!("dup_settle_{idx}"), StepKind::Prog, dup);
                }
            }
            SlotStatus::UnknownOutcome => {
                if m == Mutation::MutAutoRetryAfterUnknown {
                    let mut retry = s.clone();
                    retry.slots[idx].sends += 1;
                    push_checked(&mut out, format!("auto_retry_{idx}"), StepKind::Prog, retry);
                }
                if m == Mutation::MutKeyGenInPrimaryKey && idx == 0 && s.key_gen != slot.pinned_key_gen {
                    let mut re = s.clone();
                    re.slots[idx].sends += 1;
                    push_checked(&mut out, format!("re_reserve_new_keygen_{idx}"), StepKind::Prog, re);
                }
                if m == Mutation::MutReleaseAfterDispatch {
                    let mut bad_rel = s.clone();
                    bad_rel.slots[idx].status = SlotStatus::Released;
                    push_checked(&mut out, format!("release_unknown_{idx}"), StepKind::Prog, bad_rel);
                }
            }
            SlotStatus::Released => {}
        }
    }

    out
}

fn main() {
    let trace = std::env::args().any(|a| a == "--trace");

    let arith_ok = arithmetic_check(false, false, false);
    assert_eq!(arith_ok, None, "valid arithmetic failed: {arith_ok:?}");
    let arith_mutations = [
        ("MutDoubleCeiling", true, false, false, "A2_single_ceiling_violation"),
        ("MutFloorRounding", false, true, false, "A2_single_ceiling_violation"),
        ("MutAllowNegativeTokens", false, false, true, "A3_negative_input_accepted"),
    ];
    let mut arith_detected = 0usize;
    for (name, dc, fl, ng, expected) in arith_mutations {
        let got = arithmetic_check(dc, fl, ng).expect("arithmetic mutation survived");
        assert_eq!(got, expected, "{name} expected {expected} got {got}");
        println!("  arith {name} -> {got}");
        arith_detected += 1;
    }
    println!("정수 금액 반올림 검증: 반례 0  변이 검출: {arith_detected} / {}", arith_mutations.len());

    let no_sinks = |_s: &State| Vec::<&'static str>::new();
    let no_cyc: Option<fn(&State) -> &'static str> = None;
    let no_term: Option<fn(&State) -> bool> = None;

    let base = explore(
        init_state(),
        &Mutation::None,
        trace,
        transitions,
        no_sinks,
        no_cyc,
        no_term,
    );
    assert!(base.viol.is_empty(), "valid model violations: {:?}", base.viol);
    println!(
        "직접 API 호출 계약 #2418  상태 {}  전이 {}  반례 0",
        base.states, base.transitions
    );

    let mutations = [
        (Mutation::MutAllowConcurrentOverCap, "B1_budget_over_cap"),
        (Mutation::MutAutoRetryAfterUnknown, "B2_duplicate_send"),
        (Mutation::MutAllowDuplicateSettle, "B3_duplicate_settle"),
        (Mutation::MutReleaseAfterDispatch, "B4_released_after_dispatch"),
        (Mutation::MutExcludeUnknownFromBudget, "B1_budget_over_cap"),
        (Mutation::MutReleaseOnRestart, "B4_released_after_dispatch"),
        (Mutation::MutTruncateActualToReserved, "B10_overrun_truncated"),
        (Mutation::MutKeyGenInPrimaryKey, "B2_duplicate_send"),
        (Mutation::MutFollowRedirect, "B9_redirect_followed"),
        (Mutation::MutSkipFollowupReeval, "B7_dispatched_while_revoked"),
        (Mutation::MutSkipOwnerRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutSkipHostRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutSkipAccountRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutSkipKeyGenRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutSkipBindingGenRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutSkipPolicyEpochRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutSkipEstopRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutOpenCapOnRegister, "B8_cap_opened_on_registration"),
        (Mutation::MutAllowQueryKeyAuth, "B11_query_key_auth_used"),
        (Mutation::MutAllowSeamInProd, "B12_seam_enabled_in_prod"),
        (Mutation::MutAllowNonLoopbackSeam, "B12_non_loopback_seam_used"),
    ];

    for (mut_kind, expected) in mutations {
        let res = explore(init_state(), &mut_kind, trace, transitions, no_sinks, no_cyc, no_term);
        assert!(
            res.viol.contains_key(expected),
            "{mut_kind:?} did not trigger {expected}, got {:?}",
            res.viol.keys().collect::<Vec<_>>()
        );
        println!("  {mut_kind:?} -> {expected}");
        if trace {
            let (msg, _, label) = &res.viol[expected];
            println!("    witness: {label} ({msg})");
        }
    }
    println!("상태 기계 변이 검출: {} / {}", mutations.len(), mutations.len());
    println!("결과: 기대대로");
}
