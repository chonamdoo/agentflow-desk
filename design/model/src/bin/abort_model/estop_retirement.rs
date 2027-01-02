use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const PHASE_PRE_BOOT: i32 = 0;
const PHASE_SETTINGS_SAVED: i32 = 1;
const PHASE_MIGRATED: i32 = 2;
const PHASE_RESTORE_STAGING: i32 = 3;
const PHASE_RESTORE_SETTINGS_SAVED: i32 = 4;
const PHASE_READY: i32 = 5;
const PHASE_FAILED: i32 = 6;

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

const OVERRIDE_NULL: i32 = 0;
const OVERRIDE_TRUE: i32 = 1;
const OVERRIDE_FALSE: i32 = 2;

const STATUS_UNAVAILABLE: i32 = 0;
const STATUS_FALSE: i32 = 1;
const STATUS_TRUE: i32 = 2;

const F_PHASE: usize = 0;
const F_LEGACY_ESTOP: usize = 1;
const F_VAL_KIND: usize = 2;
const F_BACKUP_ESTOP: usize = 3;
const F_LIVE_ESTOP: usize = 4;
const F_EPOCH: usize = 5;
const F_INIT_EPOCH: usize = 6;
const F_TURN: usize = 7;
const F_BOT: usize = 8;
const F_ROOM: usize = 9;
const F_AUTO_ON: usize = 10;
const F_OVERRIDE: usize = 11;
const F_FACTORY: usize = 12;
const F_SLICE: usize = 13;
const F_PENDING_AUTO: usize = 14;
const F_STATUS: usize = 15;
const F_AUTO_STARTS: usize = 16;
const F_AF_ABORT: usize = 17;
const F_CHAT_OK: usize = 18;
const F_WAS_ACTIVE: usize = 19;
const F_FROM_RESTORE: usize = 20;
const F_WRITE_410: usize = 21;
const F_LIVE_SETTINGS_DIRTY: usize = 22;
const F_FALSE_OVR_CLEARED: usize = 23;

type State = [i32; 24];

const FIELDS: [&str; 24] = [
    "phase",
    "legacy_estop",
    "val_kind",
    "backup_estop",
    "live_estop",
    "epoch",
    "init_epoch",
    "turn",
    "bot",
    "room",
    "auto_on",
    "override",
    "factory",
    "slice",
    "pending_auto",
    "status",
    "auto_starts",
    "af_abort",
    "chat_ok",
    "was_active",
    "from_restore",
    "write_410",
    "live_settings_dirty",
    "false_ovr_cleared",
];

