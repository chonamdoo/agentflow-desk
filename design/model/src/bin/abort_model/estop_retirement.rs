use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const PHASE_PRE_BOOT: i32 = 0;
const PHASE_MIGRATED: i32 = 1;
const PHASE_RESTORING: i32 = 2;
const PHASE_READY: i32 = 3;
const PHASE_FAILED: i32 = 4;

const VAL_NUMERIC_1: i32 = 1;
const VAL_STR_TRUE: i32 = 2;
const VAL_STR_ON: i32 = 3;

const TURN_NONE: i32 = 0;
const TURN_AF_RUNNING: i32 = 1;
const TURN_RESTART_SCHEDULED: i32 = 2;
const TURN_CLOSED_POLICY_STOP: i32 = 3;

const BOT_ACTIVE: i32 = 0;
const BOT_ESTOPPED: i32 = 1;
const BOT_PAUSED: i32 = 2;

const ROOM_IDLE: i32 = 0;
const ROOM_ESTOPPED: i32 = 1;
const ROOM_HALTED_LOOP: i32 = 2;

const FACTORY_ASSISTED: i32 = 0;
const FACTORY_AUTO: i32 = 1;
const FACTORY_ABORTED_KILL: i32 = 2;

const SLICE_NONE: i32 = 0;
const SLICE_PENDING: i32 = 1;
const SLICE_CLOSED_KEEP_ROW: i32 = 2;
const SLICE_DELETED_OPEN: i32 = 3;

const STATUS_UNAVAILABLE: i32 = 0;
const STATUS_FALSE: i32 = 1;
const STATUS_TRUE: i32 = 2;

const F_PHASE: usize = 0;
const F_LEGACY_ESTOP: usize = 1;
const F_VAL_KIND: usize = 2;
const F_BACKUP_ESTOP: usize = 3;
const F_EPOCH: usize = 4;
const F_INIT_EPOCH: usize = 5;
const F_TURN: usize = 6;
const F_BOT: usize = 7;
const F_ROOM: usize = 8;
const F_AUTO_ON: usize = 9;
const F_OVERRIDE_ON: usize = 10;
const F_FACTORY: usize = 11;
const F_SLICE: usize = 12;
const F_STATUS: usize = 13;
const F_AUTO_STARTS: usize = 14;
const F_AF_ABORT: usize = 15;
const F_CHAT_OK: usize = 16;
const F_WAS_ACTIVE: usize = 17;
const F_WRITE_410: usize = 18;
const F_CLEAN_MUTATED: usize = 19;

type State = [i32; 20];

const FIELDS: [&str; 20] = [
    "phase",
    "legacy_estop",
    "val_kind",
    "backup_estop",
    "epoch",
    "init_epoch",
    "turn",
    "bot",
    "room",
    "auto_on",
    "override_on",
    "factory",
    "slice",
    "status",
    "auto_starts",
    "af_abort",
    "chat_ok",
    "was_active",
    "write_410",
    "clean_mutated",
];

const INIT: State = [
    PHASE_PRE_BOOT,
    0,
    0,
    0,
    1,
    1,
    TURN_NONE,
    BOT_ACTIVE,
    ROOM_IDLE,
    0,
    0,
    FACTORY_ASSISTED,
    SLICE_NONE,
    STATUS_UNAVAILABLE,
    0,
    0,
    0,
    0,
    0,
    0,
];

#[derive(Clone, Copy, Debug, Default)]
struct Cfg {
    repair_before_retire: bool,
    restore_rewrites_estop: bool,
    restore_drops_epoch_bump: bool,
    release_bots_to_active: bool,
    only_match_numeric_one: bool,
    skip_override_clear: bool,
    factory_uses_kill_switch: bool,
    delete_swarm_slices: bool,
    leave_room_estopped: bool,
    false_ready_on_failure: bool,
    write_api_accepts_200: bool,
    reset_epoch_to_zero: bool,
}

