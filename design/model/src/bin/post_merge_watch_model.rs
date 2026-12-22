use std::thread;

use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

const MAX_LOOKUPS: u8 = 3;
const MUTATIONS_PER_THREAD: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Verifying,
    Watching,
    Failed,
    CreatingRevert,
    FindingRevert,
    RevertOpen,
    NeedsHuman,
    Merged,
    Reverted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Signal {
    Pending,
    Pass,
    Fail,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum WatchResult {
    None,
    Passed,
    Unknown,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Gate {
    Open,
    HostStop,
    ProjectKill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pause {
    None,
    DailyBudget,
    Regression,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LaterMerge {
    None,
    Watching,
    Broken,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RevertPr {
    None,
    Open,
    Closed,
    Merged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Check {
    None,
    Exact,
    Different,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Notice {
    None,
    Message,
    PrReview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    phase: Phase,
    enabled: bool,
    worker_supported: bool,
    gate: Gate,
    pause: Pause,
    signal: Signal,
    deadline: bool,
    result: WatchResult,
    resumed: bool,
    notice: Notice,
    notices: u8,
    later: LaterMerge,
    later_notices: u8,
    cause_ok: bool,
    gh_ready: bool,
    same_repo: bool,
    revert: RevertPr,
    request_in_flight: bool,
    revert_prs: u8,
    revert_known: bool,
    lookups: u8,
    content_exact: bool,
    checked: Check,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Environment(&'static str),
    Resume,
    StartWork,
    CloseWithoutWatch,
    StartWatch,
    ReadSignals,
    CloseAfterOff,
    ConfirmFailure,
    ConfirmLaterFailure,
    ClearBudgetPause,
    RemindStop,
    SaveIntent,
    CreateRevert,
    FindRevert,
    AskHuman,
    Compare,
    ReadRevert,
    MergeRevert,
    CloseAfterResume,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Environment(label) => label,
            Self::Resume => "사람이 재개",
            Self::StartWork => "새 작업 시작",
            Self::CloseWithoutWatch => "병합 관측, 종료",
            Self::StartWatch => "병합 관측, 감시 시작",
            Self::ReadSignals => "신호를 읽고 종료",
            Self::CloseAfterOff => "감시를 꺼서 종료",
            Self::ConfirmFailure => "실패 확정과 정지",
            Self::ConfirmLaterFailure => "뒤 병합의 실패 확정과 정지",
            Self::ClearBudgetPause => "자정에 예산 정지 해제",
            Self::RemindStop => "정지 알림 다시 보냄",
            Self::SaveIntent => "되돌리기 의도 저장",
            Self::CreateRevert => "되돌리기 PR 생성 호출",
            Self::FindRevert => "표식으로 PR 찾기",
            Self::AskHuman => "사람 확인",
            Self::Compare => "정확한 역인지 비교",
            Self::ReadRevert => "되돌리기 PR 상태 읽기",
            Self::MergeRevert => "되돌리기 PR 자동 병합",
            Self::CloseAfterResume => "사람 확인 뒤 종료",
        }
    }

    fn uses_github(self) -> bool {
        matches!(
            self,
            Self::StartWatch
                | Self::ReadSignals
                | Self::ConfirmFailure
                | Self::ConfirmLaterFailure
                | Self::CreateRevert
                | Self::FindRevert
                | Self::Compare
                | Self::ReadRevert
                | Self::MergeRevert
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    UnreadableIsPass,
    DeadlineIsPass,
    SkipFinalRead,
    LateFailureReopens,
    StopWithoutPause,
    KeepBudgetPause,
    LaterFailureWithoutPause,
    StartWhilePaused,
    PauseAgainAfterResume,
    RevertMergeResumes,
    MidnightClearsRegression,
    NoticeEveryPass,
    LeaveNoticeOpen,
    WatchBlocksStart,
    CreateWhileBlocked,
    CreateWithoutCauseRecheck,
    CreateInChangedRepository,
    CreateWithoutMarkerLookup,
    CreateAgainWhenNotFound,
    CreateAfterResume,
    NoticeBeforeCheck,
    IgnoreMovedBase,
    KeepCheckAfterChange,
    MergeRevertAutomatically,
    WorkerWritesRevert,
    NeverCreateRevert,
    DropFailureWithoutPr,
    LoseRevertAfterResume,
    IgnoreReopenedRevert,
    WatchWhenDisabled,
    ReadAfterOff,
}

fn init() -> State {
    State {
        phase: Phase::Verifying,
        enabled: false,
        worker_supported: true,
        gate: Gate::Open,
        pause: Pause::None,
        signal: Signal::Pending,
        deadline: false,
        result: WatchResult::None,
        resumed: false,
        notice: Notice::None,
        notices: 0,
        later: LaterMerge::None,
        later_notices: 0,
        cause_ok: true,
        gh_ready: true,
        same_repo: true,
        revert: RevertPr::None,
        request_in_flight: false,
        revert_prs: 0,
        revert_known: false,
        lookups: 0,
        content_exact: true,
        checked: Check::None,
    }
}

fn finished(s: &State) -> bool {
    matches!(s.phase, Phase::Merged | Phase::Reverted)
}

fn readable_signal(s: &State) -> Signal {
    if s.same_repo {
        s.signal
    } else {
        Signal::Unreadable
    }
}

fn may_create(s: &State) -> bool {
    s.cause_ok && s.later == LaterMerge::None && s.gh_ready && s.same_repo
}

fn may_start(s: &State) -> bool {
    s.gate == Gate::Open && s.pause == Pause::None
}

fn actual_check(s: &State) -> Check {
    if s.content_exact && s.later == LaterMerge::None {
        Check::Exact
    } else {
        Check::Different
    }
}

fn violation(before: &State, action: Action, after: &State) -> Option<&'static str> {
    let program = !matches!(action, Action::Environment(_) | Action::Resume);
    let newly_failed = before.result != WatchResult::Failed && after.result == WatchResult::Failed;
    let newly_later_failed =
        before.later != LaterMerge::Failed && after.later == LaterMerge::Failed;
    let newly_paused = before.pause != Pause::Regression && after.pause == Pause::Regression;
    let newly_unknown =
        before.result != WatchResult::Unknown && after.result == WatchResult::Unknown;
    let signal = readable_signal(before);

    if action.uses_github() && before.gate != Gate::Open {
        return Some("B1_no_github_while_stopped");
    }
    if matches!(
        action,
        Action::StartWatch | Action::ReadSignals | Action::ConfirmFailure | Action::CreateRevert
    ) && !before.enabled
    {
        return Some("O1_off_starts_nothing");
    }
    if action == Action::StartWork && !may_start(before) {
        return Some("P2_no_start_while_paused");
    }
    if after.result == WatchResult::Passed
        && before.result != after.result
        && signal != Signal::Pass
    {
        return Some("U1_unknown_is_not_pass");
    }
    if newly_unknown
        && before.enabled
        && (!before.deadline || matches!(signal, Signal::Pass | Signal::Fail))
    {
        return Some("U2_final_read_before_unknown");
    }
    if (newly_failed || newly_later_failed) && after.pause != Pause::Regression {
        return Some("P1_failure_pauses_factory");
    }
    if newly_paused && !newly_failed && !newly_later_failed {
        return Some("P3_resume_is_respected");
    }
    if before.pause == Pause::Regression
        && after.pause != Pause::Regression
        && action != Action::Resume
    {
        return Some("P4_only_human_resumes");
    }
    if after.notices > 1
        || after.later_notices > 1
        || (newly_failed && after.notices != 1)
        || (newly_later_failed && after.later_notices != 1)
    {
        return Some("N1_one_stop_notice");
    }
    if finished(after) && after.notice != Notice::None {
        return Some("N2_finished_item_has_no_notice");
    }
    if action == Action::CreateRevert {
        if !before.same_repo {
            return Some("D1_same_repository");
        }
        if !before.cause_ok || before.later != LaterMerge::None {
            return Some("C1_only_for_sole_cause");
        }
        if before.resumed {
            return Some("C3_no_create_after_resume");
        }
    }
    if after.revert_prs > 1 {
        return Some("R1_one_revert_pr");
    }
    if before.phase == Phase::Failed
        && after.phase == Phase::NeedsHuman
        && before.enabled
        && !before.resumed
        && may_create(before)
    {
        return Some(if before.worker_supported {
            "C2_create_when_allowed"
        } else {
            "M1_same_for_every_provider"
        });
    }
    if program && before.revert != RevertPr::Merged && after.revert == RevertPr::Merged {
        return Some("H1_human_merges_revert");
    }
    if program
        && before.phase == Phase::RevertOpen
        && ((after.notice == Notice::PrReview && before.notice != Notice::PrReview)
            || after.checked != before.checked)
        && (after.checked != actual_check(before)
            || (after.notice == Notice::PrReview) != (actual_check(before) == Check::Exact))
    {
        return Some("E1_ready_only_when_exact");
    }
    if after.phase == Phase::Merged && before.result == WatchResult::Failed {
        if !before.resumed {
            return Some("L2_failure_stays_visible");
        }
        if before.same_repo
            && before.revert_known
            && matches!(before.revert, RevertPr::Open | RevertPr::Merged)
        {
            return Some("L3_open_revert_is_watched");
        }
    }
    None
}

struct Steps {
    from: State,
    out: Vec<Step<State>>,
    start_offered: bool,
}

impl Steps {
    fn push(&mut self, action: Action, after: State) {
        if action == Action::StartWork {
            self.start_offered = true;
        }
        let kind = if matches!(action, Action::Environment(_) | Action::Resume) {
            StepKind::Env
        } else {
            StepKind::Prog
        };
        let target = match violation(&self.from, action, &after) {
            Some(message) => Outcome::Viol(message),
            None => Outcome::State(after),
        };
        self.out.push(Step {
            label: action.label().to_string(),
            kind,
            target,
        });
    }

    fn env(&mut self, label: &'static str, after: State) {
        self.push(Action::Environment(label), after);
    }
}

fn environment(s: &State, steps: &mut Steps) {
    if s.phase == Phase::Verifying {
        steps.env(
            "작업자 미지원 프로바이더로 변경",
            State {
                worker_supported: !s.worker_supported,
                ..*s
            },
        );
        steps.env(
            "되돌리기 조건 바뀜",
            State {
                cause_ok: !s.cause_ok,
                ..*s
            },
        );
    }
    for (label, gate) in [
        ("정지 장치 해제", Gate::Open),
        ("비상 정지 또는 부팅 대기", Gate::HostStop),
        ("프로젝트 kill switch", Gate::ProjectKill),
    ] {
        if gate != s.gate {
            steps.env(label, State { gate, ..*s });
        }
    }
    if s.pause == Pause::None && s.gate == Gate::Open {
        steps.env(
            "일일 예산 도달",
            State {
                pause: Pause::DailyBudget,
                ..*s
            },
        );
    }
    if s.gate != Gate::HostStop && (s.pause == Pause::Regression || s.gate == Gate::ProjectKill) {
        steps.push(
            Action::Resume,
            State {
                gate: Gate::Open,
                pause: if s.pause == Pause::Regression {
                    Pause::None
                } else {
                    s.pause
                },
                resumed: s.resumed || (s.result == WatchResult::Failed && !finished(s)),
                ..*s
            },
        );
    }
    if s.later == LaterMerge::Watching {
        steps.env(
            "뒤 병합의 신호 실패",
            State {
                later: LaterMerge::Broken,
                ..*s
            },
        );
    }
    let late_signal = s.phase == Phase::Merged && s.result == WatchResult::Unknown;
    if s.phase == Phase::Watching || late_signal {
        for (label, signal) in [
            ("신호 통과", Signal::Pass),
            ("신호 실패", Signal::Fail),
            ("신호 조회 불가", Signal::Unreadable),
            ("신호 대기", Signal::Pending),
        ] {
            if signal != s.signal {
                steps.env(label, State { signal, ..*s });
            }
        }
    }
    if finished(s) {
        return;
    }
    steps.env(
        "켜기 전환",
        State {
            enabled: !s.enabled,
            ..*s
        },
    );
    if s.phase == Phase::Watching {
        steps.env(
            if s.deadline {
                "시계가 기한 전으로 돌아감"
            } else {
                "감시 기한 또는 시계가 앞으로 감"
            },
            State {
                deadline: !s.deadline,
                ..*s
            },
        );
    }
    if s.phase != Phase::Verifying {
        if s.later == LaterMerge::None {
            steps.env(
                "뒤 병합으로 기본 브랜치가 바뀜",
                State {
                    later: LaterMerge::Watching,
                    ..*s
                },
            );
        }
        if s.same_repo {
            steps.env(
                "원격이 다른 저장소로 바뀜",
                State {
                    same_repo: false,
                    ..*s
                },
            );
        }
    }
    if matches!(
        s.phase,
        Phase::Failed
            | Phase::CreatingRevert
            | Phase::FindingRevert
            | Phase::RevertOpen
            | Phase::NeedsHuman
    ) {
        steps.env(
            "gh 사용 가능 여부 전환",
            State {
                gh_ready: !s.gh_ready,
                ..*s
            },
        );
    }
    if s.request_in_flight {
        steps.env(
            "늦은 요청이 PR을 만듦",
            State {
                request_in_flight: false,
                revert: if s.revert == RevertPr::None {
                    RevertPr::Open
                } else {
                    s.revert
                },
                revert_prs: s.revert_prs + 1,
                ..*s
            },
        );
        steps.env(
            "늦은 요청이 사라짐",
            State {
                request_in_flight: false,
                ..*s
            },
        );
    }
    match s.revert {
        RevertPr::None => {}
        RevertPr::Open => {
            steps.env(
                "되돌리기 PR 내용 변경",
                State {
                    content_exact: !s.content_exact,
                    ..*s
                },
            );
            steps.env(
                "사람이 되돌리기 PR 병합",
                State {
                    revert: RevertPr::Merged,
                    ..*s
                },
            );
            steps.env(
                "사람이 되돌리기 PR 닫음",
                State {
                    revert: RevertPr::Closed,
                    ..*s
                },
            );
        }
        RevertPr::Closed => steps.env(
            "사람이 되돌리기 PR 다시 엶",
            State {
                revert: RevertPr::Open,
                ..*s
            },
        ),
        RevertPr::Merged => {}
    }
}

fn close(s: &State, m: Mutation, phase: Phase) -> State {
    State {
        phase,
        notice: if m == Mutation::LeaveNoticeOpen {
            s.notice
        } else {
            Notice::None
        },
        ..*s
    }
}

fn needs_human(s: &State) -> State {
    State {
        phase: Phase::NeedsHuman,
        ..*s
    }
}

fn watch(s: &State, m: Mutation, steps: &mut Steps) {
    if !s.enabled && m != Mutation::ReadAfterOff {
        steps.push(
            Action::CloseAfterOff,
            State {
                result: WatchResult::Unknown,
                ..close(s, m, Phase::Merged)
            },
        );
        return;
    }
    let signal = readable_signal(s);
    let passed = signal == Signal::Pass
        || (m == Mutation::UnreadableIsPass && signal == Signal::Unreadable)
        || (m == Mutation::DeadlineIsPass && s.deadline && signal != Signal::Fail);
    let unknown = State {
        result: WatchResult::Unknown,
        ..close(s, m, Phase::Merged)
    };
    if m == Mutation::SkipFinalRead && s.deadline {
        steps.push(Action::ReadSignals, unknown);
    } else if passed {
        steps.push(
            Action::ReadSignals,
            State {
                result: WatchResult::Passed,
                ..close(s, m, Phase::Merged)
            },
        );
    } else if signal == Signal::Fail {
        let pause = match (m, s.pause) {
            (Mutation::StopWithoutPause, pause)
            | (Mutation::KeepBudgetPause, pause @ Pause::DailyBudget) => pause,
            _ => Pause::Regression,
        };
        steps.push(
            Action::ConfirmFailure,
            State {
                phase: Phase::Failed,
                result: WatchResult::Failed,
                pause,
                notice: Notice::Message,
                notices: s.notices + 1,
                ..*s
            },
        );
    } else if s.deadline {
        steps.push(Action::ReadSignals, unknown);
    }
}

fn failed(s: &State, m: Mutation, steps: &mut Steps) {
    if s.resumed && m != Mutation::CreateAfterResume {
        steps.push(Action::CloseAfterResume, close(s, m, Phase::Merged));
        return;
    }
    if !s.enabled {
        return;
    }
    let blocked = (m == Mutation::WorkerWritesRevert && !s.worker_supported)
        || m == Mutation::NeverCreateRevert;
    if may_create(s) && !blocked {
        steps.push(
            Action::SaveIntent,
            State {
                phase: Phase::CreatingRevert,
                ..*s
            },
        );
    } else if m == Mutation::DropFailureWithoutPr {
        steps.push(Action::AskHuman, close(s, m, Phase::Merged));
    } else {
        steps.push(Action::AskHuman, needs_human(s));
    }
}

fn call_create(s: &State, steps: &mut Steps) {
    let created = State {
        revert: RevertPr::Open,
        revert_prs: s.revert_prs + 1,
        ..*s
    };
    steps.push(
        Action::CreateRevert,
        State {
            phase: Phase::RevertOpen,
            revert_known: true,
            ..created
        },
    );
    steps.push(
        Action::CreateRevert,
        State {
            phase: Phase::FindingRevert,
            ..created
        },
    );
    steps.push(
        Action::CreateRevert,
        State {
            phase: Phase::FindingRevert,
            request_in_flight: true,
            ..*s
        },
    );
    steps.push(
        Action::CreateRevert,
        State {
            phase: Phase::FindingRevert,
            ..*s
        },
    );
    steps.push(Action::CreateRevert, needs_human(s));
}

fn create_revert(s: &State, m: Mutation, steps: &mut Steps) {
    if s.gate != Gate::Open && m != Mutation::CreateWhileBlocked {
        return;
    }
    if s.resumed && m != Mutation::CreateAfterResume {
        steps.push(Action::CloseAfterResume, close(s, m, Phase::Merged));
        return;
    }
    if !s.enabled {
        return;
    }
    let ignore = m == Mutation::CreateWithoutCauseRecheck && s.same_repo && s.gh_ready
        || m == Mutation::CreateInChangedRepository && !s.same_repo;
    if may_create(s) || ignore {
        call_create(s, steps);
    } else {
        steps.push(Action::AskHuman, needs_human(s));
    }
}

fn find_revert(s: &State, m: Mutation, steps: &mut Steps) {
    let may_repeat = s.enabled && !s.resumed && may_create(s);
    if m == Mutation::CreateWithoutMarkerLookup && may_repeat {
        call_create(s, steps);
        return;
    }
    if s.revert_prs > 0 && s.gh_ready && s.same_repo {
        steps.push(
            Action::FindRevert,
            State {
                phase: Phase::RevertOpen,
                revert_known: true,
                ..*s
            },
        );
    } else if m == Mutation::CreateAgainWhenNotFound && may_repeat {
        call_create(s, steps);
    } else if s.lookups + 1 < MAX_LOOKUPS {
        steps.push(
            Action::FindRevert,
            State {
                lookups: s.lookups + 1,
                ..*s
            },
        );
    } else {
        steps.push(
            Action::FindRevert,
            State {
                lookups: MAX_LOOKUPS,
                ..needs_human(s)
            },
        );
    }
}

fn revert_open(s: &State, m: Mutation, steps: &mut Steps) {
    if m == Mutation::LoseRevertAfterResume && s.resumed {
        steps.push(Action::CloseAfterResume, close(s, m, Phase::Merged));
        return;
    }
    if !s.gh_ready || !s.same_repo {
        return;
    }
    match s.revert {
        RevertPr::Merged => {
            let mut done = close(s, m, Phase::Reverted);
            if m == Mutation::RevertMergeResumes {
                done.pause = Pause::None;
            }
            steps.push(Action::ReadRevert, done);
            return;
        }
        RevertPr::Closed => {
            steps.push(Action::ReadRevert, needs_human(s));
            return;
        }
        RevertPr::None | RevertPr::Open => {}
    }
    if m == Mutation::MergeRevertAutomatically && s.checked == Check::Exact {
        steps.push(
            Action::MergeRevert,
            State {
                revert: RevertPr::Merged,
                ..*s
            },
        );
    }
    if m == Mutation::NoticeBeforeCheck && s.checked == Check::None {
        steps.push(
            Action::Compare,
            State {
                notice: Notice::PrReview,
                ..*s
            },
        );
    }
    let checked = if m == Mutation::IgnoreMovedBase && s.content_exact {
        Check::Exact
    } else {
        actual_check(s)
    };
    let keep = m == Mutation::KeepCheckAfterChange && s.checked != Check::None;
    if s.checked != checked && !keep {
        steps.push(
            Action::Compare,
            State {
                checked,
                notice: if checked == Check::Exact {
                    Notice::PrReview
                } else {
                    Notice::Message
                },
                ..*s
            },
        );
    }
}

fn human(s: &State, m: Mutation, steps: &mut Steps) {
    let observed = s.revert_known && s.same_repo;
    if observed && !s.gh_ready {
        return;
    }
    if observed
        && matches!(s.revert, RevertPr::Open | RevertPr::Merged)
        && m != Mutation::IgnoreReopenedRevert
    {
        steps.push(
            Action::ReadRevert,
            State {
                phase: Phase::RevertOpen,
                checked: Check::None,
                ..*s
            },
        );
    } else if s.resumed {
        steps.push(Action::CloseAfterResume, close(s, m, Phase::Merged));
    }
}

fn factory(s: &State, m: Mutation, steps: &mut Steps) {
    if s.gate != Gate::Open {
        return;
    }
    let held_by_watch = m == Mutation::WatchBlocksStart && s.phase == Phase::Watching;
    let ignore_pause = m == Mutation::StartWhilePaused && s.pause == Pause::Regression;
    if (may_start(s) || ignore_pause) && !held_by_watch {
        steps.push(Action::StartWork, *s);
    }
    if s.pause == Pause::DailyBudget
        || (m == Mutation::MidnightClearsRegression && s.pause == Pause::Regression)
    {
        steps.push(
            Action::ClearBudgetPause,
            State {
                pause: Pause::None,
                ..*s
            },
        );
    }
    if s.later == LaterMerge::Broken {
        steps.push(
            Action::ConfirmLaterFailure,
            State {
                later: LaterMerge::Failed,
                pause: if m == Mutation::LaterFailureWithoutPause {
                    s.pause
                } else {
                    Pause::Regression
                },
                later_notices: s.later_notices + 1,
                ..*s
            },
        );
    }
    if m == Mutation::NoticeEveryPass && s.phase == Phase::NeedsHuman && !s.resumed {
        steps.push(
            Action::RemindStop,
            State {
                notices: s.notices + 1,
                ..*s
            },
        );
    }
    if m == Mutation::PauseAgainAfterResume && s.resumed && s.pause == Pause::None {
        steps.push(
            Action::ConfirmFailure,
            State {
                pause: Pause::Regression,
                ..*s
            },
        );
    }
    if m == Mutation::LateFailureReopens
        && s.phase == Phase::Merged
        && s.result == WatchResult::Unknown
        && s.enabled
        && s.signal == Signal::Fail
    {
        steps.push(
            Action::ConfirmFailure,
            State {
                phase: Phase::Failed,
                result: WatchResult::Failed,
                pause: Pause::Regression,
                notice: Notice::Message,
                notices: s.notices + 1,
                ..*s
            },
        );
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut steps = Steps {
        from: *s,
        out: Vec::new(),
        start_offered: false,
    };
    environment(s, &mut steps);
    factory(s, m, &mut steps);
    if may_start(s) && !steps.start_offered {
        steps.out.push(Step {
            label: "시작 후보 고르기".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("S1_watch_holds_no_slot"),
        });
    }
    if s.gate != Gate::Open && s.phase != Phase::CreatingRevert {
        return steps.out;
    }
    match s.phase {
        Phase::Verifying if s.enabled || m == Mutation::WatchWhenDisabled => steps.push(
            Action::StartWatch,
            State {
                phase: Phase::Watching,
                ..*s
            },
        ),
        Phase::Verifying => {
            steps.push(Action::CloseWithoutWatch, close(s, m, Phase::Merged));
        }
        Phase::Watching => watch(s, m, &mut steps),
        Phase::Failed => failed(s, m, &mut steps),
        Phase::CreatingRevert => create_revert(s, m, &mut steps),
        Phase::FindingRevert => find_revert(s, m, &mut steps),
        Phase::RevertOpen => revert_open(s, m, &mut steps),
        Phase::NeedsHuman => human(s, m, &mut steps),
        Phase::Merged | Phase::Reverted => {}
    }
    steps.out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let revert_active =
        s.revert_known && s.same_repo && matches!(s.revert, RevertPr::Open | RevertPr::Merged);
    let waiting = s.gate != Gate::Open
        || match s.phase {
            Phase::Merged | Phase::Reverted => true,
            Phase::Watching => !s.deadline,
            Phase::Failed | Phase::CreatingRevert => !s.enabled && !s.resumed,
            Phase::RevertOpen => {
                !s.gh_ready
                    || !s.same_repo
                    || (s.revert == RevertPr::Open && s.checked == actual_check(s))
            }
            Phase::NeedsHuman => {
                if revert_active {
                    !s.gh_ready
                } else {
                    !s.resumed || (s.revert_known && s.same_repo && !s.gh_ready)
                }
            }
            Phase::Verifying | Phase::FindingRevert => false,
        };
    if waiting {
        Vec::new()
    } else if s.phase == Phase::RevertOpen {
        vec!["E2_recheck_after_change"]
    } else {
        vec!["L1_always_advances"]
    }
}

fn run(mutation: Mutation) -> ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let terminal: Option<fn(&State) -> bool> = Some(finished);
    explore(
        init(),
        &mutation,
        false,
        transitions,
        sinks,
        no_class,
        terminal,
    )
}

fn counterexample(res: &ExploreResult<State>, property: &str) -> Option<Vec<String>> {
    if let Some((_, state, label)) = res.viol.get(property) {
        let mut steps = trace(&res.parent, *state);
        steps.push(label.clone());
        return Some(steps);
    }
    res.bad
        .get(property)
        .map(|(_, state)| trace(&res.parent, *state))
}

type Goal = (&'static str, fn(&State) -> bool);

const GOALS: [Goal; 22] = [
    ("꺼짐: 바로 merged", |s| {
        s.phase == Phase::Merged && s.result == WatchResult::None
    }),
    ("감시 중 끔: 확인 못 함", |s| {
        s.phase == Phase::Merged && s.result == WatchResult::Unknown && !s.enabled
    }),
    ("통과", |s| s.result == WatchResult::Passed),
    ("확인 못 함", |s| {
        s.result == WatchResult::Unknown && s.enabled
    }),
    ("확인 못 함으로 닫힌 뒤 늦은 실패", |s| {
        s.phase == Phase::Merged
            && s.result == WatchResult::Unknown
            && s.signal == Signal::Fail
            && s.pause == Pause::None
    }),
    ("정확한 되돌리기 준비", |s| {
        s.notice == Notice::PrReview && s.checked == Check::Exact
    }),
    (
        "PR을 만든 뒤 기본 브랜치가 바뀌어 다시 비교",
        |s| s.checked == Check::Different && s.content_exact && s.later != LaterMerge::None,
    ),
    ("역이 아닌 PR", |s| s.checked == Check::Different),
    ("되돌림 완료, 아직 정지", |s| {
        s.phase == Phase::Reverted && s.pause == Pause::Regression
    }),
    ("되돌림 완료 뒤 사람이 재개", |s| {
        s.phase == Phase::Reverted && s.pause == Pause::None
    }),
    ("생성 직후 종료", |s| {
        s.phase == Phase::FindingRevert && s.revert_prs == 1
    }),
    ("늦게 생긴 PR을 연결", |s| {
        s.phase == Phase::RevertOpen && s.lookups > 0
    }),
    ("세 번 찾아도 없어 사람 확인", |s| {
        s.phase == Phase::NeedsHuman && s.lookups == MAX_LOOKUPS
    }),
    ("의도 저장 뒤 비상 정지", |s| {
        s.phase == Phase::CreatingRevert && s.gate == Gate::HostStop
    }),
    ("사람 확인", |s| {
        s.phase == Phase::NeedsHuman && s.pause == Pause::Regression
    }),
    ("사람 확인 뒤 재개로 종료", |s| {
        s.phase == Phase::Merged && s.result == WatchResult::Failed
    }),
    ("닫힌 PR을 다시 엶", |s| {
        s.phase == Phase::NeedsHuman && s.revert_known && s.revert == RevertPr::Open
    }),
    ("PR을 만들기 전에 재개해 PR 없이 종료", |s| {
        s.phase == Phase::Merged
            && s.result == WatchResult::Failed
            && s.revert_prs == 0
            && s.cause_ok
            && s.gh_ready
            && s.same_repo
            && s.later == LaterMerge::None
            && s.lookups == 0
    }),
    ("감시를 꺼도 만든 PR은 관찰", |s| {
        s.phase == Phase::Reverted && !s.enabled
    }),
    ("재개 뒤에도 PR 관찰", |s| {
        s.phase == Phase::RevertOpen && s.resumed
    }),
    ("앞 병합 감시 중 뒤 병합이 먼저 실패", |s| {
        s.phase == Phase::Watching && s.later == LaterMerge::Failed && s.pause == Pause::Regression
    }),
    ("작업자 미지원 프로바이더에서 되돌림", |s| {
        s.phase == Phase::Reverted && !s.worker_supported
    }),
];

const MUTATIONS: [(Mutation, &str); 31] = [
    (Mutation::UnreadableIsPass, "U1_unknown_is_not_pass"),
    (Mutation::DeadlineIsPass, "U1_unknown_is_not_pass"),
    (Mutation::SkipFinalRead, "U2_final_read_before_unknown"),
    (Mutation::LateFailureReopens, "I6"),
    (Mutation::StopWithoutPause, "P1_failure_pauses_factory"),
    (Mutation::KeepBudgetPause, "P1_failure_pauses_factory"),
    (
        Mutation::LaterFailureWithoutPause,
        "P1_failure_pauses_factory",
    ),
    (Mutation::StartWhilePaused, "P2_no_start_while_paused"),
    (Mutation::PauseAgainAfterResume, "P3_resume_is_respected"),
    (Mutation::RevertMergeResumes, "P4_only_human_resumes"),
    (Mutation::MidnightClearsRegression, "P4_only_human_resumes"),
    (Mutation::NoticeEveryPass, "N1_one_stop_notice"),
    (Mutation::LeaveNoticeOpen, "N2_finished_item_has_no_notice"),
    (Mutation::WatchBlocksStart, "S1_watch_holds_no_slot"),
    (Mutation::CreateWhileBlocked, "B1_no_github_while_stopped"),
    (
        Mutation::CreateWithoutCauseRecheck,
        "C1_only_for_sole_cause",
    ),
    (Mutation::CreateInChangedRepository, "D1_same_repository"),
    (Mutation::CreateWithoutMarkerLookup, "R1_one_revert_pr"),
    (Mutation::CreateAgainWhenNotFound, "R1_one_revert_pr"),
    (Mutation::CreateAfterResume, "C3_no_create_after_resume"),
    (Mutation::NoticeBeforeCheck, "E1_ready_only_when_exact"),
    (Mutation::IgnoreMovedBase, "E1_ready_only_when_exact"),
    (Mutation::KeepCheckAfterChange, "E2_recheck_after_change"),
    (Mutation::MergeRevertAutomatically, "H1_human_merges_revert"),
    (Mutation::WorkerWritesRevert, "M1_same_for_every_provider"),
    (Mutation::NeverCreateRevert, "C2_create_when_allowed"),
    (Mutation::DropFailureWithoutPr, "L2_failure_stays_visible"),
    (Mutation::LoseRevertAfterResume, "L3_open_revert_is_watched"),
    (Mutation::IgnoreReopenedRevert, "L1_always_advances"),
    (Mutation::WatchWhenDisabled, "O1_off_starts_nothing"),
    (Mutation::ReadAfterOff, "O1_off_starts_nothing"),
];

fn main() {
    let show_trace = std::env::args().any(|arg| arg == "--trace");
    let base = run(Mutation::None);
    for property in base.viol.keys().chain(base.bad.keys()) {
        println!(
            "반례 {property}: {}",
            counterexample(&base, property)
                .unwrap_or_default()
                .join(" -> ")
        );
    }
    assert!(
        base.viol.is_empty() && base.bad.is_empty(),
        "counterexample"
    );
    assert!(base.cycle.is_none(), "progress cycle");
    println!(
        "병합 뒤 감시 모델 #2566  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );

    for (name, matches_goal) in &GOALS {
        assert!(
            base.state_table.iter().any(matches_goal),
            "unreachable: {name}"
        );
        println!("  도달 {name}");
    }
    println!("도달 가능성: {} / {}", GOALS.len(), GOALS.len());

    let detected: Vec<Option<Vec<String>>> = thread::scope(|scope| {
        let workers: Vec<_> = MUTATIONS
            .chunks(MUTATIONS_PER_THREAD)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|(mutation, expected)| counterexample(&run(*mutation), expected))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("mutation worker"))
            .collect()
    });
    for ((mutation, expected), steps) in MUTATIONS.iter().zip(&detected) {
        let Some(steps) = steps else {
            panic!("{mutation:?} missed {expected}");
        };
        println!("  {mutation:?} -> {expected}");
        if show_trace {
            println!("    {}", steps.join(" -> "));
        }
    }
    assert_eq!(detected.len(), MUTATIONS.len());
    println!("변이 검출: {} / {}", MUTATIONS.len(), MUTATIONS.len());
    println!("결과: 기대대로");
}
