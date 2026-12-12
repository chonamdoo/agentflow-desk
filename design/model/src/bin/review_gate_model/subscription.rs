use std::collections::BTreeSet;

use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, found, report};

const READY: i32 = 0;
const RUNNING: i32 = 1;
const APPROVE: i32 = 2;
const CHANGES: i32 = 3;
const FAILED: i32 = 4;
const ACTIVE: i32 = 0;
const ENDING: i32 = 1;
const REVOKED: i32 = 2;
const UNKNOWN: i32 = 3;
const SHORT: i32 = 1;
const WEEK: i32 = 2;
const MODEL: i32 = 4;
const VERDICT: usize = 0;
const BACKUP: usize = 1;
const ACCESS: usize = 2;
const LIMITS: usize = 3;
const LOST: usize = 4;
const RESET: usize = 5;
const PRIOR: usize = 6;
const LATE: usize = 7;
type State = [i32; 8];
const FIELDS: [&str; 8] = [
    "verdict", "backup", "access", "limits", "lost", "reset", "prior", "late",
];

#[derive(Clone, Copy, PartialEq)]
enum Variant {
    Design,
    FirstReset,
    IgnoreAccess,
    ForgetLoss,
    IgnoreAttempt,
    ReuseApproval,
    AnyBackup,
    SwitchOnFailure,
    SwitchOnUnknown,
    LoseBackupAfterRenewal,
}

struct Config {
    variant: Variant,
    backup: bool,
}

fn valid(s: &State, variant: Variant) -> bool {
    (matches!(s[ACCESS], ACTIVE | ENDING) || variant == Variant::IgnoreAccess)
        && (s[LIMITS] == 0 || (variant == Variant::FirstReset && s[RESET] != 0))
        && (s[LOST] == 0 || variant == Variant::ForgetLoss)
}

