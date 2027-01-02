use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Decision {
    Open,
    Joined,
    Failed,
    Cancelled,
    Interrupted,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gate {
    Single,
    Complete,
    Failure,
    Cancel,
    Restart,
    Generation,
    EStop,
    PolicyGeneration,
    Atomic,
    Taint,
    Ceiling,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    done: u8,
    published: u8,
    decision: Decision,
    commits: u8,
    taint: u8,
    ceiling: u8,
    stale: bool,
    estop: bool,
    policy_generation: u8,
}

fn explore(n: u8, initial: (u8, u8), missing: Option<Gate>) -> Result<usize, Gate> {
    use Decision::*;
    let all = (1 << n) - 1;
    let mut queue = vec![State {
        done: 0,
        published: 0,
        decision: Open,
        commits: 0,
        taint: initial.0,
        ceiling: initial.1,
        stale: false,
        estop: false,
        policy_generation: 1,
    }];
    let mut seen = BTreeSet::new();
    while let Some(s) = queue.pop() {
        if !seen.insert(s) {
            continue;
        }
        if s.stale {
            return Err(Gate::Generation);
        }
        if s.commits > 1 {
            return Err(match s.decision {
                Failed => Gate::Failure,
                Cancelled => Gate::Cancel,
                Interrupted => Gate::Restart,
                _ => Gate::Single,
            });
        }
        if s.decision == Joined {
            if s.estop {
                return Err(Gate::EStop);
            }
            if s.policy_generation != 1 {
                return Err(Gate::PolicyGeneration);
            }
            if s.done != all || s.published != all {
                return Err(Gate::Complete);
            }
            if s.taint != 1 {
                return Err(Gate::Taint);
            }
            if s.ceiling != 0 {
                return Err(Gate::Ceiling);
            }
        } else if s.published != 0 {
            return Err(Gate::Atomic);
        }
        match s.decision {
            Open => {
                if s.estop {
                    queue.push(State {
                        estop: false,
                        policy_generation: 2,
                        ..s
                    });
                } else {
                    queue.push(State { estop: true, ..s });
                    queue.push(State {
                        policy_generation: 2,
                        ..s
                    });
                }
                for decision in [Failed, Cancelled, Interrupted] {
                    queue.push(State {
                        decision,
                        commits: 1,
                        ..s
                    });
                }
            }
            Failed if missing == Some(Gate::Failure) => {}
            Cancelled if missing == Some(Gate::Cancel) => {}
            Interrupted if missing == Some(Gate::Restart) => {}
            Joined if missing == Some(Gate::Single) => {}
            _ => continue,
        }
        for branch in 0..n {
            for generation in [0, 1] {
                if generation != 1 && missing != Some(Gate::Generation) {
                    continue;
                }
                let mut next = State {
                    done: s.done | 1 << branch,
                    stale: generation != 1,
                    ..s
                };
                if missing == Some(Gate::Atomic) {
                    next.published = next.done
                }
                if next.done == all || missing == Some(Gate::Complete) {
                    if (s.estop && missing != Some(Gate::EStop))
                        || (s.policy_generation != 1 && missing != Some(Gate::PolicyGeneration))
                    {
                        queue.push(State {
                            decision: Interrupted,
                            commits: 1,
                            ..s
                        });
                        continue;
                    }
                    next.commits += 1;
                    next.published = next.done;
                    if s.decision == Open {
                        next.decision = Joined
                    }
                    for b in 0..n {
                        let (taint, ceiling) = if b == 0 { (1, 0) } else { (0, 3) };
                        if missing != Some(Gate::Taint) {
                            next.taint = next.taint.max(taint)
                        }
                        if missing != Some(Gate::Ceiling) {
                            next.ceiling = next.ceiling.min(ceiling)
                        }
                    }
                }
                queue.push(next);
            }
        }
    }
    for goal in [Joined, Failed, Cancelled, Interrupted] {
        assert!(seen.iter().any(|s| s.decision == goal && s.commits == 1));
    }
    Ok(seen.len())
}

pub fn check() -> bool {
    let gates = [
        Gate::Single,
        Gate::Complete,
        Gate::Failure,
        Gate::Cancel,
        Gate::Restart,
        Gate::Generation,
        Gate::EStop,
        Gate::PolicyGeneration,
        Gate::Atomic,
        Gate::Taint,
        Gate::Ceiling,
    ];
    let mut states = 0;
    let mut caught = 0;
    for n in 2..=4 {
        for initial in [(0, 3), (1, 1), (0, 0)] {
            let Ok(count) = explore(n, initial, None) else {
                return false;
            };
            states += count;
        }
        caught += gates
            .iter()
            .filter(|&&gate| explore(n, (0, 3), Some(gate)) == Err(gate))
            .count();
    }
    println!(
        "U18 parallel 상태 {states}개, 반례 0건, 변이 검출 {caught}/{}",
        3 * gates.len()
    );
    caught == 3 * gates.len()
}