const INIT: State = [
    PHASE_PRE_BOOT,
    0,
    0,
    0,
    0,
    1,
    1,
    TURN_NONE,
    BOT_ACTIVE,
    ROOM_IDLE,
    0,
    OVERRIDE_NULL,
    FACTORY_ASSISTED,
    SLICE_NONE,
    0,
    STATUS_UNAVAILABLE,
    0,
    0,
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
    restore_ignores_live_estop: bool,
    restore_drops_epoch_bump: bool,
    restore_staging_mutates_live_settings: bool,
    restore_renames_before_settings_file: bool,
    release_bots_to_active: bool,
    only_match_numeric_one: bool,
    skip_override_clear: bool,
    clear_false_override: bool,
    db_cleared_before_settings_file: bool,
    skip_auto_on_disable: bool,
    skip_factory_downgrade: bool,
    skip_pending_auto_expire: bool,
    skip_turn_close: bool,
    factory_uses_kill_switch: bool,
    delete_swarm_slices: bool,
    leave_room_estopped: bool,
    false_ready_on_failure: bool,
    early_false_before_ready: bool,
    write_api_accepts_200: bool,
    reset_epoch_to_zero: bool,
    migrate_clean_db_bug: bool,
    clean_boot_clears_pending_auto: bool,
    clean_boot_clears_override: bool,
    clean_boot_turns_automations_off: bool,
    restore_crash_mutates_clean_live_db: bool,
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
    let from_restore = s[F_FROM_RESTORE];
    let write_410 = s[F_WRITE_410];
    let live_settings_dirty = s[F_LIVE_SETTINGS_DIRTY];
    let false_ovr_cleared = s[F_FALSE_OVR_CLEARED];

    if af_abort != 0 {
        return Some("M6");
    }

    if write_410 == -1 {
        return Some("R1");
    }

    if false_ovr_cleared != 0 {
        return Some("M_OVR");
    }

    if from_restore == 1 && phase == PHASE_FAILED && live_settings_dirty != 0 {
        return Some("M_STG");
    }

    if epoch < init_epoch {
        return Some("M3");
    }

    if phase != PHASE_READY && status == STATUS_FALSE {
        return Some("M5");
    }

    if phase == PHASE_READY && (legacy != 0 || room == ROOM_ESTOPPED) {
        return Some("M1");
    }

    if phase == PHASE_READY && (was_active == 1 || from_restore == 1) && epoch <= init_epoch {
        return Some("M3");
    }

    if phase == PHASE_READY && was_active == 0 && from_restore == 0 {
        let expected_auto_on = i32::from(live_settings_dirty == 0);
        let preserved = s[F_BOT] == BOT_ACTIVE
            && s[F_AUTO_ON] == expected_auto_on
            && s[F_OVERRIDE] == OVERRIDE_FALSE
            && s[F_FACTORY] == FACTORY_AUTO
            && s[F_PENDING_AUTO] == 1
            && epoch == init_epoch;
        if !preserved {
            return Some("M4");
        }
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
        if s[F_FROM_RESTORE] == 1
            && c.restore_ignores_live_estop
            && s[F_LIVE_ESTOP] == 1
            && s[F_BACKUP_ESTOP] == 0
        {
            false
        } else {
            !(c.only_match_numeric_one && s[F_VAL_KIND] != VAL_NUMERIC_1)
        }
    } else {
        false
    };

    if recognized_active {
        if c.reset_epoch_to_zero {
            t[F_EPOCH] = 0;
        } else if !(s[F_FROM_RESTORE] == 1 && c.restore_drops_epoch_bump) {
            t[F_EPOCH] = s[F_EPOCH] + 1;
        }
        if t[F_TURN] == TURN_AF_RUNNING && !c.skip_turn_close {
            t[F_TURN] = TURN_CLOSED_POLICY_STOP;
        }
        if matches!(t[F_BOT], BOT_ESTOPPED | BOT_ACTIVE) {
            t[F_BOT] = if c.release_bots_to_active {
                BOT_ACTIVE
            } else {
                BOT_PAUSED
            };
        }
        if t[F_ROOM] == ROOM_ESTOPPED && !c.leave_room_estopped {
            t[F_ROOM] = ROOM_HALTED_LOOP;
        }
        if !c.skip_auto_on_disable {
            t[F_AUTO_ON] = 0;
        }
        if t[F_OVERRIDE] == OVERRIDE_TRUE && !c.skip_override_clear {
            t[F_OVERRIDE] = OVERRIDE_NULL;
        } else if t[F_OVERRIDE] == OVERRIDE_FALSE && c.clear_false_override {
            t[F_OVERRIDE] = OVERRIDE_NULL;
            t[F_FALSE_OVR_CLEARED] = 1;
        }
        if t[F_FACTORY] == FACTORY_AUTO && !c.skip_factory_downgrade {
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
        if t[F_PENDING_AUTO] == 1 && !c.skip_pending_auto_expire {
            t[F_PENDING_AUTO] = 0;
        }
        t[F_LEGACY_ESTOP] = 0;
    } else if !active_input {
        if s[F_ROOM] == ROOM_ESTOPPED && !c.leave_room_estopped {
            t[F_ROOM] = ROOM_HALTED_LOOP;
        }
        if s[F_FROM_RESTORE] == 1 {
            if c.reset_epoch_to_zero {
                t[F_EPOCH] = 0;
            } else if !c.restore_drops_epoch_bump {
                t[F_EPOCH] = s[F_EPOCH] + 1;
            }
            if t[F_OVERRIDE] == OVERRIDE_FALSE && c.clear_false_override {
                t[F_OVERRIDE] = OVERRIDE_NULL;
                t[F_FALSE_OVR_CLEARED] = 1;
            }
        } else {
            if c.migrate_clean_db_bug {
                t[F_BOT] = BOT_PAUSED;
                t[F_AUTO_ON] = 0;
                t[F_FACTORY] = FACTORY_ASSISTED;
            }
            if c.clean_boot_clears_pending_auto {
                t[F_PENDING_AUTO] = 0;
            }
            if c.clean_boot_clears_override {
                t[F_OVERRIDE] = OVERRIDE_NULL;
            }
            if c.clean_boot_turns_automations_off {
                t[F_AUTO_ON] = 0;
            }
            if c.reset_epoch_to_zero {
                t[F_EPOCH] = 0;
            }
        }
    }

    t[F_PHASE] = PHASE_MIGRATED;
    t
}

fn trans(s: &State, c: &Cfg) -> Vec<Step<State>> {
    let mut out = Vec::new();
    let phase = s[F_PHASE];

    if phase == PHASE_PRE_BOOT && s[F_VAL_KIND] == 0 && s[F_FROM_RESTORE] == 0 {
        let mut clean = *s;
        clean[F_VAL_KIND] = -1;
        clean[F_BOT] = BOT_ACTIVE;
        clean[F_AUTO_ON] = 1;
        clean[F_OVERRIDE] = OVERRIDE_FALSE;
        clean[F_FACTORY] = FACTORY_AUTO;
        clean[F_PENDING_AUTO] = 1;
        push(&mut out, "env:clean_db_estop_0", StepKind::Env, clean);

        let mut clean_room = clean;
        clean_room[F_ROOM] = ROOM_ESTOPPED;
        push(
            &mut out,
            "env:clean_db_with_legacy_estopped_room",
            StepKind::Env,
            clean_room,
        );

        for vk in [VAL_NUMERIC_1, VAL_STR_TRUE, VAL_STR_ON] {
            for bot in [BOT_ESTOPPED, BOT_ACTIVE] {
                for ovr in [OVERRIDE_TRUE, OVERRIDE_FALSE] {
                    let mut act = *s;
                    act[F_LEGACY_ESTOP] = 1;
                    act[F_LIVE_ESTOP] = 1;
                    act[F_VAL_KIND] = vk;
                    act[F_WAS_ACTIVE] = 1;
                    act[F_TURN] = TURN_AF_RUNNING;
                    act[F_BOT] = bot;
                    act[F_ROOM] = ROOM_ESTOPPED;
                    act[F_AUTO_ON] = 1;
                    act[F_OVERRIDE] = ovr;
                    act[F_FACTORY] = FACTORY_AUTO;
                    act[F_SLICE] = SLICE_PENDING;
                    act[F_PENDING_AUTO] = 1;
                    push(
                        &mut out,
                        &format!("env:legacy_db_vk={vk}_bot={bot}_ovr={ovr}"),
                        StepKind::Env,
                        act,
                    );
                }
            }
        }
        return out;
    }

    if phase == PHASE_PRE_BOOT {
        if c.early_false_before_ready {
            let mut bad = *s;
            bad[F_STATUS] = STATUS_FALSE;
            push(
                &mut out,
                "fault:early_status_false_pre_boot",
                StepKind::Prog,
                bad,
            );
        }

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

        if s[F_LEGACY_ESTOP] == 1 {
            if c.db_cleared_before_settings_file {
                let mut rev = apply_retirement(s, c, true);
                rev[F_AUTO_ON] = 1;
                rev[F_PHASE] = PHASE_MIGRATED;
                push(
                    &mut out,
                    "fault:db_cleared_before_settings_file_crash",
                    StepKind::Prog,
                    rev,
                );
            } else {
                let mut saved = *s;
                saved[F_PHASE] = PHASE_SETTINGS_SAVED;
                if !c.skip_auto_on_disable {
                    saved[F_AUTO_ON] = 0;
                }
                push(
                    &mut out,
                    "prog:step1_settings_json_automations_false",
                    StepKind::Prog,
                    saved,
                );
            }
        } else {
            let migrated = apply_retirement(s, c, false);
            push(
                &mut out,
                "prog:finish_connection_clean_boot",
                StepKind::Prog,
                migrated,
            );
        }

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

    if phase == PHASE_SETTINGS_SAVED {
        let mut retry = *s;
        retry[F_PHASE] = PHASE_PRE_BOOT;
        push(
            &mut out,
            "env:crash_between_settings_and_db_idempotent_retry",
            StepKind::Env,
            retry,
        );

        let migrated = apply_retirement(s, c, true);
        push(
            &mut out,
            "prog:step2_sqlite_tx_retire_before_repair",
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
            "env:step2_db_tx_failed_estop_retained",
            StepKind::Env,
            fail,
        );
    }

    if phase == PHASE_MIGRATED {
        if s[F_TURN] == TURN_AF_RUNNING {
            let mut rep = *s;
            rep[F_TURN] = TURN_RESTART_SCHEDULED;
            rep[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:migrate_rs_874_repairs_open_turn",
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
        if s[F_WAS_ACTIVE] == 1 && s[F_AUTO_ON] == 1 {
            let mut fired = *s;
            fired[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:automations_enabled_fires_after_migration",
                StepKind::Prog,
                fired,
            );
        }
        if s[F_WAS_ACTIVE] == 1 && s[F_OVERRIDE] == OVERRIDE_TRUE {
            let mut fired = *s;
            fired[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:automation_schedule_override_bypasses_disable",
                StepKind::Prog,
                fired,
            );
        }
        if s[F_WAS_ACTIVE] == 1 && s[F_FACTORY] == FACTORY_AUTO {
            let mut fired = *s;
            fired[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:factory_autonomy_starts_after_migration",
                StepKind::Prog,
                fired,
            );
        }
        if s[F_WAS_ACTIVE] == 1 && s[F_PENDING_AUTO] == 1 {
            let mut fired = *s;
            fired[F_AUTO_STARTS] += 1;
            push(
                &mut out,
                "prog:pending_resume_or_handoff_fires",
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

        if s[F_FROM_RESTORE] == 0 && s[F_EPOCH] < 3 {
            for (live, backup, label) in [
                (0, 0, "env:host_adopt_restore_clean_00"),
                (0, 1, "env:host_adopt_restore_backup_active_01"),
                (1, 0, "env:host_adopt_restore_live_active_10"),
                (1, 1, "env:host_adopt_restore_both_active_11"),
            ] {
                let merged_active = live == 1 || backup == 1;
                let mut rs = *s;
                rs[F_PHASE] = PHASE_RESTORE_STAGING;
                rs[F_FROM_RESTORE] = 1;
                rs[F_LIVE_ESTOP] = live;
                rs[F_BACKUP_ESTOP] = backup;
                rs[F_LEGACY_ESTOP] = i32::from(live == 1);
                rs[F_VAL_KIND] = if merged_active { VAL_NUMERIC_1 } else { -1 };
                rs[F_TURN] = TURN_NONE;
                rs[F_INIT_EPOCH] = s[F_EPOCH];
                rs[F_WAS_ACTIVE] = i32::from(merged_active);
                rs[F_BOT] = BOT_ACTIVE;
                rs[F_ROOM] = ROOM_ESTOPPED;
                rs[F_AUTO_ON] = 1;
                rs[F_OVERRIDE] = if merged_active {
                    OVERRIDE_TRUE
                } else {
                    OVERRIDE_FALSE
                };
                rs[F_FACTORY] = if merged_active {
                    FACTORY_AUTO
                } else {
                    FACTORY_ASSISTED
                };
                rs[F_SLICE] = if merged_active {
                    SLICE_PENDING
                } else {
                    SLICE_NONE
                };
                rs[F_PENDING_AUTO] = i32::from(merged_active);
                rs[F_STATUS] = STATUS_UNAVAILABLE;
                rs[F_LIVE_SETTINGS_DIRTY] = 0;
                push(&mut out, label, StepKind::Env, rs);
            }
        }
    }

    if phase == PHASE_RESTORE_STAGING {
        let active_merge = s[F_LIVE_ESTOP] == 1 || s[F_BACKUP_ESTOP] == 1;
        let mut fail = *s;
        fail[F_PHASE] = PHASE_FAILED;
        fail[F_LIVE_SETTINGS_DIRTY] = i32::from(c.restore_staging_mutates_live_settings);
        fail[F_STATUS] = if c.false_ready_on_failure {
            STATUS_FALSE
        } else {
            STATUS_UNAVAILABLE
        };
        push(
            &mut out,
            "env:restore_staging_failed_live_untouched",
            StepKind::Env,
            fail,
        );

        if active_merge {
            if c.restore_renames_before_settings_file {
                let mut rev = apply_retirement(s, c, true);
                rev[F_AUTO_ON] = 1;
                rev[F_PHASE] = PHASE_MIGRATED;
                push(
                    &mut out,
                    "fault:restore_renames_db_before_settings_file",
                    StepKind::Prog,
                    rev,
                );
            } else {
                let mut saved = *s;
                saved[F_PHASE] = PHASE_RESTORE_SETTINGS_SAVED;
                if !c.skip_auto_on_disable {
                    saved[F_AUTO_ON] = 0;
                }
                saved[F_LIVE_SETTINGS_DIRTY] = 1;
                push(
                    &mut out,
                    "prog:restore_commit_step1_live_settings_false",
                    StepKind::Prog,
                    saved,
                );
            }
        } else {
            let t = apply_retirement(s, c, false);
            push(
                &mut out,
                "prog:restore_clean_rename_staging_db",
                StepKind::Prog,
                t,
            );
        }
    }

    if phase == PHASE_RESTORE_SETTINGS_SAVED {
        let mut crash = *s;
        crash[F_PHASE] = PHASE_PRE_BOOT;
        crash[F_LEGACY_ESTOP] = s[F_LIVE_ESTOP];
        crash[F_FROM_RESTORE] = 0;
        if s[F_LIVE_ESTOP] == 0 {
            crash[F_VAL_KIND] = -1;
            crash[F_WAS_ACTIVE] = 0;
            crash[F_BOT] = if c.restore_crash_mutates_clean_live_db {
                BOT_PAUSED
            } else {
                BOT_ACTIVE
            };
            crash[F_ROOM] = ROOM_IDLE;
            crash[F_OVERRIDE] = OVERRIDE_FALSE;
            crash[F_FACTORY] = FACTORY_AUTO;
            crash[F_SLICE] = SLICE_NONE;
            crash[F_PENDING_AUTO] = 1;
        }
        push(
            &mut out,
            "env:restore_crash_after_settings_before_rename",
            StepKind::Env,
            crash,
        );

        let mut t = apply_retirement(s, c, true);
        if c.restore_rewrites_estop {
            t[F_LEGACY_ESTOP] = 1;
            t[F_STATUS] = STATUS_TRUE;
        }
        if c.restore_ignores_live_estop && s[F_LIVE_ESTOP] == 1 && s[F_BACKUP_ESTOP] == 0 {
            t[F_LEGACY_ESTOP] = 1;
            t[F_PHASE] = PHASE_READY;
            t[F_STATUS] = STATUS_FALSE;
        }
        push(
            &mut out,
            "prog:restore_commit_step2_rename_staging_db",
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
    println!("== #5237 E-Stop 전면 폐기: 2단계 부팅 이행·복원 정화·410 계약 모델 ==");
    let base = explore(
        INIT,
        &Cfg::default(),
        trace,
        trans,
        sinks,
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    );
    let props = ["M1", "M2", "M3", "M4", "M5", "M6", "M_OVR", "M_STG", "R1"];
    let mut allok = report(
        "설계(7대 안전 불변식 + 2단계 저장 + 복원 스테이징 분리 + 410 폐기 응답)",
        &base,
        &FIELDS,
        true,
        Some(&props),
        trace,
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 11] = [
        ("active_db_migrated_and_chat_open", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_WAS_ACTIVE] == 1
                && s[F_FROM_RESTORE] == 0
                && s[F_LEGACY_ESTOP] == 0
                && s[F_BOT] == BOT_PAUSED
                && s[F_ROOM] == ROOM_HALTED_LOOP
                && s[F_AUTO_ON] == 0
                && s[F_OVERRIDE] == OVERRIDE_NULL
                && s[F_FACTORY] == FACTORY_ASSISTED
                && s[F_SLICE] == SLICE_CLOSED_KEEP_ROW
                && s[F_PENDING_AUTO] == 0
                && s[F_CHAT_OK] == 1
                && s[F_EPOCH] > s[F_INIT_EPOCH]
        }),
        (
            "explicit_false_override_preserved_on_active_migration",
            |s| {
                s[F_PHASE] == PHASE_READY
                    && s[F_WAS_ACTIVE] == 1
                    && s[F_OVERRIDE] == OVERRIDE_FALSE
                    && s[F_FALSE_OVR_CLEARED] == 0
            },
        ),
        ("clean_db_boot_preserves_state_and_epoch", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_WAS_ACTIVE] == 0
                && s[F_FROM_RESTORE] == 0
                && s[F_BOT] == BOT_ACTIVE
                && s[F_AUTO_ON] == 1
                && s[F_OVERRIDE] == OVERRIDE_FALSE
                && s[F_FACTORY] == FACTORY_AUTO
                && s[F_PENDING_AUTO] == 1
                && s[F_EPOCH] == s[F_INIT_EPOCH]
        }),
        ("legacy_estopped_room_unlocked_on_clean_db", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_WAS_ACTIVE] == 0
                && s[F_FROM_RESTORE] == 0
                && s[F_ROOM] == ROOM_HALTED_LOOP
        }),
        ("migration_failure_rolls_back_without_false", |s| {
            s[F_PHASE] == PHASE_FAILED && s[F_STATUS] == STATUS_UNAVAILABLE
        }),
        ("retired_write_api_returns_410", |s| {
            s[F_PHASE] == PHASE_READY && s[F_WRITE_410] == 1
        }),
        ("restore_active_backup_sanitized_epoch_bumped", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_FROM_RESTORE] == 1
                && s[F_LIVE_ESTOP] == 0
                && s[F_BACKUP_ESTOP] == 1
                && s[F_LEGACY_ESTOP] == 0
                && s[F_EPOCH] > s[F_INIT_EPOCH]
        }),
        ("restore_live_active_backup_clean_sanitized", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_FROM_RESTORE] == 1
                && s[F_LIVE_ESTOP] == 1
                && s[F_BACKUP_ESTOP] == 0
                && s[F_LEGACY_ESTOP] == 0
                && s[F_EPOCH] > s[F_INIT_EPOCH]
        }),
        ("restore_clean_backup_still_bumps_epoch", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_FROM_RESTORE] == 1
                && s[F_LIVE_ESTOP] == 0
                && s[F_BACKUP_ESTOP] == 0
                && s[F_WAS_ACTIVE] == 0
                && s[F_EPOCH] > s[F_INIT_EPOCH]
        }),
        ("restore_crash_live_clean_keeps_only_automations_off", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_FROM_RESTORE] == 0
                && s[F_LIVE_ESTOP] == 0
                && s[F_BACKUP_ESTOP] == 1
                && s[F_WAS_ACTIVE] == 0
                && s[F_AUTO_ON] == 0
                && s[F_BOT] == BOT_ACTIVE
                && s[F_EPOCH] == s[F_INIT_EPOCH]
        }),
        ("restore_crash_live_active_retires_on_next_boot", |s| {
            s[F_PHASE] == PHASE_READY
                && s[F_FROM_RESTORE] == 0
                && s[F_LIVE_ESTOP] == 1
                && s[F_LIVE_SETTINGS_DIRTY] == 1
                && s[F_WAS_ACTIVE] == 1
                && s[F_LEGACY_ESTOP] == 0
                && s[F_BOT] == BOT_PAUSED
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
            "복원 병합에서 live=1 값 무시(live=1, backup=0)",
            Cfg {
                restore_ignores_live_estop: true,
                ..Cfg::default()
            },
            "M1",
        ),
        (
            "F6 정상/활성 복원 세대 증가 누락",
            Cfg {
                restore_drops_epoch_bump: true,
                ..Cfg::default()
            },
            "M3",
        ),
        (
            "복원 스테이징 실패 시 라이브 settings.json 오염",
            Cfg {
                restore_staging_mutates_live_settings: true,
                ..Cfg::default()
            },
            "M_STG",
        ),
        (
            "복원 교체 순서 역전(DB rename 먼저 → settings.json 쓰기 실패)",
            Cfg {
                restore_renames_before_settings_file: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "F3 estopped/active 봇을 active로 유지",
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
            "automation_schedules.enabled_override=true 정리 누락",
            Cfg {
                skip_override_clear: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "automation_schedules.enabled_override=false를 NULL로 초기화",
            Cfg {
                clear_false_override: true,
                ..Cfg::default()
            },
            "M_OVR",
        ),
        (
            "2단계 순서 역전(DB 먼저 삭제 → settings.json 쓰기 실패)",
            Cfg {
                db_cleared_before_settings_file: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "settings.automations.enabled=false 저장 누락",
            Cfg {
                skip_auto_on_disable: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "팩토리 autonomy_mode assisted 하향 누락",
            Cfg {
                skip_factory_downgrade: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "대기 한도 재개·재시작 이어 하기·핸드오프 만료 누락",
            Cfg {
                skip_pending_auto_expire: true,
                ..Cfg::default()
            },
            "M2",
        ),
        (
            "실행 중 턴 policy_stop 종결 누락(migrate.rs:874 재예약)",
            Cfg {
                skip_turn_close: true,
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
            "이행/복원 실패 시 status.estop=false 허위 보고",
            Cfg {
                false_ready_on_failure: true,
                ..Cfg::default()
            },
            "M5",
        ),
        (
            "이행 완료 전 status.estop=false 조기 노출",
            Cfg {
                early_false_before_ready: true,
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
        (
            "깨끗한 estop=0 DB에 이행을 잘못 적용",
            Cfg {
                migrate_clean_db_bug: true,
                ..Cfg::default()
            },
            "M4",
        ),
        (
            "깨끗한 estop=0 DB에서 pending_auto를 잘못 만료",
            Cfg {
                clean_boot_clears_pending_auto: true,
                ..Cfg::default()
            },
            "M4",
        ),
        (
            "깨끗한 estop=0 DB에서 override=false를 잘못 삭제",
            Cfg {
                clean_boot_clears_override: true,
                ..Cfg::default()
            },
            "M4",
        ),
        (
            "깨끗한 estop=0 DB에서 자동화를 잘못 끔(복원 크래시 예외 밖)",
            Cfg {
                clean_boot_turns_automations_off: true,
                ..Cfg::default()
            },
            "M4",
        ),
        (
            "live=0 복원 교체 크래시에서 라이브 DB까지 변경",
            Cfg {
                restore_crash_mutates_clean_live_db: true,
                ..Cfg::default()
            },
            "M4",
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
