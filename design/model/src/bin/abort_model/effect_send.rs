use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Publish,
    Ask,
    Ready,
    Claimed,
    Sending,
    InFlight,
    Recorded,
    Held,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Gate {
    Prior,
    Owner,
    Body,
    Target,
    Expiry,
    Once,
    Uncertain,
    Cancel,
    Restart,
    Late,
    Durable,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    stage: Stage,
    published: bool,
    approved: bool,
    body: bool,
    target: bool,
    expired: bool,
    sent: u8,
    stopped: Option<Gate>,
    closed: bool,
    success: bool,
}

fn explore(missing: Option<Gate>) -> Result<usize, Gate> {
    use Stage::*;
    let mut seen = BTreeSet::new();
    let mut pending = vec![State {
        stage: Publish,
        published: false,
        approved: false,
        body: true,
        target: true,
        expired: false,
        sent: 0,
        stopped: None,
        closed: false,
        success: false,
    }];
    while let Some(s) = pending.pop() {
        if !seen.insert(s) {
            continue;
        }
        let next = |stage| State { stage, ..s };
        if matches!(s.stage, Done | Held) {
            if !s.closed {
                return Err(Gate::Durable);
            }
            if s.stage == Done && s.stopped.is_some() {
                return Err(Gate::Late);
            }
            if s.sent > 1 {
                return Err(Gate::Uncertain);
            }
            continue;
        }
        if s.stopped.is_none() && s.stage != Sending {
            for stop in [Gate::Cancel, Gate::Restart] {
                pending.push(State {
                    stopped: Some(stop),
                    ..s
                });
            }
        }
        match s.stage {
            Publish => {
                pending.push(State {
                    published: true,
                    ..next(Ask)
                });
                if missing == Some(Gate::Prior) {
                    pending.push(next(Ask))
                }
            }
            Ask => {
                pending.push(State {
                    approved: true,
                    ..next(Ready)
                });
                if missing == Some(Gate::Owner) {
                    pending.push(next(Ready))
                }
            }
            Ready | Claimed => {
                if let Some(stop) = s.stopped
                    && missing != Some(stop)
                {
                    continue;
                }
                pending.push(State { body: false, ..s });
                pending.push(State { target: false, ..s });
                pending.push(State { expired: true, ..s });
                if !s.body && missing != Some(Gate::Body)
                    || !s.target && missing != Some(Gate::Target)
                    || s.expired && missing != Some(Gate::Expiry)
                    || s.sent > 0 && missing != Some(Gate::Once)
                {
                    continue;
                }
                if s.stage == Ready {
                    pending.push(next(Claimed));
                    continue;
                }
                pending.push(State {
                    sent: s.sent + 1,
                    ..next(Sending)
                });
            }
            Sending => {
                if let Some(stop) = s.stopped {
                    return Err(stop);
                }
                for (ok, gate) in [
                    (s.published, Gate::Prior),
                    (s.approved, Gate::Owner),
                    (s.body, Gate::Body),
                    (s.target, Gate::Target),
                    (!s.expired, Gate::Expiry),
                    (s.sent == 1, Gate::Once),
                ] {
                    if !ok {
                        return Err(gate);
                    }
                }
                pending.extend([next(InFlight), next(Ready)]);
            }
            InFlight => {
                for success in [false, true] {
                    pending.push(State {
                        success,
                        closed: true,
                        ..next(Recorded)
                    });
                }
            }
            Recorded => {
                if !s.success {
                    pending.push(State {
                        sent: s.sent + u8::from(missing == Some(Gate::Uncertain)),
                        ..next(Held)
                    });
                    continue;
                }
                let needs_you = s.stopped.is_none();
                if needs_you || missing == Some(Gate::Late) {
                    pending.push(next(Done));
                }
                pending.push(State {
                    closed: missing != Some(Gate::Durable) && s.closed,
                    ..next(Held)
                });
            }
            Done | Held => unreachable!(),
        }
    }
    assert!(seen.iter().any(|s| s.stage == Done));
    assert!(
        seen.iter()
            .any(|s| s.stage == Held && s.stopped.is_some() && s.success && s.closed)
    );
    Ok(seen.len())
}

pub fn check() -> bool {
    let Ok(states) = explore(None) else {
        return false;
    };
    let gates = [
        Gate::Prior,
        Gate::Owner,
        Gate::Body,
        Gate::Target,
        Gate::Expiry,
        Gate::Once,
        Gate::Uncertain,
        Gate::Cancel,
        Gate::Restart,
        Gate::Late,
        Gate::Durable,
    ];
    let caught = gates
        .iter()
        .filter(|&&g| explore(Some(g)) == Err(g))
        .count();
    println!(
        "U18 effect_send 상태 {states}개, 반례 0건, 변이 검출 {caught}/{}",
        gates.len()
    );
    caught == gates.len()
}
