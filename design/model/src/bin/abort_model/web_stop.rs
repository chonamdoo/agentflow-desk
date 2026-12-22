use std::collections::BTreeSet;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const VIEW_A: i32 = 0;
const VIEW_B: i32 = 1;
const VIEW_EMPTY: i32 = 2;

const TURN_R1: i32 = 0;
const TURN_R2: i32 = 1;

const PHASE_ACTIVE: i32 = 0;
const PHASE_TERM_EVENT_LOST: i32 = 1;
const PHASE_TERM_SEEN: i32 = 2;

const LOCK_NONE: i32 = 0;
const LOCK_REQUESTED: i32 = 1;
const LOCK_ACCEPTED: i32 = 2;

const BOUND_UNBOUND: i32 = 0;
const BOUND_R1: i32 = 1;
const BOUND_R2: i32 = 2;

const HTTP_NONE: i32 = 0;
const HTTP_INFLIGHT: i32 = 1;

const SCOPE_NONE: i32 = 0;
const SCOPE_A: i32 = 1;
const SCOPE_B: i32 = 2;

type StateW = [i32; 15];

const FW: [&str; 15] = [
    "view",
    "auth_ep",
    "turn",
    "id_known",
    "phase",
    "lock",
    "lock_scope",
    "lock_ep",
    "lock_bound",
    "lock_tok",
    "http",
    "http_ep",
    "http_turn",
    "http_tok",
    "r1_acked",
];

const INIT_W: StateW = [
    VIEW_A,
    0,
    TURN_R1,
    0,
    PHASE_ACTIVE,
    LOCK_NONE,
    SCOPE_NONE,
    0,
    BOUND_UNBOUND,
    0,
    HTTP_NONE,
    0,
    0,
    0,
    0,
];

#[derive(Clone, Copy)]
struct CfgW {
    shared_store: bool,
    keep_on_200: bool,
    keep_on_nav: bool,
    keep_on_empty: bool,
    bind_late_id: bool,
    release_on_term_event: bool,
    release_on_reread: bool,
    release_on_next_turn: bool,
    release_on_auth: bool,
    release_on_failure: bool,
    scope_by_bot_conv: bool,
    no_escalate_global: bool,
    token_check_on_ack: bool,
}

impl Default for CfgW {
    fn default() -> Self {
        Self {
            shared_store: true,
            keep_on_200: true,
            keep_on_nav: true,
            keep_on_empty: true,
            bind_late_id: true,
            release_on_term_event: true,
            release_on_reread: true,
            release_on_next_turn: true,
            release_on_auth: true,
            release_on_failure: true,
            scope_by_bot_conv: true,
            no_escalate_global: true,
            token_check_on_ack: true,
        }
    }
}

fn clear_lock(t: &mut StateW) {
    t[5] = LOCK_NONE;
    t[6] = SCOPE_NONE;
    t[7] = 0;
    t[8] = BOUND_UNBOUND;
    t[9] = 0;
}

fn current_bound(turn: i32, id_known: i32) -> i32 {
    if turn == TURN_R1 {
        if id_known == 1 {
            BOUND_R1
        } else {
            BOUND_UNBOUND
        }
    } else {
        BOUND_R2
    }
}

fn is_locked_for_view(s: &StateW, c: &CfgW) -> bool {
    let [view, auth_ep, turn, id_known, phase, lock, lock_scope, lock_ep, lock_bound, ..] = *s;
    if lock == LOCK_NONE || phase == PHASE_TERM_SEEN {
        return false;
    }
    if view == VIEW_EMPTY {
        return false;
    }
    if view == VIEW_B {
        if !c.scope_by_bot_conv && lock_scope == SCOPE_A {
            return true;
        }
        return lock_scope == SCOPE_B && lock_ep == auth_ep;
    }
    if lock_scope != SCOPE_A {
        return false;
    }
    if lock_ep != auth_ep {
        return c.release_on_auth;
    }
    let cur = current_bound(turn, id_known);
    if lock_bound == BOUND_UNBOUND {
        return true;
    }
    if cur == BOUND_UNBOUND {
        return false;
    }
    lock_bound == cur
}

