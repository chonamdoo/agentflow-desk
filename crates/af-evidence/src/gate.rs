//! Gate outcomes and the stack result (design §9 (1)–(4), `unavailable` r2
//! G5, #119·#127·#382).
//!
//! One gate: an exec failure before the program ran (`ENOENT`, `EACCES`,
//! `ENOEXEC`, …) or exit 126/127 is `unavailable` (neither failure nor RED);
//! a timeout or a missing supervision receipt (group not reaped) is `error`;
//! a test gate's missing or damaged JUnit receipt is `error` (v2.10.13); exit
//! ≠ 0, a JUnit receipt with zero executed tests (passed + failed + error —
//! a skipped case is not executed, §32.x) or with a failed/error case is
//! `fail`; exit 0 otherwise is `green`. A gate that is not a test gate and
//! wrote no JUnit (`NotRequired`, a build) is judged by its exit code alone.
//!
//! A `network: none` gate whose child could not enter its network namespace
//! is `unavailable(network_isolation_unavailable)` (§32.x).
//!
//! The stack: a required `unavailable` blocks (`gate_unavailable`); any
//! `error` — optional gates included, a timed-out gate is never green —
//! makes the result `error`; a required `fail` makes it `fail`; otherwise
//! `green`. Optional `unavailable`/`fail` gates are recorded only.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Green,
    Fail,
    Error,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GateMode {
    #[default]
    Enforce,
    Observe,
}

impl GateMode {
    pub fn as_str(self) -> &'static str {
        match self {
            GateMode::Enforce => "enforce",
            GateMode::Observe => "observe",
        }
    }
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Green => "green",
            Outcome::Fail => "fail",
            Outcome::Error => "error",
            Outcome::Unavailable => "unavailable",
        }
    }
}

/// What the supervisor observed of one gate run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observed {
    /// The symbolic errno of a failure before the program ran.
    pub spawn_error: Option<String>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub unreaped: bool,
    pub receipt: Receipt,
}

/// The gate's JUnit receipt as the controller found it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Receipt {
    /// Not a test gate and it wrote none.
    #[default]
    NotRequired,
    /// A test gate (or a gate that started one) wrote none.
    Absent,
    /// Present but not a JUnit document.
    Damaged,
    Parsed {
        tests: usize,
        /// Passed + failed + error cases; skipped ones are not executed.
        executed: usize,
        failing: usize,
    },
}

/// Exec failures that mean "could not start" (§9 `unavailable`).
pub const EXEC_UNAVAILABLE: [&str; 5] = ["ENOENT", "EACCES", "ENOEXEC", "ENOTDIR", "ELOOP"];

/// The symbolic spawn error of a child that could not enter its network
/// namespace (`af_sandbox::errno_name(ISOLATION_FAILED_ERRNO)`).
pub const ISOLATION_FAILED: &str = "network_isolation_failed";

/// The gate reason when a `network: none` gate cannot be isolated (§32.x
/// feat/1b-network-gates).
pub const NETWORK_UNAVAILABLE: &str = "network_isolation_unavailable";

