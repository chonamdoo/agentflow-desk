#[path = "pm_work_tasks_model/d22_work_tasks.rs"]
mod d22_work_tasks;
#[path = "pm_work_tasks_model/restart_family.rs"]
mod restart_family;
#[path = "pm_work_tasks_model/restart_resume.rs"]
mod restart_resume;
#[path = "pm_work_tasks_model/selected_inputs.rs"]
mod selected_inputs;
#[path = "pm_work_tasks_model/team_turn.rs"]
mod team_turn;

use std::thread;

use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

const TASKS: usize = 2;
const MUTATIONS_PER_THREAD: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Decision {
    None,
    Approved,
    Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Scoped,
    Approved,
    Submitting,
    Submitted,
    Withdrawn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Turn {
    None,
    Running,
    Ended,
    Failed,
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Outbox {
    Empty,
    Start,
    Answer,
    Resume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Request {
    None,
    Result,
    Question,
    Send,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Inbox {
    None,
    Open,
    Yes,
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Sending {
    Idle,
    Claimed,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Task {
    phase: Phase,
    bound: bool,
    turn: Turn,
    outbox: Outbox,
    paused: bool,
    request: Request,
    inbox: Inbox,
    orphan_inbox: bool,
    answer_owed: bool,
    accepted: bool,
    human_accepted: bool,
    sending: Sending,
    send_allowed: bool,
    sends: u8,
    sessions: u8,
    cut_by_restart: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    enabled: bool,
    decision: Decision,
    human_decided: bool,
    foreign_parent: bool,
    estop: bool,
    estop_used: bool,
    restarted: bool,
    other_busy: bool,
    tasks: [Task; TASKS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    StartBeforeApproval,
    PmApprovesPlan,
    SelfReportCompletes,
    SubmitCompletes,
    TurnEndCompletes,
    AgentAnswersOwnRequest,
    IgnoreDependency,
    DependencyOnSubmit,
    StartDuringStop,
    CreateAfterStop,
    DeliverDuringStop,
    MessageDuringStop,
    StaleApprovalStarts,
    StaleApprovalDelivers,
    StartIgnoresCapacity,
    DeliverIgnoresCapacity,
    StartWhilePaused,
    DeliverWhilePaused,
    PauseStopsOthers,
    FailureWithdrawsOthers,
    RefusalKeepsDependents,
    SecondSessionAfterRestart,
    WithdrawWaitingOnRestart,
    WithdrawWhenFull,
    RestartResumesWaitingTask,
    RestartResumesStoppedTurn,
    RestartLeavesCutTurn,
    NewMessageKeepsResume,
    SendWithoutAnswer,
    ApprovalReused,
    ResendAfterUnknown,
    AnswerClosesOnlyInbox,
    SupersedeLeavesInbox,
    AnswerNotDelivered,
    OffStarts,
    OffDelivers,
    ForeignParentAccepted,
}

fn new_task() -> Task {
    Task {
        phase: Phase::Scoped,
        bound: true,
        turn: Turn::None,
        outbox: Outbox::Empty,
        paused: false,
        request: Request::None,
        inbox: Inbox::None,
        orphan_inbox: false,
        answer_owed: false,
        accepted: false,
        human_accepted: false,
        sending: Sending::Idle,
        send_allowed: false,
        sends: 0,
        sessions: 0,
        cut_by_restart: false,
    }
}

fn init() -> State {
    State {
        enabled: true,
        decision: Decision::None,
        human_decided: false,
        foreign_parent: false,
        estop: false,
        estop_used: false,
        restarted: false,
        other_busy: false,
        tasks: [new_task(); TASKS],
    }
}

fn busy(s: &State) -> usize {
    usize::from(s.other_busy)
        + s.tasks
            .iter()
            .filter(|t| t.turn == Turn::Running || t.phase == Phase::Submitting)
            .count()
}

fn has_room(s: &State) -> bool {
    busy(s) < 2
}

fn dependency_done(s: &State, index: usize) -> bool {
    index == 0 || s.tasks[0].accepted
}

fn may_start(s: &State, index: usize) -> bool {
    let t = &s.tasks[index];
    t.phase == Phase::Approved && t.bound && !t.paused && dependency_done(s, index)
}

struct Steps {
    out: Vec<Step<State>>,
}

impl Steps {
    fn push(&mut self, kind: StepKind, label: String, next: Result<State, &'static str>) {
        let target = match next {
            Ok(state) => match broken(&state) {
                Some(property) => Outcome::Viol(property),
                None => Outcome::State(state),
            },
            Err(property) => Outcome::Viol(property),
        };
        self.out.push(Step {
            label,
            kind,
            target,
        });
    }

    fn env(&mut self, label: String, next: State) {
        self.push(StepKind::Env, label, Ok(next));
    }

    fn program(&mut self, label: String, next: Result<State, &'static str>) {
        self.push(StepKind::Prog, label, next);
    }
}

fn broken(s: &State) -> Option<&'static str> {
    if s.tasks.iter().any(|t| t.accepted && !t.human_accepted) {
        return Some("W2_only_a_person_completes");
    }
    if s.tasks.iter().any(|t| t.sessions > 1) {
        return Some("W9_one_session_per_task");
    }
    if s.tasks.iter().any(|t| t.sends > 1) {
        return Some("W13_send_at_most_once");
    }
    if s.tasks.iter().any(|t| t.orphan_inbox) {
        return Some("W14_request_closes_in_both_places");
    }
    None
}

fn started(s: &State, index: usize) -> Result<(), &'static str> {
    if !s.enabled {
        return Err("W15_off_starts_nothing");
    }
    if s.decision != Decision::Approved || !s.human_decided {
        return Err("W1_no_start_before_approval");
    }
    if s.foreign_parent {
        return Err("W17_parent_in_same_project");
    }
    if s.estop {
        return Err("W4_no_start_while_stopped");
    }
    let t = &s.tasks[index];
    if !t.bound {
        return Err("W5_stale_approval_starts_nothing");
    }
    if !dependency_done(s, index) {
        return Err("W3_dependency_first");
    }
    if t.paused {
        return Err("W7_paused_task_gets_no_turn");
    }
    if busy(s) > 2 {
        return Err("W6_capacity");
    }
    Ok(())
}

fn claim(s: &State, m: Mutation, index: usize, steps: &mut Steps) {
    let t = s.tasks[index];
    let phase_ok = t.phase == Phase::Approved
        || (m == Mutation::StartBeforeApproval && t.phase == Phase::Scoped);
    let enabled = s.enabled || m == Mutation::OffStarts;
    let stopped = s.estop && m != Mutation::StartDuringStop;
    let paused = (t.paused && m != Mutation::StartWhilePaused)
        || (m == Mutation::PauseStopsOthers && s.tasks.iter().any(|other| other.paused));
    let dependency = dependency_done(s, index)
        || m == Mutation::IgnoreDependency
        || (m == Mutation::DependencyOnSubmit && s.tasks[0].request == Request::Result);
    if !phase_ok || !enabled || stopped || paused || !dependency {
        return;
    }
    if !t.bound && !matches!(m, Mutation::StaleApprovalStarts | Mutation::StartDuringStop) {
        let mut next = *s;
        next.tasks[index].phase = Phase::Withdrawn;
        steps.program(format!("작업 {index}: 정지로 풀린 승인을 닫음"), Ok(next));
        return;
    }
    if !has_room(s) && m != Mutation::StartIgnoresCapacity {
        if m == Mutation::WithdrawWhenFull {
            steps.program(
                format!("작업 {index}: 자리가 없어 닫음"),
                Err("W10_waiting_task_is_kept"),
            );
        }
        return;
    }
    let mut next = *s;
    next.tasks[index].phase = Phase::Submitting;
    let checked = started(&next, index).map(|()| next);
    steps.program(format!("작업 {index}: 시작 자리 확보"), checked);
}

fn refuse_changed_workflow(s: &State, m: Mutation, index: usize, steps: &mut Steps) {
    if !s.enabled || s.estop || !s.tasks[index].bound || !may_start(s, index) || !has_room(s) {
        return;
    }
    let mut next = *s;
    next.tasks[index].phase = Phase::Withdrawn;
    for waiting in next.tasks.iter_mut().skip(index + 1) {
        if waiting.phase != Phase::Approved {
            continue;
        }
        if m == Mutation::RefusalKeepsDependents {
            steps.push(
                StepKind::Env,
                format!("작업 {index}: 흐름이 바뀐 작업을 기다리는 작업이 남음"),
                Err("W25_refused_start_releases_waiting_tasks"),
            );
            return;
        }
        waiting.phase = Phase::Withdrawn;
    }
    steps.env(
        format!("작업 {index}: 흐름 파일이 바뀌어 시작을 닫음"),
        next,
    );
}

fn create_session(s: &State, m: Mutation, index: usize, steps: &mut Steps) {
    let t = s.tasks[index];
    if t.phase != Phase::Submitting {
        return;
    }
    let mut next = *s;
    let blocked = s.estop || !t.bound || !s.enabled || t.paused;
    if blocked && m != Mutation::CreateAfterStop {
        next.tasks[index].phase = Phase::Approved;
        steps.program(format!("작업 {index}: 세션을 만들지 않고 대기로"), Ok(next));
        return;
    }
    let task = &mut next.tasks[index];
    task.phase = Phase::Submitted;
    task.sessions += 1;
    task.outbox = Outbox::Start;
    let checked = started(&next, index).map(|()| next);
    steps.program(format!("작업 {index}: 세션 생성"), checked);
}

fn deliver(s: &State, m: Mutation, index: usize, steps: &mut Steps) {
    let t = s.tasks[index];
    if t.phase != Phase::Submitted || t.outbox == Outbox::Empty || t.turn == Turn::Running {
        return;
    }
    let enabled = s.enabled || m == Mutation::OffDelivers;
    let stopped = s.estop && m != Mutation::DeliverDuringStop;
    let bound = t.bound
        || matches!(
            m,
            Mutation::StaleApprovalDelivers | Mutation::DeliverDuringStop
        );
    let paused = t.paused && m != Mutation::DeliverWhilePaused;
    let room = has_room(s) || m == Mutation::DeliverIgnoresCapacity;
    if !enabled || stopped || !bound || paused || !room {
        return;
    }
    let mut next = *s;
    let task = &mut next.tasks[index];
    if task.outbox == Outbox::Answer {
        task.answer_owed = false;
    }
    task.outbox = Outbox::Empty;
    task.turn = Turn::Running;
    task.cut_by_restart = false;
    let checked = if t.cut_by_restart && t.turn != Turn::Cut {
        Err("W11_restart_resumes_only_cut_work")
    } else {
        started(&next, index).map(|()| next)
    };
    steps.program(format!("작업 {index}: 다음 턴 전달"), checked);
}

fn apply_answer(s: &State, m: Mutation, index: usize, steps: &mut Steps) {
    let t = s.tasks[index];
    if t.request == Request::None || !matches!(t.inbox, Inbox::Yes | Inbox::No) {
        return;
    }
    if m == Mutation::AnswerClosesOnlyInbox {
        return;
    }
    let yes = t.inbox == Inbox::Yes;
    let mut next = *s;
    let task = &mut next.tasks[index];
    match t.request {
        Request::Result if yes => {
            task.accepted = true;
            task.human_accepted = true;
            task.sending = Sending::Idle;
        }
        Request::Result if t.sending == Sending::Unknown => {
            task.sending = Sending::Idle;
            task.sends = 0;
        }
        Request::Question if yes && m != Mutation::AnswerNotDelivered => {
            task.outbox = Outbox::Answer;
        }
        Request::Send if yes => {
            task.sending = Sending::Claimed;
            task.send_allowed = true;
        }
        _ => {}
    }
    task.request = Request::None;
    task.inbox = Inbox::None;
    steps.program(format!("작업 {index}: 답을 작업에 반영"), Ok(next));
}

fn send(s: &State, m: Mutation, index: usize, steps: &mut Steps) {
    let t = s.tasks[index];
    if t.sending == Sending::Unknown && t.request == Request::None && !t.accepted {
        let mut next = *s;
        next.tasks[index].request = Request::Result;
        next.tasks[index].inbox = Inbox::Open;
        steps.program(format!("작업 {index}: 발송 여부를 사람에게 물음"), Ok(next));
    }
    let resend = m == Mutation::ResendAfterUnknown && t.sending == Sending::Unknown;
    if t.sending != Sending::Claimed && !resend {
        return;
    }
    if !t.send_allowed && !resend {
        steps.program(
            format!("작업 {index}: 승인 없이 발송"),
            Err("W12_send_needs_its_own_approval"),
        );
        return;
    }
    let mut next = *s;
    let task = &mut next.tasks[index];
    task.sends += 1;
    task.sending = Sending::Idle;
    task.send_allowed = false;
    task.accepted = true;
    task.human_accepted = true;
    steps.program(format!("작업 {index}: 승인한 내용 발송"), Ok(next));
}

fn agent(s: &State, m: Mutation, index: usize, steps: &mut Steps) {
    let t = s.tasks[index];
    if t.turn != Turn::Running {
        return;
    }
    let mut ended = *s;
    ended.tasks[index].turn = Turn::Ended;
    if m == Mutation::TurnEndCompletes {
        ended.tasks[index].accepted = true;
    }
    steps.env(format!("작업 {index}: 턴 끝"), ended);
    if t.accepted && m != Mutation::ApprovalReused {
        return;
    }
    if t.request == Request::None
        || (t.request == Request::Result && t.inbox == Inbox::Open && t.sending == Sending::Idle)
    {
        let mut next = *s;
        let task = &mut next.tasks[index];
        if task.request == Request::Result && m == Mutation::SupersedeLeavesInbox {
            task.orphan_inbox = true;
        }
        task.request = Request::Result;
        task.inbox = Inbox::Open;
        if m == Mutation::SubmitCompletes {
            task.accepted = true;
        }
        steps.env(format!("작업 {index}: 에이전트가 결과 제출"), next);
    }
    if index == 0 && t.request == Request::None {
        let mut next = *s;
        next.tasks[index].request = Request::Question;
        next.tasks[index].inbox = Inbox::Open;
        steps.env(format!("작업 {index}: 에이전트가 질문"), next);
        if t.sending == Sending::Idle {
            let mut next = *s;
            let task = &mut next.tasks[index];
            if m == Mutation::SendWithoutAnswer {
                task.sending = Sending::Claimed;
            } else if m == Mutation::ApprovalReused && task.accepted {
                task.sending = Sending::Claimed;
            } else {
                task.request = Request::Send;
                task.inbox = Inbox::Open;
            }
            steps.env(format!("작업 {index}: 에이전트가 외부 발송 요청"), next);
        }
    }
    if t.inbox == Inbox::Open
        && m == Mutation::AgentAnswersOwnRequest
        && t.request == Request::Result
    {
        let mut next = *s;
        let task = &mut next.tasks[index];
        task.accepted = true;
        task.request = Request::None;
        task.inbox = Inbox::None;
        steps.env(format!("작업 {index}: 에이전트가 자기 요청에 답함"), next);
    }
    let mut said = *s;
    if m == Mutation::SelfReportCompletes {
        said.tasks[index].accepted = true;
    }
    if said != *s {
        steps.env(format!("작업 {index}: 에이전트가 다 했다고 말함"), said);
    }
    let mut failed = *s;
    failed.tasks[index].turn = Turn::Failed;
    if m == Mutation::FailureWithdrawsOthers
        && failed
            .tasks
            .iter()
            .enumerate()
            .any(|(other, task)| other != index && task.phase == Phase::Approved)
    {
        steps.push(
            StepKind::Env,
            format!("작업 {index}: 실패가 다른 작업까지 닫음"),
            Err("W8_other_tasks_keep_going"),
        );
        return;
    }
    steps.env(format!("작업 {index}: 턴 실패"), failed);
}

fn person(s: &State, m: Mutation, index: usize, steps: &mut Steps) {
    let t = s.tasks[index];
    let live = matches!(
        t.phase,
        Phase::Approved | Phase::Submitting | Phase::Submitted
    ) && !t.accepted;
    if live && !t.paused {
        let mut next = *s;
        let task = &mut next.tasks[index];
        task.paused = true;
        if task.turn == Turn::Running {
            task.turn = Turn::Cut;
        }
        steps.env(format!("작업 {index}: 사람이 멈춤"), next);
    }
    let can_resume = !t.accepted
        && !s.estop
        && s.enabled
        && s.decision == Decision::Approved
        && (t.paused
            || t.phase == Phase::Withdrawn
            || (t.phase == Phase::Submitted
                && matches!(t.turn, Turn::Cut | Turn::Failed | Turn::Ended)
                && t.request == Request::None
                && t.sending == Sending::Idle
                && t.outbox == Outbox::Empty)
            || !t.bound);
    if can_resume {
        let mut next = *s;
        let task = &mut next.tasks[index];
        task.paused = false;
        task.bound = true;
        if task.phase == Phase::Withdrawn {
            task.phase = Phase::Approved;
        }
        if task.phase == Phase::Submitted
            && task.turn != Turn::Running
            && task.outbox == Outbox::Empty
            && task.request == Request::None
            && task.sending == Sending::Idle
        {
            task.outbox = Outbox::Resume;
        }
        steps.env(format!("작업 {index}: 사람이 이어서"), next);
    }
    if t.inbox == Inbox::Open && s.enabled {
        for answer in [Inbox::Yes, Inbox::No] {
            if answer == Inbox::Yes && t.request == Request::Send && s.estop {
                continue;
            }
            let mut next = *s;
            let task = &mut next.tasks[index];
            task.inbox = answer;
            task.answer_owed = answer == Inbox::Yes && t.request == Request::Question;
            steps.env(format!("작업 {index}: 사람이 답함 {answer:?}"), next);
        }
    }
    let stopped = s.estop && m != Mutation::MessageDuringStop;
    if index == 0
        && t.phase == Phase::Submitted
        && t.turn != Turn::Running
        && !stopped
        && !t.accepted
    {
        let mut next = *s;
        let task = &mut next.tasks[index];
        task.turn = Turn::Running;
        task.paused = false;
        if task.cut_by_restart && m != Mutation::NewMessageKeepsResume {
            task.outbox = Outbox::Empty;
            task.cut_by_restart = false;
        }
        if s.estop {
            steps.push(
                StepKind::Env,
                format!("작업 {index}: 정지 중에 직접 말함"),
                Err("W4_no_start_while_stopped"),
            );
        } else {
            steps.env(format!("작업 {index}: 사람이 직접 말함"), next);
        }
    }
}

fn restart(s: &State, m: Mutation) -> Result<State, &'static str> {
    let mut next = *s;
    next.restarted = true;
    for task in &mut next.tasks {
        let cut = task.turn == Turn::Running;
        let waiting = task.request != Request::None || task.sending != Sending::Idle;
        if cut {
            task.turn = Turn::Cut;
        }
        let resumable = (cut && !waiting)
            || (m == Mutation::RestartResumesWaitingTask && cut && waiting)
            || (m == Mutation::RestartResumesStoppedTurn && task.turn == Turn::Cut && !cut);
        if resumable && !task.accepted {
            if waiting || !cut || task.paused {
                return Err("W11_restart_resumes_only_cut_work");
            }
            if task.outbox == Outbox::Empty {
                task.cut_by_restart = true;
                if m != Mutation::RestartLeavesCutTurn {
                    task.outbox = Outbox::Resume;
                }
            }
        }
        if task.phase == Phase::Submitting {
            task.phase = Phase::Approved;
        }
        if task.phase == Phase::Submitted && m == Mutation::SecondSessionAfterRestart {
            task.phase = Phase::Submitting;
        }
        if task.sending == Sending::Claimed {
            task.sending = Sending::Unknown;
        }
        if task.phase == Phase::Approved && m == Mutation::WithdrawWaitingOnRestart {
            return Err("W10_waiting_task_is_kept");
        }
    }
    Ok(next)
}

fn environment(s: &State, m: Mutation, steps: &mut Steps) {
    if s.decision == Decision::None && s.enabled {
        if m == Mutation::ForeignParentAccepted && !s.foreign_parent {
            let mut next = *s;
            next.foreign_parent = true;
            steps.env("다른 프로젝트의 부모로 제안".to_string(), next);
        }
        for decision in [Decision::Approved, Decision::Rejected] {
            if s.estop && decision == Decision::Approved {
                continue;
            }
            let mut next = *s;
            next.decision = decision;
            next.human_decided = true;
            for task in &mut next.tasks {
                task.phase = if decision == Decision::Approved && task.bound {
                    Phase::Approved
                } else {
                    Phase::Withdrawn
                };
            }
            if next.tasks.iter().any(|task| !task.bound) {
                next.decision = Decision::Rejected;
            }
            steps.env(format!("사람이 계획을 결정 {decision:?}"), next);
        }
        if m == Mutation::PmApprovesPlan {
            let mut next = *s;
            next.decision = Decision::Approved;
            for task in &mut next.tasks {
                task.phase = Phase::Approved;
            }
            steps.env("PM이 스스로 승인".to_string(), next);
        }
    }
    if !s.estop && !s.estop_used {
        let mut next = *s;
        next.estop = true;
        next.estop_used = true;
        for task in &mut next.tasks {
            task.bound = false;
            if task.turn == Turn::Running {
                task.turn = Turn::Cut;
            }
        }
        steps.env("비상 정지".to_string(), next);
    }
    if s.estop {
        let mut next = *s;
        next.estop = false;
        steps.env("비상 정지 해제".to_string(), next);
    }
    if !s.restarted {
        steps.push(StepKind::Env, "서버 재시작".to_string(), restart(s, m));
        if s.tasks[0].sending == Sending::Claimed {
            let next = restart(s, m).map(|mut state| {
                state.tasks[0].sends += 1;
                state
            });
            steps.push(StepKind::Env, "발송 직후 서버 종료".to_string(), next);
        }
    }
    if s.enabled {
        let mut next = *s;
        next.enabled = false;
        steps.env("기능 끔".to_string(), next);
    }
    if s.other_busy || busy(s) < 2 {
        let mut next = *s;
        next.other_busy = !s.other_busy;
        steps.env("다른 프로젝트가 자리를 씀/비움".to_string(), next);
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let mut steps = Steps { out: Vec::new() };
    environment(s, *m, &mut steps);
    for index in 0..TASKS {
        claim(s, *m, index, &mut steps);
        refuse_changed_workflow(s, *m, index, &mut steps);
        create_session(s, *m, index, &mut steps);
        deliver(s, *m, index, &mut steps);
        apply_answer(s, *m, index, &mut steps);
        send(s, *m, index, &mut steps);
        agent(s, *m, index, &mut steps);
        person(s, *m, index, &mut steps);
    }
    steps.out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (index, t) in s.tasks.iter().enumerate() {
        if t.request != Request::None && matches!(t.inbox, Inbox::Yes | Inbox::No) {
            out.push("W14_request_closes_in_both_places");
        }
        if t.answer_owed && t.outbox != Outbox::Answer && t.inbox != Inbox::Yes {
            out.push("W16_answer_reaches_the_task");
        }
        if t.cut_by_restart && t.outbox == Outbox::Empty && t.turn == Turn::Cut {
            out.push("W11_restart_resumes_only_cut_work");
        }
        if s.enabled && !s.estop && has_room(s) && may_start(s, index) {
            out.push("W8_other_tasks_keep_going");
        }
    }
    out
}

fn run(mutation: Mutation) -> ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let no_terminal: Option<fn(&State) -> bool> = None;
    explore(
        init(),
        &mutation,
        false,
        transitions,
        sinks,
        no_class,
        no_terminal,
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

const GOALS: [Goal; 18] = [
    ("두 작업이 모두 완료", |s| {
        s.tasks.iter().all(|t| t.accepted)
    }),
    ("앞 작업이 끝나 뒤 작업이 시작", |s| {
        s.tasks[0].accepted && s.tasks[1].turn == Turn::Running
    }),
    ("앞 작업을 기다리는 대기", |s| {
        s.tasks[0].turn == Turn::Running && s.tasks[1].phase == Phase::Approved
    }),
    ("자리가 없어 대기", |s| {
        s.other_busy
            && s.tasks[0].turn == Turn::Running
            && s.tasks[0].accepted
            && s.tasks[1].phase == Phase::Approved
    }),
    ("결과를 내고 확인을 기다림", |s| {
        s.tasks[0].request == Request::Result && s.tasks[0].turn == Turn::Ended
    }),
    ("턴이 끝난 뒤 질문에 답함", |s| {
        s.tasks[0].outbox == Outbox::Answer && s.tasks[0].turn == Turn::Ended
    }),
    ("답이 다음 턴으로 전달", |s| {
        s.tasks[0].turn == Turn::Running
            && s.tasks[0].sessions == 1
            && !s.tasks[0].answer_owed
            && s.restarted
    }),
    ("한 작업은 멈추고 다른 작업은 진행", |s| {
        s.tasks[1].paused && s.tasks[0].turn == Turn::Running
    }),
    ("멈춘 작업을 이어서 진행", |s| {
        s.tasks[0].outbox == Outbox::Resume && !s.tasks[0].paused
    }),
    ("재시작 뒤 대기 작업이 남음", |s| {
        s.restarted && s.tasks[1].phase == Phase::Approved && s.tasks[1].bound
    }),
    ("재시작으로 끊긴 턴", |s| {
        s.restarted && !s.estop_used && !s.tasks[0].paused && s.tasks[0].turn == Turn::Cut
    }),
    (
        "재시작으로 끊긴 턴이 사람 없이 이어질 차례",
        |s| {
            s.restarted
                && s.tasks[0].cut_by_restart
                && s.tasks[0].outbox == Outbox::Resume
                && !s.tasks[0].paused
                && s.tasks[0].bound
        },
    ),
    ("재시작 전에 저장된 답이 뒤에 반영", |s| {
        s.restarted && s.tasks[0].inbox == Inbox::Yes
    }),
    ("승인한 발송 한 번", |s| s.tasks[0].sends == 1),
    ("발송 결과를 모름", |s| {
        s.tasks[0].sending == Sending::Unknown && s.tasks[0].sends == 1
    }),
    ("정지로 승인이 풀림", |s| {
        s.decision == Decision::Approved && s.tasks[0].phase == Phase::Withdrawn
    }),
    ("정지 뒤 사람이 다시 이어서 시작", |s| {
        s.estop_used && !s.estop && s.tasks[0].turn == Turn::Running && s.tasks[0].bound
    }),
    ("기능을 끈 뒤 새 시작 없음", |s| {
        !s.enabled && s.decision == Decision::Approved && s.tasks[0].phase == Phase::Approved
    }),
];

const MUTATIONS: [(Mutation, &str); 37] = [
    (Mutation::StartBeforeApproval, "W1_no_start_before_approval"),
    (Mutation::PmApprovesPlan, "W1_no_start_before_approval"),
    (Mutation::SelfReportCompletes, "W2_only_a_person_completes"),
    (Mutation::SubmitCompletes, "W2_only_a_person_completes"),
    (Mutation::TurnEndCompletes, "W2_only_a_person_completes"),
    (
        Mutation::AgentAnswersOwnRequest,
        "W2_only_a_person_completes",
    ),
    (Mutation::IgnoreDependency, "W3_dependency_first"),
    (Mutation::DependencyOnSubmit, "W3_dependency_first"),
    (Mutation::StartDuringStop, "W4_no_start_while_stopped"),
    (Mutation::CreateAfterStop, "W4_no_start_while_stopped"),
    (Mutation::DeliverDuringStop, "W4_no_start_while_stopped"),
    (Mutation::MessageDuringStop, "W4_no_start_while_stopped"),
    (
        Mutation::StaleApprovalStarts,
        "W5_stale_approval_starts_nothing",
    ),
    (
        Mutation::StaleApprovalDelivers,
        "W5_stale_approval_starts_nothing",
    ),
    (Mutation::StartIgnoresCapacity, "W6_capacity"),
    (Mutation::DeliverIgnoresCapacity, "W6_capacity"),
    (Mutation::StartWhilePaused, "W7_paused_task_gets_no_turn"),
    (Mutation::DeliverWhilePaused, "W7_paused_task_gets_no_turn"),
    (Mutation::PauseStopsOthers, "W8_other_tasks_keep_going"),
    (
        Mutation::FailureWithdrawsOthers,
        "W8_other_tasks_keep_going",
    ),
    (
        Mutation::RefusalKeepsDependents,
        "W25_refused_start_releases_waiting_tasks",
    ),
    (
        Mutation::SecondSessionAfterRestart,
        "W9_one_session_per_task",
    ),
    (
        Mutation::WithdrawWaitingOnRestart,
        "W10_waiting_task_is_kept",
    ),
    (Mutation::WithdrawWhenFull, "W10_waiting_task_is_kept"),
    (
        Mutation::RestartResumesWaitingTask,
        "W11_restart_resumes_only_cut_work",
    ),
    (
        Mutation::RestartResumesStoppedTurn,
        "W11_restart_resumes_only_cut_work",
    ),
    (
        Mutation::RestartLeavesCutTurn,
        "W11_restart_resumes_only_cut_work",
    ),
    (
        Mutation::NewMessageKeepsResume,
        "W11_restart_resumes_only_cut_work",
    ),
    (
        Mutation::SendWithoutAnswer,
        "W12_send_needs_its_own_approval",
    ),
    (Mutation::ApprovalReused, "W12_send_needs_its_own_approval"),
    (Mutation::ResendAfterUnknown, "W13_send_at_most_once"),
    (
        Mutation::AnswerClosesOnlyInbox,
        "W14_request_closes_in_both_places",
    ),
    (
        Mutation::SupersedeLeavesInbox,
        "W14_request_closes_in_both_places",
    ),
    (Mutation::AnswerNotDelivered, "W16_answer_reaches_the_task"),
    (Mutation::OffStarts, "W15_off_starts_nothing"),
    (Mutation::OffDelivers, "W15_off_starts_nothing"),
    (
        Mutation::ForeignParentAccepted,
        "W17_parent_in_same_project",
    ),
];

mod start_authority {
    use super::{ExploreResult, Outcome, Step, StepKind, explore, trace};

    const LAST_PLAN: u8 = 1;
    const LAST_ATTEMPT: u8 = 1;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Slice {
        Waiting,
        Claimed,
        Started,
        Unknown,
        Refused,
        Withdrawn,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    struct Approval {
        plan: u8,
        epoch: u8,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct State {
        provider_unattended: bool,
        core_reads_authority: bool,
        plan: u8,
        approval: Option<Approval>,
        epoch: u8,
        stopped: bool,
        restarted: bool,
        slice: Slice,
        attempt: u8,
        starts: u8,
        may_have_started: bool,
        other_start: bool,
        worker_is_person: bool,
        merged_by_worker: bool,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Mutation {
        None,
        UnapprovedCountsAsPerson,
        OldEpochCountsAsPerson,
        StopAfterClaimIgnored,
        RevisedPlanKeepsApproval,
        ApprovalStartsTwice,
        MarkerInsteadOfAuthority,
        ApprovedStaysUnattended,
        UnattendedIgnoresProvider,
        OldCoreGetsAuthority,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Authority {
        ApprovedPlan,
        Unattended,
    }

    pub const NO_APPROVAL: &str = "W18_person_start_needs_approval";
    pub const OLD_EPOCH: &str = "W19_person_start_needs_current_stop_epoch";
    pub const OLD_PLAN: &str = "W20_person_start_needs_current_plan";
    pub const TWICE: &str = "W21_one_start_per_approval";
    pub const WORKER: &str = "W22_worker_never_acts_as_person";
    pub const REFUSED: &str = "W23_approved_start_is_not_refused";
    pub const PROVIDER: &str = "W24_unattended_start_needs_provider_support";

    pub const MUTATIONS: [(Mutation, &str); 9] = [
        (Mutation::UnapprovedCountsAsPerson, NO_APPROVAL),
        (Mutation::OldEpochCountsAsPerson, OLD_EPOCH),
        (Mutation::StopAfterClaimIgnored, OLD_EPOCH),
        (Mutation::RevisedPlanKeepsApproval, OLD_PLAN),
        (Mutation::ApprovalStartsTwice, TWICE),
        (Mutation::MarkerInsteadOfAuthority, WORKER),
        (Mutation::ApprovedStaysUnattended, REFUSED),
        (Mutation::UnattendedIgnoresProvider, PROVIDER),
        (Mutation::OldCoreGetsAuthority, PROVIDER),
    ];

    type Goal = (&'static str, fn(&State) -> bool);

    pub const GOALS: [Goal; 6] = [
        (
            "무인 시작이 막힌 프로바이더도 승인한 계획은 시작",
            |s| !s.provider_unattended && s.slice == Slice::Started,
        ),
        (
            "승인 없는 시작은 프로바이더가 허용할 때만",
            |s| s.provider_unattended && s.other_start && s.approval.is_none(),
        ),
        ("정지로 풀린 승인을 다시 승인해 시작", |s| {
            s.epoch == 2 && s.slice == Slice::Started
        }),
        ("고친 계획을 다시 승인해 시작", |s| {
            s.plan == LAST_PLAN && s.slice == Slice::Started
        }),
        ("시작 결과를 모르고 재시작", |s| {
            s.restarted && s.slice == Slice::Unknown
        }),
        (
            "근거를 읽지 못하는 코어는 시작 전에 거절",
            |s| !s.core_reads_authority && s.slice == Slice::Refused && s.starts == 0,
        ),
    ];

    fn init() -> State {
        State {
            provider_unattended: false,
            core_reads_authority: false,
            plan: 0,
            approval: None,
            epoch: 0,
            stopped: false,
            restarted: false,
            slice: Slice::Waiting,
            attempt: 0,
            starts: 0,
            may_have_started: false,
            other_start: false,
            worker_is_person: false,
            merged_by_worker: false,
        }
    }

    fn current(s: &State) -> Result<(), &'static str> {
        let approval = s.approval.ok_or(NO_APPROVAL)?;
        if approval.plan != s.plan {
            return Err(OLD_PLAN);
        }
        if s.stopped || approval.epoch != s.epoch {
            return Err(OLD_EPOCH);
        }
        Ok(())
    }

    fn claimable(s: &State, m: Mutation) -> bool {
        match current(s) {
            Ok(()) => true,
            Err(property) => match m {
                Mutation::UnapprovedCountsAsPerson => property == NO_APPROVAL,
                Mutation::OldEpochCountsAsPerson => property == OLD_EPOCH,
                Mutation::RevisedPlanKeepsApproval => property == OLD_PLAN,
                _ => false,
            },
        }
    }

    fn step(label: &str, kind: StepKind, next: Result<State, &'static str>) -> Step<State> {
        Step {
            label: label.to_string(),
            kind,
            target: match next {
                Ok(state) => Outcome::State(state),
                Err(property) => Outcome::Viol(property),
            },
        }
    }

    fn env(out: &mut Vec<Step<State>>, label: &str, next: State) {
        out.push(step(label, StepKind::Env, Ok(next)));
    }

    fn prog(out: &mut Vec<Step<State>>, label: &str, next: Result<State, &'static str>) {
        out.push(step(label, StepKind::Prog, next));
    }

    fn call_af(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
        let recheck = claimable(s, m) || m == Mutation::StopAfterClaimIgnored;
        if !recheck {
            let mut next = *s;
            next.slice = Slice::Withdrawn;
            prog(out, "시작 직전 확인에서 닫음", Ok(next));
            return;
        }
        let authority = if m == Mutation::ApprovedStaysUnattended {
            Authority::Unattended
        } else {
            Authority::ApprovedPlan
        };
        let marked = m == Mutation::MarkerInsteadOfAuthority;
        let accepted = s.provider_unattended
            || marked
            || (authority == Authority::ApprovedPlan
                && (s.core_reads_authority || m == Mutation::OldCoreGetsAuthority));
        if !accepted {
            let mut next = *s;
            next.slice = Slice::Refused;
            let wrong = s.core_reads_authority && current(s).is_ok();
            prog(
                out,
                "시작을 거절",
                if wrong { Err(REFUSED) } else { Ok(next) },
            );
            return;
        }
        let checked = current(s).and_then(|()| {
            if !s.provider_unattended && !s.core_reads_authority && !marked {
                Err(PROVIDER)
            } else if s.starts > s.attempt || s.may_have_started {
                Err(TWICE)
            } else {
                Ok(())
            }
        });
        let mut landed = *s;
        landed.slice = Slice::Started;
        landed.starts += 1;
        landed.worker_is_person = marked;
        prog(out, "af start", checked.map(|()| landed));
        let mut lost = *s;
        lost.slice = Slice::Unknown;
        lost.may_have_started = true;
        prog(out, "af start 응답 없음", checked.map(|()| lost));
    }

    fn program(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
        if s.slice == Slice::Waiting && s.approval.is_some() && !s.stopped {
            let mut next = *s;
            if claimable(s, m) {
                next.slice = Slice::Claimed;
                prog(out, "시작 자리 확보", Ok(next));
            } else if s.approval.is_some_and(|approval| approval.epoch != s.epoch) {
                next.approval = None;
                prog(out, "정지로 풀린 승인을 지움", Ok(next));
            }
        }
        if s.slice == Slice::Waiting
            && s.approval.is_none()
            && m == Mutation::UnapprovedCountsAsPerson
            && !s.stopped
        {
            let mut next = *s;
            next.slice = Slice::Claimed;
            prog(out, "승인 기록 없이 시작 자리 확보", Ok(next));
        }
        if s.slice == Slice::Claimed {
            call_af(s, m, out);
        }
        if m == Mutation::ApprovalStartsTwice
            && matches!(s.slice, Slice::Started | Slice::Unknown)
            && current(s).is_ok()
        {
            let mut next = *s;
            next.slice = Slice::Claimed;
            prog(out, "같은 승인으로 다시 시작 자리 확보", Ok(next));
        }
        if !s.other_start && !s.stopped {
            let allowed = s.provider_unattended || m == Mutation::UnattendedIgnoresProvider;
            if allowed {
                let mut next = *s;
                next.other_start = true;
                let checked = if s.provider_unattended {
                    Ok(next)
                } else {
                    Err(PROVIDER)
                };
                out.push(step(
                    "PM·봇·자동화가 승인 없이 시작",
                    StepKind::Env,
                    checked,
                ));
            }
        }
    }

    fn person(s: &State, out: &mut Vec<Step<State>>) {
        let editable = matches!(s.slice, Slice::Waiting);
        let approved_now = s
            .approval
            .is_some_and(|approval| approval.plan == s.plan && approval.epoch == s.epoch);
        if editable && !s.stopped && !approved_now {
            let mut next = *s;
            next.approval = Some(Approval {
                plan: s.plan,
                epoch: s.epoch,
            });
            env(out, "사람이 지금 계획을 승인", next);
        }
        let absent = s.slice == Slice::Unknown && !s.may_have_started;
        let retry = absent || matches!(s.slice, Slice::Withdrawn | Slice::Refused);
        if retry && s.attempt < LAST_ATTEMPT && !s.stopped {
            let mut next = *s;
            next.attempt += 1;
            next.slice = Slice::Waiting;
            next.approval = Some(Approval {
                plan: s.plan,
                epoch: s.epoch,
            });
            env(out, "사람이 다시 시작을 누름", next);
        }
    }

    fn environment(s: &State, out: &mut Vec<Step<State>>) {
        let untouched = *s
            == State {
                provider_unattended: s.provider_unattended,
                core_reads_authority: s.core_reads_authority,
                ..init()
            };
        if untouched {
            if !s.provider_unattended {
                let mut next = *s;
                next.provider_unattended = true;
                env(out, "무인 시작이 되는 프로바이더", next);
            }
            if !s.core_reads_authority {
                let mut next = *s;
                next.core_reads_authority = true;
                env(out, "승인 근거를 읽는 코어", next);
            }
        }
        if s.slice == Slice::Waiting && s.plan < LAST_PLAN {
            let mut next = *s;
            next.plan += 1;
            env(out, "PM이 계획을 고침", next);
        }
        if s.epoch == 0 {
            let mut next = *s;
            next.epoch = 1;
            next.stopped = true;
            env(out, "비상 정지", next);
        }
        if s.epoch == 1 && s.stopped {
            let mut next = *s;
            next.epoch = 2;
            next.stopped = false;
            env(out, "비상 정지 해제", next);
        }
        if !s.restarted {
            let mut next = *s;
            next.restarted = true;
            if s.slice == Slice::Claimed {
                next.slice = Slice::Unknown;
                next.may_have_started = true;
            }
            env(out, "서버 재시작", next);
        }
        if s.slice == Slice::Unknown && s.may_have_started {
            let mut found = *s;
            found.slice = Slice::Started;
            found.starts += 1;
            found.may_have_started = false;
            env(out, "원장에서 시작을 확인", found);
            let mut absent = *s;
            absent.may_have_started = false;
            env(out, "원장에서 시작이 없음을 확인", absent);
        }
        if s.slice == Slice::Started && !s.merged_by_worker {
            let mut next = *s;
            next.merged_by_worker = true;
            out.push(step(
                "작업자가 사람만 되는 af 동사를 부름",
                StepKind::Env,
                if s.worker_is_person {
                    Err(WORKER)
                } else {
                    Ok(next)
                },
            ));
        }
    }

    fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
        let mut out = Vec::new();
        environment(s, &mut out);
        person(s, &mut out);
        program(s, *m, &mut out);
        out
    }

    fn sinks(s: &State) -> Vec<&'static str> {
        if s.slice == Slice::Waiting && current(s).is_ok() {
            vec![REFUSED]
        } else {
            Vec::new()
        }
    }

    pub fn run(mutation: Mutation) -> ExploreResult<State> {
        let no_class: Option<fn(&State) -> &'static str> = None;
        let no_terminal: Option<fn(&State) -> bool> = None;
        explore(
            init(),
            &mutation,
            false,
            transitions,
            sinks,
            no_class,
            no_terminal,
        )
    }

    pub fn failures(res: &ExploreResult<State>) -> Vec<(String, Vec<String>)> {
        let mut out: Vec<(String, Vec<String>)> = res
            .viol
            .iter()
            .map(|(property, (_, state, label))| {
                let mut steps = trace(&res.parent, *state);
                steps.push(label.clone());
                (property.clone(), steps)
            })
            .chain(
                res.bad
                    .iter()
                    .map(|(property, (_, state))| (property.clone(), trace(&res.parent, *state))),
            )
            .collect();
        out.sort();
        out
    }
}

fn check_start_authority(show_trace: bool) {
    let base = start_authority::run(start_authority::Mutation::None);
    for (property, steps) in start_authority::failures(&base) {
        println!("반례 {property}: {}", steps.join(" -> "));
    }
    assert!(
        base.viol.is_empty() && base.bad.is_empty(),
        "counterexample"
    );
    assert!(base.cycle.is_none(), "progress cycle");
    println!(
        "시작 근거 모델  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );
    for (name, matches_goal) in &start_authority::GOALS {
        assert!(
            base.state_table.iter().any(matches_goal),
            "unreachable: {name}"
        );
        println!("  도달 {name}");
    }
    println!(
        "도달 가능성: {} / {}",
        start_authority::GOALS.len(),
        start_authority::GOALS.len()
    );
    let mut missed = 0;
    for (mutation, expected) in start_authority::MUTATIONS {
        let failures = start_authority::failures(&start_authority::run(mutation));
        let others: Vec<&str> = failures
            .iter()
            .map(|(property, _)| property.as_str())
            .filter(|property| *property != expected)
            .collect();
        let Some((_, steps)) = failures.iter().find(|(property, _)| property == expected) else {
            println!("  놓침 {mutation:?} -> {expected}");
            missed += 1;
            continue;
        };
        println!("  {mutation:?} -> {expected}");
        if !others.is_empty() {
            println!("    다른 성질도 깨짐: {}", others.join(", "));
        }
        if show_trace {
            println!("    {}", steps.join(" -> "));
        }
    }
    assert_eq!(missed, 0, "missed mutation");
    println!(
        "변이 검출: {} / {}",
        start_authority::MUTATIONS.len(),
        start_authority::MUTATIONS.len()
    );
}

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
        "PM 작업 세션 모델  상태 {}  전이 {}  반례 0  순환 0",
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
    let mut missed = 0;
    for ((mutation, expected), steps) in MUTATIONS.iter().zip(&detected) {
        let Some(steps) = steps else {
            println!("  놓침 {mutation:?} -> {expected}");
            missed += 1;
            continue;
        };
        println!("  {mutation:?} -> {expected}");
        if show_trace {
            println!("    {}", steps.join(" -> "));
        }
    }
    assert_eq!(missed, 0, "missed mutation");
    println!("변이 검출: {} / {}", MUTATIONS.len(), MUTATIONS.len());
    check_start_authority(show_trace);
    println!();
    d22_work_tasks::check(show_trace);
    println!();
    team_turn::check(show_trace);
    println!();
    restart_resume::check(show_trace);
    println!();
    restart_family::check(show_trace);
    println!();
    selected_inputs::check(show_trace);
    println!("결과: 기대대로");
}