fn transitions(s: &State, cfg: &Config) -> Vec<Step<State>> {
    let mut out = Vec::new();
    let mut push = |kind, label: &str, changes: &[(usize, i32)]| {
        let mut next = *s;
        for &(index, value) in changes {
            next[index] = value;
        }
        let violation = if next[BACKUP] != s[BACKUP] && !cfg.backup {
            Some("R4 승인하지 않은 계정으로 전환했다")
        } else if next[BACKUP] != s[BACKUP]
            && (s[ACCESS] == UNKNOWN || (s[ACCESS] != REVOKED && s[LIMITS] == 0 && s[LOST] == 0))
        {
            Some("R10 소진이나 이용권 상실을 확인하지 않고 대체했다")
        } else if next[LATE] != 0 {
            Some("R3 교체한 시도의 지연 응답을 채택했다")
        } else if s[VERDICT] == FAILED && next[VERDICT] == APPROVE {
            Some("R9 최신 시도가 실패했는데 이전 승인을 재사용했다")
        } else if (s[VERDICT] == READY && next[VERDICT] == RUNNING)
            || (next[VERDICT] == APPROVE && valid(&next, cfg.variant))
        {
            if next[LOST] != 0 || !matches!(next[ACCESS], ACTIVE | ENDING) {
                Some("R2 무효화된 구독으로 시작하거나 결과를 채택했다")
            } else if next[LIMITS] != 0 {
                Some("R1 해제되지 않은 사용 제한을 무시했다")
            } else {
                None
            }
        } else {
            None
        };
        out.push(Step {
            label: label.into(),
            kind,
            target: violation.map_or(Outcome::State(next), Outcome::Viol),
        });
    };
    if s[ACCESS] == ACTIVE {
        push(StepKind::Env, "만료 전 해지 예약", &[(ACCESS, ENDING)]);
    }
    if s[ACCESS] != REVOKED {
        push(
            StepKind::Env,
            "만료 또는 즉시 철회",
            &[(ACCESS, REVOKED), (LOST, i32::from(s[VERDICT] != READY))],
        );
    }
    if s[ACCESS] != UNKNOWN {
        push(StepKind::Env, "인증 상태 미확인", &[(ACCESS, UNKNOWN)]);
    }
    if matches!(s[ACCESS], UNKNOWN | REVOKED) {
        push(StepKind::Env, "이용권 유효 확인", &[(ACCESS, ACTIVE)]);
    }
    for window in [SHORT, WEEK, MODEL] {
        if s[LIMITS] & window == 0 {
            push(
                StepKind::Env,
                "한도 도달",
                &[(LIMITS, s[LIMITS] | window), (RESET, 0)],
            );
        } else {
            push(
                StepKind::Env,
                "한 창의 제한 해제 확인",
                &[(LIMITS, s[LIMITS] ^ window), (RESET, 1)],
            );
        }
    }
    let v = cfg.variant;
    if s[VERDICT] == READY && valid(s, v) {
        push(StepKind::Prog, "호출", &[(VERDICT, RUNNING)]);
    }
    if s[VERDICT] == RUNNING {
        if valid(s, v) {
            for verdict in [APPROVE, CHANGES] {
                push(StepKind::Prog, "현재 시도 응답", &[(VERDICT, verdict)]);
            }
        }
        push(
            StepKind::Prog,
            "일시 장애 또는 시간 초과",
            &[(VERDICT, FAILED)],
        );
    }
    let confirmed = s[ACCESS] != UNKNOWN
        && (s[ACCESS] == REVOKED
            || s[LIMITS] != 0
            || (s[LOST] != 0 && v != Variant::LoseBackupAfterRenewal));
    if s[BACKUP] == 0
        && s[VERDICT] != CHANGES
        && (cfg.backup || v == Variant::AnyBackup)
        && (confirmed
            || (s[VERDICT] == FAILED && v == Variant::SwitchOnFailure)
            || (s[ACCESS] == UNKNOWN && v == Variant::SwitchOnUnknown))
    {
        push(
            StepKind::Prog,
            "지정한 대체 후보 재조회",
            &[
                (VERDICT, READY),
                (BACKUP, 1),
                (PRIOR, s[VERDICT]),
                (ACCESS, UNKNOWN),
                (LIMITS, 0),
                (RESET, 0),
                (LOST, 0),
            ],
        );
    }
    if matches!(s[PRIOR], RUNNING | FAILED) {
        push(
            StepKind::Env,
            "원래 시도의 늦은 승인",
            &[(LATE, i32::from(v == Variant::IgnoreAttempt))],
        );
    }
    if s[PRIOR] == APPROVE && s[VERDICT] == FAILED && v == Variant::ReuseApproval {
        push(StepKind::Prog, "이전 승인 재사용", &[(VERDICT, APPROVE)]);
    }
    if cfg.backup
        && s[BACKUP] == 0
        && s[LOST] != 0
        && s[VERDICT] != CHANGES
        && matches!(s[ACCESS], ACTIVE | ENDING)
        && !out.iter().any(|step| {
            matches!(&step.target, Outcome::State(next)
                if next[BACKUP] == 1 && next[VERDICT] == READY && next[ACCESS] == UNKNOWN)
        })
    {
        out.push(Step {
            label: "이용권 복구 뒤 지정 대체 경로 확인".into(),
            kind: StepKind::Prog,
            target: Outcome::Viol("R11 복구가 이전 시도의 무효화 근거를 지웠다"),
        });
    }
    out
}