fn check_state(s: &State) -> Option<&'static str> {
    let phase = s[F_PHASE];
    let legacy = s[F_LEGACY_ESTOP];
    let epoch = s[F_EPOCH];
    let init_epoch = s[F_INIT_EPOCH];
    let room = s[F_ROOM];
    let status = s[F_STATUS];
    let auto_starts = s[F_AUTO_STARTS];
    let af_abort = s[F_AF_ABORT];
    let was_active = s[F_WAS_ACTIVE];
    let write_410 = s[F_WRITE_410];
    let clean_mutated = s[F_CLEAN_MUTATED];

    if af_abort != 0 {
        return Some("M6");
    }

    if write_410 == -1 {
        return Some("R1");
    }

    if epoch < init_epoch {
        return Some("M3");
    }

    if phase == PHASE_READY && (legacy != 0 || room == ROOM_ESTOPPED) {
        return Some("M1");
    }

    if phase == PHASE_READY && was_active == 1 && epoch <= init_epoch {
        return Some("M3");
    }

    if phase == PHASE_READY && was_active == 0 && clean_mutated != 0 {
        return Some("M4");
    }

    if phase == PHASE_FAILED && status == STATUS_FALSE {
        return Some("M5");
    }

    if was_active == 1 && auto_starts > 0 {
        return Some("M2");
    }

    None
}

