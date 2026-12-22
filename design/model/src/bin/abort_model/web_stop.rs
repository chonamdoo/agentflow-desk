use std::collections::BTreeSet;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const VIEW_A: i32 = 0;
const VIEW_B: i32 = 1;
const VIEW_EMPTY: i32 = 2;

const TURN_R1: i32 = 0;
const TURN_R2: i32 = 1;

const PHASE_SENDING_NO_TURN: i32 = 0;
const PHASE_ACTIVE: i32 = 1;
const PHASE_TERM_EVENT_LOST: i32 = 2;
const PHASE_TERM_SEEN: i32 = 3;
const PHASE_SEND_FAILED: i32 = 4;
const PHASE_DUPLICATE_DONE_200: i32 = 5;
const PHASE_OWN_VISIBLE_BEFORE_201: i32 = 6;
const PHASE_OTHER_VISIBLE_IN_SEND: i32 = 7;
const PHASE_OWN_DONE_BEFORE_201: i32 = 8;

const LOCK_NONE: i32 = 0;
const LOCK_INTENT: i32 = 1;
const LOCK_LOCKED: i32 = 2;

const BOUND_UNBOUND: i32 = 0;
const BOUND_R1: i32 = 1;
const BOUND_R2: i32 = 2;

const HTTP_NONE: i32 = 0;
const HTTP_INFLIGHT: i32 = 1;

const SCOPE_NONE: i32 = 0;
const SCOPE_A: i32 = 1;
const SCOPE_B: i32 = 2;

const VERIFY_S: i32 = 0;
const VERIFY_PENDING_NULL: i32 = 1;

type StateW = [i32; 15];

const FW: [&str; 15] = [
    "view",
    "auth_ep",
    "turn",
    "phase",
    "verify",
    "lock",
    "lock_scope",
    "lock_bound",
    "lock_tok",
    "http",
    "http_ep",
    "http_turn",
    "http_tok",
    "http_cancelled",
    "r1_acked",
];

const INIT_W: StateW = [
    VIEW_A,
    0,
    TURN_R1,
    PHASE_SENDING_NO_TURN,
    VERIFY_S,
    LOCK_NONE,
    SCOPE_NONE,
    BOUND_UNBOUND,
    0,
    HTTP_NONE,
    0,
    0,
    0,
    0,
    0,
];

#[derive(Clone, Copy)]
struct CfgW {
    shared_store: bool,
    defer_before_id: bool,
    dispatch_at_send_end: bool,
    clear_intent_at_send_end: bool,
    wait_for_own_send: bool,
    skip_finished_own_answer: bool,
    drop_intent_after_auth: bool,
    keep_on_200: bool,
    keep_on_nav: bool,
    keep_on_empty: bool,
    keep_on_null_scope: bool,
    purge_on_diff_scope: bool,
    purge_on_verify_fail: bool,
    bind_own_id: bool,
    release_on_term_event: bool,
    release_on_reread: bool,
    match_turn_id: bool,
    release_on_auth: bool,
    release_on_failure: bool,
    scope_by_bot_conv: bool,
    no_escalate_global: bool,
    token_check_on_fail: bool,
}

impl Default for CfgW {
    fn default() -> Self {
        Self {
            shared_store: true,
            defer_before_id: true,
            dispatch_at_send_end: true,
            clear_intent_at_send_end: true,
            wait_for_own_send: true,
            skip_finished_own_answer: true,
            drop_intent_after_auth: true,
            keep_on_200: true,
            keep_on_nav: true,
            keep_on_empty: true,
            keep_on_null_scope: true,
            purge_on_diff_scope: true,
            purge_on_verify_fail: true,
            bind_own_id: true,
            release_on_term_event: true,
            release_on_reread: true,
            match_turn_id: true,
            release_on_auth: true,
            release_on_failure: true,
            scope_by_bot_conv: true,
            no_escalate_global: true,
            token_check_on_fail: true,
        }
    }
}

fn clear_lock(t: &mut StateW) {
    t[5] = LOCK_NONE;
    t[6] = SCOPE_NONE;
    t[7] = BOUND_UNBOUND;
    t[8] = 0;
}

fn send_open(phase: i32) -> bool {
    matches!(
        phase,
        PHASE_SENDING_NO_TURN
            | PHASE_OWN_VISIBLE_BEFORE_201
            | PHASE_OTHER_VISIBLE_IN_SEND
            | PHASE_OWN_DONE_BEFORE_201
    )
}