fn trans_w(s: &StateW, c: &CfgW) -> Vec<Step<StateW>> {
    let [
        view,
        auth_ep,
        turn,
        id_known,
        phase,
        lock,
        lock_scope,
        _lock_ep,
        lock_bound,
        _lock_tok,
        http,
        http_ep,
        http_turn,
        http_tok,
        r1_acked,
    ] = *s;
    let mut o = Vec::new();
    let push_state = |o: &mut Vec<Step<StateW>>, label: &str, kind: StepKind, t: StateW| {
        o.push(Step {
            label: label.to_string(),
            kind,
            target: Outcome::State(t),
        });
    };
    let push_viol = |o: &mut Vec<Step<StateW>>, label: &str, msg: &'static str| {
        o.push(Step {
            label: label.to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
    };

    if view != VIEW_B {
        let mut t = *s;
        t[0] = VIEW_B;
        if !c.shared_store || !c.keep_on_nav {
            clear_lock(&mut t);
        }
        push_state(&mut o, "nav:move_to_B", StepKind::Env, t);
    }
    if view != VIEW_EMPTY {
        let mut t = *s;
        t[0] = VIEW_EMPTY;
        if !c.shared_store || !c.keep_on_empty {
            clear_lock(&mut t);
        }
        push_state(&mut o, "nav:loading_empty_screen", StepKind::Env, t);
    }
    if view != VIEW_A {
        let mut t = *s;
        t[0] = VIEW_A;
        push_state(&mut o, "nav:return_to_A", StepKind::Env, t);
    }

    if auth_ep == 0 {
        let mut t = *s;
        t[1] = 1;
        if c.release_on_auth {
            clear_lock(&mut t);
        } else if lock != LOCK_NONE {
            push_viol(
                &mut o,
                "auth:boundary_changed_lock_survives",
                "W4 lock survived auth boundary change",
            );
            return o;
        }
        push_state(&mut o, "auth:boundary_changed", StepKind::Env, t);
    }

    if turn == TURN_R1 && id_known == 0 && phase != PHASE_TERM_SEEN {
        let mut t = *s;
        t[3] = 1;
        if c.bind_late_id
            && t[5] != LOCK_NONE
            && t[6] == SCOPE_A
            && t[7] == auth_ep
            && t[8] == BOUND_UNBOUND
        {
            t[8] = BOUND_R1;
        }
        push_state(&mut o, "turn:r1_id_arrived", StepKind::Env, t);
    }

    if phase == PHASE_ACTIVE {
        let mut t_ev = *s;
        t_ev[4] = PHASE_TERM_SEEN;
        if c.release_on_term_event {
            if t_ev[5] != LOCK_NONE
                && t_ev[6] == SCOPE_A
                && t_ev[7] == auth_ep
                && (t_ev[8] == BOUND_UNBOUND
                    || t_ev[8] == if turn == TURN_R1 { BOUND_R1 } else { BOUND_R2 })
            {
                clear_lock(&mut t_ev);
            }
        } else if t_ev[5] != LOCK_NONE && t_ev[6] == SCOPE_A && t_ev[7] == auth_ep {
            push_viol(
                &mut o,
                "turn:terminated_event_keeps_lock",
                "W2 lock survived confirmed termination event",
            );
            return o;
        }
        push_state(&mut o, "turn:terminated_event", StepKind::Env, t_ev);

        let mut t_lost = *s;
        t_lost[4] = PHASE_TERM_EVENT_LOST;
        push_state(&mut o, "turn:terminated_event_lost", StepKind::Env, t_lost);
    }

    if phase == PHASE_TERM_EVENT_LOST {
        let mut t = *s;
        t[4] = PHASE_TERM_SEEN;
        if c.release_on_reread {
            if t[5] != LOCK_NONE
                && t[6] == SCOPE_A
                && t[7] == auth_ep
                && (t[8] == BOUND_UNBOUND
                    || t[8] == if turn == TURN_R1 { BOUND_R1 } else { BOUND_R2 })
            {
                clear_lock(&mut t);
            }
            push_state(&mut o, "reread:observes_terminal_releases_lock", StepKind::Prog, t);
        } else {
            push_state(&mut o, "reread:observes_terminal_keeps_lock", StepKind::Prog, t);
        }
    }

    if turn == TURN_R1 && phase == PHASE_TERM_SEEN {
        let mut t = *s;
        t[2] = TURN_R2;
        t[3] = 1;
        t[4] = PHASE_ACTIVE;
        if c.release_on_next_turn {
            if t[5] != LOCK_NONE && t[6] == SCOPE_A && t[8] == BOUND_R1 {
                clear_lock(&mut t);
            }
        } else if t[5] != LOCK_NONE && t[6] == SCOPE_A {
            push_viol(
                &mut o,
                "turn:next_turn_inherits_old_lock",
                "W3 lock leaked to next response turn",
            );
            return o;
        }
        push_state(&mut o, "turn:r2_started", StepKind::Env, t);
    } else if turn == TURN_R1 && phase == PHASE_ACTIVE && id_known == 1 {
        let mut t = *s;
        t[2] = TURN_R2;
        t[3] = 1;
        t[4] = PHASE_ACTIVE;
        if c.release_on_next_turn {
            if t[5] != LOCK_NONE && t[6] == SCOPE_A && t[8] == BOUND_R1 {
                clear_lock(&mut t);
            }
        } else if t[5] != LOCK_NONE && t[6] == SCOPE_A {
            push_viol(
                &mut o,
                "turn:next_turn_inherits_old_lock",
                "W3 lock leaked to next response turn",
            );
            return o;
        }
        push_state(&mut o, "turn:r2_started_direct", StepKind::Env, t);
    }

    if view == VIEW_A && phase == PHASE_ACTIVE && !is_locked_for_view(s, c) {
        let already_acked_this_turn = turn == TURN_R1 && r1_acked == 1 && auth_ep == 0;
        let same_inflight =
            http == HTTP_INFLIGHT && http_ep == auth_ep && http_turn == turn;
        if same_inflight || already_acked_this_turn {
            push_viol(
                &mut o,
                "user:second_stop_sent_for_same_response",
                "W1 more than one stop request sent for the same response",
            );
        } else if http == HTTP_NONE {
            let mut t = *s;
            let tok = if turn == TURN_R1 { 1 } else { 2 };
            t[5] = LOCK_REQUESTED;
            t[6] = SCOPE_A;
            t[7] = auth_ep;
            t[8] = current_bound(turn, id_known);
            t[9] = tok;
            t[10] = HTTP_INFLIGHT;
            t[11] = auth_ep;
            t[12] = turn;
            t[13] = tok;
            push_state(&mut o, "user:click_stop_A", StepKind::Env, t);
        }
    }

    if view == VIEW_B && lock != LOCK_NONE && lock_scope == SCOPE_A && !c.scope_by_bot_conv {
        push_viol(
            &mut o,
            "scope:lock_leaked_to_bot_B",
            "W4 stop lock leaked from bot A to bot B",
        );
    }

    if http == HTTP_INFLIGHT {
        let mut t_ok = *s;
        t_ok[10] = HTTP_NONE;
        let matches = c.shared_store
            && t_ok[5] == LOCK_REQUESTED
            && t_ok[6] == SCOPE_A
            && t_ok[7] == http_ep
            && t_ok[9] == http_tok;
        if http_ep == auth_ep && http_turn == TURN_R1 && auth_ep == 0 {
            t_ok[14] = 1;
        }
        if !c.token_check_on_ack {
            if phase != PHASE_ACTIVE || http_ep != auth_ep || http_turn != turn {
                push_viol(
                    &mut o,
                    "http:late_200_resurrects_lock",
                    "W2 late 200 resurrected a released or superseded lock",
                );
            }
        }
        if matches {
            if c.keep_on_200 {
                t_ok[5] = LOCK_ACCEPTED;
            } else {
                clear_lock(&mut t_ok);
            }
        }
        push_state(&mut o, "http:stop_200_delivered", StepKind::Env, t_ok);

        if !c.no_escalate_global {
            push_viol(
                &mut o,
                "http:stop_failed_escalates_global",
                "W6 stop failure escalated to bot-wide stop",
            );
        } else {
            let mut t_fail = *s;
            t_fail[10] = HTTP_NONE;
            if c.release_on_failure {
                if t_fail[5] == LOCK_REQUESTED
                    && t_fail[6] == SCOPE_A
                    && t_fail[7] == http_ep
                    && t_fail[9] == http_tok
                {
                    clear_lock(&mut t_fail);
                }
                push_state(&mut o, "http:stop_failed_or_refused", StepKind::Prog, t_fail);
            } else {
                push_state(
                    &mut o,
                    "http:stop_failed_keeps_lock",
                    StepKind::Prog,
                    t_fail,
                );
            }
        }
    }

    if turn == TURN_R2 && lock != LOCK_NONE && lock_scope == SCOPE_A && lock_bound == BOUND_UNBOUND
    {
        push_viol(
            &mut o,
            "turn:unbound_lock_leaked_to_r2",
            "W3 unbound lock leaked to next response turn",
        );
    }

    o
}

fn sinks_w(s: &StateW) -> Vec<&'static str> {
    let [_, auth_ep, turn, _, phase, lock, lock_scope, lock_ep, lock_bound, _, http, ..] = *s;
    let mut bad = Vec::new();
    if phase == PHASE_TERM_SEEN
        && lock != LOCK_NONE
        && lock_scope == SCOPE_A
        && lock_ep == auth_ep
        && (lock_bound == BOUND_UNBOUND
            || lock_bound == if turn == TURN_R1 { BOUND_R1 } else { BOUND_R2 })
    {
        bad.push("W2");
    }
    if phase == PHASE_TERM_EVENT_LOST && lock != LOCK_NONE {
        bad.push("W5");
    }
    if lock == LOCK_REQUESTED && http == HTTP_NONE {
        bad.push("W5");
    }
    if lock != LOCK_NONE && lock_ep != auth_ep {
        bad.push("W4");
    }
    if turn == TURN_R2 && lock != LOCK_NONE && lock_scope == SCOPE_A && lock_bound != BOUND_R2 {
        bad.push("W3");
    }
    bad
}