fn push(out: &mut Vec<Step<State>>, label: &str, kind: StepKind, next: State) {
    let target = match check_state(&next) {
        Some(v) => Outcome::Viol(v),
        None => Outcome::State(next),
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn apply_retirement(s: &State, c: &Cfg, active_input: bool) -> State {
    let mut t = *s;
    t[F_WAS_ACTIVE] = i32::from(active_input);
    let recognized_active = if active_input {
        if c.only_match_numeric_one && s[F_VAL_KIND] != VAL_NUMERIC_1 {
            false
        } else {
            true
        }
    } else {
        false
    };

    if recognized_active {
        if c.reset_epoch_to_zero {
            t[F_EPOCH] = 0;
        } else if !c.restore_drops_epoch_bump {
            t[F_EPOCH] = s[F_EPOCH] + 1;
        }
        if t[F_TURN] == TURN_AF_RUNNING {
            t[F_TURN] = TURN_CLOSED_POLICY_STOP;
        }
        if t[F_BOT] == BOT_ESTOPPED {
            t[F_BOT] = if c.release_bots_to_active {
                BOT_ACTIVE
            } else {
                BOT_PAUSED
            };
        }
        if t[F_ROOM] == ROOM_ESTOPPED && !c.leave_room_estopped {
            t[F_ROOM] = ROOM_HALTED_LOOP;
        }
        t[F_AUTO_ON] = 0;
        if !c.skip_override_clear {
            t[F_OVERRIDE_ON] = 0;
        }
        if t[F_FACTORY] == FACTORY_AUTO {
            if c.factory_uses_kill_switch {
                t[F_FACTORY] = FACTORY_ABORTED_KILL;
                t[F_AF_ABORT] = 1;
            } else {
                t[F_FACTORY] = FACTORY_ASSISTED;
            }
        }
        if t[F_SLICE] == SLICE_PENDING {
            t[F_SLICE] = if c.delete_swarm_slices {
                SLICE_DELETED_OPEN
            } else {
                SLICE_CLOSED_KEEP_ROW
            };
        }
        t[F_LEGACY_ESTOP] = 0;
    } else if !active_input {
        if s[F_ROOM] == ROOM_ESTOPPED && !c.leave_room_estopped {
            t[F_ROOM] = ROOM_HALTED_LOOP;
        }
        if s[F_PHASE] == PHASE_RESTORING && !c.restore_drops_epoch_bump {
            if c.reset_epoch_to_zero {
                t[F_EPOCH] = 0;
            } else {
                t[F_EPOCH] = s[F_EPOCH] + 1;
            }
        } else if s[F_PHASE] == PHASE_PRE_BOOT && c.reset_epoch_to_zero {
            t[F_EPOCH] = 0;
            t[F_CLEAN_MUTATED] = 1;
        }
    }

    t[F_PHASE] = PHASE_MIGRATED;
    t
}

fn trans(s: &State, c: &Cfg) -> Vec<Step<State>> {
    let mut out = Vec::new();
    let phase = s[F_PHASE];

    if phase == PHASE_PRE_BOOT && s[F_VAL_KIND] == 0 && s[F_EPOCH] == 1 && s[F_INIT_EPOCH] == 1 {
        let mut clean = *s;
        clean[F_VAL_KIND] = -1;
        push(&mut out, "env:clean_db_estop_0", StepKind::Env, clean);

        let mut clean_room = *s;
        clean_room[F_VAL_KIND] = -1;
        clean_room[F_ROOM] = ROOM_ESTOPPED;
        push(
            &mut out,
            "env:clean_db_with_legacy_estopped_room",
            StepKind::Env,
            clean_room,
        );

        for vk in [VAL_NUMERIC_1, VAL_STR_TRUE, VAL_STR_ON] {
            let mut act = *s;
            act[F_LEGACY_ESTOP] = 1;
            act[F_VAL_KIND] = vk;
            act[F_WAS_ACTIVE] = 1;
            act[F_TURN] = TURN_AF_RUNNING;
            act[F_BOT] = BOT_ESTOPPED;
            act[F_ROOM] = ROOM_ESTOPPED;
            act[F_AUTO_ON] = 1;
            act[F_OVERRIDE_ON] = 1;
            act[F_FACTORY] = FACTORY_AUTO;
            act[F_SLICE] = SLICE_PENDING;
            let lbl = match vk {
                VAL_NUMERIC_1 => "env:legacy_db_value_1",
                VAL_STR_TRUE => "env:legacy_db_value_true",
                _ => "env:legacy_db_value_on",
            };
            push(&mut out, lbl, StepKind::Env, act);
        }
        return out;
    }

    if phase == PHASE_PRE_BOOT {
        if c.repair_before_retire && s[F_TURN] == TURN_AF_RUNNING {
            let mut rep = *s;
            rep[F_TURN] = TURN_RESTART_SCHEDULED;
            rep[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "fault:migrate_repair_runs_before_retire",
                StepKind::Prog,
                rep,
            );
        }

        let active_input = s[F_LEGACY_ESTOP] == 1;
        let migrated = apply_retirement(s, c, active_input);
        push(
            &mut out,
            "prog:finish_connection_retire_before_repair",
            StepKind::Prog,
            migrated,
        );

        let mut fail = *s;
        fail[F_PHASE] = PHASE_FAILED;
        fail[F_STATUS] = if c.false_ready_on_failure {
            STATUS_FALSE
        } else {
            STATUS_UNAVAILABLE
        };
        push(
            &mut out,
            "env:migration_tx_failed_rollback",
            StepKind::Env,
            fail,
        );
    }

    if phase == PHASE_MIGRATED {
        if s[F_LEGACY_ESTOP] == 1 && s[F_TURN] == TURN_AF_RUNNING {
            let mut rep = *s;
            rep[F_TURN] = TURN_RESTART_SCHEDULED;
            rep[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:repair_sees_unretired_turn",
                StepKind::Prog,
                rep,
            );
        }
        if s[F_WAS_ACTIVE] == 1 && s[F_BOT] == BOT_ACTIVE {
            let mut started = *s;
            started[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:bot_auto_resumes_after_release_bug",
                StepKind::Prog,
                started,
            );
        }
        if s[F_WAS_ACTIVE] == 1 && s[F_OVERRIDE_ON] == 1 {
            let mut fired = *s;
            fired[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:automation_override_bypasses_disable",
                StepKind::Prog,
                fired,
            );
        }
        if s[F_WAS_ACTIVE] == 1 && s[F_SLICE] == SLICE_DELETED_OPEN {
            let mut opened = *s;
            opened[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:deleted_slice_becomes_open_queue",
                StepKind::Prog,
                opened,
            );
        }

        let mut ready = *s;
        ready[F_PHASE] = PHASE_READY;
        ready[F_STATUS] = STATUS_FALSE;
        push(
            &mut out,
            "prog:boot_ready_compat_false",
            StepKind::Prog,
            ready,
        );
    }

    if phase == PHASE_READY {
        if s[F_CHAT_OK] == 0 {
            let mut chat = *s;
            chat[F_CHAT_OK] = 1;
            push(&mut out, "env:user_starts_normal_chat", StepKind::Env, chat);
        }

        if s[F_WRITE_410] == 0 {
            let mut req = *s;
            req[F_WRITE_410] = if c.write_api_accepts_200 { -1 } else { 1 };
            push(
                &mut out,
                "env:post_bots_estop_or_challenge",
                StepKind::Env,
                req,
            );
        }

        if s[F_BACKUP_ESTOP] == 0 && s[F_EPOCH] < 3 {
            let mut restore_on = *s;
            restore_on[F_PHASE] = PHASE_RESTORING;
            restore_on[F_BACKUP_ESTOP] = 1;
            restore_on[F_INIT_EPOCH] = s[F_EPOCH];
            restore_on[F_WAS_ACTIVE] = 1;
            restore_on[F_BOT] = BOT_ESTOPPED;
            restore_on[F_ROOM] = ROOM_ESTOPPED;
            restore_on[F_AUTO_ON] = 1;
            restore_on[F_OVERRIDE_ON] = 1;
            restore_on[F_FACTORY] = FACTORY_AUTO;
            restore_on[F_SLICE] = SLICE_PENDING;
            restore_on[F_STATUS] = STATUS_UNAVAILABLE;
            push(
                &mut out,
                "env:host_adopt_restore_backup_active",
                StepKind::Env,
                restore_on,
            );

            let mut restore_off = *s;
            restore_off[F_PHASE] = PHASE_RESTORING;
            restore_off[F_BACKUP_ESTOP] = 0;
            restore_off[F_INIT_EPOCH] = s[F_EPOCH];
            restore_off[F_WAS_ACTIVE] = 0;
            restore_off[F_ROOM] = ROOM_ESTOPPED;
            restore_off[F_STATUS] = STATUS_UNAVAILABLE;
            push(
                &mut out,
                "env:host_adopt_restore_backup_clean",
                StepKind::Env,
                restore_off,
            );
        }
    }

    if phase == PHASE_RESTORING {
        let active_merge = s[F_LEGACY_ESTOP] == 1 || s[F_BACKUP_ESTOP] == 1;
        let mut t = apply_retirement(s, c, active_merge);
        if c.restore_rewrites_estop && active_merge {
            t[F_LEGACY_ESTOP] = 1;
            t[F_STATUS] = STATUS_TRUE;
        }
        push(
            &mut out,
            "prog:restore_sanitize_merged_value",
            StepKind::Prog,
            t,
        );
    }

    out
}

fn sinks(_s: &State) -> Vec<&'static str> {
    Vec::new()
}

pub(super) fn check(trace: bool) -> bool {
    println!("== #5237 E-Stop 전면 폐기: 1회성 부팅 이행·복원 정화·410 계약 모델 ==");
    let base = explore(
        INIT,
        &Cfg::default(),
        trace,
        trans,
        sinks,
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    );
    let props = ["M1", "M2", "M3", "M4", "M5", "M6", "R1"];
    let mut allok = report(
        "설계(7대 안전 불변식 + 410 폐기 응답)",
        &base,
        &FIELDS,
        true,
        Some(&props),
        trace,
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 6] = [
        ("active_db_migrated_and_chat_open", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_WAS_ACTIVE] == 1
                && s[F_LEGACY_ESTOP] == 0
                && s[F_BOT] == BOT_PAUSED
                && s[F_ROOM] == ROOM_HALTED_LOOP
                && s[F_AUTO_ON] == 0
                && s[F_OVERRIDE_ON] == 0
                && s[F_FACTORY] == FACTORY_ASSISTED
                && s[F_SLICE] == SLICE_CLOSED_KEEP_ROW
                && s[F_CHAT_OK] == 1
                && s[F_EPOCH] > s[F_INIT_EPOCH]
        }),
        ("clean_db_boot_preserves_epoch_and_bots", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_WAS_ACTIVE] == 0
                && s[F_BOT] == BOT_ACTIVE
                && s[F_EPOCH] == s[F_INIT_EPOCH]
                && s[F_CLEAN_MUTATED] == 0
        }),
        ("legacy_estopped_room_unlocked_on_clean_db", |s| {
            s[F_PHASE] == PHASE_READY && s[F_WAS_ACTIVE] == 0 && s[F_ROOM] == ROOM_HALTED_LOOP
        }),
        ("migration_failure_rolls_back_without_false", |s| {
            s[F_PHASE] == PHASE_FAILED && s[F_STATUS] == STATUS_UNAVAILABLE
        }),
        ("retired_write_api_returns_410", |s| {
            s[F_PHASE] == PHASE_READY && s[F_WRITE_410] == 1
        }),
        ("restore_active_backup_sanitized_epoch_bumped", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_BACKUP_ESTOP] == 1
                && s[F_LEGACY_ESTOP] == 0
                && s[F_EPOCH] > s[F_INIT_EPOCH]
        }),
    ];
    let mut reached = 0usize;
    for (name, pred) in goals {
        if base.state_table.iter().any(pred) {
            reached += 1;
            println!("  도달 {name}");
        } else {
            println!("  !! 미도달 {name}");
            allok = false;
        }
    }
    println!("#5237 이행 도달 가능성: {reached} / {}", goals.len());

    let muts: Vec<(&str, Cfg, &str)> = vec![
        (
            "F1 부팅 이행보다 턴 수리 선실행(migrate.rs:874)",
            Cfg {
                repair_before_retire: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "F2 복원 정화가 estop=1 재기록(host_adopt.rs)",
            Cfg {
                restore_rewrites_estop: true,
                ..Cfg::default()
            },
            "M1",
        ),
        (
            "F6 복원 세대 증가 누락",
            Cfg {
                restore_drops_epoch_bump: true,
                ..Cfg::default()
            },
            "M3",
        ),
        (
            "F3 estopped 봇을 active로 해제",
            Cfg {
                release_bots_to_active: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "F4 숫자 1만 인식(true/on 누락)",
            Cfg {
                only_match_numeric_one: true,
                ..Cfg::default()
            },
            "M1",
        ),
        (
            "automation_projects.enabled_override 정리 누락",
            Cfg {
                skip_override_clear: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "F5 팩토리를 kill-switch로 정지(af abort 발사)",
            Cfg {
                factory_uses_kill_switch: true,
                ..Cfg::default()
            },
            "M6",
        ),
        (
            "pm_swarm_slices 행 삭제(대기 요청 Open)",
            Cfg {
                delete_swarm_slices: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "F7 ESTOPPED 방 영구 잠금 방치",
            Cfg {
                leave_room_estopped: true,
                ..Cfg::default()
            },
            "M1",
        ),
        (
            "이행 실패 시 status.estop=false 허위 보고",
            Cfg {
                false_ready_on_failure: true,
                ..Cfg::default()
            },
            "M5",
        ),
        (
            "F8 폐기 POST /api/bots/estop 200 수락",
            Cfg {
                write_api_accepts_200: true,
                ..Cfg::default()
            },
            "R1",
        ),
        (
            "estop_epoch 0으로 초기화",
            Cfg {
                reset_epoch_to_zero: true,
                ..Cfg::default()
            },
            "M3",
        ),
    ];

    let mut detected = 0usize;
    for (name, cfg, expected) in &muts {
        let res = explore(
            INIT,
            cfg,
            trace,
            trans,
            sinks,
            None::<fn(&State) -> &'static str>,
            None::<fn(&State) -> bool>,
        );
        let ok = report(name, &res, &FIELDS, false, None, false);
        let got = found(&res);
        let hit = got.iter().any(|p| p == expected);
        if ok && hit {
            detected += 1;
        } else {
            println!(
                "    !! 기대 성질 {expected} 미검출 (실제: {})",
                got.join(",")
            );
            allok = false;
        }
    }
    println!("#5237 이행 변이 검출: {detected} / {}", muts.len());
    allok && detected == muts.len()
}
