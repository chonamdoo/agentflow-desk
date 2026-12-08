use af_desk_db::{DbError, DeskDb, PmSwarmNote};
use serde::Serialize;
use serde_json::{Value, json};

/// L2 event name recorded for every escalation decision sample.
pub const ESCALATION_DECIDED_EVENT: &str = "escalation.decided";

/// Files read or raw output tokens at which a direct answer is promoted to a read-only subagent.
pub const READ_FILES_PROMOTE: u32 = 4;
pub const RAW_OUTPUT_TOKENS_PROMOTE: u32 = 15_000;
pub const CONTEXT_PROTECT_TOKENS: u32 = 54_000;
pub const MIN_PARALLEL_SLICES: u32 = 2;
pub const MAX_WORKER_STARTS_PER_USER_TURN: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalationStage {
    DirectAnswer,
    ReadOnlySubagent,
    SingleWorker,
    ParallelBoard,
}

impl EscalationStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectAnswer => "direct_answer",
            Self::ReadOnlySubagent => "read_only_subagent",
            Self::SingleWorker => "single_worker",
            Self::ParallelBoard => "parallel_board",
        }
    }

    pub fn ordinal(self) -> u8 {
        match self {
            Self::DirectAnswer => 1,
            Self::ReadOnlySubagent => 2,
            Self::SingleWorker => 3,
            Self::ParallelBoard => 4,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EscalationSignals {
    pub code_change: bool,
    pub provenance_user: bool,
    pub files_to_read: u32,
    pub raw_output_tokens: u32,
    pub parallel_modules: u32,
    pub context_tokens: u32,
    pub read_only_lock_available: bool,
    pub independent_slices: u32,
    pub disjoint_owned_paths: bool,
    pub frozen_untouched: bool,
    pub acceptance_per_slice: bool,
    pub capacity_available: bool,
    pub worker_starts_this_turn: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EscalationDecision {
    pub stage: EscalationStage,
    pub reasons: Vec<&'static str>,
    pub signals: EscalationSignals,
}

impl EscalationDecision {
    pub fn to_json(&self) -> Value {
        json!({
            "stage": self.stage.as_str(),
            "stageOrdinal": self.stage.ordinal(),
            "reasons": self.reasons,
            "signals": self.signals,
        })
    }
}

fn parallel_conditions_met(signals: &EscalationSignals) -> bool {
    signals.independent_slices >= MIN_PARALLEL_SLICES
        && signals.disjoint_owned_paths
        && signals.frozen_untouched
        && signals.acceptance_per_slice
        && signals.capacity_available
}

fn decide_for_code_change(signals: &EscalationSignals) -> (EscalationStage, Vec<&'static str>) {
    if !signals.provenance_user {
        return (
            EscalationStage::DirectAnswer,
            vec!["code_change_requires_user_provenance"],
        );
    }
    if signals.worker_starts_this_turn >= MAX_WORKER_STARTS_PER_USER_TURN {
        return (
            EscalationStage::ParallelBoard,
            vec!["user_turn_worker_slot_taken", "human_approval_required"],
        );
    }
    if parallel_conditions_met(signals) {
        return (
            EscalationStage::ParallelBoard,
            vec!["independent_slices", "human_plan_approval_required"],
        );
    }
    (
        EscalationStage::SingleWorker,
        vec!["code_change_default_worker", "provenance_user"],
    )
}

fn decide_for_read_only(signals: &EscalationSignals) -> (EscalationStage, Vec<&'static str>) {
    let mut reasons = Vec::new();
    if signals.files_to_read >= READ_FILES_PROMOTE {
        reasons.push("files_to_read_at_or_above_threshold");
    }
    if signals.raw_output_tokens >= RAW_OUTPUT_TOKENS_PROMOTE {
        reasons.push("raw_output_at_or_above_threshold");
    }
    if signals.parallel_modules >= MIN_PARALLEL_SLICES {
        reasons.push("independent_modules_to_survey");
    }
    if signals.context_tokens >= CONTEXT_PROTECT_TOKENS {
        reasons.push("protect_pm_context");
    }
    if reasons.is_empty() {
        return (
            EscalationStage::DirectAnswer,
            vec!["light_read_only_request"],
        );
    }
    if !signals.read_only_lock_available {
        reasons.push("read_only_lock_unavailable");
        return (EscalationStage::DirectAnswer, reasons);
    }
    (EscalationStage::ReadOnlySubagent, reasons)
}

/// Pure escalation decider: always picks the lightest stage whose entry criteria hold.
pub fn decide(signals: &EscalationSignals) -> EscalationDecision {
    let (stage, reasons) = if signals.code_change {
        decide_for_code_change(signals)
    } else {
        decide_for_read_only(signals)
    };
    EscalationDecision {
        stage,
        reasons,
        signals: signals.clone(),
    }
}

/// Appends an `escalation.decided` sample to the project's PM notes.
pub fn record_escalation_decided(
    db: &DeskDb,
    project_id: &str,
    user_turn_id: &str,
    decision: &EscalationDecision,
) -> Result<PmSwarmNote, DbError> {
    let mut body = decision.to_json();
    if let Some(object) = body.as_object_mut() {
        object.insert("event".to_string(), json!(ESCALATION_DECIDED_EVENT));
        object.insert("userTurnId".to_string(), json!(user_turn_id));
    }
    db.create_pm_swarm_note(project_id, &body.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_only() -> EscalationSignals {
        EscalationSignals {
            read_only_lock_available: true,
            ..EscalationSignals::default()
        }
    }

    fn code_change() -> EscalationSignals {
        EscalationSignals {
            code_change: true,
            provenance_user: true,
            independent_slices: 1,
            ..EscalationSignals::default()
        }
    }

    fn board_ready() -> EscalationSignals {
        EscalationSignals {
            independent_slices: 3,
            disjoint_owned_paths: true,
            frozen_untouched: true,
            acceptance_per_slice: true,
            capacity_available: true,
            ..code_change()
        }
    }

    #[test]
    fn stage_one_direct_answer_for_light_read_only_work() {
        let decision = decide(&EscalationSignals {
            files_to_read: 3,
            ..read_only()
        });
        assert_eq!(decision.stage, EscalationStage::DirectAnswer);
        assert_eq!(decision.stage.ordinal(), 1);
    }

    #[test]
    fn stage_two_read_only_subagent_when_survey_is_large() {
        for signals in [
            EscalationSignals {
                files_to_read: READ_FILES_PROMOTE,
                ..read_only()
            },
            EscalationSignals {
                raw_output_tokens: RAW_OUTPUT_TOKENS_PROMOTE,
                ..read_only()
            },
            EscalationSignals {
                parallel_modules: 2,
                ..read_only()
            },
            EscalationSignals {
                context_tokens: CONTEXT_PROTECT_TOKENS,
                ..read_only()
            },
        ] {
            let decision = decide(&signals);
            assert_eq!(decision.stage, EscalationStage::ReadOnlySubagent);
            assert!(!decision.reasons.is_empty());
        }
    }

    #[test]
    fn stage_two_falls_back_to_direct_answer_without_read_only_lock() {
        let decision = decide(&EscalationSignals {
            files_to_read: 9,
            read_only_lock_available: false,
            ..read_only()
        });
        assert_eq!(decision.stage, EscalationStage::DirectAnswer);
        assert!(decision.reasons.contains(&"read_only_lock_unavailable"));
    }

    #[test]
    fn stage_three_single_worker_is_the_default_for_user_code_changes() {
        let decision = decide(&code_change());
        assert_eq!(decision.stage, EscalationStage::SingleWorker);
        assert_eq!(decision.stage.ordinal(), 3);
    }

    #[test]
    fn code_change_without_user_provenance_never_reaches_a_worker() {
        let decision = decide(&EscalationSignals {
            provenance_user: false,
            ..board_ready()
        });
        assert_eq!(decision.stage, EscalationStage::DirectAnswer);
    }

    #[test]
    fn stage_four_requires_every_parallel_condition() {
        let ready = decide(&board_ready());
        assert_eq!(ready.stage, EscalationStage::ParallelBoard);
        for broken in [
            EscalationSignals {
                independent_slices: 1,
                ..board_ready()
            },
            EscalationSignals {
                disjoint_owned_paths: false,
                ..board_ready()
            },
            EscalationSignals {
                frozen_untouched: false,
                ..board_ready()
            },
            EscalationSignals {
                acceptance_per_slice: false,
                ..board_ready()
            },
            EscalationSignals {
                capacity_available: false,
                ..board_ready()
            },
        ] {
            assert_eq!(decide(&broken).stage, EscalationStage::SingleWorker);
        }
    }

    #[test]
    fn second_worker_start_in_one_user_turn_is_promoted_to_stage_four() {
        let first = decide(&EscalationSignals {
            worker_starts_this_turn: 0,
            ..code_change()
        });
        assert_eq!(first.stage, EscalationStage::SingleWorker);
        let second = decide(&EscalationSignals {
            worker_starts_this_turn: MAX_WORKER_STARTS_PER_USER_TURN,
            ..code_change()
        });
        assert_eq!(second.stage, EscalationStage::ParallelBoard);
        assert!(second.reasons.contains(&"user_turn_worker_slot_taken"));
    }

    #[test]
    fn recorded_sample_carries_event_stage_reasons_and_signals() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let decision = decide(&code_change());
        record_escalation_decided(&db, "proj-a", "turn-1", &decision).expect("record");
        let notes = db.list_pm_swarm_notes("proj-a").expect("notes");
        assert_eq!(notes.len(), 1);
        let body: Value = serde_json::from_str(&notes[0].body_json).expect("json");
        assert_eq!(body["event"], ESCALATION_DECIDED_EVENT);
        assert_eq!(body["stage"], "single_worker");
        assert_eq!(body["userTurnId"], "turn-1");
        assert_eq!(body["signals"]["code_change"], true);
        assert!(body["reasons"].as_array().is_some_and(|r| !r.is_empty()));
    }
}
