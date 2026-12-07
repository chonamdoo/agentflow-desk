use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::bot_templates::{CommitPackInstallInput, UpsertInstallIntentInput};
use af_desk_db::{DbError, DeskDb};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn open_temp_db(label: &str) -> (DeskDb, PathBuf) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-bot-tpl-db-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir temp db");
    let migrations = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations)).expect("open db");
    (db, dir)
}

#[test]
fn bot_templates_db_intent_approval_commit_and_fail_closed_guards() {
    let (db, dir) = open_temp_db("lifecycle");
    assert_eq!(db.current_policy_epoch().expect("epoch"), 1);

    let bundle_sha = "a".repeat(64);
    let preview_sha = "b".repeat(64);
    let pack_sha = "c".repeat(64);

    let blocked = db
        .upsert_p45_install_intent(&UpsertInstallIntentInput {
            format: "bot_md".to_string(),
            bundle_sha256: "d".repeat(64),
            preview_sha256: "e".repeat(64),
            pack_sha256: Some(pack_sha.clone()),
            pack_json: Some("{\"title\":\"Blocked\"}".to_string()),
            loss_report_json: "{}".to_string(),
            findings_json: "[{\"code\":\"prompt_injection\",\"severity\":\"blocker\"}]".to_string(),
            has_blockers: true,
        })
        .expect("upsert blocked intent");
    let blocked_err = db
        .create_owner_install_approval(&blocked.intent_id, &"e".repeat(64), Some(1))
        .expect_err("blocked intent must reject approval");
    assert!(matches!(
        blocked_err,
        DbError::Conflict {
            code: "intent_has_blockers",
            ..
        }
    ));

    let intent = db
        .upsert_p45_install_intent(&UpsertInstallIntentInput {
            format: "bot_md".to_string(),
            bundle_sha256: bundle_sha.clone(),
            preview_sha256: preview_sha.clone(),
            pack_sha256: Some(pack_sha.clone()),
            pack_json: Some(
                "{\"title\":\"리뷰 도우미\",\"summary\":\"읽기 전용 점검\",\"instructionsMd\":\"# 리뷰\"}"
                    .to_string(),
            ),
            loss_report_json: "{}".to_string(),
            findings_json: "[]".to_string(),
            has_blockers: false,
        })
        .expect("upsert clean intent");

    let appr = db
        .create_owner_install_approval(&intent.intent_id, &preview_sha, Some(1))
        .expect("create approval");
    let approval_id = appr["approval"]["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();

    let commit_in = CommitPackInstallInput {
        intent_id: intent.intent_id.clone(),
        preview_sha256: preview_sha.clone(),
        approval_id: approval_id.clone(),
        policy_epoch: 1,
        bundle_sha256: bundle_sha.clone(),
        pack_sha256: pack_sha.clone(),
        display_name: "리뷰 도우미".to_string(),
        slug: "review-helper".to_string(),
        role: "읽기 전용 점검".to_string(),
        instructions_md: "# 리뷰".to_string(),
        origin_template_id: Some("tpl-pr-code-reviewer".to_string()),
    };

    let unapproved = db
        .commit_owner_install_pack(&commit_in)
        .expect_err("pending approval must reject commit");
    assert!(matches!(
        unapproved,
        DbError::Conflict {
            code: "approval_not_approved",
            ..
        }
    ));

    let approved = db
        .approve_owner_install_approval(&approval_id, "desktop_owner:local-human")
        .expect("approve");
    assert_eq!(approved["approved"], true);

    let mut tampered = commit_in.clone();
    tampered.bundle_sha256 = "f".repeat(64);
    let tamper_err = db
        .commit_owner_install_pack(&tampered)
        .expect_err("tampered bundle must reject");
    assert!(matches!(
        tamper_err,
        DbError::Conflict {
            code: "bundle_tampered",
            ..
        }
    ));

    let committed = db
        .commit_owner_install_pack(&commit_in)
        .expect("commit pack");
    assert_eq!(committed["status"], "committed");
    let bot_id = committed["botId"].as_str().expect("botId");
    let bot = db.get_bot(bot_id).expect("get provisioned bot");
    assert_eq!(bot["autonomyLevel"], 0);
    assert_eq!(bot["writeMode"], "read_only");
    assert_eq!(bot["execTier"], 1);

    let replay_err = db
        .commit_owner_install_pack(&commit_in)
        .expect_err("replayed commit must fail");
    assert!(matches!(
        replay_err,
        DbError::Conflict {
            code: "approval_already_consumed",
            ..
        }
    ));

    let _ = fs::remove_dir_all(dir);
}
