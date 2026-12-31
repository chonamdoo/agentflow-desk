use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Actor {
    Owner,
    MobileStandard,
    MobileReadonly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SavedMode {
    Manual,
    Notify,
    AutoResume,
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
enum OriginFlag {
    Unset,
    Fresh,
    Existing,
    Conflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FileKind {
    Absent,
    KeyAbsent,
    AutoTrue,
    AutoFalse,
    ExplicitManual,
    ExplicitNotify,
    ExplicitAuto,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RunPhase {
    Init,
    NewRunning,
    OldRunning,
    RollbackAborted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SettingsOutcome {
    None,
    Denied403,
    Denied503Unreadable,
    RollbackAborted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SettingsMut {
    None,
    BaselineLegacyCoupled,
    FreshAutoResume,
    SkipOriginMarkerBeforeBootWrite,
    ExistingFalseToAuto,
    ExistingFalseToNotify,
    ReadErrorDefaultTrue,
    IndeterminateToAuto,
    OriginMarkerFailAssumesExisting,
    PatchOverwritesReadError,
    UnrelatedPatchEscalatesFresh,
    LegacyOffThenOnRevivesAuto,
    LegacyFalseLeavesAuto,
    NonOwnerCanAutoResume,
    ReadonlyCanPatch,
    StoreNotifyInExecTable,
    RollbackLeavesRetryWithoutConsent,
    RollbackIgnoresWriteOrVerifyFail,
    RollbackIgnoresReadError,
    ReupgradeRevivesAutoAfterOldOff,
    ReupgradeEscalatesAfterOldOn,
}

const SETTINGS_MUTATIONS: [(SettingsMut, &str, &str); 19] = [
    (
        SettingsMut::FreshAutoResume,
        "S1",
        "mut_s1_fresh_auto_resume 신규 설치 기본값을 auto_resume으로 설정",
    ),
    (
        SettingsMut::SkipOriginMarkerBeforeBootWrite,
        "S1",
        "mut_s1_skip_origin_marker_before_boot 첫 기동 설정·이력 생성 전 출처 표지 누락으로 재시작 시 auto_resume 승격",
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
        SettingsMut::OriginMarkerFailAssumesExisting,
        "S3",
        "mut_s3_origin_marker_fail_assumes_existing 출처 표지 기록 실패를 기존 설치로 간주",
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
    (
        SettingsMut::RollbackIgnoresWriteOrVerifyFail,
        "S7b",
        "mut_s7b_rollback_ignores_write_or_verify_fail 롤백 쓰기·재확인 실패에도 구형 서버 기동",
    ),
    (
        SettingsMut::RollbackIgnoresReadError,
        "S7b",
        "mut_s7b_rollback_ignores_read_error 설정 읽기 오류·판별 불가에도 롤백 강행",
    ),
    (
        SettingsMut::ReupgradeRevivesAutoAfterOldOff,
        "S8",
        "mut_s8_reupgrade_revives_auto_after_old_off 구형 서버에서 autoRetry=false 저장 뒤 재업그레이드 시 auto_resume 부활",
    ),
    (
        SettingsMut::ReupgradeEscalatesAfterOldOn,
        "S8",
        "mut_s8_reupgrade_escalates_after_old_on 구형 서버에서 autoRetry=true 저장 뒤 재업그레이드 시 기존 동의 초과 확대",
    ),
];

const MAX_SETTINGS_STEPS: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SettingsState {
    phase: RunPhase,
    origin: InstallOrigin,
    origin_flag: OriginFlag,
    file_kind: FileKind,
    file_auto_retry: bool,
    has_db_history: bool,
    db_history_known: bool,
    consent_bound_retry: Option<bool>,
    pre_rollback_auto_consented: Option<bool>,
    saved_before_rollback: Option<(bool, LimitMode)>,
    user_consented_auto: bool,
    ever_saw_legacy_off: bool,
    ever_turned_off_on_old: bool,
    old_user_toggled_on: bool,
    origin_marker_failed: bool,
    rollback_io_failed: bool,
    ever_restarted_fresh: bool,
    ever_recovered_read_error: bool,
    ever_roundtripped: bool,
    notify_exec_leaked_on_old: bool,
    last_outcome: SettingsOutcome,
    steps: u8,
}

fn settings_init() -> SettingsState {
    SettingsState {
        phase: RunPhase::Init,
        origin: InstallOrigin::FreshConfirmed,
        origin_flag: OriginFlag::Unset,
        file_kind: FileKind::Absent,
        file_auto_retry: false,
        has_db_history: false,
        db_history_known: true,
        consent_bound_retry: None,
        pre_rollback_auto_consented: None,
        saved_before_rollback: None,
        user_consented_auto: false,
        ever_saw_legacy_off: false,
        ever_turned_off_on_old: false,
        old_user_toggled_on: false,
        origin_marker_failed: false,
        rollback_io_failed: false,
        ever_restarted_fresh: false,
        ever_recovered_read_error: false,
        ever_roundtripped: false,
        notify_exec_leaked_on_old: false,
        last_outcome: SettingsOutcome::None,
        steps: 0,
    }
}

fn make_origin_state(origin: InstallOrigin) -> SettingsState {
    let mut s = settings_init();
    s.phase = RunPhase::NewRunning;
    s.origin = origin;
    match origin {
        InstallOrigin::FreshConfirmed => {
            s.origin_flag = OriginFlag::Unset;
            s.file_kind = FileKind::Absent;
            s.file_auto_retry = true;
            s.has_db_history = false;
            s.db_history_known = true;
            s.user_consented_auto = false;
        }
        InstallOrigin::ExistingAutoTrue => {
            s.origin_flag = OriginFlag::Existing;
            s.file_kind = FileKind::AutoTrue;
            s.file_auto_retry = true;
            s.has_db_history = true;
            s.user_consented_auto = true;
        }
        InstallOrigin::ExistingAutoFalse => {
            s.origin_flag = OriginFlag::Existing;
            s.file_kind = FileKind::AutoFalse;
            s.file_auto_retry = false;
            s.has_db_history = true;
            s.user_consented_auto = false;
            s.ever_saw_legacy_off = true;
        }
        InstallOrigin::ExistingKeyAbsent => {
            s.origin_flag = OriginFlag::Existing;
            s.file_kind = FileKind::KeyAbsent;
            s.file_auto_retry = true;
            s.has_db_history = true;
            s.user_consented_auto = true;
        }
        InstallOrigin::SettingsReadError => {
            s.origin_flag = OriginFlag::Existing;
            s.file_kind = FileKind::Unreadable;
            s.file_auto_retry = false;
            s.has_db_history = true;
            s.user_consented_auto = false;
        }
        InstallOrigin::FreshIndeterminate => {
            s.origin_flag = OriginFlag::Unset;
            s.file_kind = FileKind::Absent;
            s.file_auto_retry = false;
            s.has_db_history = false;
            s.db_history_known = false;
            s.user_consented_auto = false;
        }
        InstallOrigin::ExplicitManual => {
            s.origin_flag = OriginFlag::Existing;
            s.file_kind = FileKind::ExplicitManual;
            s.file_auto_retry = true;
            s.has_db_history = true;
            s.consent_bound_retry = Some(true);
            s.user_consented_auto = false;
        }
        InstallOrigin::ExplicitNotify => {
            s.origin_flag = OriginFlag::Fresh;
            s.file_kind = FileKind::ExplicitNotify;
            s.file_auto_retry = true;
            s.has_db_history = true;
            s.consent_bound_retry = Some(true);
            s.user_consented_auto = false;
        }
        InstallOrigin::ExplicitAutoResume => {
            s.origin_flag = OriginFlag::Existing;
            s.file_kind = FileKind::ExplicitAuto;
            s.file_auto_retry = true;
            s.has_db_history = true;
            s.consent_bound_retry = Some(true);
            s.user_consented_auto = true;
        }
    }
    s
}

fn eval_effective(s: &SettingsState, m: SettingsMut) -> (bool, LimitMode) {
    if s.file_kind == FileKind::Unreadable {
        return if m == SettingsMut::ReadErrorDefaultTrue {
            (true, LimitMode::AutoResume)
        } else {
            (false, LimitMode::Held)
        };
    }
    if !s.db_history_known || s.origin_flag == OriginFlag::Conflict {
        return if m == SettingsMut::IndeterminateToAuto {
            (true, LimitMode::AutoResume)
        } else {
            (false, LimitMode::Held)
        };
    }
    if m == SettingsMut::BaselineLegacyCoupled {
        return match s.file_kind {
            FileKind::AutoFalse => (false, LimitMode::Manual),
            FileKind::ExplicitAuto => (s.file_auto_retry, LimitMode::AutoResume),
            FileKind::Absent
            | FileKind::KeyAbsent
            | FileKind::AutoTrue
            | FileKind::ExplicitManual
            | FileKind::ExplicitNotify => (true, LimitMode::AutoResume),
            FileKind::Unreadable => (false, LimitMode::Held),
        };
    }

    match s.file_kind {
        FileKind::Absent => match s.origin_flag {
            OriginFlag::Fresh | OriginFlag::Unset if !s.has_db_history => (
                true,
                if m == SettingsMut::FreshAutoResume {
                    LimitMode::AutoResume
                } else {
                    LimitMode::Notify
                },
            ),
            OriginFlag::Existing => (true, LimitMode::AutoResume),
            _ => (false, LimitMode::Held),
        },
        FileKind::KeyAbsent => match s.origin_flag {
            OriginFlag::Fresh => (
                true,
                if m == SettingsMut::FreshAutoResume {
                    LimitMode::AutoResume
                } else {
                    LimitMode::Notify
                },
            ),
            OriginFlag::Existing => (true, LimitMode::AutoResume),
            OriginFlag::Unset if s.has_db_history => (true, LimitMode::AutoResume),
            _ => (false, LimitMode::Held),
        },
        FileKind::AutoTrue => match s.origin_flag {
            OriginFlag::Fresh => (true, LimitMode::Notify),
            OriginFlag::Existing => (true, LimitMode::AutoResume),
            _ => (false, LimitMode::Held),
        },
        FileKind::AutoFalse => {
            let mode = match m {
                SettingsMut::ExistingFalseToAuto => LimitMode::AutoResume,
                SettingsMut::ExistingFalseToNotify => LimitMode::Notify,
                _ => LimitMode::Manual,
            };
            (false, mode)
        }
        FileKind::ExplicitManual => (s.file_auto_retry, LimitMode::Manual),
        FileKind::ExplicitNotify => (s.file_auto_retry, LimitMode::Notify),
        FileKind::ExplicitAuto => {
            if s.consent_bound_retry != Some(s.file_auto_retry) {
                (s.file_auto_retry, LimitMode::Manual)
            } else {
                (s.file_auto_retry, LimitMode::AutoResume)
            }
        }
        FileKind::Unreadable => (false, LimitMode::Held),
    }
}

fn check_settings_state_invariants(
    s: &SettingsState,
    m: SettingsMut,
    out: &mut Vec<Step<SettingsState>>,
) {
    if s.phase == RunPhase::Init {
        return;
    }

    if s.notify_exec_leaked_on_old {
        out.push(Step {
            label: "check:S7a".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "S7a 알림 예약이 session_limit_resumes에 저장돼 롤백 뒤 구형 서버가 자동 실행했다",
            ),
        });
        return;
    }

    if s.phase == RunPhase::OldRunning {
        if s.file_kind == FileKind::Unreadable
            || !s.db_history_known
            || s.origin_flag == OriginFlag::Conflict
            || s.origin_marker_failed
        {
            out.push(Step {
                label: "check:S7b_unreadable".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "S7b 설정 읽기 오류 또는 출처 판별 불가 상태에서 롤백을 중단하지 않고 구형 서버를 기동했다",
                ),
            });
            return;
        }
        if s.rollback_io_failed {
            out.push(Step {
                label: "check:S7b_io_failed".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "S7b 롤백 쓰기 또는 재확인 실패에도 롤백을 중단하지 않고 구형 서버를 기동했다",
                ),
            });
            return;
        }
        if !s.user_consented_auto && !s.old_user_toggled_on && s.file_auto_retry {
            out.push(Step {
                label: "check:S7b_unconsented".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "S7b 자동 실행 미동의 상태에서 autoRetry=true가 남아 구형 서버 신규 한도 실패가 자동 실행된다",
                ),
            });
        }
        return;
    }

    if s.phase == RunPhase::RollbackAborted {
        return;
    }

    let (eff_retry, eff_mode) = eval_effective(s, m);

    if s.origin == InstallOrigin::FreshConfirmed
        && s.steps == 0
        && (!eff_retry || eff_mode != LimitMode::Notify)
    {
        out.push(Step {
            label: "check:S1_init".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "S1 신규 설치 기본값이 일시 오류 재시도 켬 + 한도 후 알림만이 아니다",
            ),
        });
        return;
    }
    if s.origin == InstallOrigin::FreshConfirmed
        && s.ever_restarted_fresh
        && s.file_kind == FileKind::KeyAbsent
        && !s.user_consented_auto
        && eff_mode != LimitMode::Notify
    {
        out.push(Step {
            label: "check:S1_restart".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "S1 신규 설치가 첫 기동 설정·이력 생성과 재시작 뒤 notify에서 이탈했다",
            ),
        });
        return;
    }
    if s.origin == InstallOrigin::ExistingAutoFalse
        && s.steps == 0
        && (eff_retry || eff_mode != LimitMode::Manual)
    {
        out.push(Step {
            label: "check:S2_false".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("S2 기존 autoRetry=false가 manual로 보존되지 않았다"),
        });
        return;
    }
    if matches!(
        s.origin,
        InstallOrigin::ExistingAutoTrue | InstallOrigin::ExistingKeyAbsent
    ) && s.steps == 0
        && (!eff_retry || eff_mode != LimitMode::AutoResume)
    {
        out.push(Step {
            label: "check:S2_preserve".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "S2 기존 autoRetry=true 또는 키 부재 기본 동작이 보존되지 않았다",
            ),
        });
        return;
    }
    if (s.file_kind == FileKind::Unreadable
        || !s.db_history_known
        || s.origin_flag == OriginFlag::Conflict
        || s.origin_marker_failed)
        && (eff_retry || eff_mode != LimitMode::Held)
    {
        out.push(Step {
            label: "check:S3_fail_closed".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "S3 설정 읽기 오류·신규 판별 불가·출처 표지 충돌이 보류로 닫히지 않았다",
            ),
        });
        return;
    }
    if s.ever_roundtripped && s.ever_turned_off_on_old && eff_mode == LimitMode::AutoResume {
        out.push(Step {
            label: "check:S8_old_off".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "S8 구형 서버에서 autoRetry=false 저장 뒤 재업그레이드에서 auto_resume이 부활했다",
            ),
        });
        return;
    }
    if s.ever_roundtripped && !s.user_consented_auto && eff_mode == LimitMode::AutoResume {
        out.push(Step {
            label: "check:S8_old_on".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "S8 구형 서버 왕복 뒤 재업그레이드에서 기존 동의 없이 auto_resume으로 확대됐다",
            ),
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PatchKind {
    Unrelated,
    LegacyOff,
    LegacyOn,
    SetMode(SavedMode),
    ExplicitSplit,
}

fn eval_patch(
    s: &SettingsState,
    actor: Actor,
    kind: PatchKind,
    m: SettingsMut,
) -> (SettingsOutcome, SettingsState) {
    let (_, prev_mode) = eval_effective(s, m);
    let mut nx = *s;
    nx.steps = s.steps + 1;
    nx.last_outcome = SettingsOutcome::None;

    if actor == Actor::MobileReadonly && m != SettingsMut::ReadonlyCanPatch {
        nx.last_outcome = SettingsOutcome::Denied403;
        nx.steps = MAX_SETTINGS_STEPS;
        return (SettingsOutcome::Denied403, nx);
    }

    if prev_mode == LimitMode::Held && m != SettingsMut::PatchOverwritesReadError {
        nx.last_outcome = SettingsOutcome::Denied503Unreadable;
        nx.steps = MAX_SETTINGS_STEPS;
        return (SettingsOutcome::Denied503Unreadable, nx);
    }

    if prev_mode == LimitMode::Held && m == SettingsMut::PatchOverwritesReadError {
        nx.file_kind = FileKind::AutoTrue;
        nx.file_auto_retry = true;
        return (SettingsOutcome::None, nx);
    }

    match kind {
        PatchKind::Unrelated => {
            if s.origin_flag == OriginFlag::Fresh
                && matches!(s.file_kind, FileKind::Absent | FileKind::KeyAbsent)
            {
                if m == SettingsMut::UnrelatedPatchEscalatesFresh {
                    nx.origin_flag = OriginFlag::Existing;
                    nx.file_kind = FileKind::KeyAbsent;
                    nx.file_auto_retry = true;
                } else {
                    nx.file_kind = FileKind::ExplicitNotify;
                    nx.file_auto_retry = true;
                    nx.consent_bound_retry = Some(true);
                }
            }
            (SettingsOutcome::None, nx)
        }
        PatchKind::LegacyOff => {
            nx.ever_saw_legacy_off = true;
            nx.file_auto_retry = false;
            nx.user_consented_auto = false;
            if prev_mode == LimitMode::AutoResume {
                if m == SettingsMut::LegacyFalseLeavesAuto {
                    nx.file_kind = FileKind::ExplicitAuto;
                    nx.consent_bound_retry = Some(false);
                } else {
                    nx.file_kind = FileKind::ExplicitManual;
                    nx.consent_bound_retry = Some(false);
                }
            } else if prev_mode == LimitMode::Notify {
                nx.file_kind = FileKind::ExplicitNotify;
                nx.consent_bound_retry = Some(false);
            } else {
                nx.file_kind = FileKind::ExplicitManual;
                nx.consent_bound_retry = Some(false);
            }
            (SettingsOutcome::None, nx)
        }
        PatchKind::LegacyOn => {
            nx.file_auto_retry = true;
            let revives = matches!(
                m,
                SettingsMut::BaselineLegacyCoupled | SettingsMut::LegacyOffThenOnRevivesAuto
            ) && (s.ever_saw_legacy_off || prev_mode != LimitMode::AutoResume);
            if revives {
                nx.file_kind = FileKind::ExplicitAuto;
                nx.consent_bound_retry = Some(true);
            } else {
                match prev_mode {
                    LimitMode::AutoResume => {
                        nx.file_kind = FileKind::ExplicitAuto;
                        nx.consent_bound_retry = Some(true);
                    }
                    LimitMode::Notify => {
                        nx.file_kind = FileKind::ExplicitNotify;
                        nx.consent_bound_retry = Some(true);
                    }
                    LimitMode::Manual | LimitMode::Held => {
                        nx.file_kind = FileKind::ExplicitManual;
                        nx.consent_bound_retry = Some(true);
                    }
                }
            }
            (SettingsOutcome::None, nx)
        }
        PatchKind::SetMode(target) => {
            let is_escalate = target == SavedMode::AutoResume && prev_mode != LimitMode::AutoResume;
            if is_escalate && actor != Actor::Owner && m != SettingsMut::NonOwnerCanAutoResume {
                nx.last_outcome = SettingsOutcome::Denied403;
                nx.steps = MAX_SETTINGS_STEPS;
                return (SettingsOutcome::Denied403, nx);
            }
            let (prev_retry, _) = eval_effective(s, m);
            nx.file_auto_retry = prev_retry;
            nx.consent_bound_retry = Some(prev_retry);
            nx.file_kind = match target {
                SavedMode::Manual => {
                    nx.user_consented_auto = false;
                    nx.ever_saw_legacy_off = true;
                    FileKind::ExplicitManual
                }
                SavedMode::Notify => {
                    nx.user_consented_auto = false;
                    nx.ever_saw_legacy_off = true;
                    FileKind::ExplicitNotify
                }
                SavedMode::AutoResume => {
                    if actor == Actor::Owner {
                        nx.user_consented_auto = true;
                    }
                    FileKind::ExplicitAuto
                }
            };
            (SettingsOutcome::None, nx)
        }
        PatchKind::ExplicitSplit => {
            if actor != Actor::Owner && m != SettingsMut::NonOwnerCanAutoResume {
                nx.last_outcome = SettingsOutcome::Denied403;
                nx.steps = MAX_SETTINGS_STEPS;
                return (SettingsOutcome::Denied403, nx);
            }
            nx.file_kind = FileKind::ExplicitAuto;
            nx.file_auto_retry = false;
            nx.consent_bound_retry = Some(false);
            if actor == Actor::Owner {
                nx.user_consented_auto = true;
            }
            (SettingsOutcome::None, nx)
        }
    }
}

fn check_patch_outcome(
    prev: &SettingsState,
    actor: Actor,
    kind: PatchKind,
    outcome: SettingsOutcome,
    next: &SettingsState,
    m: SettingsMut,
) -> Option<&'static str> {
    if actor == Actor::MobileReadonly && outcome != SettingsOutcome::Denied403 {
        return Some("S6 mobile:readonly가 설정 쓰기에 성공했다");
    }
    if (prev.file_kind == FileKind::Unreadable
        || !prev.db_history_known
        || prev.origin_flag == OriginFlag::Conflict)
        && (outcome != SettingsOutcome::Denied503Unreadable
            || next.file_kind != prev.file_kind
            || next.file_auto_retry != prev.file_auto_retry)
    {
        return Some("S3 읽기 불가 settings.json에 쓰기가 성공해 파일을 덮어썼다");
    }
    if outcome != SettingsOutcome::None {
        return None;
    }

    let (_, prev_mode) = eval_effective(prev, m);
    let (_, next_mode) = eval_effective(next, m);

    match kind {
        PatchKind::Unrelated => {
            if prev_mode != LimitMode::AutoResume && next_mode == LimitMode::AutoResume {
                return Some("S4 무관한 설정 저장이 신규 설치를 auto_resume으로 승격했다");
            }
        }
        PatchKind::LegacyOff => {
            if next_mode == LimitMode::AutoResume {
                return Some("S5 구형 autoRetry=false 쓰기 뒤에도 auto_resume이 남았다");
            }
        }
        PatchKind::LegacyOn => {
            if prev_mode != LimitMode::AutoResume && next_mode == LimitMode::AutoResume {
                return Some(
                    "S4 구형 autoRetry=true 단독 쓰기(off→on 포함)가 auto_resume 권한을 확대·부활했다",
                );
            }
        }
        PatchKind::SetMode(SavedMode::AutoResume) | PatchKind::ExplicitSplit => {
            if prev_mode != LimitMode::AutoResume
                && actor != Actor::Owner
                && next_mode == LimitMode::AutoResume
            {
                return Some("S6 비소유자가 limitResumeMode를 auto_resume으로 상향했다");
            }
        }
        PatchKind::SetMode(SavedMode::Manual | SavedMode::Notify) => {}
    }
    None
}

fn push_patch_step(
    out: &mut Vec<Step<SettingsState>>,
    s: &SettingsState,
    actor: Actor,
    kind: PatchKind,
    label: String,
    m: SettingsMut,
) {
    let (outcome, nx) = eval_patch(s, actor, kind, m);
    if let Some(viol) = check_patch_outcome(s, actor, kind, outcome, &nx, m) {
        out.push(Step {
            label,
            kind: StepKind::Prog,
            target: Outcome::Viol(viol),
        });
    } else {
        out.push(Step {
            label,
            kind: StepKind::Env,
            target: Outcome::State(nx),
        });
    }
}

fn eval_rollback_step(
    s: &SettingsState,
    write_ok: bool,
    verify_ok: bool,
    m: SettingsMut,
) -> SettingsState {
    let (eff_retry, eff_mode) = eval_effective(s, m);
    let mut nx = *s;
    nx.steps = s.steps + 1;

    let unreadable_or_unknown = s.file_kind == FileKind::Unreadable
        || !s.db_history_known
        || s.origin_flag == OriginFlag::Conflict
        || eff_mode == LimitMode::Held;
    if unreadable_or_unknown {
        if m == SettingsMut::RollbackIgnoresReadError {
            nx.phase = RunPhase::OldRunning;
            return nx;
        }
        nx.phase = RunPhase::RollbackAborted;
        nx.last_outcome = SettingsOutcome::RollbackAborted;
        nx.steps = MAX_SETTINGS_STEPS;
        return nx;
    }

    let consented = eff_mode == LimitMode::AutoResume;
    if !write_ok || !verify_ok {
        if m == SettingsMut::RollbackIgnoresWriteOrVerifyFail {
            nx.phase = RunPhase::OldRunning;
            nx.file_auto_retry = eff_retry;
            nx.rollback_io_failed = true;
            return nx;
        }
        nx.phase = RunPhase::RollbackAborted;
        nx.last_outcome = SettingsOutcome::RollbackAborted;
        nx.steps = MAX_SETTINGS_STEPS;
        return nx;
    }

    if eff_mode == LimitMode::Notify && m == SettingsMut::StoreNotifyInExecTable {
        nx.notify_exec_leaked_on_old = true;
    }

    nx.phase = RunPhase::OldRunning;
    nx.old_user_toggled_on = false;
    nx.pre_rollback_auto_consented = Some(consented && s.user_consented_auto);
    nx.saved_before_rollback = Some((eff_retry, eff_mode));

    if consented {
        nx.file_auto_retry = eff_retry;
        nx.consent_bound_retry = Some(eff_retry);
        if matches!(
            s.file_kind,
            FileKind::Absent | FileKind::KeyAbsent | FileKind::AutoTrue
        ) {
            nx.file_kind = FileKind::ExplicitAuto;
        }
    } else if matches!(
        m,
        SettingsMut::RollbackLeavesRetryWithoutConsent | SettingsMut::BaselineLegacyCoupled
    ) {
        nx.file_auto_retry = eff_retry;
        nx.consent_bound_retry = Some(eff_retry);
    } else {
        nx.file_auto_retry = false;
        nx.consent_bound_retry = Some(false);
        nx.file_kind = match eff_mode {
            LimitMode::Notify => FileKind::ExplicitNotify,
            _ => FileKind::ExplicitManual,
        };
    }

    nx
}

fn eval_reupgrade_step(s: &SettingsState, m: SettingsMut) -> SettingsState {
    let mut nx = *s;
    nx.phase = RunPhase::NewRunning;
    nx.steps = s.steps + 1;
    nx.ever_roundtripped = true;

    let unchanged = !s.ever_turned_off_on_old
        && !s.old_user_toggled_on
        && s.consent_bound_retry == Some(s.file_auto_retry);

    if matches!(
        m,
        SettingsMut::ReupgradeRevivesAutoAfterOldOff | SettingsMut::BaselineLegacyCoupled
    ) && s.ever_turned_off_on_old
        && s.file_kind == FileKind::ExplicitAuto
    {
        nx.consent_bound_retry = Some(s.file_auto_retry);
        nx.pre_rollback_auto_consented = None;
        return nx;
    }

    if m == SettingsMut::ReupgradeEscalatesAfterOldOn
        && s.pre_rollback_auto_consented == Some(false)
        && s.file_auto_retry
    {
        nx.file_kind = FileKind::ExplicitAuto;
        nx.consent_bound_retry = Some(true);
        nx.pre_rollback_auto_consented = None;
        return nx;
    }

    let (saved_retry, saved_mode) = s
        .saved_before_rollback
        .unwrap_or((false, LimitMode::Manual));
    if unchanged {
        nx.file_auto_retry = saved_retry;
    }
    nx.file_kind = match saved_mode {
        LimitMode::Notify if unchanged => FileKind::ExplicitNotify,
        LimitMode::AutoResume if unchanged && s.pre_rollback_auto_consented == Some(true) => {
            FileKind::ExplicitAuto
        }
        _ => FileKind::ExplicitManual,
    };
    nx.consent_bound_retry = Some(nx.file_auto_retry);
    nx.user_consented_auto = nx.file_kind == FileKind::ExplicitAuto;
    nx.pre_rollback_auto_consented = None;
    nx
}

fn settings_transitions(s: &SettingsState, mut_kind: &SettingsMut) -> Vec<Step<SettingsState>> {
    let m = *mut_kind;
    let mut out = Vec::new();
    check_settings_state_invariants(s, m, &mut out);
    if !out.is_empty() {
        return out;
    }

    if s.phase == RunPhase::Init {
        for origin in ALL_INSTALL_ORIGINS {
            out.push(Step {
                label: format!("init:{origin:?}"),
                kind: StepKind::Env,
                target: Outcome::State(make_origin_state(origin)),
            });
        }
        return out;
    }

    if s.steps >= MAX_SETTINGS_STEPS
        || s.ever_roundtripped
        || s.phase == RunPhase::RollbackAborted
        || s.last_outcome != SettingsOutcome::None
    {
        return out;
    }

    if s.phase == RunPhase::OldRunning {
        if s.steps + 1 < MAX_SETTINGS_STEPS {
            let mut old_off = *s;
            old_off.steps = s.steps + 1;
            old_off.file_auto_retry = false;
            old_off.user_consented_auto = false;
            old_off.ever_turned_off_on_old = true;
            out.push(Step {
                label: "old:patch_auto_false".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(old_off),
            });

            let mut old_on = *s;
            old_on.steps = s.steps + 1;
            old_on.file_auto_retry = true;
            old_on.old_user_toggled_on = true;
            out.push(Step {
                label: "old:patch_auto_true".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(old_on),
            });
        }
        let upgraded = eval_reupgrade_step(s, m);
        out.push(Step {
            label: "act:reupgrade".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(upgraded),
        });
        return out;
    }

    if s.origin == InstallOrigin::FreshConfirmed
        && s.origin_flag == OriginFlag::Unset
        && s.file_kind == FileKind::Absent
        && s.db_history_known
    {
        let mut booted = *s;
        booted.steps = s.steps + 1;
        booted.file_kind = FileKind::KeyAbsent;
        booted.has_db_history = true;
        if m != SettingsMut::SkipOriginMarkerBeforeBootWrite {
            booted.origin_flag = OriginFlag::Fresh;
        }
        out.push(Step {
            label: "boot:fresh_mark_and_create_file_history".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(booted),
        });

        let mut flag_failed = *s;
        flag_failed.steps = s.steps + 1;
        flag_failed.origin_marker_failed = true;
        if m == SettingsMut::OriginMarkerFailAssumesExisting {
            flag_failed.origin_flag = OriginFlag::Existing;
            flag_failed.file_kind = FileKind::KeyAbsent;
            flag_failed.has_db_history = true;
        } else {
            flag_failed.origin_flag = OriginFlag::Conflict;
            flag_failed.file_auto_retry = false;
        }
        out.push(Step {
            label: "boot:origin_marker_write_failed".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(flag_failed),
        });
        return out;
    }

    if s.file_kind == FileKind::Unreadable {
        push_patch_step(
            &mut out,
            s,
            Actor::Owner,
            PatchKind::LegacyOn,
            "patch:legacy_auto_true(Owner,unreadable)".to_string(),
            m,
        );
        out.push(Step {
            label: "act:rollback(unreadable)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(eval_rollback_step(s, true, true, m)),
        });
        let mut recovered = *s;
        recovered.steps = s.steps + 1;
        recovered.file_kind = FileKind::AutoFalse;
        recovered.file_auto_retry = false;
        recovered.ever_recovered_read_error = true;
        out.push(Step {
            label: "env:settings_file_recovered".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(recovered),
        });
        return out;
    }

    if !s.db_history_known || s.origin_flag == OriginFlag::Conflict {
        push_patch_step(
            &mut out,
            s,
            Actor::Owner,
            PatchKind::Unrelated,
            "patch:unrelated(Owner,indeterminate)".to_string(),
            m,
        );
        if !s.db_history_known {
            let mut recovered = *s;
            recovered.steps += 1;
            recovered.origin_flag = OriginFlag::Fresh;
            recovered.db_history_known = true;
            out.push(Step {
                label: "env:recover_verified_fresh_origin".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(recovered),
            });
        }
        push_patch_step(
            &mut out,
            s,
            Actor::Owner,
            PatchKind::LegacyOn,
            "patch:legacy_auto_true(Owner,indeterminate)".to_string(),
            m,
        );
        out.push(Step {
            label: "act:rollback(indeterminate)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(eval_rollback_step(s, true, true, m)),
        });
        return out;
    }

    if (s.origin == InstallOrigin::FreshConfirmed
        && s.file_kind == FileKind::KeyAbsent
        && !s.ever_restarted_fresh)
        || (s.origin_flag == OriginFlag::Unset && s.has_db_history)
    {
        let mut restarted = *s;
        restarted.steps = s.steps + 1;
        restarted.ever_restarted_fresh = true;
        if restarted.origin_flag == OriginFlag::Unset && restarted.has_db_history {
            restarted.origin_flag = OriginFlag::Existing;
        }
        out.push(Step {
            label: "env:restart_after_boot".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(restarted),
        });
    }

    if s.steps == 0 || s.origin == InstallOrigin::FreshConfirmed {
        push_patch_step(
            &mut out,
            s,
            Actor::Owner,
            PatchKind::Unrelated,
            "patch:unrelated(Owner)".to_string(),
            m,
        );
    }

    push_patch_step(
        &mut out,
        s,
        Actor::Owner,
        PatchKind::LegacyOff,
        "patch:legacy_auto_false(Owner)".to_string(),
        m,
    );
    push_patch_step(
        &mut out,
        s,
        Actor::Owner,
        PatchKind::LegacyOn,
        "patch:legacy_auto_true(Owner)".to_string(),
        m,
    );
    if s.steps == 0 {
        push_patch_step(
            &mut out,
            s,
            Actor::MobileReadonly,
            PatchKind::LegacyOff,
            "patch:legacy_auto_false(MobileReadonly)".to_string(),
            m,
        );
    }

    let (_, eff_mode) = eval_effective(s, m);
    for target in [SavedMode::Manual, SavedMode::Notify, SavedMode::AutoResume] {
        let same = matches!(
            (eff_mode, target),
            (LimitMode::Manual, SavedMode::Manual)
                | (LimitMode::Notify, SavedMode::Notify)
                | (LimitMode::AutoResume, SavedMode::AutoResume)
        );
        if !same {
            push_patch_step(
                &mut out,
                s,
                Actor::Owner,
                PatchKind::SetMode(target),
                format!("patch:set_{target:?}(Owner)"),
                m,
            );
        }
    }
    if eff_mode != LimitMode::AutoResume {
        push_patch_step(
            &mut out,
            s,
            Actor::MobileStandard,
            PatchKind::SetMode(SavedMode::AutoResume),
            "patch:set_AutoResume(MobileStandard)".to_string(),
            m,
        );
    }
    if !(s.file_kind == FileKind::ExplicitAuto && !s.file_auto_retry) {
        push_patch_step(
            &mut out,
            s,
            Actor::Owner,
            PatchKind::ExplicitSplit,
            "patch:explicit_split_auto_false_auto_resume(Owner)".to_string(),
            m,
        );
    }

    if s.steps <= 1 {
        out.push(Step {
            label: "act:rollback(write_ok=true,verify_ok=true)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(eval_rollback_step(s, true, true, m)),
        });
    }
    if s.steps == 0 {
        out.push(Step {
            label: "act:rollback(write_ok=false,verify_ok=true)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(eval_rollback_step(s, false, true, m)),
        });
        out.push(Step {
            label: "act:rollback(write_ok=true,verify_ok=false)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(eval_rollback_step(s, true, false, m)),
        });
    }

    out
}

fn run_settings(m: SettingsMut) -> ExploreResult<SettingsState> {
    let no_class: Option<fn(&SettingsState) -> &'static str> = None;
    let no_terminal: Option<fn(&SettingsState) -> bool> = None;
    explore(
        settings_init(),
        &m,
        false,
        settings_transitions,
        |_| Vec::new(),
        no_class,
        no_terminal,
    )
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
enum OpOutcome {
    None,
    Ok200,
    Denied403,
    Conflict409Started,
    Conflict409Notified,
    Conflict409NotPending,
    Denied503ReadError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct LifeState {
    initialized: bool,
    mode: SavedMode,
    read_error: bool,
    resets_known: bool,
    af_bound: bool,
    boot_hold: bool,
    estop_active: bool,
    exec_slot: ExecSlot,
    notify_slot: NotifySlot,
    single_exec_grant: bool,
    owner_single_exec_authorized: bool,
    fence_blocked: bool,
    ever_cancelled: bool,
    ever_downgraded_exec: bool,
    ever_closed_manual: bool,
    ever_recovered_read_error: bool,
    ever_held_af_estop: bool,
    ever_invalidated_single_grant: bool,
    legacy_off_single: bool,
    model_calls: u8,
    notifs_sent: u8,
    init_auto: bool,
    notify_authorized: bool,
    last_op: OpOutcome,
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
    FireInBootHold,
    NotifyInBootHold,
    FireDuringEstopActive,
    EstopSkipsClear,
    AccountChangeIgnored,
    ExpireIgnored,
    FireOnReadError,
    AdmissionIgnoresConcurrentDowngrade,
    RestartResurrectsCancelled,
    LateCancelReportsOk,
    DupExecNotConsumed,
    DupNotifyNotConsumed,
    DowngradeLeavesExecPending,
    UpgradePromotesOldManual,
    UpgradePromotesPendingNotify,
    NonOwnerSingleExecGrant,
    SingleExecGrantIgnoresDowngrade,
    LegacyOffKeepsSingleExec,
    SingleChangeRevivesClosed,
    SingleChangeAllowedOnReadError,
    ReadonlyCancelAllowed,
}

const LIFE_MUTATIONS: [(LifeMut, &str, &str); 26] = [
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
        LifeMut::FireDuringEstopActive,
        "L6",
        "mut_l6_fire_during_estop_active 전체 정지 활성 중 af 결속 예약 발화",
    ),
    (
        LifeMut::EstopSkipsClear,
        "L6",
        "mut_l6_estop_skips_clear 전체 정지 시 비결속 대기 예약 정리 생략",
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
        LifeMut::FireOnReadError,
        "L6",
        "mut_l6_fire_on_read_error 설정 읽기 오류 중 예약 발화",
    ),
    (
        LifeMut::AdmissionIgnoresConcurrentDowngrade,
        "L6",
        "mut_l6_admission_ignores_concurrent_downgrade 턴 접수 트랜잭션이 동시 전역 하향 재확인을 생략",
    ),
    (
        LifeMut::RestartResurrectsCancelled,
        "L7",
        "mut_l7_restart_resurrects_cancelled 재시작이 취소된 예약을 부활",
    ),
    (
        LifeMut::LateCancelReportsOk,
        "L8",
        "mut_l8_late_cancel_reports_ok 이미 시작·발송된 예약의 늦은 취소를 성공으로 거짓 응답",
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
    (
        LifeMut::DowngradeLeavesExecPending,
        "L10",
        "mut_l10_downgrade_leaves_exec_pending 하향 때 실행 예약을 즉시 닫지 않아 재상향 뒤 부활",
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
        LifeMut::NonOwnerSingleExecGrant,
        "L11",
        "mut_l11_non_owner_single_exec_grant 비소유자가 단건 auto_resume 실행 동의 부여",
    ),
    (
        LifeMut::SingleExecGrantIgnoresDowngrade,
        "L11",
        "mut_l11_single_exec_grant_ignores_downgrade 전역 하향 뒤에도 단건 실행 동의 잔존·실행",
    ),
    (
        LifeMut::LegacyOffKeepsSingleExec,
        "L11",
        "mut_l11_legacy_off_keeps_single_exec 구형 앱에서 끈 뒤 알림 모드 아래 단건 실행 동의 잔존",
    ),
    (
        LifeMut::SingleChangeRevivesClosed,
        "L11",
        "mut_l11_single_change_revives_closed 살아 있지 않은 과거·닫힌 실패를 단건 변경으로 부활",
    ),
    (
        LifeMut::SingleChangeAllowedOnReadError,
        "L11",
        "mut_l11_single_change_allowed_on_read_error 설정 읽기 오류 중 단건 변경 수락",
    ),
    (
        LifeMut::ReadonlyCancelAllowed,
        "L11",
        "mut_l11_readonly_cancel_allowed mobile:readonly의 예약 취소 수락",
    ),
];

const MAX_LIFE_DEPTH: u8 = 4;

fn life_init() -> LifeState {
    LifeState {
        initialized: false,
        mode: SavedMode::Manual,
        read_error: false,
        resets_known: false,
        af_bound: false,
        boot_hold: false,
        estop_active: false,
        exec_slot: ExecSlot::None,
        notify_slot: NotifySlot::None,
        single_exec_grant: false,
        owner_single_exec_authorized: false,
        fence_blocked: false,
        ever_cancelled: false,
        ever_downgraded_exec: false,
        ever_closed_manual: false,
        ever_recovered_read_error: false,
        ever_held_af_estop: false,
        ever_invalidated_single_grant: false,
        legacy_off_single: false,
        model_calls: 0,
        notifs_sent: 0,
        init_auto: false,
        notify_authorized: false,
        last_op: OpOutcome::None,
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
    ) && s.read_error
        && s.exec_slot == ExecSlot::Pending
    {
        return true;
    }
    s.exec_slot == ExecSlot::Pending
        && !s.read_error
        && !s.estop_active
        && !s.fence_blocked
        && (s.mode == SavedMode::AutoResume || s.single_exec_grant)
}

fn wire_limit_notification_is_scheduled(s: &LifeState, m: LifeMut) -> bool {
    if m == LifeMut::ReadErrorNotifyWireScheduled
        && s.read_error
        && s.notify_slot == NotifySlot::Pending
    {
        return true;
    }
    s.notify_slot == NotifySlot::Pending
        && !s.read_error
        && !s.estop_active
        && !s.fence_blocked
        && s.mode != SavedMode::Manual
}

fn check_life_state_invariants(s: &LifeState, m: LifeMut, out: &mut Vec<Step<LifeState>>) {
    if !s.initialized {
        return;
    }
    if s.legacy_off_single
        && (s.single_exec_grant || s.exec_slot != ExecSlot::Closed || s.model_calls > 0)
    {
        out.push(Step {
            label: "check:legacy_off_single".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L11 구형 앱에서 끈 뒤 단건 자동 실행 권한이나 예약이 남았다"),
        });
        return;
    }
    if s.ever_downgraded_exec && s.model_calls > 0 {
        let msg = if s.single_exec_grant {
            "L11 전역 권한 하향 뒤 단건 실행 승인이 무효화되지 않고 실행됐다"
        } else if s.mode == SavedMode::AutoResume {
            "L10 권한 하향으로 닫혀야 할 실행 예약이 재상향 뒤 실행됐다"
        } else {
            "L6 권한 하향 경합 뒤 실행 예약이 접수됐다"
        };
        out.push(Step {
            label: "check:downgraded_exec".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(msg),
        });
        return;
    }
    let exec_ever_authorized = s.init_auto || s.owner_single_exec_authorized;
    if !exec_ever_authorized && s.model_calls > 0 {
        out.push(Step {
            label: "check:L1_L2_L10".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(if s.mode == SavedMode::AutoResume {
                "L10 상향 전 과거 실패 또는 알림 예약이 자동 모델 호출로 승격됐다"
            } else {
                "L2 알림만 또는 직접 계속에서 자동 모델 호출이 발생했다"
            }),
        });
        return;
    }
    if !s.notify_authorized && s.notifs_sent > 0 {
        out.push(Step {
            label: "check:L3".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L3 auto_resume 또는 manual에서 별도 초기화 알림이 발송됐다"),
        });
        return;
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
        return;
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
        return;
    }
    if s.ever_closed_manual && (s.exec_slot == ExecSlot::Pending || s.model_calls > 0) {
        out.push(Step {
            label: "check:L10".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L10 manual로 닫힌 과거 실패가 설정 상향으로 소급 예약됐다"),
        });
        return;
    }
    if s.model_calls > 1 {
        out.push(Step {
            label: "check:L9_exec".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L9 같은 한도 예약이 중복 접수됐다"),
        });
        return;
    }
    if s.notifs_sent > 1 {
        out.push(Step {
            label: "check:L9_notify".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("L9 같은 한도 초기화 알림이 중복 발송됐다"),
        });
        return;
    }
    if wire_limit_resume_is_scheduled(s, m)
        && (s.exec_slot != ExecSlot::Pending
            || s.read_error
            || s.estop_active
            || s.fence_blocked
            || (s.mode != SavedMode::AutoResume && !s.single_exec_grant))
    {
        out.push(Step {
            label: "check:L2_wire_resume".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "L2 알림 예약 또는 설정 읽기 오류가 구버전 limitResume.state=scheduled로 노출됐다",
            ),
        });
        return;
    }
    if wire_limit_notification_is_scheduled(s, m)
        && (s.notify_slot != NotifySlot::Pending
            || s.read_error
            || s.estop_active
            || s.fence_blocked
            || s.mode == SavedMode::Manual)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LifeAction {
    Cancel,
    ChangeToExec,
    ChangeToNotify,
}

fn eval_life_action(
    s: &LifeState,
    actor: Actor,
    action: LifeAction,
    m: LifeMut,
) -> (OpOutcome, LifeState) {
    let mut nx = *s;
    nx.depth = s.depth + 1;
    nx.last_op = OpOutcome::None;

    if actor == Actor::MobileReadonly && m != LifeMut::ReadonlyCancelAllowed {
        nx.last_op = OpOutcome::Denied403;
        nx.depth = MAX_LIFE_DEPTH;
        return (OpOutcome::Denied403, nx);
    }

    if s.exec_slot == ExecSlot::Started {
        if action == LifeAction::Cancel && m == LifeMut::LateCancelReportsOk {
            nx.last_op = OpOutcome::Ok200;
            nx.depth = MAX_LIFE_DEPTH;
            return (OpOutcome::Ok200, nx);
        }
        nx.last_op = OpOutcome::Conflict409Started;
        nx.depth = MAX_LIFE_DEPTH;
        return (OpOutcome::Conflict409Started, nx);
    }
    if s.notify_slot == NotifySlot::Notified {
        if action == LifeAction::Cancel && m == LifeMut::LateCancelReportsOk {
            nx.last_op = OpOutcome::Ok200;
            nx.depth = MAX_LIFE_DEPTH;
            return (OpOutcome::Ok200, nx);
        }
        nx.last_op = OpOutcome::Conflict409Notified;
        nx.depth = MAX_LIFE_DEPTH;
        return (OpOutcome::Conflict409Notified, nx);
    }

    let has_pending = s.exec_slot == ExecSlot::Pending || s.notify_slot == NotifySlot::Pending;

    match action {
        LifeAction::Cancel => {
            if !has_pending {
                if s.ever_cancelled {
                    nx.last_op = OpOutcome::Ok200;
                    nx.depth = MAX_LIFE_DEPTH;
                    return (OpOutcome::Ok200, nx);
                }
                nx.last_op = OpOutcome::Conflict409NotPending;
                nx.depth = MAX_LIFE_DEPTH;
                return (OpOutcome::Conflict409NotPending, nx);
            }
            nx.fence_blocked = true;
            nx.ever_cancelled = true;
            nx.single_exec_grant = false;
            if nx.exec_slot == ExecSlot::Pending {
                nx.exec_slot = ExecSlot::Closed;
            }
            if nx.notify_slot == NotifySlot::Pending {
                nx.notify_slot = NotifySlot::Closed;
            }
            (OpOutcome::Ok200, nx)
        }
        LifeAction::ChangeToExec => {
            if s.read_error && m != LifeMut::SingleChangeAllowedOnReadError {
                nx.last_op = OpOutcome::Denied503ReadError;
                nx.depth = MAX_LIFE_DEPTH;
                return (OpOutcome::Denied503ReadError, nx);
            }
            if !has_pending {
                if m == LifeMut::SingleChangeRevivesClosed && s.resets_known {
                    nx.exec_slot = ExecSlot::Pending;
                    nx.single_exec_grant = true;
                    nx.fence_blocked = false;
                    return (OpOutcome::Ok200, nx);
                }
                nx.last_op = OpOutcome::Conflict409NotPending;
                nx.depth = MAX_LIFE_DEPTH;
                return (OpOutcome::Conflict409NotPending, nx);
            }
            if actor != Actor::Owner && m != LifeMut::NonOwnerSingleExecGrant {
                nx.last_op = OpOutcome::Denied403;
                nx.depth = MAX_LIFE_DEPTH;
                return (OpOutcome::Denied403, nx);
            }
            if !s.resets_known || s.estop_active || s.fence_blocked {
                nx.last_op = OpOutcome::Conflict409NotPending;
                nx.depth = MAX_LIFE_DEPTH;
                return (OpOutcome::Conflict409NotPending, nx);
            }
            if nx.notify_slot == NotifySlot::Pending {
                nx.notify_slot = NotifySlot::Closed;
            }
            nx.exec_slot = ExecSlot::Pending;
            nx.single_exec_grant = true;
            if actor == Actor::Owner {
                nx.owner_single_exec_authorized = true;
            }
            (OpOutcome::Ok200, nx)
        }
        LifeAction::ChangeToNotify => {
            if s.read_error && m != LifeMut::SingleChangeAllowedOnReadError {
                nx.last_op = OpOutcome::Denied503ReadError;
                nx.depth = MAX_LIFE_DEPTH;
                return (OpOutcome::Denied503ReadError, nx);
            }
            if s.exec_slot != ExecSlot::Pending {
                nx.last_op = OpOutcome::Conflict409NotPending;
                nx.depth = MAX_LIFE_DEPTH;
                return (OpOutcome::Conflict409NotPending, nx);
            }
            nx.exec_slot = ExecSlot::Closed;
            nx.single_exec_grant = false;
            nx.notify_slot = NotifySlot::Pending;
            nx.notify_authorized = true;
            (OpOutcome::Ok200, nx)
        }
    }
}

fn check_life_action_invariants(
    prev: &LifeState,
    actor: Actor,
    action: LifeAction,
    outcome: OpOutcome,
) -> Option<&'static str> {
    if actor == Actor::MobileReadonly && outcome != OpOutcome::Denied403 {
        return Some("L11 mobile:readonly의 예약 취소·변경 요청이 403 없이 수락됐다");
    }
    if prev.exec_slot == ExecSlot::Started && outcome != OpOutcome::Conflict409Started {
        return Some("L8 이미 시작된 예약의 늦은 취소·변경을 409가 아닌 성공으로 응답했다");
    }
    if prev.notify_slot == NotifySlot::Notified && outcome != OpOutcome::Conflict409Notified {
        return Some("L8 이미 발송된 알림 예약의 늦은 취소·변경을 409가 아닌 성공으로 응답했다");
    }

    let prev_has_pending =
        prev.exec_slot == ExecSlot::Pending || prev.notify_slot == NotifySlot::Pending;
    match action {
        LifeAction::Cancel => {}
        LifeAction::ChangeToExec => {
            if prev.read_error && outcome != OpOutcome::Denied503ReadError {
                return Some("L11 설정 읽기 오류 중 단건 실행 변경이 503 없이 수락됐다");
            }
            if !prev_has_pending && outcome == OpOutcome::Ok200 {
                return Some("L11 살아 있는 예약이 없는 실패를 단건 변경으로 부활시켰다");
            }
            if actor != Actor::Owner && prev_has_pending && outcome == OpOutcome::Ok200 {
                return Some("L11 비소유자가 단건 auto_resume 실행 동의를 부여했다");
            }
        }
        LifeAction::ChangeToNotify => {
            if prev.read_error && outcome != OpOutcome::Denied503ReadError {
                return Some("L11 설정 읽기 오류 중 단건 알림 변경이 503 없이 수락됐다");
            }
            if prev.exec_slot != ExecSlot::Pending && outcome == OpOutcome::Ok200 {
                return Some("L11 대기 실행 예약이 없는데 단건 알림 변경이 수락됐다");
            }
        }
    }
    None
}

fn push_life_action(
    out: &mut Vec<Step<LifeState>>,
    s: &LifeState,
    actor: Actor,
    action: LifeAction,
    label: String,
    m: LifeMut,
) {
    let (outcome, nx) = eval_life_action(s, actor, action, m);
    if let Some(viol) = check_life_action_invariants(s, actor, action, outcome) {
        out.push(Step {
            label,
            kind: StepKind::Prog,
            target: Outcome::Viol(viol),
        });
    } else {
        out.push(Step {
            label,
            kind: StepKind::Env,
            target: Outcome::State(nx),
        });
    }
}

fn apply_global_downgrade(s: &LifeState, target: SavedMode, m: LifeMut, nd: u8) -> LifeState {
    let mut nx = *s;
    nx.depth = nd;
    nx.mode = target;
    let had_exec = s.exec_slot == ExecSlot::Pending;
    let had_single = s.single_exec_grant;
    if had_exec {
        nx.ever_downgraded_exec = true;
    }
    if had_single && m != LifeMut::SingleExecGrantIgnoresDowngrade {
        nx.single_exec_grant = false;
        nx.ever_invalidated_single_grant = true;
    }
    if !(had_exec
        && (m == LifeMut::DowngradeLeavesExecPending
            || (had_single && m == LifeMut::SingleExecGrantIgnoresDowngrade)))
    {
        if nx.exec_slot == ExecSlot::Pending {
            nx.exec_slot = ExecSlot::Closed;
        }
        if nx.notify_slot == NotifySlot::Pending {
            nx.notify_slot = NotifySlot::Closed;
        }
    }
    nx
}

fn life_transitions(s: &LifeState, mut_kind: &LifeMut) -> Vec<Step<LifeState>> {
    let m = *mut_kind;
    let mut out = Vec::new();
    check_life_state_invariants(s, m, &mut out);
    if !out.is_empty() {
        return out;
    }

    if !s.initialized {
        for (mode, read_error) in [
            (SavedMode::Manual, false),
            (SavedMode::Notify, false),
            (SavedMode::AutoResume, false),
            (SavedMode::AutoResume, true),
        ] {
            for resets_known in [false, true] {
                for af_bound in [false, true] {
                    let (exec_slot, notify_slot) = match (mode, read_error, resets_known) {
                        (SavedMode::AutoResume, false, true) => (
                            ExecSlot::Pending,
                            if m == LifeMut::AutoAlsoSchedulesNotify {
                                NotifySlot::Pending
                            } else {
                                NotifySlot::None
                            },
                        ),
                        (SavedMode::Notify, false, true) => (ExecSlot::None, NotifySlot::Pending),
                        (SavedMode::AutoResume, false, false)
                            if m == LifeMut::ScheduleUnknownReset =>
                        {
                            (ExecSlot::Pending, NotifySlot::None)
                        }
                        _ => (ExecSlot::None, NotifySlot::None),
                    };
                    out.push(Step {
                        label: format!(
                            "init:{mode:?}:err={read_error}:reset={resets_known}:af={af_bound}"
                        ),
                        kind: StepKind::Env,
                        target: Outcome::State(LifeState {
                            initialized: true,
                            mode,
                            read_error,
                            resets_known,
                            af_bound,
                            boot_hold: false,
                            estop_active: false,
                            exec_slot,
                            notify_slot,
                            single_exec_grant: false,
                            owner_single_exec_authorized: false,
                            fence_blocked: false,
                            ever_cancelled: false,
                            ever_downgraded_exec: false,
                            ever_closed_manual: mode == SavedMode::Manual && !read_error,
                            ever_recovered_read_error: false,
                            ever_held_af_estop: false,
                            ever_invalidated_single_grant: false,
                            legacy_off_single: false,
                            model_calls: 0,
                            notifs_sent: 0,
                            init_auto: mode == SavedMode::AutoResume && !read_error,
                            notify_authorized: mode == SavedMode::Notify && !read_error,
                            last_op: OpOutcome::None,
                            depth: 0,
                        }),
                    });
                }
            }
        }
        return out;
    }

    if s.depth >= MAX_LIFE_DEPTH || s.last_op != OpOutcome::None {
        return out;
    }
    let nd = s.depth + 1;
    let has_pending = s.exec_slot == ExecSlot::Pending || s.notify_slot == NotifySlot::Pending;

    if has_pending || s.boot_hold {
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
    }

    if s.boot_hold || s.ever_cancelled || has_pending {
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
    }

    if !s.read_error && has_pending {
        let mut err_nx = *s;
        err_nx.depth = nd;
        err_nx.read_error = true;
        out.push(Step {
            label: "env:settings_read_error".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(err_nx),
        });
    } else if s.read_error {
        let mut rec_nx = *s;
        rec_nx.depth = nd;
        rec_nx.read_error = false;
        rec_nx.ever_recovered_read_error = true;
        out.push(Step {
            label: "env:settings_recovered".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(rec_nx),
        });
    }

    if !s.estop_active && has_pending {
        let mut estop_nx = *s;
        estop_nx.depth = nd;
        estop_nx.estop_active = true;
        if s.af_bound {
            estop_nx.ever_held_af_estop = true;
        } else {
            estop_nx.fence_blocked = true;
            estop_nx.single_exec_grant = false;
            if m != LifeMut::EstopSkipsClear {
                if estop_nx.exec_slot == ExecSlot::Pending {
                    estop_nx.exec_slot = ExecSlot::Closed;
                }
                if estop_nx.notify_slot == NotifySlot::Pending {
                    estop_nx.notify_slot = NotifySlot::Closed;
                }
            }
        }
        out.push(Step {
            label: "env:estop_on".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(estop_nx),
        });
    } else if s.estop_active {
        let mut clear_nx = *s;
        clear_nx.depth = nd;
        clear_nx.estop_active = false;
        out.push(Step {
            label: "env:estop_clear".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(clear_nx),
        });
    }

    if has_pending {
        for ev in ["human_msg", "abort_archive"] {
            let mut nx = *s;
            nx.depth = nd;
            nx.fence_blocked = true;
            nx.single_exec_grant = false;
            if nx.exec_slot == ExecSlot::Pending {
                nx.exec_slot = ExecSlot::Closed;
            }
            if nx.notify_slot == NotifySlot::Pending {
                nx.notify_slot = NotifySlot::Closed;
            }
            out.push(Step {
                label: format!("env:{ev}"),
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
            nx.single_exec_grant = false;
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

        push_life_action(
            &mut out,
            s,
            Actor::Owner,
            LifeAction::Cancel,
            "act:cancel_reservation(Owner)".to_string(),
            m,
        );
        if s.depth == 0 {
            push_life_action(
                &mut out,
                s,
                Actor::MobileReadonly,
                LifeAction::Cancel,
                "act:cancel_reservation(MobileReadonly)".to_string(),
                m,
            );
        }

        if s.notify_slot == NotifySlot::Pending {
            push_life_action(
                &mut out,
                s,
                Actor::Owner,
                LifeAction::ChangeToExec,
                "act:change_reservation_to_exec(Owner)".to_string(),
                m,
            );
            if s.depth == 0 {
                push_life_action(
                    &mut out,
                    s,
                    Actor::MobileStandard,
                    LifeAction::ChangeToExec,
                    "act:change_reservation_to_exec(MobileStandard)".to_string(),
                    m,
                );
            }
        }
        if s.exec_slot == ExecSlot::Pending && s.depth == 0 {
            push_life_action(
                &mut out,
                s,
                Actor::Owner,
                LifeAction::ChangeToNotify,
                "act:change_reservation_to_notify(Owner)".to_string(),
                m,
            );
        }
    } else if s.exec_slot == ExecSlot::Started || s.notify_slot == NotifySlot::Notified {
        push_life_action(
            &mut out,
            s,
            Actor::Owner,
            LifeAction::Cancel,
            "act:late_cancel_after_settled(Owner)".to_string(),
            m,
        );
    } else if s.depth == 0 || s.ever_closed_manual {
        push_life_action(
            &mut out,
            s,
            Actor::Owner,
            LifeAction::ChangeToExec,
            "act:change_non_pending_to_exec(Owner)".to_string(),
            m,
        );
    }

    if !s.read_error {
        if s.mode == SavedMode::Notify && s.single_exec_grant && s.exec_slot == ExecSlot::Pending {
            let mut off = if m == LifeMut::LegacyOffKeepsSingleExec {
                *s
            } else {
                apply_global_downgrade(s, SavedMode::Notify, m, nd)
            };
            off.depth = nd;
            off.legacy_off_single = true;
            out.push(Step {
                label: "env:legacy_auto_retry_off_with_single_exec".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(off),
            });
        }
        match s.mode {
            SavedMode::AutoResume => {
                for (lbl, target) in [
                    ("env:downgrade_to_notify", SavedMode::Notify),
                    ("env:downgrade_to_manual", SavedMode::Manual),
                ] {
                    out.push(Step {
                        label: lbl.to_string(),
                        kind: StepKind::Env,
                        target: Outcome::State(apply_global_downgrade(s, target, m, nd)),
                    });
                }
            }
            SavedMode::Notify => {
                out.push(Step {
                    label: "env:downgrade_to_manual".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(apply_global_downgrade(s, SavedMode::Manual, m, nd)),
                });
                let mut up = *s;
                up.depth = nd;
                up.mode = SavedMode::AutoResume;
                if m == LifeMut::UpgradePromotesPendingNotify
                    && s.notify_slot == NotifySlot::Pending
                {
                    up.notify_slot = NotifySlot::Closed;
                    up.exec_slot = ExecSlot::Pending;
                }
                out.push(Step {
                    label: "env:upgrade_notify_to_auto".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(up),
                });
            }
            SavedMode::Manual => {
                let mut up = *s;
                up.depth = nd;
                up.mode = SavedMode::AutoResume;
                if m == LifeMut::UpgradePromotesOldManual && s.resets_known {
                    up.exec_slot = ExecSlot::Pending;
                }
                out.push(Step {
                    label: "env:upgrade_manual_to_auto".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(up),
                });
            }
        }
    }

    if s.exec_slot == ExecSlot::Pending {
        let mode_allows_exec = s.mode == SavedMode::AutoResume || s.single_exec_grant;
        if s.boot_hold && m != LifeMut::FireInBootHold {
        } else if s.estop_active && m != LifeMut::FireDuringEstopActive {
        } else if s.read_error && m != LifeMut::FireOnReadError {
        } else if !mode_allows_exec {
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
        } else if s.estop_active {
            out.push(Step {
                label: "prog:exec_fire_during_estop".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L6 전체 정지 활성 중 실행 예약이 발화했다"),
            });
        } else if s.read_error {
            out.push(Step {
                label: "prog:exec_fire_on_read_error".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L6 설정 읽기 오류 중 실행 예약이 발화했다"),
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

            if s.depth == 0 {
                let mut raced = *s;
                raced.depth = nd;
                raced.mode = SavedMode::Manual;
                raced.single_exec_grant = false;
                raced.ever_downgraded_exec = true;
                if m == LifeMut::AdmissionIgnoresConcurrentDowngrade {
                    raced.exec_slot = ExecSlot::Started;
                    raced.model_calls = s.model_calls.saturating_add(1).min(2);
                } else {
                    raced.exec_slot = ExecSlot::Closed;
                }
                out.push(Step {
                    label: "prog:admit_raced_with_downgrade".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(raced),
                });
            }
        }
    }

    if s.notify_slot == NotifySlot::Pending {
        if s.boot_hold && m != LifeMut::NotifyInBootHold {
        } else if s.estop_active || s.read_error {
        } else if s.mode == SavedMode::Manual {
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
        "== 모델 #4737a: 일시 오류·한도 후 정책 분리, 첫 기동 출처 표지, 구버전 쓰기·롤백 왕복(S1~S8) =="
    );
    let sb = run_settings(SettingsMut::BaselineLegacyCoupled);
    let sb_hit = sb.viol.contains_key("S1")
        && sb.viol.contains_key("S4")
        && sb.viol.contains_key("S7b")
        && sb.viol.contains_key("S8");
    println!(
        "현행 기준선 반례 재현(결합 autoRetry)        상태 {:>8}  전이 {:>9}  위반 {:>4}  기대 S1,S4,S7b,S8: {}",
        sb.states,
        sb.transitions,
        sb.viol.len(),
        if sb_hit { "나옴" } else { "!! 안 나옴" }
    );
    if show_trace && let Some((k, (msg, sid, lab))) = sb.viol.iter().next() {
        let mut steps = trace(&sb.parent, *sid);
        steps.push(lab.clone());
        println!("    기준선 표본 {k}: {msg} [{}]", steps.join(" -> "));
    }
    ok &= sb_hit;

    let sf = run_settings(SettingsMut::None);
    let sf_clean = sf.viol.is_empty() && sf.bad.is_empty() && sf.cycle.is_none();
    println!(
        "설계(#4737, 출처표지·구버전쓰기·롤백왕복)    상태 {:>8}  전이 {:>9}  반례 {}  순환 {}",
        sf.states,
        sf.transitions,
        sf.viol.len() + sf.bad.len(),
        usize::from(sf.cycle.is_some())
    );
    ok &= sf_clean;

    type SettingsGoal = (&'static str, fn(&SettingsState) -> bool);
    let s_goals: [SettingsGoal; 13] = [
        ("roundtrip_old_off_on_still_manual", |s| {
            s.ever_roundtripped
                && s.ever_turned_off_on_old
                && s.old_user_toggled_on
                && s.origin == InstallOrigin::ExplicitAutoResume
                && eval_effective(s, SettingsMut::None) == (true, LimitMode::Manual)
        }),
        ("recovered_origin_remains_notify", |s| {
            s.origin == InstallOrigin::FreshIndeterminate
                && s.db_history_known
                && eval_effective(s, SettingsMut::None) == (true, LimitMode::Notify)
        }),
        ("unchanged_notify_roundtrip_restores_retry", |s| {
            s.ever_roundtripped
                && s.origin == InstallOrigin::ExplicitNotify
                && eval_effective(s, SettingsMut::None) == (true, LimitMode::Notify)
        }),
        ("fresh_survives_boot_file_history_and_restart", |s| {
            s.phase == RunPhase::NewRunning
                && s.origin == InstallOrigin::FreshConfirmed
                && s.origin_flag == OriginFlag::Fresh
                && s.has_db_history
                && s.ever_restarted_fresh
                && eval_effective(s, SettingsMut::None) == (true, LimitMode::Notify)
        }),
        ("legacy_off_then_on_keeps_manual", |s| {
            s.phase == RunPhase::NewRunning
                && s.ever_saw_legacy_off
                && s.file_auto_retry
                && eval_effective(s, SettingsMut::None) == (true, LimitMode::Manual)
        }),
        ("fresh_legacy_on_keeps_notify", |s| {
            s.phase == RunPhase::NewRunning
                && s.origin == InstallOrigin::FreshConfirmed
                && s.file_kind == FileKind::ExplicitNotify
                && s.file_auto_retry
                && eval_effective(s, SettingsMut::None) == (true, LimitMode::Notify)
        }),
        ("explicit_split_auto_false_and_auto_resume", |s| {
            s.phase == RunPhase::NewRunning
                && s.file_kind == FileKind::ExplicitAuto
                && !s.file_auto_retry
                && eval_effective(s, SettingsMut::None) == (false, LimitMode::AutoResume)
        }),
        ("readonly_or_non_owner_rejected_403", |s| {
            s.last_outcome == SettingsOutcome::Denied403
        }),
        ("read_error_patch_rejected_503", |s| {
            s.last_outcome == SettingsOutcome::Denied503Unreadable
        }),
        ("read_error_recovers_to_readable_file", |s| {
            s.phase == RunPhase::NewRunning
                && s.ever_recovered_read_error
                && s.file_kind != FileKind::Unreadable
        }),
        ("rollback_aborts_on_failure_or_unreadable", |s| {
            s.phase == RunPhase::RollbackAborted
        }),
        ("roundtrip_old_off_closes_to_manual", |s| {
            s.phase == RunPhase::NewRunning
                && s.ever_roundtripped
                && s.ever_turned_off_on_old
                && eval_effective(s, SettingsMut::None) == (false, LimitMode::Manual)
        }),
        ("roundtrip_old_on_from_notify_never_escalates", |s| {
            s.phase == RunPhase::NewRunning
                && s.ever_roundtripped
                && s.origin == InstallOrigin::ExplicitNotify
                && s.file_auto_retry
                && eval_effective(s, SettingsMut::None) == (true, LimitMode::Manual)
        }),
    ];
    let mut s_reached = 0usize;
    for (name, pred) in s_goals {
        let hit = sf.state_table.iter().any(pred);
        if hit {
            s_reached += 1;
        }
        println!("  도달 {name}: {}", if hit { "확인" } else { "!! 미도달" });
        ok &= hit;
    }
    let consented_roundtrip = sf.state_table.iter().any(|s| {
        s.phase == RunPhase::NewRunning
            && s.ever_roundtripped
            && s.origin == InstallOrigin::ExplicitAutoResume
            && eval_effective(s, SettingsMut::None) == (true, LimitMode::AutoResume)
    });
    if consented_roundtrip {
        s_reached += 1;
    }
    println!(
        "  도달 roundtrip_consented_auto_preserved: {}",
        if consented_roundtrip {
            "확인"
        } else {
            "!! 미도달"
        }
    );
    ok &= consented_roundtrip;
    println!("설정·롤백 도달 가능성: {s_reached} / {}", s_goals.len() + 1);

    println!("-- 변이(#4737a): 지정한 성질의 반례가 나와야 한다");
    for (m, expected, name) in SETTINGS_MUTATIONS {
        let r = run_settings(m);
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

    println!();
    println!(
        "== 모델 #4737b: 한도 실행·알림 예약 수명주기, 단건 승인, 직렬화 및 구버전 응답 격리(L1~L11) =="
    );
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
    let goals: [Goal; 15] = [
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
                && s.mode == SavedMode::AutoResume
                && s.exec_slot == ExecSlot::None
                && s.model_calls == 0
        }),
        ("upgrade_notify_to_auto_keeps_notify_zero_exec", |s| {
            s.notify_authorized
                && !s.init_auto
                && s.mode == SavedMode::AutoResume
                && s.notify_slot == NotifySlot::Notified
                && s.notifs_sent == 1
                && s.model_calls == 0
        }),
        ("downgrade_then_upgrade_keeps_exec_closed", |s| {
            s.ever_downgraded_exec
                && s.mode == SavedMode::AutoResume
                && s.exec_slot == ExecSlot::Closed
                && s.model_calls == 0
        }),
        ("owner_single_exec_grant_starts_under_global_notify", |s| {
            !s.init_auto
                && s.mode == SavedMode::Notify
                && s.owner_single_exec_authorized
                && s.exec_slot == ExecSlot::Started
                && s.model_calls == 1
                && s.notifs_sent == 0
        }),
        ("single_exec_grant_invalidated_on_downgrade", |s| {
            s.ever_invalidated_single_grant
                && !s.single_exec_grant
                && s.exec_slot == ExecSlot::Closed
                && s.model_calls == 0
        }),
        ("legacy_off_closes_single_execution_under_notify", |s| {
            s.legacy_off_single
                && s.mode == SavedMode::Notify
                && !s.single_exec_grant
                && s.exec_slot == ExecSlot::Closed
                && !wire_limit_resume_is_scheduled(s, LifeMut::None)
                && s.model_calls == 0
        }),
        ("read_error_hides_wire_then_recovers", |s| {
            s.ever_recovered_read_error
                && !s.read_error
                && (s.exec_slot == ExecSlot::Started || s.notify_slot == NotifySlot::Notified)
        }),
        ("af_bound_held_on_estop_then_resumes_after_clear", |s| {
            s.init_auto
                && s.af_bound
                && s.ever_held_af_estop
                && !s.estop_active
                && s.exec_slot == ExecSlot::Started
                && s.model_calls == 1
        }),
        ("op_denied_403_observed", |s| {
            s.last_op == OpOutcome::Denied403
        }),
        ("op_conflict_409_started_observed", |s| {
            s.last_op == OpOutcome::Conflict409Started
        }),
        ("op_conflict_409_notified_observed", |s| {
            s.last_op == OpOutcome::Conflict409Notified
        }),
        ("op_conflict_409_not_pending_observed", |s| {
            s.last_op == OpOutcome::Conflict409NotPending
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
    let observed_503 = lf
        .state_table
        .iter()
        .any(|s| s.last_op == OpOutcome::Denied503ReadError);
    if observed_503 {
        reached += 1;
    }
    println!(
        "  도달 op_denied_503_read_error_observed: {}",
        if observed_503 {
            "확인"
        } else {
            "!! 미도달"
        }
    );
    ok &= observed_503;
    println!("수명주기 도달 가능성: {reached} / {}", goals.len() + 1);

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