fn holds_intent(s: &StateW) -> bool {
    s[5] == LOCK_INTENT && s[6] == SCOPE_A
}

fn dispatch_intent(t: &mut StateW, c: &CfgW, cancelled: i32) {
    t[5] = LOCK_LOCKED;
    t[7] = if c.bind_own_id {
        BOUND_R1
    } else {
        BOUND_UNBOUND
    };
    t[8] = 1;
    t[9] = HTTP_INFLIGHT;
    t[10] = t[1];
    t[11] = TURN_R1;
    t[12] = 1;
    t[13] = cancelled;
}

fn end_send(s: &StateW, c: &CfgW, next_phase: i32, answered: bool) -> Result<StateW, &'static str> {
    let mut t = *s;
    t[3] = next_phase;
    if !holds_intent(s) {
        return Ok(t);
    }
    if answered && s[1] != 0 {
        if !c.drop_intent_after_auth {
            return Err("W4 stop intent crossed the auth boundary of its send");
        }
        clear_lock(&mut t);
        return Ok(t);
    }
    if answered && s[3] == PHASE_OWN_DONE_BEFORE_201 {
        if !c.skip_finished_own_answer {
            return Err("W8 stop sent to the conversation after its own answer finished");
        }
        clear_lock(&mut t);
        return Ok(t);
    }
    if answered {
        if !c.dispatch_at_send_end {
            return Err("W7 intent never sent stop for its own running answer");
        }
        dispatch_intent(&mut t, c, 1);
        return Ok(t);
    }
    if c.clear_intent_at_send_end {
        clear_lock(&mut t);
    }
    Ok(t)
}

fn current_bound(turn: i32, phase: i32) -> i32 {
    if turn == TURN_R2 {
        BOUND_R2
    } else if matches!(
        phase,
        PHASE_SENDING_NO_TURN
            | PHASE_SEND_FAILED
            | PHASE_DUPLICATE_DONE_200
            | PHASE_OTHER_VISIBLE_IN_SEND
            | PHASE_OWN_DONE_BEFORE_201
    ) {
        BOUND_UNBOUND
    } else {
        BOUND_R1
    }
}

fn is_locked_for_view(s: &StateW, c: &CfgW) -> bool {
    let [
        view,
        _auth_ep,
        turn,
        phase,
        _verify,
        lock,
        lock_scope,
        lock_bound,
        ..,
    ] = *s;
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
        return lock_scope == SCOPE_B;
    }
    if lock_scope != SCOPE_A {
        return false;
    }
    let cur = current_bound(turn, phase);
    if lock_bound == BOUND_UNBOUND {
        return true;
    }
    if cur == BOUND_UNBOUND {
        return false;
    }
    lock_bound == cur || !c.match_turn_id
}