fn cycle_class_w(_s: &StateW) -> &'static str {
    "W5"
}

fn check_w(name: &str, cfg: &CfgW, must: &[&str], show: bool) -> bool {
    let res = explore(
        INIT_W,
        cfg,
        show,
        trans_w,
        sinks_w,
        Some(cycle_class_w),
        None::<fn(&StateW) -> bool>,
    );
    let props = ["W1", "W2", "W3", "W4", "W5", "W6"];
    let ok = report(
        name,
        &res,
        &FW,
        must.is_empty(),
        if must.is_empty() { Some(&props) } else { None },
        show,
    );
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    let missing: Vec<&str> = must.iter().copied().filter(|m| !got.contains(*m)).collect();
    if !must.is_empty() {
        println!(
            "    기대 성질 {}: {}",
            must.join(","),
            if missing.is_empty() {
                "나옴"
            } else {
                "!! 안 나옴"
            }
        );
    }
    ok && missing.is_empty()
}

pub(super) fn check(show: bool) -> bool {
    let mut ok = true;
    println!("== 웹 봇 대화 중단 외부 저장소 모델 (#2316) ==");
    ok &= check_w("설계(공유 저장소·모든 가드 켬)", &CfgW::default(), &[], true);
    println!("-- 음성 대조군 및 변이: 지정한 성질의 반례가 나와야 한다");
    let muts: [(CfgW, &str, &[&str]); 13] = [
        (
            CfgW {
                shared_store: false,
                ..CfgW::default()
            },
            "음성 대조군: 기존 화면 내부 잠금(B 이동·지연 200·A 복귀)",
            &["W1"],
        ),
        (
            CfgW {
                keep_on_200: false,
                ..CfgW::default()
            },
            "200 수락 응답만으로 잠금 해제",
            &["W1"],
        ),
        (
            CfgW {
                keep_on_nav: false,
                ..CfgW::default()
            },
            "화면 이동 시 잠금 해제",
            &["W1"],
        ),
        (
            CfgW {
                keep_on_empty: false,
                ..CfgW::default()
            },
            "로딩 중 빈 화면에서 잠금 해제",
            &["W1"],
        ),
        (
            CfgW {
                bind_late_id: false,
                ..CfgW::default()
            },
            "나중에 온 응답 ID를 잠금에 묶지 않음",
            &["W3"],
        ),
        (
            CfgW {
                release_on_term_event: false,
                ..CfgW::default()
            },
            "종결 이벤트에서 잠금 미해제",
            &["W2"],
        ),
        (
            CfgW {
                release_on_reread: false,
                ..CfgW::default()
            },
            "종결 이벤트 누락 뒤 재조회에서 잠금 미해제",
            &["W2"],
        ),
        (
            CfgW {
                release_on_next_turn: false,
                ..CfgW::default()
            },
            "다음 응답 턴 시작 시 이전 잠금 미해제",
            &["W3"],
        ),
        (
            CfgW {
                release_on_auth: false,
                ..CfgW::default()
            },
            "인증 경계 변경 시 잠금 미해제",
            &["W4"],
        ),
        (
            CfgW {
                release_on_failure: false,
                ..CfgW::default()
            },
            "요청 실패·거절 시 잠금 미해제",
            &["W5"],
        ),
        (
            CfgW {
                scope_by_bot_conv: false,
                ..CfgW::default()
            },
            "봇·대화 키 격리 끔(B로 누출)",
            &["W4"],
        ),
        (
            CfgW {
                no_escalate_global: false,
                ..CfgW::default()
            },
            "실패 시 봇 전체 정지로 확대",
            &["W6"],
        ),
        (
            CfgW {
                token_check_on_ack: false,
                ..CfgW::default()
            },
            "지연 200 응답의 요청 토큰 검사 끔",
            &["W2"],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must) in muts {
        let good = check_w(name, &cfg, must, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("웹 봇 대화 중단 변이 검출: {n} / {}", muts.len());
    ok
}
