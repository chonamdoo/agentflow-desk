#![forbid(unsafe_code)]

use af_desk_db::bot_policy::{ActionTarget, TargetKind, ToolRoute};
use af_desk_db::write_bots::ProposeBotToolInput;
use af_desk_db::{DbError, DeskDb, af_delegate_payload_sha256};
use serde_json::{Value, json};

fn gate(db: &DeskDb, turn: &str, args: &Value) -> Result<Value, DbError> {
    db.evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
        bot_id: "bot-gate",
        run_id: None,
        step_id: None,
        turn_key: turn,
        slot: 0,
        tool_name: "af_delegate",
        caller_action_class: None,
        caller_reversible: None,
        route: ToolRoute::AfDelegate,
        target: ActionTarget {
            kind: TargetKind::Repo,
            value: "proj-gate".to_string(),
            url_sha256: None,
            element_sha256: None,
        },
        args,
        schema_sha256: None,
        tool_manifest_sha256: None,
        credential_id: None,
        amount: None,
        tainted: false,
        in_room_handoff: None,
        registered_tools: &[],
        known_recipients: &[],
        scoped_write_external_targets: &[],
        allowed_repos: &[],
        credential_grants: &[],
        chain_authority_ceiling: None,
        channel: Some("desktop"),
        skill_binding: None,
    })
}

fn open() -> DeskDb {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-gate",
        "slug": "bot-gate",
        "displayName": "Gate",
        "kind": "specialist",
        "role": "coding",
        "autonomyLevel": 0
    }))
    .expect("create bot");
    db
}

#[test]
fn af_delegate_tool_approval_stores_the_delegation_payload_hash() {
    let db = open();
    let task = "  Implement the gate\n";
    let decision = gate(
        &db,
        "turn-a",
        &json!({ "repoId": "proj-gate", "task": task }),
    )
    .expect("gate af_delegate");
    assert_eq!(decision["effect"], "ask", "{decision}");
    assert_eq!(decision["actionClass"], "af_delegate");
    let expected = af_delegate_payload_sha256("proj-gate", task);
    assert_eq!(decision["payloadSha256"], expected);
    let approval_id = decision["approvalId"].as_str().expect("approvalId");
    let stored = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT payload_sha256 FROM bot_approvals WHERE approval_id = ?1",
                [approval_id],
                |r| r.get::<_, String>(0),
            )
            .map_err(DbError::from)
        })
        .expect("stored hash");
    assert_eq!(stored, expected);
}

#[test]
fn af_delegate_tool_approval_is_refused_without_repo_and_task_args() {
    let db = open();
    for (turn, args) in [
        ("turn-none", json!({})),
        ("turn-task", json!({ "task": "do it" })),
        ("turn-repo", json!({ "repoId": "proj-gate" })),
        (
            "turn-blank",
            json!({ "repoId": "proj-gate", "task": "  \n" }),
        ),
    ] {
        let err = gate(&db, turn, &args).expect_err("approval without repoId and task");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_args",
                    ..
                }
            ),
            "{turn}: {err:?}"
        );
    }
    let approvals: i64 = db
        .with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM bot_approvals", [], |r| r.get(0))
                .map_err(DbError::from)
        })
        .expect("count");
    assert_eq!(approvals, 0);
}
