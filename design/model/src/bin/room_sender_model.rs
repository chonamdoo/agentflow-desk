#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Owner,
    Bot,
    Guest,
    External,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sender {
    role: Role,
    id: &'static str,
}

const OWNER: Sender = Sender {
    role: Role::Owner,
    id: "owner",
};
const WRITER: Sender = Sender {
    role: Role::Guest,
    id: "writer-a",
};
const BOT: Sender = Sender {
    role: Role::Bot,
    id: "bot-a",
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Omitted,
    Empty,
    Null,
    Claim(Role),
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alias {
    None,
    SenderBotId,
    BotId,
    AuthorBotId,
    ConflictingBotIds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Path {
    Direct,
    Restart,
    LostBinding,
    RevokedAtDequeue,
    RevokedAtLaunch,
    ReservedReplay,
    AcceptedReplay,
    UnknownReplay,
    ExplicitResume,
    DifferentSessionResume,
}

#[derive(Clone, Copy, Debug)]
struct Request {
    sender: Sender,
    origin: Origin,
    alias: Alias,
    handoff: bool,
    auto_run: bool,
    approval_grant: bool,
    path: Path,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Policy {
    RejectMismatch,
    Normalize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    BodyOnly,
    TrustClaim,
    TrustBotId,
    OverwriteWriter,
    DefaultOwner,
    SkipDequeue,
    SkipLaunch,
    TrustNewSession,
    ReplayReserved,
    ReplayAccepted,
    ReplayUnknown,
    InferApproval,
    IgnoreHandoff,
    IgnoreOptOut,
    SuppressOwner,
    AcceptInvalidOrigin,
    AcceptConflictingIds,
    ReverseMismatchPolicy,
    AutoRunCorrected,
    SuppressCorrectedResume,
    HoldIneligible,
}

#[derive(Clone, Copy, Debug)]
struct Decision {
    author: Sender,
    owner_branch: bool,
    held: bool,
    approval_grant: bool,
}

fn decide(r: Request, policy: Policy, fault: Fault) -> Option<Decision> {
    let mut author = r.sender;
    match (fault, r.origin) {
        (Fault::TrustClaim, Origin::Claim(role)) => author.role = role,
        (Fault::TrustBotId, _) if r.alias != Alias::None => author = BOT,
        _ => {}
    }
    if (r.origin == Origin::Invalid && fault != Fault::AcceptInvalidOrigin)
        || (r.alias == Alias::ConflictingBotIds && fault != Fault::AcceptConflictingIds)
    {
        return None;
    }
    let mismatch = matches!(r.origin, Origin::Claim(role) if role != author.role)
        || (r.alias != Alias::None && author != BOT);
    let reject_mismatch =
        (policy == Policy::RejectMismatch) != (fault == Fault::ReverseMismatchPolicy);
    if mismatch && reject_mismatch {
        return None;
    }
    if fault == Fault::OverwriteWriter && r.path == Path::Restart {
        author = OWNER;
    }
    if r.path == Path::LostBinding {
        if fault != Fault::DefaultOwner {
            return None;
        }
        author = OWNER;
    }
    let admitted = match r.path {
        Path::ReservedReplay => fault == Fault::ReplayReserved,
        Path::AcceptedReplay => fault == Fault::ReplayAccepted,
        Path::UnknownReplay => fault == Fault::ReplayUnknown,
        Path::DifferentSessionResume => fault == Fault::TrustNewSession,
        Path::RevokedAtDequeue => fault == Fault::SkipDequeue,
        Path::RevokedAtLaunch => fault == Fault::SkipLaunch,
        _ => true,
    };
    let compatible = matches!(
        r.origin,
        Origin::Omitted | Origin::Empty | Origin::Null | Origin::Claim(Role::Owner)
    ) && r.alias == Alias::None;
    let corrected_owner = policy == Policy::Normalize
        && author.role == Role::Owner
        && !compatible
        && (!r.handoff || fault == Fault::IgnoreHandoff)
        && (r.auto_run || fault == Fault::IgnoreOptOut);
    let corrected_runs = corrected_owner
        && ((r.path == Path::ExplicitResume && fault != Fault::SuppressCorrectedResume)
            || (fault == Fault::AutoRunCorrected && r.path != Path::ExplicitResume));
    let ordinary_runs = (author.role == Role::Owner || fault == Fault::BodyOnly)
        && compatible
        && (!r.handoff || fault == Fault::IgnoreHandoff)
        && (r.auto_run || fault == Fault::IgnoreOptOut)
        && fault != Fault::SuppressOwner;
    let owner_branch = admitted && (ordinary_runs || corrected_runs);
    let held = admitted
        && ((corrected_owner && r.path != Path::ExplicitResume)
            || (fault == Fault::HoldIneligible
                && policy == Policy::Normalize
                && !compatible
                && r.path == Path::Direct));
    Some(Decision {
        author,
        owner_branch,
        held,
        approval_grant: r.approval_grant
            || (fault == Fault::InferApproval && author.role == Role::Owner),
    })
}

fn violation(r: Request, policy: Policy, result: Option<Decision>) -> Option<&'static str> {
    let role_agrees = match r.origin {
        Origin::Invalid => return result.map(|_| "invalid_origin"),
        Origin::Claim(role) => role == r.sender.role,
        Origin::Empty | Origin::Null | Origin::Omitted => true,
    };
    let id_agrees = match r.alias {
        Alias::ConflictingBotIds => return result.map(|_| "conflicting_ids"),
        Alias::None => true,
        Alias::BotId | Alias::SenderBotId | Alias::AuthorBotId => r.sender == BOT,
    };
    if r.path == Path::LostBinding {
        return result.map(|_| "unbound_record");
    }
    if result.is_some_and(|d| d.author != r.sender) {
        return Some("author_identity");
    }
    let expected = match policy {
        Policy::Normalize => true,
        Policy::RejectMismatch => role_agrees && id_agrees,
    };
    if result.is_some() != expected {
        return Some("policy_admission");
    }
    let compatible = matches!(
        r.origin,
        Origin::Omitted | Origin::Empty | Origin::Null | Origin::Claim(Role::Owner)
    ) && r.alias == Alias::None;
    let ordinary_owner = r.sender == OWNER && compatible && r.auto_run && !r.handoff;
    let corrected_owner =
        policy == Policy::Normalize && r.sender == OWNER && !compatible && r.auto_run && !r.handoff;
    let runnable = matches!(r.path, Path::Direct | Path::Restart | Path::ExplicitResume);
    if ordinary_owner && runnable && !result.is_some_and(|d| d.owner_branch) {
        return Some("normal_owner");
    }
    if corrected_owner && r.path == Path::ExplicitResume && !result.is_some_and(|d| d.owner_branch)
    {
        return Some("corrected_resume");
    }
    let decision = result?;
    if decision.approval_grant != r.approval_grant {
        return Some("approval_separation");
    }
    let expected_held = corrected_owner && matches!(r.path, Path::Direct | Path::Restart);
    if decision.held != expected_held {
        return Some("hold_eligibility");
    }
    if decision.owner_branch {
        if r.sender != OWNER {
            return Some("non_owner");
        }
        if !(ordinary_owner || corrected_owner && r.path == Path::ExplicitResume) {
            return Some("sender_intent");
        }
        if !runnable {
            return Some("delivery_gate");
        }
    }
    None
}

fn requests(mut visit: impl FnMut(Request)) {
    for sender in [
        WRITER,
        OWNER,
        BOT,
        Sender {
            role: Role::Bot,
            id: "bot-b",
        },
        Sender {
            role: Role::External,
            id: "external-a",
        },
    ] {
        for origin in [
            Origin::Omitted,
            Origin::Empty,
            Origin::Null,
            Origin::Claim(Role::Owner),
            Origin::Claim(Role::Guest),
            Origin::Claim(Role::Bot),
            Origin::Claim(Role::External),
            Origin::Invalid,
        ] {
            for alias in [
                Alias::None,
                Alias::SenderBotId,
                Alias::BotId,
                Alias::AuthorBotId,
                Alias::ConflictingBotIds,
            ] {
                for bits in 0..8 {
                    for path in [
                        Path::Direct,
                        Path::Restart,
                        Path::LostBinding,
                        Path::RevokedAtDequeue,
                        Path::RevokedAtLaunch,
                        Path::ReservedReplay,
                        Path::AcceptedReplay,
                        Path::UnknownReplay,
                        Path::ExplicitResume,
                        Path::DifferentSessionResume,
                    ] {
                        visit(Request {
                            sender,
                            origin,
                            alias,
                            handoff: bits & 1 != 0,
                            auto_run: bits & 2 != 0,
                            approval_grant: bits & 4 != 0,
                            path,
                        });
                    }
                }
            }
        }
    }
}

fn check(policy: Policy, trace: bool) {
    let mut examined = 0;
    let mut rejected = 0;
    let mut owner_branches = 0;
    let mut held_cases = 0;
    let mut writers = 0;
    requests(|r| {
        let result = decide(r, policy, Fault::None);
        assert_eq!(violation(r, policy, result), None, "{r:?} -> {result:?}");
        examined += 1;
        match result {
            Some(d) if d.owner_branch => owner_branches += 1,
            Some(d) if d.held => held_cases += 1,
            Some(d) if d.author == WRITER && r.path == Path::Restart => writers += 1,
            Some(_) => {}
            None => rejected += 1,
        }
    });
    assert!(owner_branches > 0 && writers > 0);
    if policy == Policy::Normalize {
        assert!(held_cases > 0);
    } else {
        assert_eq!(held_cases, 0);
    }
    println!(
        "{policy:?}: cases={examined} rejected={rejected} owner_branches={owner_branches} held_cases={held_cases} writer_restarts={writers} counterexamples=0"
    );
    let mut faults = vec![
        (Fault::AcceptInvalidOrigin, "invalid_origin"),
        (Fault::AcceptConflictingIds, "conflicting_ids"),
        (Fault::ReverseMismatchPolicy, "policy_admission"),
        (Fault::BodyOnly, "non_owner"),
        (Fault::OverwriteWriter, "author_identity"),
        (Fault::DefaultOwner, "unbound_record"),
        (Fault::SkipDequeue, "delivery_gate"),
        (Fault::SkipLaunch, "delivery_gate"),
        (Fault::TrustNewSession, "delivery_gate"),
        (Fault::ReplayReserved, "delivery_gate"),
        (Fault::ReplayAccepted, "delivery_gate"),
        (Fault::ReplayUnknown, "delivery_gate"),
        (Fault::InferApproval, "approval_separation"),
        (Fault::IgnoreHandoff, "sender_intent"),
        (Fault::IgnoreOptOut, "sender_intent"),
        (Fault::SuppressOwner, "normal_owner"),
        (Fault::TrustClaim, "author_identity"),
        (Fault::TrustBotId, "author_identity"),
    ];
    if policy == Policy::Normalize {
        faults.extend([
            (Fault::AutoRunCorrected, "sender_intent"),
            (Fault::SuppressCorrectedResume, "corrected_resume"),
            (Fault::HoldIneligible, "hold_eligibility"),
        ]);
    }
    for (fault, property) in faults {
        let mut witness = None;
        requests(|r| {
            let result = decide(r, policy, fault);
            if violation(r, policy, result) == Some(property) && witness.is_none() {
                witness = Some((r, result));
            }
        });
        let (request, result) = witness.unwrap_or_else(|| panic!("undetected {fault:?}"));
        println!("  {fault:?} -> {property}");
        if trace {
            println!("    {request:?} -> {result:?}");
        }
    }
}

fn main() {
    let trace = std::env::args().any(|arg| arg == "--trace");
    check(Policy::RejectMismatch, trace);
    check(Policy::Normalize, trace);
}
