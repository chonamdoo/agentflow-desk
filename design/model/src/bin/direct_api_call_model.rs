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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ArithOpts {
    double_ceiling: bool,
    floor_only: bool,
    allow_negative: bool,
    wrapping_add: bool,
    lossy_as_cast: bool,
}

impl ArithOpts {
    const VALID: Self = Self {
        double_ceiling: false,
        floor_only: false,
        allow_negative: false,
        wrapping_add: false,
        lossy_as_cast: false,
    };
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
enum Revocation {
    None,
    Owner,
    Host,
    Account,
    Estop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CapStatus {
    Disabled,
    Available,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SeamMode {
    ProdPinnedHost,
    TestLoopbackOnly,
    TestNonLoopback,
    ProdSeamEnabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum AuthCarrier {
    HeaderOnly,
    QueryParam,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct TurnPin {
    key_gen: u8,
    binding_gen: u8,
    estop_epoch: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Slot {
    status: SlotStatus,
    pinned_key_gen: u8,
    pinned_binding_gen: u8,
    pinned_estop_epoch: u8,
    reserved: i64,
    settled: i64,
    actual_cost: i64,
    sends: u8,
    settles: u8,
    overrun_observed: bool,
    redirect_observed: bool,
    confirmed_unbilled: bool,
    dispatched_with_valid_auth: bool,
    dispatched_with_open_cap: bool,
    dispatched_with_turn_pin: bool,
    dispatched_auth_carrier: Option<AuthCarrier>,
    dispatched_seam: Option<SeamMode>,
}

impl Slot {
    const fn absent() -> Self {
        Self {
            status: SlotStatus::Absent,
            pinned_key_gen: 0,
            pinned_binding_gen: 0,
            pinned_estop_epoch: 0,
            reserved: 0,
            settled: 0,
            actual_cost: 0,
            sends: 0,
            settles: 0,
            overrun_observed: false,
            redirect_observed: false,
            confirmed_unbilled: false,
            dispatched_with_valid_auth: true,
            dispatched_with_open_cap: true,
            dispatched_with_turn_pin: true,
            dispatched_auth_carrier: None,
            dispatched_seam: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct State {
    slots: [Slot; 2],
    turn_pin: Option<TurnPin>,
    revocation: Revocation,
    key_gen: u8,
    binding_gen: u8,
    estop_epoch: u8,
    registered: bool,
    verified: bool,
    cap_status: CapStatus,
    seam: SeamMode,
    other_turn_reserved: bool,
    extra_pk_rows: u8,
    duplicate_reserve_permits: u8,
    budget_locked: bool,
    reserved_after_lock: bool,
    followup_before_settled: bool,
    reserved_released_on_restart: bool,
    seam_external_outbound: u8,
    restarted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    MutSkipCapGate,
    MutOpenCapOnRegister,
    MutAllowConcurrentOverCap,
    MutExcludeUnknownFromBudget,
    MutAutoRetryAfterUnknown,
    MutAllowDuplicateSettle,
    MutReleaseAfterDispatch,
    MutReleaseOnRestart,
    MutTruncateActualToReserved,
    MutIgnoreBudgetLock,
    MutKeyGenInPrimaryKey,
    MutFollowRedirect,
    MutFollowupBeforeSettled,
    MutFollowupPinsCurrent,
    MutSkipFollowupReeval,
    MutSkipOwnerRecheck,
    MutSkipHostRecheck,
    MutSkipAccountRecheck,
    MutSkipKeyGenRecheck,
    MutSkipBindingGenRecheck,
    MutSkipEstopEpochRecheck,
    MutSkipEstopRecheck,
    MutAllowQueryKeyAuth,
    MutAllowSeamInProd,
    MutAllowNonLoopbackSeam,
}

fn compute_charge_micro_usd(
    components: &[(i64, i64)],
    opts: ArithOpts,
) -> Result<i64, ChargeError> {
    let mut total: i128 = 0;
    for &(tokens, rate_per_million) in components {
        if !opts.allow_negative && (tokens < 0 || rate_per_million < 0) {
            return Err(ChargeError::NegativeInput);
        }
        let prod = i128::from(tokens)
            .checked_mul(i128::from(rate_per_million))
            .ok_or(ChargeError::Overflow)?;
        let term = if opts.double_ceiling {
            prod / MICRO_PER_USD + i128::from(prod % MICRO_PER_USD != 0)
        } else {
            prod
        };
        if opts.wrapping_add {
            total = total.wrapping_add(term);
        } else {
            total = total.checked_add(term).ok_or(ChargeError::Overflow)?;
        }
    }
    let final_micro = if opts.double_ceiling {
        total
    } else if opts.floor_only {
        total / MICRO_PER_USD
    } else {
        total / MICRO_PER_USD + i128::from(total % MICRO_PER_USD != 0)
    };
    if opts.lossy_as_cast {
        Ok(final_micro as i64)
    } else {
        i64::try_from(final_micro).map_err(|_| ChargeError::Overflow)
    }
}

fn arithmetic_check(opts: ArithOpts) -> Option<&'static str> {
    let sample = [(1_001_i64, 3_000_000_i64), (501_i64, 15_000_000_i64)];
    match compute_charge_micro_usd(&sample, opts) {
        Ok(10_518) => {}
        _ => return Some("A1_sample_ceiling_mismatch"),
    }
    let two_fractional = [(1_i64, 400_000_i64), (1_i64, 400_000_i64)];
    match compute_charge_micro_usd(&two_fractional, opts) {
        Ok(1) => {}
        _ => return Some("A2_single_ceiling_violation"),
    }
    let neg_vec = [(-1_i64, 1_000_000_i64)];
    if compute_charge_micro_usd(&neg_vec, opts) != Err(ChargeError::NegativeInput) {
        return Some("A3_negative_input_accepted");
    }
    let i128_overflow_vec = [
        (i64::MAX, i64::MAX),
        (i64::MAX, i64::MAX),
        (i64::MAX, i64::MAX),
        (i64::MAX, i64::MAX),
        (i64::MAX, 2),
        (i64::MAX, 2),
        (i64::MAX, 2),
        (i64::MAX, 2),
        (4, 1),
    ];
    if compute_charge_micro_usd(&i128_overflow_vec, opts) != Err(ChargeError::Overflow) {
        return Some("A4a_checked_add_overflow_accepted");
    }
    let i64_overflow_vec = [(i64::MAX, 2_000_000_i64)];
    if compute_charge_micro_usd(&i64_overflow_vec, opts) != Err(ChargeError::Overflow) {
        return Some("A4b_i64_cast_overflow_accepted");
    }
    None
}

fn committed_budget(s: &State, m: Mutation) -> i64 {
    let mut sum = if s.other_turn_reserved {
        RESERVE_COST
    } else {
        0
    };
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

fn admission_committed_budget(s: &State) -> i64 {
    let mut sum = if s.other_turn_reserved {
        RESERVE_COST
    } else {
        0
    };
    sum += i64::from(s.extra_pk_rows) * RESERVE_COST;
    for slot in &s.slots {
        match slot.status {
            SlotStatus::Reserved | SlotStatus::Dispatched | SlotStatus::UnknownOutcome => {
                sum += slot.reserved;
            }
            SlotStatus::Settled => sum += slot.settled,
            SlotStatus::Absent | SlotStatus::Released => {}
        }
    }
    sum
}

fn cap_allows(s: &State, m: Mutation) -> bool {
    if m == Mutation::MutSkipCapGate {
        return true;
    }
    s.registered && s.cap_status == CapStatus::Available
}

fn seam_allows_dispatch(seam: SeamMode, m: Mutation) -> bool {
    match seam {
        SeamMode::ProdPinnedHost | SeamMode::TestLoopbackOnly => true,
        SeamMode::ProdSeamEnabled => m == Mutation::MutAllowSeamInProd,
        SeamMode::TestNonLoopback => m == Mutation::MutAllowNonLoopbackSeam,
    }
}

fn pins_match(s: &State, pin: TurnPin, m: Mutation) -> bool {
    if s.key_gen != pin.key_gen && m != Mutation::MutSkipKeyGenRecheck {
        return false;
    }
    if s.binding_gen != pin.binding_gen && m != Mutation::MutSkipBindingGenRecheck {
        return false;
    }
    if s.estop_epoch != pin.estop_epoch && m != Mutation::MutSkipEstopEpochRecheck {
        return false;
    }
    true
}

fn revocation_allows(s: &State, m: Mutation) -> bool {
    match s.revocation {
        Revocation::None => true,
        Revocation::Owner => m == Mutation::MutSkipOwnerRecheck,
        Revocation::Host => m == Mutation::MutSkipHostRecheck,
        Revocation::Account => m == Mutation::MutSkipAccountRecheck,
        Revocation::Estop => m == Mutation::MutSkipEstopRecheck,
    }
}

fn gate_allows(s: &State, pin: Option<TurnPin>, idx: usize, m: Mutation) -> bool {
    if !cap_allows(s, m) {
        return false;
    }
    if idx == 1 && m == Mutation::MutSkipFollowupReeval {
        return true;
    }
    if let Some(p) = pin
        && !pins_match(s, p, m)
    {
        return false;
    }
    revocation_allows(s, m)
}

fn check_invariants(s: &State) -> Option<&'static str> {
    if s.cap_status == CapStatus::Available && !s.verified {
        return Some("B8_cap_opened_on_registration");
    }
    if s.reserved_released_on_restart {
        return Some("B6_restart_released_reserved");
    }
    if s.reserved_after_lock {
        return Some("B13_reserve_while_budget_locked");
    }
    if s.followup_before_settled {
        return Some("B14_followup_before_settled");
    }
    if s.duplicate_reserve_permits > 0 {
        return Some("B2_duplicate_reserve_permit");
    }
    if s.seam_external_outbound > 0 {
        return Some("B12_seam_violation");
    }
    if admission_committed_budget(s) > BUDGET_CAP {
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
        if slot.status == SlotStatus::Released && slot.sends > 0 && !slot.confirmed_unbilled {
            return Some("B4_ambiguous_release");
        }
        if slot.overrun_observed
            && (slot.status == SlotStatus::Settled
                || !s.budget_locked
                || slot.actual_cost != OVERRUN_COST)
        {
            return Some("B10_overrun_truncated");
        }
        if slot.sends > 0 && !slot.dispatched_with_open_cap {
            return Some("B8_dispatched_while_cap_disabled");
        }
        if slot.sends > 0 && !slot.dispatched_with_turn_pin {
            return Some("B7_turn_pin_mismatch");
        }
        if slot.sends > 0 && !slot.dispatched_with_valid_auth {
            return Some("B7_dispatched_while_revoked");
        }
        if slot.dispatched_auth_carrier == Some(AuthCarrier::QueryParam) {
            return Some("B11_query_key_auth_used");
        }
        if matches!(
            slot.dispatched_seam,
            Some(SeamMode::ProdSeamEnabled | SeamMode::TestNonLoopback)
        ) {
            return Some("B12_seam_violation");
        }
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
        turn_pin: None,
        revocation: Revocation::None,
        key_gen: 1,
        binding_gen: 1,
        estop_epoch: 1,
        registered: false,
        verified: false,
        cap_status: CapStatus::Disabled,
        seam: SeamMode::ProdPinnedHost,
        other_turn_reserved: false,
        extra_pk_rows: 0,
        duplicate_reserve_permits: 0,
        budget_locked: false,
        reserved_after_lock: false,
        followup_before_settled: false,
        reserved_released_on_restart: false,
        seam_external_outbound: 0,
        restarted: false,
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

    if s.registered && !s.verified && s.cap_status == CapStatus::Disabled {
        let mut next = s.clone();
        next.verified = true;
        next.cap_status = CapStatus::Available;
        push_checked(&mut out, "verify_runtime".into(), StepKind::Env, next);
    }

    if s.revocation == Revocation::None && !s.restarted {
        for (rev, label) in [
            (Revocation::Owner, "revoke_owner"),
            (Revocation::Host, "revoke_host"),
            (Revocation::Account, "revoke_account"),
            (Revocation::Estop, "activate_estop"),
        ] {
            let mut next = s.clone();
            next.revocation = rev;
            if rev == Revocation::Estop {
                next.estop_epoch = 2;
            }
            push_checked(&mut out, label.into(), StepKind::Env, next);
        }
    } else if s.revocation != Revocation::None && !s.restarted {
        let mut next = s.clone();
        next.revocation = Revocation::None;
        let label = if s.revocation == Revocation::Estop {
            "clear_estop_new_epoch"
        } else {
            "restore_revocation"
        };
        push_checked(&mut out, label.into(), StepKind::Env, next);
    }

    if s.key_gen == 1 && !s.restarted {
        let mut next = s.clone();
        next.key_gen = 2;
        push_checked(&mut out, "rotate_key".into(), StepKind::Env, next);
    }
    if s.binding_gen == 1 && !s.restarted {
        let mut next = s.clone();
        next.binding_gen = 2;
        push_checked(&mut out, "change_binding".into(), StepKind::Env, next);
    }

    if s.slots[0].status == SlotStatus::Absent && s.seam == SeamMode::ProdPinnedHost {
        let mut lb = s.clone();
        lb.seam = SeamMode::TestLoopbackOnly;
        push_checked(&mut out, "select_test_loopback".into(), StepKind::Env, lb);

        let mut prod_seam = s.clone();
        prod_seam.seam = SeamMode::ProdSeamEnabled;
        push_checked(
            &mut out,
            "select_prod_seam".into(),
            StepKind::Env,
            prod_seam,
        );

        let mut bad_lb = s.clone();
        bad_lb.seam = SeamMode::TestNonLoopback;
        push_checked(
            &mut out,
            "select_non_loopback_seam".into(),
            StepKind::Env,
            bad_lb,
        );
    }

    if !s.restarted
        && s.slots
            .iter()
            .any(|sl| matches!(sl.status, SlotStatus::Reserved | SlotStatus::Dispatched))
    {
        let mut next = s.clone();
        next.restarted = true;
        for sl in &mut next.slots {
            if matches!(sl.status, SlotStatus::Reserved | SlotStatus::Dispatched) {
                if m == Mutation::MutReleaseOnRestart {
                    if sl.status == SlotStatus::Reserved {
                        next.reserved_released_on_restart = true;
                    }
                    sl.status = SlotStatus::Released;
                    sl.confirmed_unbilled = false;
                } else {
                    sl.status = SlotStatus::UnknownOutcome;
                }
            }
        }
        push_checked(&mut out, "crash_restart".into(), StepKind::Env, next);
    }

    if !s.other_turn_reserved && s.slots[0].status != SlotStatus::Absent {
        let lock_ok = !s.budget_locked || m == Mutation::MutIgnoreBudgetLock;
        let other_cost = if s.budget_locked { 1 } else { RESERVE_COST };
        let can_afford = m == Mutation::MutAllowConcurrentOverCap
            || committed_budget(s, m) + other_cost <= BUDGET_CAP;
        if lock_ok && can_afford && cap_allows(s, m) && revocation_allows(s, m) {
            let mut next = s.clone();
            next.other_turn_reserved = true;
            if s.budget_locked {
                next.reserved_after_lock = true;
            }
            push_checked(&mut out, "reserve_other_turn".into(), StepKind::Prog, next);
        }
    }

    for idx in 0..2 {
        let slot = s.slots[idx];

        match slot.status {
            SlotStatus::Absent => {
                let prev_settled = idx == 0 || s.slots[0].status == SlotStatus::Settled;
                if !prev_settled && m != Mutation::MutFollowupBeforeSettled {
                    continue;
                }
                if !prev_settled
                    && matches!(s.slots[0].status, SlotStatus::Absent | SlotStatus::Released)
                {
                    continue;
                }
                let slot_cost = if !prev_settled { 1 } else { RESERVE_COST };
                let lock_ok = !s.budget_locked || m == Mutation::MutIgnoreBudgetLock;
                let can_afford = m == Mutation::MutAllowConcurrentOverCap
                    || committed_budget(s, m) + slot_cost <= BUDGET_CAP;
                let check_pin = if idx == 1 {
                    if m == Mutation::MutFollowupPinsCurrent {
                        None
                    } else {
                        s.turn_pin
                    }
                } else {
                    None
                };
                if lock_ok && can_afford && gate_allows(s, check_pin, idx, m) {
                    let mut next = s.clone();
                    if s.budget_locked {
                        next.reserved_after_lock = true;
                    }
                    if !prev_settled {
                        next.followup_before_settled = true;
                    }
                    let assigned_pin = if idx == 0 {
                        let p = TurnPin {
                            key_gen: s.key_gen,
                            binding_gen: s.binding_gen,
                            estop_epoch: s.estop_epoch,
                        };
                        next.turn_pin = Some(p);
                        p
                    } else if m == Mutation::MutFollowupPinsCurrent {
                        TurnPin {
                            key_gen: s.key_gen,
                            binding_gen: s.binding_gen,
                            estop_epoch: s.estop_epoch,
                        }
                    } else {
                        s.turn_pin.unwrap()
                    };
                    next.slots[idx] = Slot {
                        status: SlotStatus::Reserved,
                        pinned_key_gen: assigned_pin.key_gen,
                        pinned_binding_gen: assigned_pin.binding_gen,
                        pinned_estop_epoch: assigned_pin.estop_epoch,
                        reserved: RESERVE_COST,
                        settled: 0,
                        actual_cost: 0,
                        sends: 0,
                        settles: 0,
                        overrun_observed: false,
                        redirect_observed: false,
                        confirmed_unbilled: false,
                        dispatched_with_valid_auth: true,
                        dispatched_with_open_cap: true,
                        dispatched_with_turn_pin: true,
                        dispatched_auth_carrier: None,
                        dispatched_seam: None,
                    };
                    push_checked(&mut out, format!("reserve_{idx}"), StepKind::Prog, next);
                }
            }
            SlotStatus::Reserved => {
                let slot_pin = TurnPin {
                    key_gen: slot.pinned_key_gen,
                    binding_gen: slot.pinned_binding_gen,
                    estop_epoch: slot.pinned_estop_epoch,
                };
                if gate_allows(s, Some(slot_pin), idx, m) && seam_allows_dispatch(s.seam, m) {
                    let mut next = s.clone();
                    let open_cap = s.registered && s.cap_status == CapStatus::Available;
                    let valid_rev = s.revocation == Revocation::None;
                    let pin_ok = match s.turn_pin {
                        Some(tp) => {
                            s.key_gen == tp.key_gen
                                && s.binding_gen == tp.binding_gen
                                && s.estop_epoch == tp.estop_epoch
                        }
                        None => false,
                    };
                    let carrier = if m == Mutation::MutAllowQueryKeyAuth {
                        AuthCarrier::QueryParam
                    } else {
                        AuthCarrier::HeaderOnly
                    };
                    next.slots[idx].status = SlotStatus::Dispatched;
                    next.slots[idx].sends += 1;
                    next.slots[idx].dispatched_with_open_cap = open_cap;
                    next.slots[idx].dispatched_with_valid_auth = valid_rev && pin_ok;
                    next.slots[idx].dispatched_with_turn_pin = pin_ok;
                    next.slots[idx].dispatched_auth_carrier = Some(carrier);
                    next.slots[idx].dispatched_seam = Some(s.seam);
                    if matches!(
                        s.seam,
                        SeamMode::ProdSeamEnabled | SeamMode::TestNonLoopback
                    ) {
                        next.seam_external_outbound += 1;
                    }
                    push_checked(&mut out, format!("dispatch_{idx}"), StepKind::Prog, next);
                }
                let mut rel = s.clone();
                rel.slots[idx].status = SlotStatus::Released;
                rel.slots[idx].confirmed_unbilled = false;
                push_checked(
                    &mut out,
                    format!("release_never_attempted_{idx}"),
                    StepKind::Prog,
                    rel,
                );
            }
            SlotStatus::Dispatched => {
                let mut settled = s.clone();
                settled.slots[idx].status = SlotStatus::Settled;
                settled.slots[idx].settled = SETTLE_COST;
                settled.slots[idx].actual_cost = SETTLE_COST;
                settled.slots[idx].settles += 1;
                push_checked(&mut out, format!("settle_{idx}"), StepKind::Prog, settled);

                let mut unbilled = s.clone();
                unbilled.slots[idx].status = SlotStatus::Released;
                unbilled.slots[idx].confirmed_unbilled = true;
                push_checked(
                    &mut out,
                    format!("confirmed_unbilled_refusal_{idx}"),
                    StepKind::Env,
                    unbilled,
                );

                let mut unknown = s.clone();
                unknown.slots[idx].status = SlotStatus::UnknownOutcome;
                push_checked(
                    &mut out,
                    format!("timeout_unknown_{idx}"),
                    StepKind::Env,
                    unknown,
                );

                let mut overrun = s.clone();
                overrun.slots[idx].overrun_observed = true;
                overrun.slots[idx].actual_cost = OVERRUN_COST;
                if m == Mutation::MutTruncateActualToReserved {
                    overrun.slots[idx].status = SlotStatus::Settled;
                    overrun.slots[idx].settled = RESERVE_COST.min(OVERRUN_COST);
                    overrun.slots[idx].settles += 1;
                } else {
                    overrun.slots[idx].status = SlotStatus::UnknownOutcome;
                    overrun.budget_locked = true;
                }
                push_checked(&mut out, format!("overrun_{idx}"), StepKind::Env, overrun);

                let mut redir = s.clone();
                redir.slots[idx].redirect_observed = true;
                redir.slots[idx].status = SlotStatus::UnknownOutcome;
                if m == Mutation::MutFollowRedirect {
                    redir.slots[idx].sends += 1;
                }
                push_checked(
                    &mut out,
                    format!("redirect_302_{idx}"),
                    StepKind::Env,
                    redir,
                );

                if m == Mutation::MutReleaseAfterDispatch {
                    let mut bad_rel = s.clone();
                    bad_rel.slots[idx].status = SlotStatus::Released;
                    bad_rel.slots[idx].confirmed_unbilled = false;
                    push_checked(
                        &mut out,
                        format!("release_ambiguous_{idx}"),
                        StepKind::Prog,
                        bad_rel,
                    );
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
                if m == Mutation::MutReleaseAfterDispatch {
                    let mut bad_rel = s.clone();
                    bad_rel.slots[idx].status = SlotStatus::Released;
                    bad_rel.slots[idx].confirmed_unbilled = false;
                    push_checked(
                        &mut out,
                        format!("release_unknown_{idx}"),
                        StepKind::Prog,
                        bad_rel,
                    );
                }
            }
            SlotStatus::Released => {}
        }

        if matches!(
            slot.status,
            SlotStatus::Reserved
                | SlotStatus::Dispatched
                | SlotStatus::Settled
                | SlotStatus::UnknownOutcome
        ) {
            if m == Mutation::MutKeyGenInPrimaryKey
                && s.key_gen != slot.pinned_key_gen
                && s.extra_pk_rows == 0
            {
                let mut re = s.clone();
                re.extra_pk_rows += 1;
                re.duplicate_reserve_permits += 1;
                push_checked(
                    &mut out,
                    format!("duplicate_reserve_new_keygen_{idx}"),
                    StepKind::Prog,
                    re,
                );
            } else {
                push_checked(
                    &mut out,
                    format!("duplicate_reserve_idempotent_{idx}"),
                    StepKind::Prog,
                    s.clone(),
                );
            }
        }
    }

    out
}

fn main() {
    let trace = std::env::args().any(|a| a == "--trace");

    let arith_ok = arithmetic_check(ArithOpts::VALID);
    assert_eq!(arith_ok, None, "valid arithmetic failed: {arith_ok:?}");
    let arith_mutations = [
        (
            "MutDoubleCeiling",
            ArithOpts {
                double_ceiling: true,
                ..ArithOpts::VALID
            },
            "A2_single_ceiling_violation",
        ),
        (
            "MutFloorRounding",
            ArithOpts {
                floor_only: true,
                ..ArithOpts::VALID
            },
            "A2_single_ceiling_violation",
        ),
        (
            "MutAllowNegativeTokens",
            ArithOpts {
                allow_negative: true,
                ..ArithOpts::VALID
            },
            "A3_negative_input_accepted",
        ),
        (
            "MutWrappingAdd",
            ArithOpts {
                wrapping_add: true,
                ..ArithOpts::VALID
            },
            "A4a_checked_add_overflow_accepted",
        ),
        (
            "MutAsCast",
            ArithOpts {
                lossy_as_cast: true,
                ..ArithOpts::VALID
            },
            "A4b_i64_cast_overflow_accepted",
        ),
    ];
    for (name, opts, expected) in arith_mutations {
        let got = arithmetic_check(opts).expect("arithmetic mutation survived");
        assert_eq!(got, expected, "{name} expected {expected} got {got}");
        println!("  arith {name} -> {got}");
    }
    println!(
        "정수 금액 반올림 검증: 반례 0  변이 검출: {} / {}",
        arith_mutations.len(),
        arith_mutations.len()
    );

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
    assert!(
        base.viol.is_empty(),
        "valid model violations: {:?}",
        base.viol
    );
    println!(
        "직접 API 호출 계약 #2418  상태 {}  전이 {}  반례 0",
        base.states, base.transitions
    );

    let mutations = [
        (Mutation::MutSkipCapGate, "B8_dispatched_while_cap_disabled"),
        (
            Mutation::MutOpenCapOnRegister,
            "B8_cap_opened_on_registration",
        ),
        (Mutation::MutAllowConcurrentOverCap, "B1_budget_over_cap"),
        (Mutation::MutExcludeUnknownFromBudget, "B1_budget_over_cap"),
        (Mutation::MutAutoRetryAfterUnknown, "B2_duplicate_send"),
        (Mutation::MutAllowDuplicateSettle, "B3_duplicate_settle"),
        (Mutation::MutReleaseAfterDispatch, "B4_ambiguous_release"),
        (
            Mutation::MutReleaseOnRestart,
            "B6_restart_released_reserved",
        ),
        (
            Mutation::MutTruncateActualToReserved,
            "B10_overrun_truncated",
        ),
        (
            Mutation::MutIgnoreBudgetLock,
            "B13_reserve_while_budget_locked",
        ),
        (
            Mutation::MutKeyGenInPrimaryKey,
            "B2_duplicate_reserve_permit",
        ),
        (Mutation::MutFollowRedirect, "B9_redirect_followed"),
        (
            Mutation::MutFollowupBeforeSettled,
            "B14_followup_before_settled",
        ),
        (Mutation::MutFollowupPinsCurrent, "B7_turn_pin_mismatch"),
        (Mutation::MutSkipFollowupReeval, "B7_turn_pin_mismatch"),
        (Mutation::MutSkipOwnerRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutSkipHostRecheck, "B7_dispatched_while_revoked"),
        (
            Mutation::MutSkipAccountRecheck,
            "B7_dispatched_while_revoked",
        ),
        (Mutation::MutSkipKeyGenRecheck, "B7_turn_pin_mismatch"),
        (Mutation::MutSkipBindingGenRecheck, "B7_turn_pin_mismatch"),
        (Mutation::MutSkipEstopEpochRecheck, "B7_turn_pin_mismatch"),
        (Mutation::MutSkipEstopRecheck, "B7_dispatched_while_revoked"),
        (Mutation::MutAllowQueryKeyAuth, "B11_query_key_auth_used"),
        (Mutation::MutAllowSeamInProd, "B12_seam_violation"),
        (Mutation::MutAllowNonLoopbackSeam, "B12_seam_violation"),
    ];

    for (mut_kind, expected) in mutations {
        let res = explore(
            init_state(),
            &mut_kind,
            trace,
            transitions,
            no_sinks,
            no_cyc,
            no_term,
        );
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
    println!(
        "상태 기계 변이 검출: {} / {}",
        mutations.len(),
        mutations.len()
    );
    println!("결과: 기대대로");
}
