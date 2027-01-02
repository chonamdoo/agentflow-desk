use std::collections::BTreeSet;

#[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq, Debug)]
enum Gate {
    Cancel,
    Estop,
    Disabled,
    Restart,
    Limit,
    Preserve,
    Verify,
}

#[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq)]
enum Phase {
    Check,
    Call,
    Verify,
    NeedsYou,
    Advanced,
}

#[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq)]
struct State {
    phase: Phase,
    attempts: u8,
    stopped: Option<Gate>,
    preserved: bool,
    clean: bool,
}

fn explore(limit: u8, missing: Option<Gate>) -> Result<usize, Gate> {
    let mut seen = BTreeSet::new();
    let mut pending = vec![State {
        phase: Phase::Check,
        attempts: 0,
        stopped: None,
        preserved: true,
        clean: false,
    }];
    while let Some(s) = pending.pop() {
        if !seen.insert(s) {
            continue;
        }
        if s.attempts > limit {
            return Err(Gate::Limit);
        }
        if let Some(stop) = s.stopped
            && s.phase != Phase::NeedsYou
        {
            return Err(stop);
        }
        if s.phase == Phase::Advanced {
            if !s.preserved {
                return Err(Gate::Preserve);
            }
            if !s.clean {
                return Err(Gate::Verify);
            }
            continue;
        }
        if s.phase == Phase::NeedsYou {
            continue;
        }
        let fail = State {
            phase: Phase::NeedsYou,
            ..s
        };
        for gate in [Gate::Cancel, Gate::Estop, Gate::Disabled, Gate::Restart] {
            pending.push(State {
                stopped: Some(gate),
                ..if missing == Some(gate) { s } else { fail }
            });
        }
        pending.push(fail);
        match s.phase {
            Phase::Check | Phase::Verify => {
                pending.push(State {
                    phase: Phase::Advanced,
                    clean: true,
                    ..s
                });
                if missing == Some(Gate::Verify) {
                    pending.push(State {
                        phase: Phase::Advanced,
                        ..s
                    });
                }
                if s.attempts < limit || missing == Some(Gate::Limit) {
                    pending.push(State {
                        phase: Phase::Call,
                        attempts: s.attempts + 1,
                        ..s
                    });
                }
            }
            Phase::Call => {
                pending.push(State {
                    phase: Phase::Verify,
                    ..s
                });
                if missing == Some(Gate::Preserve) {
                    pending.push(State {
                        phase: Phase::Verify,
                        preserved: false,
                        ..s
                    });
                }
            }
            _ => unreachable!(),
        }
    }
    Ok(seen.len())
}

pub fn check() -> bool {
    let mut states = 0;
    let mut caught = 0;
    for limit in 1..=3 {
        let Ok(count) = explore(limit, None) else {
            return false;
        };
        states += count;
        for gate in [
            Gate::Cancel,
            Gate::Estop,
            Gate::Disabled,
            Gate::Restart,
            Gate::Limit,
            Gate::Preserve,
            Gate::Verify,
        ] {
            if explore(limit, Some(gate)) == Err(gate) {
                caught += 1;
            }
        }
    }
    println!("U18 bounded_repair 상태 {states}개, 반례 0건, 변이 검출 {caught}/21");
    caught == 21
}
