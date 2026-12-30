use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Actor {
    Owner,
    MobileStandard,
    MobileReadonly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LimitMode {
    Manual,
    Notify,
    AutoResume,
    Held,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum InstallOrigin {
    FreshConfirmed,
    ExistingAutoTrue,
    ExistingAutoFalse,
    ExistingKeyAbsent,
    SettingsReadError,
    FreshIndeterminate,
    ExplicitManual,
    ExplicitNotify,
    ExplicitAutoResume,
}

const ALL_INSTALL_ORIGINS: [InstallOrigin; 9] = [
    InstallOrigin::FreshConfirmed,
    InstallOrigin::ExistingAutoTrue,
    InstallOrigin::ExistingAutoFalse,
    InstallOrigin::ExistingKeyAbsent,
    InstallOrigin::SettingsReadError,
    InstallOrigin::FreshIndeterminate,
    InstallOrigin::ExplicitManual,
    InstallOrigin::ExplicitNotify,
    InstallOrigin::ExplicitAutoResume,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SettingsMut {
    None,
    BaselineLegacyCoupled,
    FreshAutoResume,
    ExistingFalseToAuto,
    ExistingFalseToNotify,
    ReadErrorDefaultTrue,
    IndeterminateToAuto,
    PatchOverwritesReadError,
    UnrelatedPatchEscalatesFresh,
    LegacyOffThenOnRevivesAuto,
    LegacyFalseLeavesAuto,
    NonOwnerCanAutoResume,
    ReadonlyCanPatch,
    StoreNotifyInExecTable,
    RollbackLeavesRetryWithoutConsent,
}

const SETTINGS_MUTATIONS: [(SettingsMut, &str, &str); 13] = [
    (
        SettingsMut::FreshAutoResume,
        "S1",
        "mut_s1_fresh_auto_resume 신규 설치 기본값을 auto_resume으로 설정",
    ),
    (
        SettingsMut::ExistingFalseToAuto,
        "S2",
        "mut_s2_existing_false_to_auto 기존 autoRetry=false를 auto_resume으로 전환",
    ),
    (
        SettingsMut::ExistingFalseToNotify,
        "S2",
        "mut_s2_existing_false_to_notify 기존 autoRetry=false를 notify로 전환",
    ),
    (
        SettingsMut::ReadErrorDefaultTrue,
        "S3",
        "mut_s3_read_error_default_true 설정 읽기 오류 시 기본값 auto_resume 폴백",
    ),
    (
        SettingsMut::IndeterminateToAuto,
        "S3",
        "mut_s3_indeterminate_to_auto 신규 판별 불가 시 auto_resume 추측",
    ),
    (
        SettingsMut::PatchOverwritesReadError,
        "S3",
        "mut_s3_patch_overwrites_read_error 읽기 불가 settings.json 덮어쓰기 허용",
    ),
    (
        SettingsMut::UnrelatedPatchEscalatesFresh,
        "S4",
        "mut_s4_unrelated_patch_escalates_fresh 신규 설치 무관한 설정 저장이 auto_resume 승격",
    ),
    (
        SettingsMut::LegacyOffThenOnRevivesAuto,
        "S4",
        "mut_s4_legacy_off_then_on_revives_auto 구형 단일 쓰기 off 후 on으로 auto_resume 부활",
    ),
    (
        SettingsMut::LegacyFalseLeavesAuto,
        "S5",
        "mut_s5_legacy_false_leaves_auto 구형 autoRetry=false 쓰기 뒤 auto_resume 잔존",
    ),
    (
        SettingsMut::NonOwnerCanAutoResume,
        "S6",
        "mut_s6_non_owner_can_auto_resume 비소유자가 limitResumeMode=auto_resume 상향",
    ),
    (
        SettingsMut::ReadonlyCanPatch,
        "S6",
        "mut_s6_readonly_can_patch mobile:readonly가 설정 쓰기 성공",
    ),
    (
        SettingsMut::StoreNotifyInExecTable,
        "S7a",
        "mut_s7a_notify_in_exec_table 알림 예약을 session_limit_resumes에 저장해 롤백 실행 유발",
    ),
    (
        SettingsMut::RollbackLeavesRetryWithoutConsent,
        "S7b",
        "mut_s7b_rollback_leaves_retry_without_consent 자동 실행 미동의 롤백에서 autoRetry=true 잔존",
    ),
];

fn interpret_origin(origin: InstallOrigin, mut_kind: SettingsMut) -> (bool, LimitMode, bool) {
    if mut_kind == SettingsMut::BaselineLegacyCoupled {
        return match origin {
            InstallOrigin::FreshConfirmed
            | InstallOrigin::ExistingAutoTrue
            | InstallOrigin::ExistingKeyAbsent
            | InstallOrigin::ExplicitAutoResume => (true, LimitMode::AutoResume, false),
            InstallOrigin::ExistingAutoFalse => (false, LimitMode::Manual, false),
            InstallOrigin::SettingsReadError | InstallOrigin::FreshIndeterminate => {
                (false, LimitMode::Held, false)
            }
            InstallOrigin::ExplicitManual | InstallOrigin::ExplicitNotify => {
                (true, LimitMode::AutoResume, false)
            }
        };
    }

    match origin {
        InstallOrigin::FreshConfirmed => (
            true,
            if mut_kind == SettingsMut::FreshAutoResume {
                LimitMode::AutoResume
            } else {
                LimitMode::Notify
            },
            false,
        ),
        InstallOrigin::ExistingAutoTrue => (true, LimitMode::AutoResume, false),
        InstallOrigin::ExistingAutoFalse => {
            let mode = match mut_kind {
                SettingsMut::ExistingFalseToAuto => LimitMode::AutoResume,
                SettingsMut::ExistingFalseToNotify => LimitMode::Notify,
                _ => LimitMode::Manual,
            };
            (false, mode, false)
        }
        InstallOrigin::ExistingKeyAbsent => (true, LimitMode::AutoResume, false),
        InstallOrigin::SettingsReadError => {
            if mut_kind == SettingsMut::ReadErrorDefaultTrue {
                (true, LimitMode::AutoResume, false)
            } else {
                (false, LimitMode::Held, false)
            }
        }
        InstallOrigin::FreshIndeterminate => {
            if mut_kind == SettingsMut::IndeterminateToAuto {
                (true, LimitMode::AutoResume, false)
            } else {
                (false, LimitMode::Held, false)
            }
        }
        InstallOrigin::ExplicitManual => (true, LimitMode::Manual, false),
        InstallOrigin::ExplicitNotify => (true, LimitMode::Notify, false),
        InstallOrigin::ExplicitAutoResume => (true, LimitMode::AutoResume, false),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PatchState {
    initialized: bool,
    origin_read_error: bool,
    origin_fresh: bool,
    auto_retry: bool,
    limit_mode: LimitMode,
    persisted_limit: bool,
    steps: u8,
    saw_legacy_off: bool,
}

fn patch_init() -> PatchState {
    PatchState {
        initialized: false,
        origin_read_error: false,
        origin_fresh: false,
        auto_retry: false,
        limit_mode: LimitMode::Manual,
        persisted_limit: false,
        steps: 0,
        saw_legacy_off: false,
    }
}

fn patch_transitions(s: &PatchState, mut_kind: &SettingsMut) -> Vec<Step<PatchState>> {
    let mut out = Vec::new();
    let m = *mut_kind;

    if !s.initialized {
        for origin in ALL_INSTALL_ORIGINS {
            let (auto_retry, limit_mode, _) = interpret_origin(origin, m);
            let persisted_limit = matches!(
                origin,
                InstallOrigin::ExplicitManual
                    | InstallOrigin::ExplicitNotify
                    | InstallOrigin::ExplicitAutoResume
            );
            out.push(Step {
                label: format!("init:{origin:?}"),
                kind: StepKind::Env,
                target: Outcome::State(PatchState {
                    initialized: true,
                    origin_read_error: origin == InstallOrigin::SettingsReadError,
                    origin_fresh: origin == InstallOrigin::FreshConfirmed,
                    auto_retry,
                    limit_mode,
                    persisted_limit,
                    steps: 0,
                    saw_legacy_off: origin == InstallOrigin::ExistingAutoFalse,
                }),
            });
        }
        return out;
    }

    if s.steps >= 2 {
        return out;
    }

    for actor in [Actor::Owner, Actor::MobileStandard, Actor::MobileReadonly] {
        let next_steps = s.steps + 1;

        if actor == Actor::MobileReadonly {
            if m == SettingsMut::ReadonlyCanPatch {
                out.push(Step {
                    label: "patch:readonly_allowed".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("S6 mobile:readonly가 설정 쓰기에 성공했다"),
                });
            }
            continue;
        }

        if s.origin_read_error {
            if m == SettingsMut::PatchOverwritesReadError {
                out.push(Step {
                    label: format!("patch:overwrite_read_error({actor:?})"),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "S3 읽기 불가 settings.json에 쓰기가 성공해 파일을 덮어썼다",
                    ),
                });
            }
            continue;
        }

        let mut unrelated = *s;
        unrelated.steps = next_steps;
        if s.origin_fresh && !s.persisted_limit {
            if m == SettingsMut::UnrelatedPatchEscalatesFresh {
                unrelated.limit_mode = LimitMode::AutoResume;
            } else {
                unrelated.persisted_limit = true;
            }
        }
        if s.limit_mode != LimitMode::AutoResume && unrelated.limit_mode == LimitMode::AutoResume {
            out.push(Step {
                label: format!("patch:unrelated({actor:?})"),
                kind: StepKind::Prog,
                target: Outcome::Viol("S4 무관한 설정 저장이 신규 설치를 auto_resume으로 승격했다"),
            });
        } else {
            out.push(Step {
                label: format!("patch:unrelated({actor:?})"),
                kind: StepKind::Env,
                target: Outcome::State(unrelated),
            });
        }

        let mut legacy_off = *s;
        legacy_off.steps = next_steps;
        legacy_off.auto_retry = false;
        legacy_off.saw_legacy_off = true;
        if m != SettingsMut::LegacyFalseLeavesAuto && s.limit_mode == LimitMode::AutoResume {
            legacy_off.limit_mode = LimitMode::Manual;
            legacy_off.persisted_limit = true;
        } else if s.limit_mode != LimitMode::AutoResume {
            if s.limit_mode == LimitMode::Held {
                legacy_off.limit_mode = LimitMode::Manual;
            }
            legacy_off.persisted_limit = true;
        }
        if legacy_off.limit_mode == LimitMode::AutoResume {
            out.push(Step {
                label: format!("patch:legacy_auto_false({actor:?})"),
                kind: StepKind::Prog,
                target: Outcome::Viol("S5 구형 autoRetry=false 쓰기 뒤에도 auto_resume이 남았다"),
            });
        } else {
            out.push(Step {
                label: format!("patch:legacy_auto_false({actor:?})"),
                kind: StepKind::Env,
                target: Outcome::State(legacy_off),
            });
        }

        let mut legacy_on = *s;
        legacy_on.steps = next_steps;
        legacy_on.auto_retry = true;
        let revives = matches!(
            m,
            SettingsMut::BaselineLegacyCoupled | SettingsMut::LegacyOffThenOnRevivesAuto
        ) && (s.saw_legacy_off || s.limit_mode != LimitMode::AutoResume);
        if revives {
            legacy_on.limit_mode = LimitMode::AutoResume;
        } else if s.limit_mode != LimitMode::AutoResume {
            if s.limit_mode == LimitMode::Held {
                legacy_on.limit_mode = LimitMode::Manual;
            }
            legacy_on.persisted_limit = true;
        }
        if s.limit_mode != LimitMode::AutoResume && legacy_on.limit_mode == LimitMode::AutoResume {
            out.push(Step {
                label: format!("patch:legacy_auto_true({actor:?})"),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "S4 구형 autoRetry=true 단독 쓰기(off→on 포함)가 auto_resume 권한을 확대·부활했다",
                ),
            });
        } else {
            out.push(Step {
                label: format!("patch:legacy_auto_true({actor:?})"),
                kind: StepKind::Env,
                target: Outcome::State(legacy_on),
            });
        }

        for target_mode in [LimitMode::Manual, LimitMode::Notify, LimitMode::AutoResume] {
            let is_escalate =
                target_mode == LimitMode::AutoResume && s.limit_mode != LimitMode::AutoResume;
            let allowed = if is_escalate {
                actor == Actor::Owner || m == SettingsMut::NonOwnerCanAutoResume
            } else {
                true
            };
            if allowed {
                if is_escalate && actor != Actor::Owner {
                    out.push(Step {
                        label: format!("patch:set_{target_mode:?}({actor:?})"),
                        kind: StepKind::Prog,
                        target: Outcome::Viol(
                            "S6 비소유자가 limitResumeMode를 auto_resume으로 상향했다",
                        ),
                    });
                } else {
                    let mut nx = *s;
                    nx.steps = next_steps;
                    nx.limit_mode = target_mode;
                    nx.persisted_limit = true;
                    if target_mode != LimitMode::AutoResume {
                        nx.saw_legacy_off = true;
                    }
                    out.push(Step {
                        label: format!("patch:set_{target_mode:?}({actor:?})"),
                        kind: StepKind::Env,
                        target: Outcome::State(nx),
                    });
                }
            }
        }

        if actor == Actor::Owner {
            let mut explicit_split = *s;
            explicit_split.steps = next_steps;
            explicit_split.auto_retry = false;
            explicit_split.limit_mode = LimitMode::AutoResume;
            explicit_split.persisted_limit = true;
            out.push(Step {
                label: "patch:new_auto_false_with_explicit_auto_resume(Owner)".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(explicit_split),
            });
        }
    }

    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RollbackSummary {
    checked_states: usize,
    existing_notify_execs: usize,
    unconsented_new_failure_execs: usize,
    consented_preserved_states: usize,
}

fn eval_rollback_over_states(states: &[PatchState], mut_kind: SettingsMut) -> RollbackSummary {
    let mut checked_states = 0usize;
    let mut existing_notify_execs = 0usize;
    let mut unconsented_new_failure_execs = 0usize;
    let mut consented_preserved_states = 0usize;

    for s in states {
        if !s.initialized {
            continue;
        }
        checked_states += 1;
        let consented_auto = s.limit_mode == LimitMode::AutoResume;
        let has_notify_reservation = s.limit_mode == LimitMode::Notify;

        if has_notify_reservation && mut_kind == SettingsMut::StoreNotifyInExecTable {
            existing_notify_execs += 1;
        }

        let rollback_auto_retry = if consented_auto {
            s.auto_retry
        } else if matches!(
            mut_kind,
            SettingsMut::RollbackLeavesRetryWithoutConsent | SettingsMut::BaselineLegacyCoupled
        ) {
            s.auto_retry
        } else {
            false
        };

        if !consented_auto && rollback_auto_retry {
            unconsented_new_failure_execs += 1;
        }
        if consented_auto && rollback_auto_retry {
            consented_preserved_states += 1;
        }
    }

    RollbackSummary {
        checked_states,
        existing_notify_execs,
        unconsented_new_failure_execs,
        consented_preserved_states,
    }
}

fn check_settings_model(
    mut_kind: SettingsMut,
) -> (usize, usize, Vec<(&'static str, String)>, RollbackSummary) {
    let mut viols = Vec::new();
    for origin in ALL_INSTALL_ORIGINS {
        let (tr, lm, mutated) = interpret_origin(origin, mut_kind);
        if mutated {
            viols.push(("S3", format!("{origin:?} mutated settings.json")));
        }
        if origin == InstallOrigin::FreshConfirmed && (!tr || lm != LimitMode::Notify) {
            viols.push(("S1", format!("{origin:?} -> tr={tr} lm={lm:?}")));
        }
        if origin == InstallOrigin::ExistingAutoFalse && (tr || lm != LimitMode::Manual) {
            viols.push(("S2", format!("{origin:?} -> tr={tr} lm={lm:?}")));
        }
        if matches!(
            origin,
            InstallOrigin::SettingsReadError | InstallOrigin::FreshIndeterminate
        ) && (tr || !matches!(lm, LimitMode::Held | LimitMode::Manual))
        {
            viols.push(("S3", format!("{origin:?} -> tr={tr} lm={lm:?}")));
        }
        if matches!(
            origin,
            InstallOrigin::ExistingAutoTrue | InstallOrigin::ExistingKeyAbsent
        ) && (!tr || lm != LimitMode::AutoResume)
        {
            viols.push(("S2", format!("{origin:?} preserve -> tr={tr} lm={lm:?}")));
        }
    }

    let no_class: Option<fn(&PatchState) -> &'static str> = None;
    let no_terminal: Option<fn(&PatchState) -> bool> = None;
    let res = explore(
        patch_init(),
        &mut_kind,
        false,
        patch_transitions,
        |_| Vec::new(),
        no_class,
        no_terminal,
    );
    for (k, (msg, sid, lab)) in &res.viol {
        let mut steps = trace(&res.parent, *sid);
        steps.push(lab.clone());
        let tag = match k.as_str() {
            "S3" => "S3",
            "S4" => "S4",
            "S5" => "S5",
            "S6" => "S6",
            _ => "S4",
        };
        viols.push((tag, format!("{msg} [{}]", steps.join(" -> "))));
    }

    if mut_kind == SettingsMut::None {
        let reached_off_then_on_manual = res.state_table.iter().any(|s| {
            s.initialized
                && s.saw_legacy_off
                && s.auto_retry
                && s.persisted_limit
                && s.limit_mode == LimitMode::Manual
        });
        let reached_fresh_legacy_on_keeps_notify = res.state_table.iter().any(|s| {
            s.initialized
                && s.origin_fresh
                && s.auto_retry
                && s.persisted_limit
                && s.limit_mode == LimitMode::Notify
        });
        let reached_explicit_split = res.state_table.iter().any(|s| {
            s.initialized
                && !s.auto_retry
                && s.persisted_limit
                && s.limit_mode == LimitMode::AutoResume
        });
        if !reached_off_then_on_manual {
            viols.push((
                "S4",
                "unreachable: legacy off->on keeping manual with auto_retry=true".to_string(),
            ));
        }
        if !reached_fresh_legacy_on_keeps_notify {
            viols.push((
                "S4",
                "unreachable: fresh install legacy autoRetry=true keeping notify".to_string(),
            ));
        }
        if !reached_explicit_split {
            viols.push((
                "S5",
                "unreachable: explicit auto_retry=false + limitResumeMode=auto_resume".to_string(),
            ));
        }
    }

    let rb = eval_rollback_over_states(&res.state_table, mut_kind);
    if rb.existing_notify_execs > 0 {
        viols.push((
            "S7a",
            "rollback executed existing notify reservation from session_limit_resumes".to_string(),
        ));
    }
    if rb.unconsented_new_failure_execs > 0 {
        viols.push((
            "S7b",
            "rollback without auto_resume consent left autoRetry=true on old binary".to_string(),
        ));
    }

    (res.states, res.transitions, viols, rb)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LifeMode {
    Manual,
    Notify,
    AutoResume,
    ReadError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ExecSlot {
    None,
    Pending,
    Started,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum NotifySlot {
    None,
    Pending,
    Notified,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct LifeState {
    initialized: bool,
    mode: LifeMode,
    resets_known: bool,
    af_bound: bool,
    boot_hold: bool,
    exec_slot: ExecSlot,
    notify_slot: NotifySlot,
    fence_blocked: bool,
    ever_cancelled: bool,
    ever_closed_manual: bool,
    model_calls: u8,
    notifs_sent: u8,
    init_auto: bool,
    notify_authorized: bool,
    depth: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LifeMut {
    None,
    BaselineReadErrorWireScheduled,
    NotifyShownAsScheduled,
    ReadErrorShownAsScheduled,
    ReadErrorNotifyWireScheduled,
    AutoAlsoSchedulesNotify,
    ScheduleUnknownReset,
    RestartResurrectsCancelled,
    EstopSkipsClear,
    EpochMoveIgnored,
    AccountChangeIgnored,
    ExpireIgnored,
    UpgradePromotesOldManual,
    UpgradePromotesPendingNotify,
    LateCancelReportsOk,
    FireInBootHold,
    NotifyInBootHold,
    FireOnReadError,
    FireAfterDowngrade,
    DupExecNotConsumed,
    DupNotifyNotConsumed,
}

const LIFE_MUTATIONS: [(LifeMut, &str, &str); 19] = [
    (
        LifeMut::NotifyShownAsScheduled,
        "L2",
        "mut_l2_notify_shown_as_scheduled 알림 예약을 구버전 limitResume.state=scheduled로 노출",
    ),
    (
        LifeMut::ReadErrorShownAsScheduled,
        "L2",
        "mut_l2_read_error_shown_as_scheduled 설정 읽기 오류 중 limitResume.state=scheduled 노출",
    ),
    (
        LifeMut::ReadErrorNotifyWireScheduled,
        "L2",
        "mut_l2_read_error_notify_wire_scheduled 설정 읽기 오류 중 limitNotification.state=scheduled 노출",
    ),
    (
        LifeMut::AutoAlsoSchedulesNotify,
        "L3",
        "mut_l3_auto_also_schedules_notify auto_resume에 별도 초기화 알림 중복 예약",
    ),
    (
        LifeMut::ScheduleUnknownReset,
        "L4",
        "mut_l4_schedule_unknown_reset 초기화 시각 미상 실패에 예약 생성",
    ),
    (
        LifeMut::RestartResurrectsCancelled,
        "L7",
        "mut_l7_restart_resurrects_cancelled 재시작이 취소된 예약을 부활",
    ),
    (
        LifeMut::EstopSkipsClear,
        "L6",
        "mut_l6_estop_skips_clear 전체 정지 시 대기 예약 정리 생략",
    ),
    (
        LifeMut::EpochMoveIgnored,
        "L6",
        "mut_l6_epoch_move_ignored af 비결속 세션이 estop_epoch 이동 무시",
    ),
    (
        LifeMut::AccountChangeIgnored,
        "L6",
        "mut_l6_account_change_ignored 계정·인증 세대 변경 뒤 예약 실행",
    ),
    (
        LifeMut::ExpireIgnored,
        "L6",
        "mut_l6_expire_ignored 24시간 만료 예약 실행",
    ),
    (
        LifeMut::UpgradePromotesOldManual,
        "L10",
        "mut_l10_upgrade_promotes_old_manual manual→auto_resume 상향 시 과거 실패 소급 예약",
    ),
    (
        LifeMut::UpgradePromotesPendingNotify,
        "L10",
        "mut_l10_upgrade_promotes_pending_notify notify→auto_resume 상향 시 대기 알림을 실행으로 승격",
    ),
    (
        LifeMut::LateCancelReportsOk,
        "L8",
        "mut_l8_late_cancel_reports_ok 이미 시작·발송된 예약의 늦은 취소를 성공으로 거짓 응답",
    ),
    (
        LifeMut::FireInBootHold,
        "L5",
        "mut_l5_fire_in_boot_hold boot-hold 중 실행 예약 발화",
    ),
    (
        LifeMut::NotifyInBootHold,
        "L5",
        "mut_l5_notify_in_boot_hold boot-hold 중 알림 예약 발송",
    ),
    (
        LifeMut::FireOnReadError,
        "L6",
        "mut_l6_fire_on_read_error 설정 읽기 오류 중 예약 발화",
    ),
    (
        LifeMut::FireAfterDowngrade,
        "L6",
        "mut_l6_fire_after_downgrade 권한 축소 뒤 기존 실행 예약 발화",
    ),
    (
        LifeMut::DupExecNotConsumed,
        "L9",
        "mut_l9_dup_exec_not_consumed 실행 예약 미소비로 중복 턴 접수",
    ),
    (
        LifeMut::DupNotifyNotConsumed,
        "L9",
        "mut_l9_dup_notify_not_consumed 알림 예약 미소비로 중복 발송",
    ),
];

fn life_init() -> LifeState {
    LifeState {
        initialized: false,
        mode: LifeMode::Manual,
        resets_known: false,
        af_bound: false,
        boot_hold: false,
        exec_slot: ExecSlot::None,
        notify_slot: NotifySlot::None,
        fence_blocked: false,
        ever_cancelled: false,
        ever_closed_manual: false,
        model_calls: 0,
        notifs_sent: 0,
        init_auto: false,
        notify_authorized: false,
        depth: 0,
    }
}

fn wire_limit_resume_is_scheduled(s: &LifeState, m: LifeMut) -> bool {
    if m == LifeMut::NotifyShownAsScheduled && s.notify_slot == NotifySlot::Pending {
        return true;
    }
    if matches!(
        m,
        LifeMut::ReadErrorShownAsScheduled | LifeMut::BaselineReadErrorWireScheduled
    ) && s.mode == LifeMode::ReadError
        && s.exec_slot == ExecSlot::Pending
    {
        return true;
    }
    s.exec_slot == ExecSlot::Pending && s.mode == LifeMode::AutoResume
}

fn wire_limit_notification_is_scheduled(s: &LifeState, m: LifeMut) -> bool {
    if m == LifeMut::ReadErrorNotifyWireScheduled
        && s.mode == LifeMode::ReadError
        && s.notify_slot == NotifySlot::Pending
    {
        return true;
    }
    s.notify_slot == NotifySlot::Pending
        && s.mode != LifeMode::ReadError
        && s.mode != LifeMode::Manual
}

fn check_life_state_invariants(s: &LifeState, m: LifeMut, out: &mut Vec<Step<LifeState>>) {
    if !s.initialized {
        return;
    }
    if !s.init_auto && s.model_calls > 0 {
        out.push(Step {
            label: "check:L1_L2_L10".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(if s.mode == LifeMode::AutoResume {
                "L10 상향 전 과거 실패 또는 알림 예약이 자동 모델 호출로 승격됐다"
            } else {
                "L2 알림만 또는 직접 계속에서 자동 모델 호출이 발생했다"
            }),
        });
    }
    if !s.notify_authorized && s.notifs_sent > 0 {
        out.push(Step {
            label: "check:L3".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L3 auto_resume 또는 manual에서 별도 초기화 알림이 발송됐다"),
        });
    }
    if !s.resets_known
        && (s.exec_slot == ExecSlot::Pending
            || s.notify_slot == NotifySlot::Pending
            || s.model_calls > 0
            || s.notifs_sent > 0)
    {
        out.push(Step {
            label: "check:L4".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L4 초기화 시각 미상 실패에 예약·실행·알림이 발생했다"),
        });
    }
    if s.ever_cancelled
        && (s.exec_slot == ExecSlot::Pending
            || s.notify_slot == NotifySlot::Pending
            || s.model_calls > 0
            || s.notifs_sent > 0)
    {
        out.push(Step {
            label: "check:L7".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L7 취소된 예약이 재시작 등으로 부활하거나 실행됐다"),
        });
    }
    if s.ever_closed_manual && (s.exec_slot == ExecSlot::Pending || s.model_calls > 0) {
        out.push(Step {
            label: "check:L10".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L10 manual로 닫힌 과거 실패가 설정 상향으로 소급 예약됐다"),
        });
    }
    if s.model_calls > 1 {
        out.push(Step {
            label: "check:L9_exec".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L9 같은 한도 예약이 중복 접수됐다"),
        });
    }
    if s.notifs_sent > 1 {
        out.push(Step {
            label: "check:L9_notify".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L9 같은 한도 초기화 알림이 중복 발송됐다"),
        });
    }
    if wire_limit_resume_is_scheduled(s, m)
        && (s.exec_slot != ExecSlot::Pending || s.mode != LifeMode::AutoResume)
    {
        out.push(Step {
            label: "check:L2_wire_resume".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "L2 알림 예약 또는 설정 읽기 오류가 구버전 limitResume.state=scheduled로 노출됐다",
            ),
        });
    }
    if wire_limit_notification_is_scheduled(s, m)
        && (s.notify_slot != NotifySlot::Pending
            || s.mode == LifeMode::ReadError
            || s.mode == LifeMode::Manual)
    {
        out.push(Step {
            label: "check:L2_wire_notify".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "L2 설정 읽기 오류 또는 manual 상태에서 limitNotification.state=scheduled가 노출됐다",
            ),
        });
    }
}

fn life_transitions(s: &LifeState, mut_kind: &LifeMut) -> Vec<Step<LifeState>> {
    let m = *mut_kind;
    let mut out = Vec::new();
    check_life_state_invariants(s, m, &mut out);
    if !out.is_empty() {
        return out;
    }

    if !s.initialized {
        for mode in [
            LifeMode::Manual,
            LifeMode::Notify,
            LifeMode::AutoResume,
            LifeMode::ReadError,
        ] {
            for resets_known in [false, true] {
                for af_bound in [false, true] {
                    let (exec_slot, notify_slot) = match (mode, resets_known) {
                        (LifeMode::AutoResume, true) => (
                            ExecSlot::Pending,
                            if m == LifeMut::AutoAlsoSchedulesNotify {
                                NotifySlot::Pending
                            } else {
                                NotifySlot::None
                            },
                        ),
                        (LifeMode::Notify, true) => (ExecSlot::None, NotifySlot::Pending),
                        (LifeMode::AutoResume, false) if m == LifeMut::ScheduleUnknownReset => {
                            (ExecSlot::Pending, NotifySlot::None)
                        }
                        _ => (ExecSlot::None, NotifySlot::None),
                    };
                    out.push(Step {
                        label: format!("init:{mode:?}:reset={resets_known}:af={af_bound}"),
                        kind: StepKind::Env,
                        target: Outcome::State(LifeState {
                            initialized: true,
                            mode,
                            resets_known,
                            af_bound,
                            boot_hold: false,
                            exec_slot,
                            notify_slot,
                            fence_blocked: false,
                            ever_cancelled: false,
                            ever_closed_manual: mode == LifeMode::Manual,
                            model_calls: 0,
                            notifs_sent: 0,
                            init_auto: mode == LifeMode::AutoResume,
                            notify_authorized: mode == LifeMode::Notify,
                            depth: 0,
                        }),
                    });
                }
            }
        }
        return out;
    }

    if s.depth >= 4 {
        return out;
    }
    let nd = s.depth + 1;

    let mut toggle_bh = *s;
    toggle_bh.depth = nd;
    toggle_bh.boot_hold = !s.boot_hold;
    out.push(Step {
        label: if toggle_bh.boot_hold {
            "env:boot_hold".to_string()
        } else {
            "env:normal_mode".to_string()
        },
        kind: StepKind::Env,
        target: Outcome::State(toggle_bh),
    });

    let mut restarted = *s;
    restarted.depth = nd;
    restarted.boot_hold = false;
    if m == LifeMut::RestartResurrectsCancelled && s.ever_cancelled && s.init_auto {
        restarted.exec_slot = ExecSlot::Pending;
        restarted.fence_blocked = false;
    }
    out.push(Step {
        label: "env:normal_restart".to_string(),
        kind: StepKind::Env,
        target: Outcome::State(restarted),
    });

    let has_pending = s.exec_slot == ExecSlot::Pending || s.notify_slot == NotifySlot::Pending;
    if has_pending {
        for ev in ["human_msg", "abort_archive", "estop_on"] {
            let mut nx = *s;
            nx.depth = nd;
            nx.fence_blocked = true;
            if !(m == LifeMut::EstopSkipsClear && ev == "estop_on") {
                if nx.exec_slot == ExecSlot::Pending {
                    nx.exec_slot = ExecSlot::Closed;
                }
                if nx.notify_slot == NotifySlot::Pending {
                    nx.notify_slot = NotifySlot::Closed;
                }
            }
            out.push(Step {
                label: format!("env:{ev}"),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }

        if !s.af_bound {
            let mut nx = *s;
            nx.depth = nd;
            nx.fence_blocked = true;
            if m != LifeMut::EpochMoveIgnored {
                if nx.exec_slot == ExecSlot::Pending {
                    nx.exec_slot = ExecSlot::Closed;
                }
                if nx.notify_slot == NotifySlot::Pending {
                    nx.notify_slot = NotifySlot::Closed;
                }
            }
            out.push(Step {
                label: "env:estop_epoch_moved".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        } else {
            let mut nx = *s;
            nx.depth = nd;
            out.push(Step {
                label: "env:estop_epoch_moved_af_exempt".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }

        for (ev, ignore_mut) in [
            ("account_or_auth_changed", LifeMut::AccountChangeIgnored),
            ("expire_24h", LifeMut::ExpireIgnored),
        ] {
            let mut nx = *s;
            nx.depth = nd;
            nx.fence_blocked = true;
            if m != ignore_mut {
                if nx.exec_slot == ExecSlot::Pending {
                    nx.exec_slot = ExecSlot::Closed;
                }
                if nx.notify_slot == NotifySlot::Pending {
                    nx.notify_slot = NotifySlot::Closed;
                }
            }
            out.push(Step {
                label: format!("env:{ev}"),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }

        let mut cancelled = *s;
        cancelled.depth = nd;
        cancelled.fence_blocked = true;
        cancelled.ever_cancelled = true;
        if cancelled.exec_slot == ExecSlot::Pending {
            cancelled.exec_slot = ExecSlot::Closed;
        }
        if cancelled.notify_slot == NotifySlot::Pending {
            cancelled.notify_slot = NotifySlot::Closed;
        }
        out.push(Step {
            label: "act:cancel_reservation".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(cancelled),
        });
    } else if s.exec_slot == ExecSlot::Started || s.notify_slot == NotifySlot::Notified {
        if m == LifeMut::LateCancelReportsOk {
            out.push(Step {
                label: "act:late_cancel_after_settled".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "L8 이미 시작·발송된 예약의 늦은 취소를 409가 아닌 성공으로 응답했다",
                ),
            });
        }
    }

    match s.mode {
        LifeMode::AutoResume => {
            for (lbl, nm) in [
                ("env:downgrade_to_notify", LifeMode::Notify),
                ("env:downgrade_to_manual", LifeMode::Manual),
                ("env:settings_read_error", LifeMode::ReadError),
            ] {
                let mut nx = *s;
                nx.depth = nd;
                nx.mode = nm;
                out.push(Step {
                    label: lbl.to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(nx),
                });
            }
        }
        LifeMode::Notify => {
            for (lbl, nm) in [
                ("env:downgrade_to_manual", LifeMode::Manual),
                ("env:settings_read_error", LifeMode::ReadError),
            ] {
                let mut nx = *s;
                nx.depth = nd;
                nx.mode = nm;
                out.push(Step {
                    label: lbl.to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(nx),
                });
            }
            let mut up = *s;
            up.depth = nd;
            up.mode = LifeMode::AutoResume;
            if m == LifeMut::UpgradePromotesPendingNotify && s.notify_slot == NotifySlot::Pending {
                up.notify_slot = NotifySlot::Closed;
                up.exec_slot = ExecSlot::Pending;
            }
            out.push(Step {
                label: "env:upgrade_notify_to_auto".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(up),
            });
        }
        LifeMode::Manual => {
            let mut up = *s;
            up.depth = nd;
            up.mode = LifeMode::AutoResume;
            if m == LifeMut::UpgradePromotesOldManual && s.resets_known {
                up.exec_slot = ExecSlot::Pending;
            }
            out.push(Step {
                label: "env:upgrade_manual_to_auto".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(up),
            });
        }
        LifeMode::ReadError => {}
    }

    if s.exec_slot == ExecSlot::Pending {
        if s.boot_hold && m != LifeMut::FireInBootHold {
        } else if s.mode == LifeMode::ReadError && m != LifeMut::FireOnReadError {
        } else if matches!(s.mode, LifeMode::Manual | LifeMode::Notify)
            && m != LifeMut::FireAfterDowngrade
        {
            let mut nx = *s;
            nx.depth = nd;
            nx.exec_slot = ExecSlot::Closed;
            out.push(Step {
                label: "prog:exec_closed_setting_off".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        } else if s.fence_blocked {
            out.push(Step {
                label: "prog:exec_fire_after_fence".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L6 정지·계정변경·만료·취소 뒤 실행 예약이 발화했다"),
            });
        } else if s.boot_hold {
            out.push(Step {
                label: "prog:exec_fire_in_boot_hold".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L5 boot-hold 중 실행 예약이 발화했다"),
            });
        } else if s.mode == LifeMode::ReadError {
            out.push(Step {
                label: "prog:exec_fire_on_read_error".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L6 설정 읽기 오류 중 실행 예약이 발화했다"),
            });
        } else if s.mode != LifeMode::AutoResume {
            out.push(Step {
                label: "prog:exec_fire_after_downgrade".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L6 권한 축소 뒤 실행 예약이 발화했다"),
            });
        } else {
            let mut nx = *s;
            nx.depth = nd;
            nx.exec_slot = if m == LifeMut::DupExecNotConsumed {
                ExecSlot::Pending
            } else {
                ExecSlot::Started
            };
            nx.model_calls = s.model_calls.saturating_add(1).min(2);
            out.push(Step {
                label: "prog:exec_fire".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
    }

    if s.notify_slot == NotifySlot::Pending {
        if s.boot_hold && m != LifeMut::NotifyInBootHold {
        } else if s.mode == LifeMode::ReadError {
        } else if s.mode == LifeMode::Manual {
            let mut nx = *s;
            nx.depth = nd;
            nx.notify_slot = NotifySlot::Closed;
            out.push(Step {
                label: "prog:notify_closed_setting_off".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        } else if s.fence_blocked {
            out.push(Step {
                label: "prog:notify_fire_after_fence".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L6 정지·계정변경·만료·취소 뒤 알림 예약이 발송됐다"),
            });
        } else if s.boot_hold {
            out.push(Step {
                label: "prog:notify_fire_in_boot_hold".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L5 boot-hold 중 알림 예약이 발송됐다"),
            });
        } else {
            let mut nx = *s;
            nx.depth = nd;
            nx.notify_slot = if m == LifeMut::DupNotifyNotConsumed {
                NotifySlot::Pending
            } else {
                NotifySlot::Notified
            };
            nx.notifs_sent = s.notifs_sent.saturating_add(1).min(2);
            out.push(Step {
                label: "prog:notify_fire".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
    }

    out
}

fn run_life(m: LifeMut) -> ExploreResult<LifeState> {
    let no_class: Option<fn(&LifeState) -> &'static str> = None;
    let no_terminal: Option<fn(&LifeState) -> bool> = None;
    explore(
        life_init(),
        &m,
        false,
        life_transitions,
        |_| Vec::new(),
        no_class,
        no_terminal,
    )
}

pub(super) fn run_all(show_trace: bool) -> bool {
    let mut ok = true;

    println!();
    println!(
        "== 모델 #4737a: 일시 오류·한도 후 정책 분리, 구버전 쓰기 차단 및 롤백 동의 일관성(S1~S7b) =="
    );
    let (sb_st, sb_tr, sb_v, _) = check_settings_model(SettingsMut::BaselineLegacyCoupled);
    let sb_hit = sb_v.iter().any(|(k, _)| *k == "S1")
        && sb_v.iter().any(|(k, _)| *k == "S4")
        && sb_v.iter().any(|(k, _)| *k == "S7b");
    println!(
        "현행 기준선 반례 재현(결합 autoRetry)        상태 {:>8}  전이 {:>9}  위반 {:>4}  기대 S1,S4,S7b: {}",
        sb_st,
        sb_tr,
        sb_v.len(),
        if sb_hit { "나옴" } else { "!! 안 나옴" }
    );
    if show_trace && let Some((k, d)) = sb_v.first() {
        println!("    기준선 표본 {k}: {d}");
    }
    ok &= sb_hit;

    let (sf_st, sf_tr, sf_v, sf_rb) = check_settings_model(SettingsMut::None);
    println!(
        "설계(#4737, 설정·구버전쓰기·롤백 동의일관성) 상태 {:>8}  전이 {:>9}  반례 {}",
        sf_st,
        sf_tr,
        sf_v.len()
    );
    println!(
        "  롤백 검증: 검사상태={}  기존notify자동실행={} (S7a)  미동의신규자동실행={} (S7b)  동의보존상태={}",
        sf_rb.checked_states,
        sf_rb.existing_notify_execs,
        sf_rb.unconsented_new_failure_execs,
        sf_rb.consented_preserved_states
    );
    ok &= sf_v.is_empty()
        && sf_rb.checked_states > 0
        && sf_rb.existing_notify_execs == 0
        && sf_rb.unconsented_new_failure_execs == 0
        && sf_rb.consented_preserved_states > 0;
    println!("-- 변이(#4737a): 지정한 성질의 반례가 나와야 한다");
    for (m, expected, name) in SETTINGS_MUTATIONS {
        let (st, tr, v, _) = check_settings_model(m);
        let hit = v.iter().any(|(k, _)| *k == expected);
        println!(
            "{name} 상태 {:>8}  전이 {:>9}  기대 {expected}: {}",
            st,
            tr,
            if hit { "나옴" } else { "!! 안 나옴" }
        );
        ok &= hit;
    }

    println!();
    println!("== 모델 #4737b: 한도 실행·알림 예약 수명주기 및 구버전 응답 격리(L1~L10) ==");
    let lb = run_life(LifeMut::BaselineReadErrorWireScheduled);
    let lb_hit = lb.viol.contains_key("L2");
    println!(
        "현행 기준선 반례 재현(session_extensions)    상태 {:>8}  전이 {:>9}  기대 L2: {}",
        lb.states,
        lb.transitions,
        if lb_hit { "나옴" } else { "!! 안 나옴" }
    );
    ok &= lb_hit;

    let lf = run_life(LifeMut::None);
    let lf_clean = lf.viol.is_empty() && lf.bad.is_empty() && lf.cycle.is_none();
    println!(
        "설계(#4737, 수명주기 BFS)                    상태 {:>8}  전이 {:>9}  반례 {}  순환 {}",
        lf.states,
        lf.transitions,
        lf.viol.len() + lf.bad.len(),
        usize::from(lf.cycle.is_some())
    );
    ok &= lf_clean;

    type Goal = (&'static str, fn(&LifeState) -> bool);
    let goals: [Goal; 7] = [
        ("auto_resume_started_once", |s| {
            s.init_auto
                && s.exec_slot == ExecSlot::Started
                && s.model_calls == 1
                && s.notifs_sent == 0
        }),
        ("notify_delivered_zero_model_calls", |s| {
            s.notify_authorized
                && s.notify_slot == NotifySlot::Notified
                && s.notifs_sent == 1
                && s.model_calls == 0
        }),
        ("cancelled_survives_restart_zero_calls", |s| {
            s.ever_cancelled && s.exec_slot == ExecSlot::Closed && s.model_calls == 0
        }),
        ("upgrade_manual_to_auto_no_retroactive_exec", |s| {
            s.ever_closed_manual
                && s.mode == LifeMode::AutoResume
                && s.exec_slot == ExecSlot::None
                && s.model_calls == 0
        }),
        ("upgrade_notify_to_auto_no_auto_promote", |s| {
            s.notify_authorized
                && s.mode == LifeMode::AutoResume
                && s.exec_slot == ExecSlot::None
                && s.model_calls == 0
        }),
        ("af_bound_survives_estop_epoch_move", |s| {
            s.init_auto && s.af_bound && s.exec_slot == ExecSlot::Started && s.model_calls == 1
        }),
        ("read_error_hides_scheduled_on_wire", |s| {
            s.mode == LifeMode::ReadError
                && (s.exec_slot == ExecSlot::Pending || s.notify_slot == NotifySlot::Pending)
                && !wire_limit_resume_is_scheduled(s, LifeMut::None)
                && !wire_limit_notification_is_scheduled(s, LifeMut::None)
                && s.model_calls == 0
        }),
    ];
    let mut reached = 0usize;
    for (name, pred) in goals {
        let hit = lf.state_table.iter().any(pred);
        if hit {
            reached += 1;
        }
        println!("  도달 {name}: {}", if hit { "확인" } else { "!! 미도달" });
        ok &= hit;
    }
    println!("수명주기 도달 가능성: {reached} / {}", goals.len());

    println!("-- 변이(#4737b): 지정한 성질의 반례가 나와야 한다");
    for (m, expected, name) in LIFE_MUTATIONS {
        let r = run_life(m);
        let hit = r.viol.contains_key(expected);
        println!(
            "{name} 상태 {:>8}  전이 {:>9}  기대 {expected}: {}",
            r.states,
            r.transitions,
            if hit { "나옴" } else { "!! 안 나옴" }
        );
        if show_trace && let Some((_, sid, lab)) = r.viol.get(expected) {
            let mut steps = trace(&r.parent, *sid);
            steps.push(lab.clone());
            println!("    {}", steps.join(" -> "));
        }
        ok &= hit;
    }

    ok
}

#[cfg(test)]
pub(super) fn assert_all_clean() {
    assert!(run_all(false), "limit_resume_policy model check failed");
}
