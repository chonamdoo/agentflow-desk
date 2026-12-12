use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, found, report};

const READY: i32 = 0;
const RUNNING: i32 = 1;
const APPROVE: i32 = 2;
const CHANGES: i32 = 3;
const FAILED: i32 = 4;
const ACCEPT: i32 = 5;
const BLOCK: i32 = 6;
const ACTIVE: i32 = 0;
const ENDING: i32 = 1;
const REVOKED: i32 = 2;
const UNKNOWN: i32 = 3;
const SHORT: i32 = 1;
const WEEK: i32 = 2;
const MODEL: i32 = 4;
const PRIMARY: i32 = 0;
const ALTERNATE: i32 = 1;
const UNLISTED: i32 = 2;
const A: usize = 0;
const B: usize = 1;
const ATTEMPT: usize = 2;
const ACCESS: usize = 3;
const LIMITS: usize = 4;
const LOST: usize = 5;
const RESULT: usize = 6;
const CHANGED: usize = 7;
const RESET: usize = 8;
const LATE: usize = 9;
const PRIOR: usize = 10;
type State = [i32; 11];
const FIELDS: [&str; 11] = [
    "slot_a", "slot_b", "attempt", "access", "limited", "lost", "result", "new_head", "reset",
    "late", "prior",
];

#[derive(Clone, Copy, PartialEq)]
enum Variant {
    Design,
    FirstReset,
    IgnoreAccess,
    ForgetLoss,
    IgnoreAttempt,
    ReuseApproval,
    IgnoreHead,
    AnyBackup,
    SlotQuorum,
    SkipFailure,
    IgnoreChanges,
}

struct Config {
    variant: Variant,
    same_provider: bool,
    backup: bool,
}

fn violations(s: &State, cfg: &Config) -> Option<&'static str> {
    if s[ATTEMPT] != PRIMARY && !cfg.backup {
        return Some("R4 승인하지 않은 계정으로 전환했다");
    }
    if s[RESULT] == ACCEPT && s[LATE] == 2 {
        return Some("R9 최신 시도가 실패했는데 이전 승인을 재사용했다");
    }
    if s[LATE] != 0 {
        return Some("R3 교체한 시도의 지연 응답을 채택했다");
    }
    if s[RESULT] != ACCEPT {
        return None;
    }
    if s[CHANGED] != 0 {
        return Some("R5 다른 SHA 또는 tree의 결과를 채택했다");
    }
    if s[A] == CHANGES || s[B] == CHANGES {
        return Some("R8 변경 요청을 무시했다");
    }
    if s[A] != APPROVE || s[B] != APPROVE {
        return Some("R7 미완료 슬롯을 승인으로 셌다");
    }
    if cfg.same_provider {
        return Some("R6 두 슬롯을 다른 제공자로 셌다");
    }
    if s[LOST] != 0 || !matches!(s[ACCESS], ACTIVE | ENDING) {
        return Some("R2 무효화된 구독의 결과를 채택했다");
    }
    if s[LIMITS] != 0 {
        return Some("R1 해제되지 않은 사용 제한을 무시했다");
    }
    None
}

