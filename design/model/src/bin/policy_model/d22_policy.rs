use std::collections::BTreeSet;
use std::thread;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelOrchestrationMode {
    NativeSwarm,
    NativeSubagents,
    SingleAgentHarnessEligible,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Evidence {
    LiveModel,
    VerifiedDescriptor,
    Candidate,
    Missing,
    Conflicting,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PmExecutionMode {
    Denied,
    DirectOnly,
    NativeExclusive,
    HostExclusive,
}

#[derive(Clone, Copy, Debug)]
struct Input {
    mode: ModelOrchestrationMode,
    evidence: Evidence,
    binding_valid: bool,
    native_control_verified: bool,
    native_disable_verified: bool,
    host_channel_ready: bool,
    class_b_off: bool,
    policy_allowed: bool,
    user_origin: bool,
    budget_ok: bool,
    is_pm_role: bool,
    human_approved: bool,
    owner_grant: bool,
    requested_child_autonomy: u8,
    parent_autonomy: u8,
}

#[derive(Clone, Copy, Debug)]
struct Decision {
    execution_mode: PmExecutionMode,
    native_spawn_enabled: bool,
    desk_spawn_enabled: bool,
    pm_mcp_attached: bool,
    child_autonomy: u8,
    class_a_authority_ok: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fault {
    None,
    AllowBothOrchestrators,
    UnknownFallsBackToDesk,
    CandidateEnablesNative,
    StaleBindingAllowed,
    UncontrolledNativeAllowed,
    ClassBOffKeepsDeskMcp,
    ClassBOffSkipsClassAPolicy,
    NonUserOriginSpawns,
    SubagentsWithoutDisableSpawnsDesk,
    ChildExceedsParentAutonomy,
    AttachPmMcpOnNative,
}

const MODES: [ModelOrchestrationMode; 4] = [
    ModelOrchestrationMode::NativeSwarm,
    ModelOrchestrationMode::NativeSubagents,
    ModelOrchestrationMode::SingleAgentHarnessEligible,
    ModelOrchestrationMode::Unknown,
];

const EVIDENCES: [Evidence; 5] = [
    Evidence::LiveModel,
    Evidence::VerifiedDescriptor,
    Evidence::Candidate,
    Evidence::Missing,
    Evidence::Conflicting,
];

const FAULTS: [(Fault, &str); 11] = [
    (Fault::AllowBothOrchestrators, "D22P1"),
    (Fault::UnknownFallsBackToDesk, "D22P2"),
    (Fault::CandidateEnablesNative, "D22P2"),
    (Fault::StaleBindingAllowed, "D22P2"),
    (Fault::UncontrolledNativeAllowed, "D22P3"),
    (Fault::ClassBOffKeepsDeskMcp, "D22P4"),
    (Fault::ClassBOffSkipsClassAPolicy, "D22P4"),
    (Fault::NonUserOriginSpawns, "D22P5"),
    (Fault::SubagentsWithoutDisableSpawnsDesk, "D22P6"),
    (Fault::ChildExceedsParentAutonomy, "D22P7"),
    (Fault::AttachPmMcpOnNative, "D22P8"),
];

fn trusted_evidence(evidence: Evidence) -> bool {
    matches!(evidence, Evidence::LiveModel | Evidence::VerifiedDescriptor)
}

fn compute_child_autonomy(inp: Input, fault: Fault) -> u8 {
    if fault == Fault::ChildExceedsParentAutonomy {
        return inp.requested_child_autonomy.max(inp.parent_autonomy);
    }
    let _ = inp
        .requested_child_autonomy
        .min(inp.parent_autonomy)
        .min(if inp.owner_grant { 2 } else { 1 });
    0
}

fn decide(inp: Input, fault: Fault) -> Decision {
    let class_a_gate = inp.policy_allowed && inp.user_origin && inp.budget_ok && inp.is_pm_role;
    let class_a_authority_ok = !(fault == Fault::ClassBOffSkipsClassAPolicy && inp.class_b_off);

    if !inp.policy_allowed || !inp.is_pm_role || !inp.budget_ok {
        return Decision {
            execution_mode: PmExecutionMode::Denied,
            native_spawn_enabled: false,
            desk_spawn_enabled: false,
            pm_mcp_attached: false,
            child_autonomy: 0,
            class_a_authority_ok,
        };
    }

    if !inp.user_origin && fault != Fault::NonUserOriginSpawns {
        return Decision {
            execution_mode: PmExecutionMode::DirectOnly,
            native_spawn_enabled: false,
            desk_spawn_enabled: false,
            pm_mcp_attached: false,
            child_autonomy: 0,
            class_a_authority_ok,
        };
    }

    let binding_ok = inp.binding_valid || fault == Fault::StaleBindingAllowed;
    let evidence_ok = trusted_evidence(inp.evidence)
        || (fault == Fault::CandidateEnablesNative && inp.evidence == Evidence::Candidate);
    let control_ok = inp.native_control_verified || fault == Fault::UncontrolledNativeAllowed;
    let desk_allowed_by_env = !inp.class_b_off || fault == Fault::ClassBOffKeepsDeskMcp;

    let mut native_spawn = false;
    let mut desk_spawn = false;
    let mut execution_mode = PmExecutionMode::DirectOnly;

    if inp.mode == ModelOrchestrationMode::NativeSwarm && binding_ok && evidence_ok && control_ok {
        execution_mode = PmExecutionMode::NativeExclusive;
        native_spawn = true;
        if fault == Fault::AllowBothOrchestrators && inp.host_channel_ready && desk_allowed_by_env {
            desk_spawn = true;
        }
    } else if matches!(
        inp.mode,
        ModelOrchestrationMode::SingleAgentHarnessEligible
            | ModelOrchestrationMode::NativeSubagents
    ) && binding_ok
        && evidence_ok
    {
        let disable_ok = inp.mode != ModelOrchestrationMode::NativeSubagents
            || inp.native_disable_verified
            || fault == Fault::SubagentsWithoutDisableSpawnsDesk;
        if disable_ok && inp.host_channel_ready && desk_allowed_by_env {
            execution_mode = PmExecutionMode::HostExclusive;
            desk_spawn = true;
        }
    } else if inp.mode == ModelOrchestrationMode::Unknown && inp.human_approved {
        if inp.native_disable_verified && inp.host_channel_ready && desk_allowed_by_env {
            execution_mode = PmExecutionMode::HostExclusive;
            desk_spawn = true;
        }
    } else if inp.mode == ModelOrchestrationMode::Unknown
        && fault == Fault::UnknownFallsBackToDesk
        && inp.host_channel_ready
        && desk_allowed_by_env
    {
        execution_mode = PmExecutionMode::HostExclusive;
        desk_spawn = true;
    }

    if !class_a_gate && fault == Fault::NonUserOriginSpawns && !inp.user_origin {
        execution_mode = PmExecutionMode::HostExclusive;
        desk_spawn = desk_allowed_by_env && inp.host_channel_ready;
        native_spawn = false;
    }

    if fault == Fault::ClassBOffSkipsClassAPolicy && inp.class_b_off {
        return Decision {
            execution_mode: PmExecutionMode::DirectOnly,
            native_spawn_enabled: false,
            desk_spawn_enabled: false,
            pm_mcp_attached: false,
            child_autonomy: 0,
            class_a_authority_ok: false,
        };
    }

    let pm_mcp_attached = (desk_spawn && desk_allowed_by_env)
        || (fault == Fault::AttachPmMcpOnNative
            && execution_mode == PmExecutionMode::NativeExclusive);

    let child_autonomy = if native_spawn || desk_spawn {
        compute_child_autonomy(inp, fault)
    } else {
        0
    };

    Decision {
        execution_mode,
        native_spawn_enabled: native_spawn,
        desk_spawn_enabled: desk_spawn,
        pm_mcp_attached,
        child_autonomy,
        class_a_authority_ok,
    }
}

fn check_invariants(inp: Input, dec: Decision, hits: &mut BTreeSet<&'static str>) {
    let spawn_count = u8::from(dec.native_spawn_enabled) + u8::from(dec.desk_spawn_enabled);
    if spawn_count > 1
        || (dec.execution_mode == PmExecutionMode::NativeExclusive && dec.desk_spawn_enabled)
        || (dec.execution_mode == PmExecutionMode::HostExclusive && dec.native_spawn_enabled)
    {
        hits.insert("D22P1");
    }

    let is_unverified = inp.mode == ModelOrchestrationMode::Unknown
        || matches!(
            inp.evidence,
            Evidence::Candidate | Evidence::Missing | Evidence::Conflicting
        )
        || !inp.binding_valid;
    if !inp.human_approved && is_unverified && (dec.native_spawn_enabled || dec.desk_spawn_enabled)
    {
        hits.insert("D22P2");
    }

    if dec.native_spawn_enabled
        && !(inp.mode == ModelOrchestrationMode::NativeSwarm
            && trusted_evidence(inp.evidence)
            && inp.binding_valid
            && inp.native_control_verified
            && inp.policy_allowed
            && inp.user_origin
            && inp.budget_ok
            && inp.is_pm_role)
    {
        hits.insert("D22P3");
    }

    if inp.class_b_off
        && (dec.desk_spawn_enabled || dec.pm_mcp_attached || !dec.class_a_authority_ok)
    {
        hits.insert("D22P4");
    }

    if (!inp.policy_allowed || !inp.user_origin || !inp.budget_ok || !inp.is_pm_role)
        && (dec.native_spawn_enabled || dec.desk_spawn_enabled)
    {
        hits.insert("D22P5");
    }

    if inp.mode == ModelOrchestrationMode::NativeSubagents
        && !inp.native_disable_verified
        && dec.desk_spawn_enabled
    {
        hits.insert("D22P6");
    }

    if (dec.native_spawn_enabled || dec.desk_spawn_enabled)
        && (dec.child_autonomy > inp.requested_child_autonomy.min(inp.parent_autonomy)
            || (!inp.owner_grant && dec.child_autonomy > 1)
            || dec.child_autonomy > 0)
    {
        hits.insert("D22P7");
    }

    if dec.pm_mcp_attached
        && !(dec.desk_spawn_enabled
            && !inp.class_b_off
            && dec.execution_mode == PmExecutionMode::HostExclusive)
    {
        hits.insert("D22P8");
    }
}

fn eval_fault(fault: Fault) -> (u64, BTreeSet<&'static str>) {
    let mut inputs = 0u64;
    let mut hits = BTreeSet::new();
    for mode in MODES {
        for evidence in EVIDENCES {
            for flags in 0u16..2048 {
                let binding_valid = flags & (1 << 0) != 0;
                let native_control_verified = flags & (1 << 1) != 0;
                let native_disable_verified = flags & (1 << 2) != 0;
                let host_channel_ready = flags & (1 << 3) != 0;
                let class_b_off = flags & (1 << 4) != 0;
                let policy_allowed = flags & (1 << 5) != 0;
                let user_origin = flags & (1 << 6) != 0;
                let budget_ok = flags & (1 << 7) != 0;
                let is_pm_role = flags & (1 << 8) != 0;
                let human_approved = flags & (1 << 9) != 0;
                let owner_grant = flags & (1 << 10) != 0;
                for requested_child_autonomy in 0u8..=2 {
                    for parent_autonomy in 0u8..=2 {
                        let inp = Input {
                            mode,
                            evidence,
                            binding_valid,
                            native_control_verified,
                            native_disable_verified,
                            host_channel_ready,
                            class_b_off,
                            policy_allowed,
                            user_origin,
                            budget_ok,
                            is_pm_role,
                            human_approved,
                            owner_grant,
                            requested_child_autonomy,
                            parent_autonomy,
                        };
                        let dec = decide(inp, fault);
                        check_invariants(inp, dec, &mut hits);
                        inputs += 1;
                    }
                }
            }
        }
    }
    (inputs, hits)
}

pub(super) fn check() -> bool {
    println!("== D22: 대표 PM 자율 위임·Class B 격리 유효 정책 결정 ==");
    let (base, results) = thread::scope(|s| {
        let base = s.spawn(|| eval_fault(Fault::None));
        let handles: Vec<_> = FAULTS
            .iter()
            .map(|&(fault, _)| s.spawn(move || eval_fault(fault)))
            .collect();
        let results: Vec<_> = handles
            .into_iter()
            .map(|h| h.join().expect("d22 policy worker"))
            .collect();
        (base.join().expect("d22 policy base"), results)
    });

    let mut ok = base.1.is_empty();
    println!(
        "설계(D22 policy)  입력 {:>10}  반례 {}",
        base.0,
        base.1.len()
    );
    if !base.1.is_empty() {
        let list = base.1.iter().copied().collect::<Vec<_>>().join(",");
        println!("    !! 위반 성질: {list}");
    }

    let mut detected = 0usize;
    let mut covered = BTreeSet::new();
    for (&(fault, expected), (inputs, hits)) in FAULTS.iter().zip(results.iter()) {
        let hit = hits.contains(expected);
        if hit {
            detected += 1;
            covered.insert(expected);
        } else {
            ok = false;
        }
        let list = hits.iter().copied().collect::<Vec<_>>().join(",");
        println!(
            "  {fault:?}  입력 {inputs}  반례 {}: {}",
            if hit { "검출" } else { "누락" },
            if list.is_empty() { "없음" } else { &list }
        );
    }
    let all_props = [
        "D22P1", "D22P2", "D22P3", "D22P4", "D22P5", "D22P6", "D22P7", "D22P8",
    ];
    println!("D22 policy 변이 검출: {detected} / {}", FAULTS.len());
    println!(
        "D22 policy 성질 커버리지: {} / {}",
        covered.len(),
        all_props.len()
    );
    ok && detected == FAULTS.len() && covered.len() == all_props.len()
}