fn trans_w(s: &StateW, c: &CfgW) -> Vec<Step<StateW>> {
    let [
        view,
        auth_ep,
        turn,
        phase,
        verify,
        lock,
        lock_scope,
        lock_bound,
        lock_tok,
        http,
        http_ep,
        http_turn,
        http_tok,
        http_cancelled,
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

    if lock == LOCK_INTENT && !send_open(phase) {
        push_viol(
            &mut o,
            "intent:outlives_send",
            "W8 stop intent outlived the send it was pressed for",
        );
        return o;
    }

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
        t[4] = VERIFY_S;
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

    if verify == VERIFY_S {
        let mut t = *s;
        t[4] = VERIFY_PENDING_NULL;
        if !c.keep_on_null_scope {
            clear_lock(&mut t);
        }
        push_state(&mut o, "ws:reconnect_verify_start_null", StepKind::Env, t);
    } else {
        let mut t_same = *s;
        t_same[4] = VERIFY_S;
        push_state(&mut o, "ws:verify_same_scope_S", StepKind::Prog, t_same);

        if auth_ep == 0 {
            let mut t_diff = *s;
            t_diff[4] = VERIFY_S;
            t_diff[1] = 1;
            if c.purge_on_diff_scope {
                clear_lock(&mut t_diff);
                push_state(&mut o, "ws:verify_diff_scope_T", StepKind::Env, t_diff);
            } else if lock != LOCK_NONE {
                push_viol(
                    &mut o,
                    "ws:verify_diff_scope_keeps_lock",
                    "W4 lock survived different verified scope",
                );
            }

            let mut t_fail = *s;
            t_fail[4] = VERIFY_S;
            t_fail[1] = 1;
            if c.purge_on_verify_fail {
                clear_lock(&mut t_fail);
                push_state(&mut o, "ws:verify_failed", StepKind::Env, t_fail);
            } else if lock != LOCK_NONE {
                push_viol(
                    &mut o,
                    "ws:verify_failed_keeps_lock",
                    "W4 lock survived scope verification failure",
                );
            }
        }
    }

    if phase == PHASE_SENDING_NO_TURN {
        for (label, next) in [
            (
                "send:own_answer_visible_before_201",
                PHASE_OWN_VISIBLE_BEFORE_201,
            ),
            ("send:other_answer_visible", PHASE_OTHER_VISIBLE_IN_SEND),
        ] {
            let mut t = *s;
            t[3] = next;
            push_state(&mut o, label, StepKind::Env, t);
        }
    }
    if phase == PHASE_OTHER_VISIBLE_IN_SEND {
        let mut t = *s;
        t[3] = PHASE_SENDING_NO_TURN;
        push_state(&mut o, "send:other_answer_finished", StepKind::Env, t);
    }
    if phase == PHASE_OWN_VISIBLE_BEFORE_201 {
        let mut t = *s;
        t[3] = PHASE_OWN_DONE_BEFORE_201;
        push_state(&mut o, "send:own_answer_done_before_201", StepKind::Env, t);
    }
    if !c.wait_for_own_send && holds_intent(s) {
        if phase == PHASE_OTHER_VISIBLE_IN_SEND {
            push_viol(
                &mut o,
                "intent:spent_on_other_answer",
                "W8 stop intent stopped an answer of another send",
            );
        } else if phase == PHASE_OWN_VISIBLE_BEFORE_201 {
            let mut t = *s;
            dispatch_intent(&mut t, c, 0);
            push_state(&mut o, "intent:sent_before_registration", StepKind::Prog, t);
        }
    }
    if send_open(phase) {
        let endings: &[(&str, i32, bool)] = match phase {
            PHASE_OWN_VISIBLE_BEFORE_201 => &[
                ("send:201_own_answer_running", PHASE_ACTIVE, true),
                ("send:response_lost_answer_running", PHASE_ACTIVE, false),
            ],
            PHASE_OWN_DONE_BEFORE_201 => &[
                ("send:201_after_own_answer_done", PHASE_TERM_SEEN, true),
                ("send:response_lost_answer_done", PHASE_TERM_SEEN, false),
            ],
            _ => &[
                ("send:201_own_answer_running", PHASE_ACTIVE, true),
                (
                    "send:duplicate_200_already_finished",
                    PHASE_DUPLICATE_DONE_200,
                    false,
                ),
                ("send:failed_no_answer", PHASE_SEND_FAILED, false),
            ],
        };
        for &(label, next, answered) in endings {
            match end_send(s, c, next, answered) {
                Ok(t) => push_state(&mut o, label, StepKind::Env, t),
                Err(msg) => push_viol(&mut o, label, msg),
            }
        }
    }

    if phase == PHASE_ACTIVE {
        let mut t_ev = *s;
        t_ev[3] = PHASE_TERM_SEEN;
        if c.release_on_term_event {
            if t_ev[5] != LOCK_NONE
                && t_ev[6] == SCOPE_A
                && (t_ev[7] == BOUND_UNBOUND
                    || t_ev[7] == if turn == TURN_R1 { BOUND_R1 } else { BOUND_R2 })
            {
                clear_lock(&mut t_ev);
            }
        } else if t_ev[5] != LOCK_NONE && t_ev[6] == SCOPE_A {
            push_viol(
                &mut o,
                "turn:terminated_event_keeps_lock",
                "W2 lock survived confirmed termination event",
            );
            return o;
        }
        push_state(&mut o, "turn:terminated_event", StepKind::Env, t_ev);

        let mut t_lost = *s;
        t_lost[3] = PHASE_TERM_EVENT_LOST;
        push_state(&mut o, "turn:terminated_event_lost", StepKind::Env, t_lost);
    }

    if phase == PHASE_TERM_EVENT_LOST {
        let mut t = *s;
        t[3] = PHASE_TERM_SEEN;
        if c.release_on_reread {
            if t[5] != LOCK_NONE
                && t[6] == SCOPE_A
                && (t[7] == BOUND_UNBOUND
                    || t[7] == if turn == TURN_R1 { BOUND_R1 } else { BOUND_R2 })
            {
                clear_lock(&mut t);
            }
            push_state(
                &mut o,
                "reread:observes_terminal_releases_lock",
                StepKind::Prog,
                t,
            );
        } else {
            push_state(
                &mut o,
                "reread:observes_terminal_keeps_lock",
                StepKind::Prog,
                t,
            );
        }
    }

    if turn == TURN_R1
        && matches!(
            phase,
            PHASE_TERM_SEEN | PHASE_SEND_FAILED | PHASE_DUPLICATE_DONE_200 | PHASE_ACTIVE
        )
    {
        let mut t = *s;
        t[2] = TURN_R2;
        t[3] = PHASE_ACTIVE;
        push_state(&mut o, "turn:r2_started", StepKind::Env, t);
    }

    if view == VIEW_A
        && matches!(
            phase,
            PHASE_SENDING_NO_TURN | PHASE_OWN_DONE_BEFORE_201 | PHASE_ACTIVE
        )
        && !is_locked_for_view(s, c)
    {
        if phase != PHASE_ACTIVE {
            let mut t = *s;
            if c.defer_before_id {
                t[5] = LOCK_INTENT;
                t[6] = SCOPE_A;
                t[7] = BOUND_UNBOUND;
                t[8] = 0;
                push_state(&mut o, "user:click_stop_records_intent", StepKind::Env, t);
            } else if http == HTTP_NONE {
                let tok = 1;
                t[5] = LOCK_LOCKED;
                t[6] = SCOPE_A;
                t[7] = BOUND_UNBOUND;
                t[8] = tok;
                t[9] = HTTP_INFLIGHT;
                t[10] = auth_ep;
                t[11] = turn;
                t[12] = tok;
                t[13] = 0;
                push_state(
                    &mut o,
                    "user:click_stop_early_no_turn_on_server",
                    StepKind::Env,
                    t,
                );
            }
        } else {
            let already_acked_this_turn = turn == TURN_R1 && r1_acked == 1 && auth_ep == 0;
            let same_inflight = http == HTTP_INFLIGHT && http_ep == auth_ep && http_turn == turn;
            if same_inflight || already_acked_this_turn {
                push_viol(
                    &mut o,
                    "user:second_stop_sent_for_same_response",
                    "W1 more than one stop request accepted for the same response",
                );
            } else if http == HTTP_NONE || (http_turn == TURN_R1 && turn == TURN_R2) {
                let mut t = *s;
                let tok = if turn == TURN_R1 { 1 } else { 2 };
                t[5] = LOCK_LOCKED;
                t[6] = SCOPE_A;
                t[7] = current_bound(turn, phase);
                t[8] = tok;
                if http == HTTP_NONE {
                    t[9] = HTTP_INFLIGHT;
                    t[10] = auth_ep;
                    t[11] = turn;
                    t[12] = tok;
                    t[13] = 1;
                }
                push_state(&mut o, "user:click_stop_A", StepKind::Env, t);
            }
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
        t_ok[9] = HTTP_NONE;
        t_ok[13] = 0;
        if http_cancelled == 0 {
            if t_ok[5] == LOCK_LOCKED && t_ok[6] == SCOPE_A && t_ok[8] == http_tok {
                push_viol(
                    &mut o,
                    "http:200_nothing_cancelled_locks_answer",
                    "W7 200 with nothing cancelled left lock stuck while answer runs",
                );
            }
        }
        if http_ep == auth_ep && http_turn == TURN_R1 && auth_ep == 0 && http_cancelled == 1 {
            t_ok[14] = 1;
        }
        if c.shared_store
            && !c.keep_on_200
            && t_ok[5] == LOCK_LOCKED
            && t_ok[6] == SCOPE_A
            && t_ok[8] == http_tok
        {
            clear_lock(&mut t_ok);
        }
        push_state(&mut o, "http:stop_200_delivered", StepKind::Env, t_ok);

        let mut t_fail = *s;
        t_fail[9] = HTTP_NONE;
        t_fail[13] = 0;
        if !c.no_escalate_global {
            push_viol(
                &mut o,
                "http:stop_failed_escalates_global",
                "W6 stop failure escalated to bot-wide stop",
            );
        } else if c.release_on_failure {
            if t_fail[5] == LOCK_LOCKED && t_fail[6] == SCOPE_A {
                if t_fail[8] == http_tok {
                    clear_lock(&mut t_fail);
                } else if !c.token_check_on_fail {
                    push_viol(
                        &mut o,
                        "http:stale_failure_clears_new_lock",
                        "W1 stale failure cleared a newer turn lock",
                    );
                    return o;
                }
            }
            push_state(
                &mut o,
                "http:stop_failed_or_refused",
                StepKind::Prog,
                t_fail,
            );
        } else {
            push_viol(
                &mut o,
                "http:stop_failed_keeps_lock",
                "W5 failed or refused stop left lock stuck",
            );
        }
    }

    let mut seen_from_a = *s;
    seen_from_a[0] = VIEW_A;
    if turn == TURN_R2 && lock_bound != BOUND_R2 && is_locked_for_view(&seen_from_a, c) {
        push_viol(
            &mut o,
            "turn:old_lock_disables_r2",
            "W3 lock of an earlier response disabled the next one",
        );
    }

    let _ = lock_tok;
    o
}

fn sinks_w(s: &StateW) -> Vec<&'static str> {
    let [
        _,
        _auth_ep,
        turn,
        phase,
        _verify,
        lock,
        lock_scope,
        lock_bound,
        ..,
    ] = *s;
    let mut bad = Vec::new();
    if phase == PHASE_TERM_SEEN
        && lock != LOCK_NONE
        && lock_scope == SCOPE_A
        && (lock_bound == BOUND_UNBOUND
            || lock_bound == if turn == TURN_R1 { BOUND_R1 } else { BOUND_R2 })
    {
        bad.push("W2");
    }
    if phase == PHASE_TERM_EVENT_LOST && lock != LOCK_NONE {
        bad.push("W5");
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
    let props = ["W1", "W2", "W3", "W4", "W5", "W6", "W7", "W8"];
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
    ok &= check_w(
        "설계(공유 저장소·모든 가드 켬)",
        &CfgW::default(),
        &[],
        true,
    );
    println!("-- 음성 대조군 및 변이: 지정한 성질의 반례가 나와야 한다");
    let muts: [(CfgW, &str, &[&str]); 22] = [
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
                defer_before_id: false,
                ..CfgW::default()
            },
            "턴 등록 전 즉시 중단 POST(미취소 200)",
            &["W7"],
        ),
        (
            CfgW {
                dispatch_at_send_end: false,
                ..CfgW::default()
            },
            "전송이 끝나 자기 답변을 알았는데 중단 미전송",
            &["W7"],
        ),
        (
            CfgW {
                clear_intent_at_send_end: false,
                ..CfgW::default()
            },
            "전송 종료 시 중단 의사 해제 끔(실패·중복 200)",
            &["W8"],
        ),
        (
            CfgW {
                wait_for_own_send: false,
                ..CfgW::default()
            },
            "전송이 끝나기 전 보이는 답변에 중단 의사 사용",
            &["W7", "W8"],
        ),
        (
            CfgW {
                skip_finished_own_answer: false,
                ..CfgW::default()
            },
            "201 전에 끝난 자기 답변에도 중단 전송",
            &["W8"],
        ),
        (
            CfgW {
                drop_intent_after_auth: false,
                ..CfgW::default()
            },
            "인증 경계가 바뀐 뒤 끝난 전송의 의사 사용",
            &["W4"],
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
                keep_on_null_scope: false,
                ..CfgW::default()
            },
            "재연결 확인 중 draftScope=null에서 잠금 해제",
            &["W1"],
        ),
        (
            CfgW {
                purge_on_diff_scope: false,
                ..CfgW::default()
            },
            "재확인된 범위가 다른데 잠금 유지",
            &["W4"],
        ),
        (
            CfgW {
                purge_on_verify_fail: false,
                ..CfgW::default()
            },
            "범위 확인 실패 시 잠금 유지",
            &["W4"],
        ),
        (
            CfgW {
                bind_own_id: false,
                ..CfgW::default()
            },
            "자기 답변 ID를 잠금에 묶지 않음",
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
                match_turn_id: false,
                ..CfgW::default()
            },
            "잠금 판정에서 답변 ID 비교 끔",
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
                token_check_on_fail: false,
                ..CfgW::default()
            },
            "지연 실패 응답의 요청 토큰 검사 끔",
            &["W1"],
        ),
    ];
    let muts_len = muts.len();
    let mut n = 0;
    for (cfg, name, must) in muts {
        let good = check_w(name, &cfg, must, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("웹 봇 대화 중단 변이 검출: {n} / {}", muts_len);
    ok
}