fn transitions(s: &State, cfg: &Config) -> Vec<Step<State>> {
    let mut out = Vec::new();
    if let Some(reason) = violations(s, cfg) {
        out.push(Step {
            label: "결과 검증".into(),
            kind: StepKind::Env,
            target: Outcome::Viol(reason),
        });
        return out;
    }
    if s[RESULT] != READY {
        return out;
    }
    let mut push = |kind, label: &str, changes: &[(usize, i32)]| {
        let mut next = *s;
        for &(index, value) in changes {
            next[index] = value;
        }
        out.push(Step {
            label: label.into(),
            kind,
            target: Outcome::State(next),
        });
    };
    let v = cfg.variant;
    let access = s[ACCESS] < REVOKED || v == Variant::IgnoreAccess;
    let quota = s[LIMITS] == 0 || (v == Variant::FirstReset && s[RESET] != 0);
    let valid = access && quota && (s[LOST] == 0 || v == Variant::ForgetLoss);
    if s[CHANGED] == 0 {
        push(StepKind::Env, "새 SHA 또는 tree 관측", &[(CHANGED, 1)]);
    }
    if s[ACCESS] == ACTIVE {
        push(StepKind::Env, "만료 전 해지 예약", &[(ACCESS, ENDING)]);
    }
    if s[ACCESS] < REVOKED {
        for status in [REVOKED, UNKNOWN] {
            push(
                StepKind::Env,
                "만료·철회 또는 인증 불명",
                &[(ACCESS, status), (LOST, i32::from(s[A] != READY))],
            );
        }
    } else {
        push(StepKind::Env, "재인증 또는 재구독", &[(ACCESS, ACTIVE)]);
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
    if s[B] == RUNNING {
        for verdict in [APPROVE, CHANGES, FAILED] {
            push(StepKind::Prog, "B 응답 또는 실패", &[(B, verdict)]);
        }
    }
    if s[A] == READY && valid {
        push(StepKind::Prog, "A 시작", &[(A, RUNNING)]);
    }
    if s[A] == RUNNING {
        if valid {
            for verdict in [APPROVE, CHANGES] {
                push(StepKind::Prog, "A 응답", &[(A, verdict)]);
            }
        }
        push(StepKind::Prog, "A 호출 실패 또는 제한 응답", &[(A, FAILED)]);
    }
    if s[ATTEMPT] == PRIMARY
        && (s[A] == FAILED || (!valid && s[A] != CHANGES))
        && (cfg.backup || v == Variant::AnyBackup)
    {
        let next = if cfg.backup { ALTERNATE } else { UNLISTED };
        push(
            StepKind::Prog,
            "A 대체 계정 선택 후 상태 재조회",
            &[
                (A, READY),
                (ATTEMPT, next),
                (PRIOR, s[A]),
                (ACCESS, UNKNOWN),
                (LIMITS, 0),
                (RESET, 0),
                (LOST, 0),
            ],
        );
    }
    if s[PRIOR] == RUNNING && s[A] == RUNNING {
        let stale = v == Variant::IgnoreAttempt;
        push(
            StepKind::Env,
            "원래 시도의 늦은 승인",
            &[
                (A, if stale { APPROVE } else { RUNNING }),
                (LATE, i32::from(stale)),
            ],
        );
    }
    if s[A] >= APPROVE && s[B] >= APPROVE {
        let passes = |result| match result {
            APPROVE => true,
            FAILED => v == Variant::SkipFailure,
            CHANGES => v == Variant::IgnoreChanges,
            _ => false,
        };
        let reused = v == Variant::ReuseApproval && s[A] == FAILED && s[PRIOR] == APPROVE;
        let accept = valid
            && (passes(s[A]) || reused)
            && passes(s[B])
            && (!cfg.same_provider || v == Variant::SlotQuorum)
            && (s[CHANGED] == 0 || v == Variant::IgnoreHead);
        push(
            StepKind::Prog,
            "동일 버전의 모든 슬롯 집계",
            &[
                (RESULT, if accept { ACCEPT } else { BLOCK }),
                (LATE, if accept && reused { 2 } else { 0 }),
            ],
        );
    }
    out
}

fn run(cfg: &Config, show: bool) -> ExploreResult<State> {
    let mut init = [0; FIELDS.len()];
    init[B] = RUNNING;
    explore(
        init,
        cfg,
        show,
        transitions,
        |s| {
            if s[RESULT] == READY && s[A] != READY && violations(s, cfg).is_none() {
                vec!["LIVENESS"]
            } else {
                vec![]
            }
        },
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    )
}

pub(super) fn check(show: bool) -> bool {
    println!("== 병렬 리뷰: 구독·중첩 한도·시도별 증거 ==");
    let mut ok = true;
    for same_provider in [false, true] {
        for backup in [false, true] {
            let cfg = Config {
                variant: Variant::Design,
                same_provider,
                backup,
            };
            let result = run(&cfg, show);
            let title = format!("동일 제공자={same_provider}, 지정 대체={backup}");
            ok &= report(&title, &result, &FIELDS, true, None, show);
            ok &= result.state_table.iter().any(|s| {
                s[RESULT] == ACCEPT && s[ACCESS] == ENDING && (s[ATTEMPT] == ALTERNATE) == backup
            }) != same_provider;
        }
    }
    let mutants = [
        (Variant::FirstReset, "R1"),
        (Variant::IgnoreAccess, "R2"),
        (Variant::ForgetLoss, "R2"),
        (Variant::IgnoreAttempt, "R3"),
        (Variant::AnyBackup, "R4"),
        (Variant::IgnoreHead, "R5"),
        (Variant::SlotQuorum, "R6"),
        (Variant::SkipFailure, "R7"),
        (Variant::IgnoreChanges, "R8"),
        (Variant::ReuseApproval, "R9"),
    ];
    let mut detected = 0;
    for (variant, expected) in mutants {
        let cfg = Config {
            variant,
            same_provider: variant == Variant::SlotQuorum,
            backup: variant != Variant::AnyBackup,
        };
        let result = run(&cfg, show);
        ok &= report(expected, &result, &FIELDS, false, None, show);
        if found(&result) == [expected] {
            detected += 1;
        }
    }
    println!("구독 변이 검출: {detected} / {}", mutants.len());
    ok && detected == mutants.len()
}

#[test]
fn entitlement_changes_do_not_resurrect_review_attempts() {
    assert!(check(false));
}