/// The outcome of one gate and its reason.
pub fn classify(o: &Observed) -> (Outcome, String) {
    if let Some(errno) = &o.spawn_error {
        if errno == ISOLATION_FAILED {
            // §32.x feat/1b-network-gates: the gate could not get its own
            // network namespace and did not run — never run with the host's.
            return (Outcome::Unavailable, NETWORK_UNAVAILABLE.to_owned());
        }
        if EXEC_UNAVAILABLE.contains(&errno.as_str()) {
            return (
                Outcome::Unavailable,
                format!("exec_{}", errno.to_lowercase()),
            );
        }
        return (Outcome::Error, format!("spawn_{}", errno.to_lowercase()));
    }
    if o.timed_out {
        return (Outcome::Error, "timeout".to_owned());
    }
    if o.unreaped {
        return (Outcome::Error, "unreaped".to_owned());
    }
    match (o.exit_code, o.signal) {
        (Some(126), _) => (Outcome::Unavailable, "exit_126".to_owned()),
        (Some(127), _) => (Outcome::Unavailable, "exit_127".to_owned()),
        (Some(0), _) => match o.receipt {
            Receipt::Absent => (Outcome::Error, "no_receipt".to_owned()),
            Receipt::Damaged => (Outcome::Error, "receipt_damaged".to_owned()),
            Receipt::Parsed { executed: 0, .. } => (Outcome::Fail, "no_tests".to_owned()),
            Receipt::Parsed { failing, .. } if failing > 0 => {
                (Outcome::Fail, "failed_cases".to_owned())
            }
            _ => (Outcome::Green, "exit_0".to_owned()),
        },
        (Some(code), _) => (Outcome::Fail, format!("exit_{code}")),
        (None, Some(9)) if o.receipt == Receipt::Absent => {
            (Outcome::Error, "no_receipt".to_owned())
        }
        (None, Some(sig)) => (Outcome::Fail, format!("signal_{sig}")),
        (None, None) => (Outcome::Error, "no_receipt".to_owned()),
    }
}

/// The stack result over `(required, outcome)` of every gate, with the
/// reason recorded in `evidence.verify.reason`.
pub fn aggregate(gates: &[(bool, Outcome)]) -> (Outcome, Option<&'static str>) {
    if gates
        .iter()
        .any(|(required, o)| *required && *o == Outcome::Unavailable)
    {
        return (Outcome::Unavailable, Some("gate_unavailable"));
    }
    if gates.iter().any(|(_, o)| *o == Outcome::Error) {
        return (Outcome::Error, Some("gate_error"));
    }
    if gates
        .iter()
        .any(|(required, o)| *required && *o == Outcome::Fail)
    {
        return (Outcome::Fail, None);
    }
    (Outcome::Green, None)
}

