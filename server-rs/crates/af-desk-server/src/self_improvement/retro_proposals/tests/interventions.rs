use super::*;
use af_factory_core::{
    EventRecord, ItemEvent, MetricsExtras, WorkType, compute_metrics_with_extras,
};

#[test]
fn factory_actions_and_retro_signals_keep_their_own_units() {
    let events = [
        EventRecord {
            item_id: "work".into(),
            seq: 1,
            event: ItemEvent::Admitted {
                by: "owner".into(),
                work_type: WorkType::Bug,
                request_id: "request".into(),
            },
            at: 100,
        },
        EventRecord {
            item_id: "work".into(),
            seq: 2,
            event: ItemEvent::Resume,
            at: 110,
        },
    ];
    let factory = compute_metrics_with_extras(
        &events,
        &[],
        &[],
        &[],
        MetricsExtras {
            resolved_inbox_items: 1,
            revise_rounds: None,
        },
    );
    let mut input = sample_retro_json(json!([]));
    input["outcomes"]["blocked_events"] = json!(1);
    let report = parse_af_retro_value(&input).unwrap();
    let retro = project_retro_proposals(
        &report,
        &RetroProposalContext {
            project_id: "proj-alpha".into(),
            provenance: "ledger",
            ..Default::default()
        },
    )
    .unwrap();
    let signals = &retro["metricsSummary"]["humanInterventions"];
    assert_eq!(factory.human_interventions, 3);
    assert_eq!(signals, 1);
    eprintln!(
        "factory actions={} retro signals={signals}",
        factory.human_interventions
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    MissingContext,
    RequiredApproval,
    ProductChoice,
    Recovery,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Task<'a> {
    id: &'a str,
    status: &'a str,
    exact: bool,
    comparable: bool,
    approval_required: bool,
    events: &'a [(&'a str, Reason)],
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Sample {
    active: usize,
    excluded: usize,
    terminal: usize,
    aborted: usize,
    unknown: usize,
    redirected: usize,
    missing_approval: usize,
    events: usize,
}

impl Sample {
    fn redirects(&self) -> Option<(usize, usize)> {
        let known = self.terminal - self.unknown;
        (known > 0).then_some((self.redirected, known))
    }
    fn unknowns(&self) -> Option<(usize, usize)> {
        (self.terminal > 0).then_some((self.unknown, self.terminal))
    }
}

fn confirmed_events<'a>(task: &Task<'a>) -> Option<std::collections::BTreeMap<&'a str, Reason>> {
    if !task.exact {
        return None;
    }
    let mut events = std::collections::BTreeMap::new();
    for &(id, reason) in task.events {
        if id.is_empty()
            || reason == Reason::Unknown
            || events.insert(id, reason).is_some_and(|old| old != reason)
        {
            return None;
        }
    }
    Some(events)
}

