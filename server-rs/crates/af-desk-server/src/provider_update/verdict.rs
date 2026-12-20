use std::cmp::Ordering;
use std::path::Path;

use af_protocol::provider_cli_update::{
    ProviderCliUpdateFailureClass, ProviderCliUpdateOutcome, ProviderCliUpdateOutcomeDetail,
};

use crate::provider_update::registry::is_same_install_target;
use crate::provider_update::version::compare_cli_versions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateVerdict {
    pub outcome: ProviderCliUpdateOutcome,
    pub outcome_detail: ProviderCliUpdateOutcomeDetail,
    pub failure_class: Option<ProviderCliUpdateFailureClass>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateVerdictInput<'a> {
    pub exit_code: Option<i32>,
    pub before_normalized_raw_path: &'a Path,
    pub before_resolved_path: &'a Path,
    pub after_normalized_raw_path: Option<&'a Path>,
    pub after_resolved_path: Option<&'a Path>,
    pub before_version: Option<&'a str>,
    pub after_version: Option<&'a str>,
    pub raw_tail: &'a str,
    pub after_binary_intact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ErrorTailClass {
    AuthOrSource,
    TransientNetwork,
    Unknown,
}

fn classify_error_tail(raw_tail: &str) -> ErrorTailClass {
    let low = raw_tail.to_ascii_lowercase();
    const AUTH_OR_SOURCE_PATTERNS: &[&str] = &[
        "eacces",
        "eperm",
        "erofs",
        "permission denied",
        "operation not permitted",
        "read-only file system",
        "unauthorized",
        "forbidden",
        "http 401",
        "http 403",
        "status 401",
        "status 403",
        "authentication required",
        "invalid token",
        "checksum mismatch",
        "sha256 mismatch",
        "integrity check failed",
        "signature verification failed",
        "invalid signature",
        "untrusted source",
        "incompatible",
        "unsupported platform",
        "unsupported architecture",
        "unsupported os",
    ];
    if AUTH_OR_SOURCE_PATTERNS.iter().any(|pat| low.contains(pat)) {
        return ErrorTailClass::AuthOrSource;
    }

    const TRANSIENT_NETWORK_PATTERNS: &[&str] = &[
        "econnrefused",
        "econnreset",
        "etimedout",
        "enetunreach",
        "ehostunreach",
        "eai_again",
        "could not resolve host",
        "temporary failure in name resolution",
        "failed to connect",
        "connection refused",
        "connection reset",
        "connection timed out",
        "network is unreachable",
        "http 429",
        "status 429",
        "too many requests",
        "http 500",
        "http 502",
        "http 503",
        "http 504",
        "status 500",
        "status 502",
        "status 503",
        "status 504",
        "service unavailable",
        "bad gateway",
        "gateway timeout",
    ];
    if TRANSIENT_NETWORK_PATTERNS
        .iter()
        .any(|pat| low.contains(pat))
    {
        return ErrorTailClass::TransientNetwork;
    }

    ErrorTailClass::Unknown
}

pub fn evaluate_update_verdict(input: &UpdateVerdictInput<'_>) -> UpdateVerdict {
    let same_target = match (input.after_normalized_raw_path, input.after_resolved_path) {
        (Some(after_raw), Some(after_resolved)) => is_same_install_target(
            input.before_normalized_raw_path,
            input.before_resolved_path,
            after_raw,
            after_resolved,
        ),
        _ => false,
    };

    if input.exit_code != Some(0) {
        if input.after_resolved_path.is_some() && !same_target {
            return UpdateVerdict {
                outcome: ProviderCliUpdateOutcome::Failed,
                outcome_detail: ProviderCliUpdateOutcomeDetail::BinaryPathChanged,
                failure_class: Some(ProviderCliUpdateFailureClass::Permanent),
            };
        }
        return match classify_error_tail(input.raw_tail) {
            ErrorTailClass::AuthOrSource => UpdateVerdict {
                outcome: ProviderCliUpdateOutcome::Failed,
                outcome_detail: ProviderCliUpdateOutcomeDetail::AuthOrSourceError,
                failure_class: Some(ProviderCliUpdateFailureClass::Permanent),
            },
            ErrorTailClass::TransientNetwork if same_target && input.after_binary_intact => {
                UpdateVerdict {
                    outcome: ProviderCliUpdateOutcome::Failed,
                    outcome_detail: ProviderCliUpdateOutcomeDetail::TransientNetwork,
                    failure_class: Some(ProviderCliUpdateFailureClass::Transient),
                }
            }
            ErrorTailClass::TransientNetwork | ErrorTailClass::Unknown => UpdateVerdict {
                outcome: ProviderCliUpdateOutcome::Failed,
                outcome_detail: ProviderCliUpdateOutcomeDetail::NonzeroExit,
                failure_class: Some(ProviderCliUpdateFailureClass::Uncertain),
            },
        };
    }

    if !same_target {
        return UpdateVerdict {
            outcome: ProviderCliUpdateOutcome::Failed,
            outcome_detail: ProviderCliUpdateOutcomeDetail::BinaryPathChanged,
            failure_class: Some(ProviderCliUpdateFailureClass::Permanent),
        };
    }

    let (Some(before), Some(after)) = (input.before_version, input.after_version) else {
        return UpdateVerdict {
            outcome: ProviderCliUpdateOutcome::Unknown,
            outcome_detail: ProviderCliUpdateOutcomeDetail::VersionUnparseable,
            failure_class: Some(ProviderCliUpdateFailureClass::Uncertain),
        };
    };

    match compare_cli_versions(before, after) {
        Some(Ordering::Less) => UpdateVerdict {
            outcome: ProviderCliUpdateOutcome::Updated,
            outcome_detail: ProviderCliUpdateOutcomeDetail::Upgraded,
            failure_class: None,
        },
        Some(Ordering::Equal) => UpdateVerdict {
            outcome: ProviderCliUpdateOutcome::Unchanged,
            outcome_detail: ProviderCliUpdateOutcomeDetail::Unchanged,
            failure_class: None,
        },
        Some(Ordering::Greater) => UpdateVerdict {
            outcome: ProviderCliUpdateOutcome::Failed,
            outcome_detail: ProviderCliUpdateOutcomeDetail::Downgraded,
            failure_class: Some(ProviderCliUpdateFailureClass::Permanent),
        },
        None => UpdateVerdict {
            outcome: ProviderCliUpdateOutcome::Unknown,
            outcome_detail: ProviderCliUpdateOutcomeDetail::VersionUnparseable,
            failure_class: Some(ProviderCliUpdateFailureClass::Uncertain),
        },
    }
}

pub const fn verdict_for_timeout() -> UpdateVerdict {
    UpdateVerdict {
        outcome: ProviderCliUpdateOutcome::Failed,
        outcome_detail: ProviderCliUpdateOutcomeDetail::Timeout,
        failure_class: Some(ProviderCliUpdateFailureClass::Uncertain),
    }
}

pub const fn verdict_for_estop() -> UpdateVerdict {
    UpdateVerdict {
        outcome: ProviderCliUpdateOutcome::Failed,
        outcome_detail: ProviderCliUpdateOutcomeDetail::EstopActive,
        failure_class: Some(ProviderCliUpdateFailureClass::Uncertain),
    }
}

pub const fn verdict_for_server_restarted() -> UpdateVerdict {
    UpdateVerdict {
        outcome: ProviderCliUpdateOutcome::Failed,
        outcome_detail: ProviderCliUpdateOutcomeDetail::ServerRestarted,
        failure_class: Some(ProviderCliUpdateFailureClass::Uncertain),
    }
}

pub fn verdict_for_spawn_failed(message: &str) -> UpdateVerdict {
    match classify_error_tail(message) {
        ErrorTailClass::AuthOrSource => UpdateVerdict {
            outcome: ProviderCliUpdateOutcome::Failed,
            outcome_detail: ProviderCliUpdateOutcomeDetail::AuthOrSourceError,
            failure_class: Some(ProviderCliUpdateFailureClass::Permanent),
        },
        ErrorTailClass::TransientNetwork | ErrorTailClass::Unknown => UpdateVerdict {
            outcome: ProviderCliUpdateOutcome::Failed,
            outcome_detail: ProviderCliUpdateOutcomeDetail::NonzeroExit,
            failure_class: Some(ProviderCliUpdateFailureClass::Uncertain),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_verdict_table_covers_all_contracts_s32_6_rows() {
        let bin = Path::new("/tmp/bin/codex");

        let upgraded = evaluate_update_verdict(&UpdateVerdictInput {
            exit_code: Some(0),
            before_normalized_raw_path: bin,
            before_resolved_path: bin,
            after_normalized_raw_path: Some(bin),
            after_resolved_path: Some(bin),
            before_version: Some("1.9"),
            after_version: Some("1.10"),
            raw_tail: "updated",
            after_binary_intact: true,
        });
        assert_eq!(upgraded.outcome, ProviderCliUpdateOutcome::Updated);
        assert_eq!(
            upgraded.outcome_detail,
            ProviderCliUpdateOutcomeDetail::Upgraded
        );
        assert_eq!(upgraded.failure_class, None);

        let unchanged = evaluate_update_verdict(&UpdateVerdictInput {
            exit_code: Some(0),
            before_normalized_raw_path: bin,
            before_resolved_path: bin,
            after_normalized_raw_path: Some(bin),
            after_resolved_path: Some(bin),
            before_version: Some("v1.10.0"),
            after_version: Some("1.10.0+build.2"),
            raw_tail: "already latest",
            after_binary_intact: true,
        });
        assert_eq!(unchanged.outcome, ProviderCliUpdateOutcome::Unchanged);
        assert_eq!(
            unchanged.outcome_detail,
            ProviderCliUpdateOutcomeDetail::Unchanged
        );
        assert_eq!(unchanged.failure_class, None);

        let downgraded = evaluate_update_verdict(&UpdateVerdictInput {
            exit_code: Some(0),
            before_normalized_raw_path: bin,
            before_resolved_path: bin,
            after_normalized_raw_path: Some(bin),
            after_resolved_path: Some(bin),
            before_version: Some("2.0"),
            after_version: Some("1.9"),
            raw_tail: "done",
            after_binary_intact: true,
        });
        assert_eq!(downgraded.outcome, ProviderCliUpdateOutcome::Failed);
        assert_eq!(
            downgraded.outcome_detail,
            ProviderCliUpdateOutcomeDetail::Downgraded
        );
        assert_eq!(
            downgraded.failure_class,
            Some(ProviderCliUpdateFailureClass::Permanent)
        );

        let path_changed = evaluate_update_verdict(&UpdateVerdictInput {
            exit_code: Some(0),
            before_normalized_raw_path: bin,
            before_resolved_path: bin,
            after_normalized_raw_path: Some(Path::new("/tmp/other/codex")),
            after_resolved_path: Some(Path::new("/tmp/other/codex")),
            before_version: Some("1.0.0"),
            after_version: Some("2.0.0"),
            raw_tail: "done",
            after_binary_intact: true,
        });
        assert_eq!(path_changed.outcome, ProviderCliUpdateOutcome::Failed);
        assert_eq!(
            path_changed.outcome_detail,
            ProviderCliUpdateOutcomeDetail::BinaryPathChanged
        );
        assert_eq!(
            path_changed.failure_class,
            Some(ProviderCliUpdateFailureClass::Permanent)
        );

        let auth_err = evaluate_update_verdict(&UpdateVerdictInput {
            exit_code: Some(1),
            before_normalized_raw_path: bin,
            before_resolved_path: bin,
            after_normalized_raw_path: Some(bin),
            after_resolved_path: Some(bin),
            before_version: Some("1.0.0"),
            after_version: Some("1.0.0"),
            raw_tail: "Error: EACCES: permission denied",
            after_binary_intact: true,
        });
        assert_eq!(auth_err.outcome, ProviderCliUpdateOutcome::Failed);
        assert_eq!(
            auth_err.outcome_detail,
            ProviderCliUpdateOutcomeDetail::AuthOrSourceError
        );
        assert_eq!(
            auth_err.failure_class,
            Some(ProviderCliUpdateFailureClass::Permanent)
        );

        let transient = evaluate_update_verdict(&UpdateVerdictInput {
            exit_code: Some(1),
            before_normalized_raw_path: bin,
            before_resolved_path: bin,
            after_normalized_raw_path: Some(bin),
            after_resolved_path: Some(bin),
            before_version: Some("1.0.0"),
            after_version: Some("1.0.0"),
            raw_tail: "curl: HTTP 503 Service Unavailable",
            after_binary_intact: true,
        });
        assert_eq!(transient.outcome, ProviderCliUpdateOutcome::Failed);
        assert_eq!(
            transient.outcome_detail,
            ProviderCliUpdateOutcomeDetail::TransientNetwork
        );
        assert_eq!(
            transient.failure_class,
            Some(ProviderCliUpdateFailureClass::Transient)
        );

        let transient_broken_bin = evaluate_update_verdict(&UpdateVerdictInput {
            exit_code: Some(1),
            before_normalized_raw_path: bin,
            before_resolved_path: bin,
            after_normalized_raw_path: Some(bin),
            after_resolved_path: Some(bin),
            before_version: Some("1.0.0"),
            after_version: None,
            raw_tail: "curl: HTTP 503 Service Unavailable",
            after_binary_intact: false,
        });
        assert_eq!(
            transient_broken_bin.outcome_detail,
            ProviderCliUpdateOutcomeDetail::NonzeroExit
        );
        assert_eq!(
            transient_broken_bin.failure_class,
            Some(ProviderCliUpdateFailureClass::Uncertain)
        );

        let unparseable = evaluate_update_verdict(&UpdateVerdictInput {
            exit_code: Some(0),
            before_normalized_raw_path: bin,
            before_resolved_path: bin,
            after_normalized_raw_path: Some(bin),
            after_resolved_path: Some(bin),
            before_version: Some("1.0.0"),
            after_version: Some("not-a-version"),
            raw_tail: "done",
            after_binary_intact: true,
        });
        assert_eq!(unparseable.outcome, ProviderCliUpdateOutcome::Unknown);
        assert_eq!(
            unparseable.outcome_detail,
            ProviderCliUpdateOutcomeDetail::VersionUnparseable
        );
        assert_eq!(
            unparseable.failure_class,
            Some(ProviderCliUpdateFailureClass::Uncertain)
        );
    }
}