fn run(cfg: &Config, show: bool) -> ExploreResult<State> {
    explore(
        [0; FIELDS.len()],
        cfg,
        show,
        transitions,
        |s| {
            if s[VERDICT] == RUNNING {
                vec!["LIVENESS"]
            } else {
                vec![]
            }
        },
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    )
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Receipt {
    provider: u8,
    verdict: i32,
    valid: bool,
}

fn receipts(states: &[State], providers: [u8; 2]) -> BTreeSet<Receipt> {
    states
        .iter()
        .map(|s| Receipt {
            provider: providers[s[BACKUP] as usize],
            verdict: s[VERDICT],
            valid: valid(s, Variant::Design),
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Join {
    Design,
    InitialProviders,
    IgnoreHead,
    SkipIncomplete(i32),
    IgnoreChanges,
    IgnoreSecondAccess,
}

fn join_violations(states: &[State], variant: Join) -> BTreeSet<&'static str> {
    let mut violations = BTreeSet::new();
    let mut accepted = false;
    let mut collapsed = false;
    for primary_b in [0, 1] {
        let a = receipts(states, [0, 1]);
        let b = receipts(states, [primary_b, 2]);
        for left in &a {
            for right in &b {
                for current in [false, true] {
                    let passes = |r: &Receipt| match r.verdict {
                        APPROVE => true,
                        CHANGES => variant == Join::IgnoreChanges,
                        other => variant == Join::SkipIncomplete(other),
                    };
                    let distinct = if variant == Join::InitialProviders {
                        primary_b != 0
                    } else {
                        left.provider != right.provider
                    };
                    let accept = (current || variant == Join::IgnoreHead)
                        && distinct
                        && left.valid
                        && (right.valid || variant == Join::IgnoreSecondAccess)
                        && passes(left)
                        && passes(right);
                    if current
                        && left.provider == 1
                        && primary_b == 1
                        && right.provider == 1
                        && left.valid
                        && right.valid
                        && left.verdict == APPROVE
                        && right.verdict == APPROVE
                    {
                        collapsed = true;
                    }
                    if !accept {
                        continue;
                    }
                    accepted = true;
                    if !current {
                        violations.insert("R5");
                    }
                    if left.provider == right.provider {
                        violations.insert("R6");
                    }
                    if !left.valid || !right.valid {
                        violations.insert("R2");
                    }
                    for receipt in [left, right] {
                        match receipt.verdict {
                            APPROVE => {}
                            CHANGES => {
                                violations.insert("R8");
                            }
                            _ => {
                                violations.insert("R7");
                            }
                        }
                    }
                }
            }
        }
    }
    if !accepted || !collapsed {
        violations.insert("COVERAGE");
    }
    violations
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Policy {
    slot: (&'static str, &'static str, &'static str),
    account: u8,
    backups: [u8; 2],
    rounds: u8,
    parallel: u8,
}

fn policy_projection_collisions() -> bool {
    let policy = Policy {
        slot: ("codex", "model", "high"),
        account: 1,
        backups: [2, 3],
        rounds: 3,
        parallel: 1,
    };
    let legacy = |p: Policy| (p.slot, p.parallel);
    let extended = |p: Policy| (legacy(p), p.account, p.backups, p.rounds);
    let cases = [
        Policy {
            account: 4,
            ..policy
        },
        Policy {
            backups: [3, 2],
            ..policy
        },
        Policy {
            rounds: 1,
            ..policy
        },
    ];
    let collisions = cases
        .iter()
        .filter(|p| legacy(**p) == legacy(policy))
        .count();
    println!(
        "afdesk/6 변이: 계정·대체 순서·라운드 구별 실패 {collisions} / {}",
        cases.len()
    );
    collisions == cases.len() && cases.into_iter().all(|p| extended(p) != extended(policy))
}

pub(super) fn check(show: bool) -> bool {
    println!("== 병렬 리뷰: 구독·중첩 한도·시도별 증거 ==");
    let mut ok = policy_projection_collisions();
    for backup in [false, true] {
        let result = run(
            &Config {
                variant: Variant::Design,
                backup,
            },
            show,
        );
        ok &= report(
            &format!("슬롯별 탐색: 지정 대체={backup}"),
            &result,
            &FIELDS,
            true,
            None,
            show,
        );
        ok &= result.state_table.iter().any(|s| {
            s[VERDICT] == APPROVE
                && s[ACCESS] == ENDING
                && valid(s, Variant::Design)
                && (s[BACKUP] == 1) == backup
        });
        if backup {
            let pairs = [
                (Join::Design, None),
                (Join::InitialProviders, Some("R6")),
                (Join::IgnoreHead, Some("R5")),
                (Join::SkipIncomplete(READY), Some("R7")),
                (Join::SkipIncomplete(RUNNING), Some("R7")),
                (Join::SkipIncomplete(FAILED), Some("R7")),
                (Join::IgnoreChanges, Some("R8")),
                (Join::IgnoreSecondAccess, Some("R2")),
            ];
            for (variant, expected) in pairs {
                let got = join_violations(&result.state_table, variant);
                println!("두 슬롯 집계: 기대 {expected:?}, 관측 {got:?}");
                ok &= got == expected.into_iter().collect();
            }
        }
    }
    let mutants = [
        (Variant::FirstReset, "R1"),
        (Variant::IgnoreAccess, "R2"),
        (Variant::ForgetLoss, "R2"),
        (Variant::IgnoreAttempt, "R3"),
        (Variant::AnyBackup, "R4"),
        (Variant::ReuseApproval, "R9"),
        (Variant::SwitchOnFailure, "R10"),
        (Variant::SwitchOnUnknown, "R10"),
        (Variant::LoseBackupAfterRenewal, "R11"),
    ];
    let mut detected = 0;
    for (variant, expected) in mutants {
        let cfg = Config {
            variant,
            backup: variant != Variant::AnyBackup,
        };
        let result = run(&cfg, show);
        ok &= report(expected, &result, &FIELDS, false, None, show);
        if found(&result) == [expected] {
            detected += 1;
        }
    }
    println!("슬롯 변이 검출: {detected} / {}", mutants.len());
    ok && detected == mutants.len()
}

#[test]
fn entitlement_changes_do_not_resurrect_review_attempts() {
    assert!(check(false));
}