pub fn aggregate_with_mode(gates: &[(bool, Outcome, GateMode)]) -> (Outcome, Option<&'static str>) {
    let enforceable: Vec<(bool, Outcome)> = gates
        .iter()
        .filter(|(_, _, mode)| *mode == GateMode::Enforce)
        .map(|(req, out, _)| (*req, *out))
        .collect();
    aggregate(&enforceable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exited(code: i32) -> Observed {
        Observed {
            exit_code: Some(code),
            ..Observed::default()
        }
    }

    #[test]
    fn a_gate_that_could_not_be_isolated_is_unavailable_not_red() {
        let o = Observed {
            spawn_error: Some(ISOLATION_FAILED.into()),
            ..Observed::default()
        };
        assert_eq!(
            classify(&o),
            (Outcome::Unavailable, NETWORK_UNAVAILABLE.to_owned())
        );
        assert_eq!(
            aggregate(&[(true, Outcome::Unavailable), (true, Outcome::Green)]),
            (Outcome::Unavailable, Some("gate_unavailable"))
        );
    }

    #[test]
    fn exec_failures_and_126_127_are_unavailable_not_red() {
        let missing = Observed {
            spawn_error: Some("ENOENT".into()),
            ..Observed::default()
        };
        assert_eq!(classify(&missing).0, Outcome::Unavailable);
        assert_eq!(classify(&exited(127)).0, Outcome::Unavailable);
        assert_eq!(classify(&exited(126)).0, Outcome::Unavailable);
        assert_eq!(classify(&exited(1)).0, Outcome::Fail);
        assert_eq!(classify(&exited(0)).0, Outcome::Green);
    }

    /// Mutation guard (M-1): a gate killed by a signal, and an unreaped one,
    /// is never green — even when the receipt it left reads clean, and a
    /// signal death is a red gate, not an environment error.
    #[test]
    fn a_gate_killed_by_a_signal_is_red_never_green() {
        let killed = Observed {
            signal: Some(9),
            receipt: Receipt::Parsed {
                tests: 3,
                executed: 3,
                failing: 0,
            },
            ..Observed::default()
        };
        assert_eq!(classify(&killed), (Outcome::Fail, "signal_9".into()));
        let without_receipt = Observed {
            receipt: Receipt::Absent,
            ..killed.clone()
        };
        assert_eq!(
            classify(&without_receipt),
            (Outcome::Error, "no_receipt".into())
        );
        let build = Observed {
            receipt: Receipt::NotRequired,
            ..killed
        };
        assert_eq!(classify(&build), (Outcome::Fail, "signal_9".into()));
        let unreaped = Observed {
            unreaped: true,
            ..exited(0)
        };
        assert_eq!(classify(&unreaped), (Outcome::Error, "unreaped".into()));
    }

    #[test]
    fn timeout_and_missing_receipt_are_errors_and_zero_tests_fail() {
        let slow = Observed {
            timed_out: true,
            exit_code: Some(0),
            ..Observed::default()
        };
        assert_eq!(classify(&slow), (Outcome::Error, "timeout".into()));
        assert_eq!(classify(&Observed::default()).0, Outcome::Error);
        let empty = Observed {
            receipt: Receipt::Parsed {
                tests: 0,
                executed: 0,
                failing: 0,
            },
            ..exited(0)
        };
        assert_eq!(classify(&empty), (Outcome::Fail, "no_tests".into()));
        let all_skipped = Observed {
            receipt: Receipt::Parsed {
                tests: 2,
                executed: 0,
                failing: 0,
            },
            ..exited(0)
        };
        assert_eq!(classify(&all_skipped), (Outcome::Fail, "no_tests".into()));
        let some_skipped = Observed {
            receipt: Receipt::Parsed {
                tests: 2,
                executed: 1,
                failing: 0,
            },
            ..exited(0)
        };
        assert_eq!(classify(&some_skipped), (Outcome::Green, "exit_0".into()));
        // A build-type gate that writes no JUnit has no zero-tests rule.
        assert_eq!(classify(&exited(0)), (Outcome::Green, "exit_0".into()));
        let failing = Observed {
            receipt: Receipt::Parsed {
                tests: 2,
                executed: 2,
                failing: 1,
            },
            ..exited(0)
        };
        assert_eq!(classify(&failing).0, Outcome::Fail);
        for receipt in [Receipt::Absent, Receipt::Damaged] {
            let missing = Observed {
                receipt,
                ..exited(0)
            };
            assert_eq!(classify(&missing).0, Outcome::Error);
        }
    }

    #[test]
    fn optional_gates_only_count_when_they_time_out() {
        use Outcome::*;
        assert_eq!(aggregate(&[(true, Green), (false, Unavailable)]).0, Green);
        assert_eq!(aggregate(&[(true, Green), (false, Fail)]).0, Green);
        assert_eq!(aggregate(&[(true, Green), (false, Error)]).0, Error);
        assert_eq!(
            aggregate(&[(true, Fail), (true, Unavailable)]).0,
            Unavailable
        );
        assert_eq!(aggregate(&[(true, Fail), (false, Error)]).0, Error);
        assert_eq!(aggregate(&[(true, Fail)]).0, Fail);
        assert_eq!(aggregate(&[]).0, Green);
    }

    #[test]
    fn observe_gates_never_alter_stack_outcome() {
        use Outcome::*;
        assert_eq!(
            aggregate_with_mode(&[
                (true, Green, GateMode::Enforce),
                (true, Fail, GateMode::Observe),
                (true, Error, GateMode::Observe),
                (true, Unavailable, GateMode::Observe),
            ])
            .0,
            Green
        );
        assert_eq!(
            aggregate_with_mode(&[
                (true, Fail, GateMode::Enforce),
                (true, Green, GateMode::Observe),
            ])
            .0,
            Fail
        );
        assert_eq!(
            aggregate_with_mode(&[
                (true, Error, GateMode::Observe),
                (false, Fail, GateMode::Enforce),
            ])
            .0,
            Green
        );
        assert_eq!(
            aggregate_with_mode(&[
                (true, Green, GateMode::Observe),
                (false, Error, GateMode::Enforce),
            ])
            .0,
            Error
        );
    }
}