fn measure(tasks: &[Task<'_>]) -> Sample {
    let mut sample = Sample::default();
    let mut grouped = std::collections::BTreeMap::new();
    for task in tasks {
        grouped.entry(task.id).or_insert_with(Vec::new).push(task);
    }
    for rows in grouped.values() {
        let task = rows[0];
        if rows
            .iter()
            .any(|row| row.status != task.status || row.comparable != task.comparable)
        {
            sample.excluded += 1;
            continue;
        }
        match task.status {
            "active" => {
                sample.active += 1;
                continue;
            }
            "done" | "aborted" if task.comparable => {}
            _ => {
                sample.excluded += 1;
                continue;
            }
        }
        sample.terminal += 1;
        sample.aborted += usize::from(task.status == "aborted");
        let Some(events) = confirmed_events(task) else {
            sample.unknown += 1;
            continue;
        };
        if rows[1..].iter().any(|row| {
            row.approval_required != task.approval_required
                || confirmed_events(row).as_ref() != Some(&events)
        }) {
            sample.unknown += 1;
            continue;
        }
        if task.approval_required && !events.values().any(|v| *v == Reason::RequiredApproval) {
            sample.missing_approval += 1;
            sample.unknown += 1;
            continue;
        }
        sample.events += events.len();
        sample.redirected += usize::from(events.values().any(|v| *v == Reason::MissingContext));
    }
    sample
}

#[test]
fn redirections_count_exact_terminal_tasks_and_preserve_unknowns() {
    use Reason::*;
    let base = Task {
        id: "task-0",
        status: "done",
        exact: true,
        comparable: true,
        approval_required: false,
        events: &[("a", MissingContext), ("b", MissingContext)],
    };
    let approval = Task {
        id: "task-1",
        events: &[("c", RequiredApproval)],
        approval_required: true,
        ..base
    };
    let unknown = Task {
        id: "task-2",
        events: &[("g", Unknown)],
        ..base
    };
    let mut tasks = [
        base,
        approval,
        Task {
            id: "task-3",
            events: &[("d", ProductChoice)],
            ..base
        },
        Task {
            id: "task-4",
            events: &[("e", Recovery)],
            status: "aborted",
            ..base
        },
        unknown,
        Task {
            id: "task-5",
            status: "active",
            ..base
        },
        Task {
            id: "task-6",
            comparable: false,
            ..base
        },
    ];
    let sample = measure(&tasks);
    assert_eq!(sample.redirects(), Some((1, 4)));
    assert_eq!(sample.unknowns(), Some((1, 5)));
    assert_eq!(
        (
            sample.aborted,
            sample.active,
            sample.excluded,
            sample.missing_approval,
            sample.events
        ),
        (1, 1, 1, 0, 5)
    );
    tasks[0].events = &[
        ("a", MissingContext),
        ("a", MissingContext),
        ("b", MissingContext),
    ];
    assert_eq!(measure(&tasks), sample);
    let mut duplicate = tasks.to_vec();
    duplicate.push(tasks[0]);
    assert_eq!(measure(&duplicate), sample);
    duplicate.push(Task {
        events: &[("b", MissingContext), ("a", MissingContext)],
        ..base
    });
    assert_eq!(measure(&duplicate), sample);
    for conflicting in [
        Task {
            status: "aborted",
            ..approval
        },
        Task {
            comparable: false,
            ..approval
        },
    ] {
        let excluded = measure(&[approval, conflicting]);
        assert_eq!((excluded.excluded, excluded.terminal), (1, 0));
    }
    let clean = measure(&[Task {
        events: &[],
        ..base
    }]);
    assert_eq!(clean.redirects(), Some((0, 1)));
    assert_eq!(clean.unknowns(), Some((0, 1)));
    let incomplete = measure(&[Task {
        exact: false,
        ..approval
    }]);
    assert_eq!(incomplete.missing_approval, 0);
    assert_eq!(incomplete.redirects(), None);
    let partial = Task {
        exact: false,
        events: &[],
        ..approval
    };
    let conflict = Task {
        events: &[("c", RequiredApproval), ("c", Recovery)],
        ..approval
    };
    let reverse = Task {
        events: &[("c", Recovery), ("c", RequiredApproval)],
        ..approval
    };
    for observations in [
        &[partial][..],
        &[conflict],
        &[reverse],
        &[approval, partial],
        &[partial, approval],
    ] {
        let observed = measure(observations);
        assert_eq!(observed.unknowns(), Some((1, 1)));
        assert_eq!(observed.missing_approval, 0);
    }
    let missing = measure(&[Task {
        events: &[("d", ProductChoice)],
        ..approval
    }]);
    assert_eq!(missing.missing_approval, 1);
    assert_eq!(missing.redirects(), None);
    assert_eq!(measure(&[]).unknowns(), None);
    for task in [
        unknown,
        Task {
            exact: false,
            ..base
        },
        Task {
            events: &[("a", Recovery), ("a", MissingContext)],
            ..base
        },
    ] {
        assert_eq!(measure(&[task]).redirects(), None);
        assert_eq!(measure(&[task]).unknowns(), Some((1, 1)));
    }
    eprintln!(
        "redirects={:?} unknown={:?} aborted={}/{} {sample:?} missing approval -> hold",
        sample.redirects(),
        sample.unknowns(),
        sample.aborted,
        sample.terminal
    );
}
