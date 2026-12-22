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

trait CommitOwnerInstallPackTestExt {
    fn commit_owner_install_pack(
        &self,
        input: &CommitPackInstallInput,
    ) -> Result<serde_json::Value, DbError>;
}

impl CommitOwnerInstallPackTestExt for DeskDb {
    fn commit_owner_install_pack(
        &self,
        input: &CommitPackInstallInput,
    ) -> Result<serde_json::Value, DbError> {
        self.commit_owner_install_pack_with_template(input)
            .map(|(result, _)| result)
    }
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

    let bots_before = db
        .list_bots()
        .expect("list bots before pack mismatch")
        .len();
    let mut wrong_pack = commit_in.clone();
    wrong_pack.pack_sha256 = "1".repeat(64);
    let pack_mismatch_err = db
        .commit_owner_install_pack(&wrong_pack)
        .expect_err("substituted pack_sha256 must fail closed");
    assert!(matches!(
        pack_mismatch_err,
        DbError::Conflict {
            code: "pack_sha256_mismatch",
            ..
        }
    ));
    let bots_after_mismatch = db.list_bots().expect("list bots after pack mismatch").len();
    assert_eq!(bots_after_mismatch, bots_before);

    let committed = db
        .commit_owner_install_pack(&commit_in)
        .expect("matching commit must succeed after unconsumed mismatch rejection");
    assert_eq!(committed["status"], "committed");
    let bots_after_commit = db.list_bots().expect("list bots after commit").len();
    assert_eq!(bots_after_commit, bots_before + 1);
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

    let missing_pack_intent = db
        .upsert_p45_install_intent(&UpsertInstallIntentInput {
            format: "bot_md".to_string(),
            bundle_sha256: "2".repeat(64),
            preview_sha256: "3".repeat(64),
            pack_sha256: None,
            pack_json: None,
            loss_report_json: "{}".to_string(),
            findings_json: "[]".to_string(),
            has_blockers: false,
        })
        .expect("upsert intent without pack_sha256");
    let missing_appr = db
        .create_owner_install_approval(&missing_pack_intent.intent_id, &"3".repeat(64), Some(1))
        .expect("create approval for missing pack intent");
    let missing_aid = missing_appr["approval"]["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    db.approve_owner_install_approval(&missing_aid, "desktop_owner:local-human")
        .expect("approve missing pack intent");
    let missing_err = db
        .commit_owner_install_pack(&CommitPackInstallInput {
            intent_id: missing_pack_intent.intent_id,
            preview_sha256: "3".repeat(64),
            approval_id: missing_aid,
            policy_epoch: 1,
            bundle_sha256: "2".repeat(64),
            pack_sha256: "4".repeat(64),
            display_name: "누락 봇".to_string(),
            slug: "missing-pack".to_string(),
            role: "test".to_string(),
            instructions_md: "# test".to_string(),
            origin_template_id: None,
        })
        .expect_err("missing stored pack_sha256 must fail closed");
    assert!(matches!(
        missing_err,
        DbError::Conflict {
            code: "pack_sha256_mismatch",
            ..
        }
    ));
    let bots_final = db.list_bots().expect("list bots final").len();
    assert_eq!(bots_final, bots_before + 1);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bot_templates_db_rerequest_cancel_retry_reinstall_and_estop_revocation() {
    let (db, dir) = open_temp_db("c09-consistency");
    let bundle_sha = "a".repeat(64);
    let preview_sha = "b".repeat(64);
    let pack_sha = "c".repeat(64);
    let intent_input = UpsertInstallIntentInput {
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
    };

    let bots_initial = db.list_bots().expect("list bots initial").len();
    let bots_total_initial = db
        .list_bots_with_archived(true)
        .expect("list all bots initial")
        .len();
    let archived_initial = db
        .list_bots_with_archived(true)
        .expect("list archived initial")
        .iter()
        .filter(|b| b["state"] == "archived")
        .count();
    let intent_1 = db
        .upsert_p45_install_intent(&intent_input)
        .expect("preview intent 1");
    assert_eq!(intent_1.state, "previewed");
    assert_eq!(
        db.list_bots().expect("list bots after preview").len(),
        bots_initial
    );

    let epoch_1 = db.current_policy_epoch().expect("epoch 1");
    let appr_1 = db
        .create_owner_install_approval(&intent_1.intent_id, &preview_sha, Some(epoch_1))
        .expect("create approval 1")["approval"]["approvalId"]
        .as_str()
        .expect("appr_1")
        .to_string();

    let intent_rereq = db
        .upsert_p45_install_intent(&intent_input)
        .expect("re-preview same pack");
    assert_eq!(intent_rereq.intent_id, intent_1.intent_id);
    assert_eq!(intent_rereq.state, "previewed");
    let appr_2 = db
        .create_owner_install_approval(&intent_1.intent_id, &preview_sha, Some(epoch_1))
        .expect("create approval 2")["approval"]["approvalId"]
        .as_str()
        .expect("appr_2")
        .to_string();

    let old_approve_err = db
        .approve_owner_install_approval(&appr_1, "desktop_owner:local-human")
        .expect_err("superseded approval 1 must fail approval");
    assert!(matches!(
        old_approve_err,
        DbError::Conflict {
            code: "approval_not_pending",
            ..
        }
    ));

    let make_commit = |intent_id: &str, approval_id: &str, epoch: i64| CommitPackInstallInput {
        intent_id: intent_id.to_string(),
        preview_sha256: preview_sha.clone(),
        approval_id: approval_id.to_string(),
        policy_epoch: epoch,
        bundle_sha256: bundle_sha.clone(),
        pack_sha256: pack_sha.clone(),
        display_name: "리뷰 도우미".to_string(),
        slug: "review-helper".to_string(),
        role: "읽기 전용 점검".to_string(),
        instructions_md: "# 리뷰".to_string(),
        origin_template_id: Some("pr_review".to_string()),
    };

    let cancelled_commit_err = db
        .commit_owner_install_pack(&make_commit(&intent_1.intent_id, &appr_2, epoch_1))
        .expect_err("cancelled unapproved attempt must not commit");
    assert!(matches!(
        cancelled_commit_err,
        DbError::Conflict {
            code: "approval_not_approved",
            ..
        }
    ));
    assert_eq!(
        db.list_bots().expect("bots after cancel").len(),
        bots_initial
    );

    db.approve_owner_install_approval(&appr_2, "desktop_owner:local-human")
        .expect("approve appr_2");
    let appr_3 = db
        .create_owner_install_approval(&intent_1.intent_id, &preview_sha, Some(epoch_1))
        .expect("re-request supersedes approved appr_2")["approval"]["approvalId"]
        .as_str()
        .expect("appr_3")
        .to_string();
    let superseded_commit_err = db
        .commit_owner_install_pack(&make_commit(&intent_1.intent_id, &appr_2, epoch_1))
        .expect_err("voided approval 2 must not commit");
    assert!(matches!(
        superseded_commit_err,
        DbError::Conflict {
            code: "approval_not_approved",
            ..
        }
    ));
    assert_eq!(
        db.list_bots().expect("bots after superseded commit").len(),
        bots_initial
    );

    db.approve_owner_install_approval(&appr_3, "desktop_owner:local-human")
        .expect("approve retry appr_3");
    let commit_1 = db
        .commit_owner_install_pack(&make_commit(&intent_1.intent_id, &appr_3, epoch_1))
        .expect("retry commit succeeds");
    let bot_1_id = commit_1["botId"].as_str().expect("bot_1_id").to_string();
    assert_eq!(
        db.list_bots().expect("bots after first install").len(),
        bots_initial + 1
    );

    let dup_preview = db
        .upsert_p45_install_intent(&intent_input)
        .expect("duplicate preview while active");
    assert_eq!(dup_preview.intent_id, intent_1.intent_id);
    assert_eq!(dup_preview.state, "committed");
    let dup_appr_err = db
        .create_owner_install_approval(&dup_preview.intent_id, &preview_sha, Some(epoch_1))
        .expect_err("duplicate import while active must fail closed");
    assert!(matches!(
        dup_appr_err,
        DbError::Conflict {
            code: "intent_not_previewed",
            ..
        }
    ));
    let active_after_dup = db.list_bots().expect("bots after duplicate check");
    assert_eq!(active_after_dup.len(), bots_initial + 1);
    assert!(active_after_dup.iter().any(|b| b["botId"] == bot_1_id));
    assert_eq!(
        db.list_bots_with_archived(true)
            .expect("all bots after duplicate check")
            .len(),
        bots_total_initial + 1
    );

    db.archive_bot(&bot_1_id).expect("archive bot 1");
    let active_after_arch_1 = db.list_bots().expect("active bots after archive 1");
    assert_eq!(active_after_arch_1.len(), bots_initial);
    assert!(!active_after_arch_1.iter().any(|b| b["botId"] == bot_1_id));
    assert_eq!(
        db.get_bot(&bot_1_id).expect("get archived bot 1")["state"],
        "archived"
    );
    assert_eq!(
        db.list_bots_with_archived(true)
            .expect("all bots after archive 1")
            .len(),
        bots_total_initial + 1
    );

    let epoch_2 = db.current_policy_epoch().expect("epoch after archive");
    let intent_2 = db
        .upsert_p45_install_intent(&intent_input)
        .expect("re-preview after delete must create fresh intent");
    assert_ne!(intent_2.intent_id, intent_1.intent_id);
    assert_eq!(intent_2.state, "previewed");
    let appr_4 = db
        .create_owner_install_approval(&intent_2.intent_id, &preview_sha, Some(epoch_2))
        .expect("create reinstall approval")["approval"]["approvalId"]
        .as_str()
        .expect("appr_4")
        .to_string();
    db.approve_owner_install_approval(&appr_4, "desktop_owner:local-human")
        .expect("approve reinstall");
    let commit_2 = db
        .commit_owner_install_pack(&make_commit(&intent_2.intent_id, &appr_4, epoch_2))
        .expect("reinstall commit succeeds");
    let bot_2_id = commit_2["botId"].as_str().expect("bot_2_id").to_string();
    assert_ne!(bot_2_id, bot_1_id);
    let bot_2 = db.get_bot(&bot_2_id).expect("get reinstalled bot");
    assert_eq!(bot_2["displayName"], "리뷰 도우미");
    assert_eq!(bot_2["state"], "active");
    assert_eq!(bot_2["autonomyLevel"], 0);
    assert_eq!(bot_2["writeMode"], "read_only");
    let active_after_reinstall = db.list_bots().expect("active bots after reinstall");
    assert_eq!(active_after_reinstall.len(), bots_initial + 1);
    assert!(
        active_after_reinstall
            .iter()
            .any(|b| b["botId"] == bot_2_id)
    );
    assert!(
        !active_after_reinstall
            .iter()
            .any(|b| b["botId"] == bot_1_id)
    );
    assert_eq!(
        db.list_bots_with_archived(true)
            .expect("all bots after reinstall")
            .len(),
        bots_total_initial + 2
    );

    db.archive_bot(&bot_2_id).expect("archive bot 2");
    let active_before_estop = db.list_bots().expect("active bots before estop");
    assert_eq!(active_before_estop.len(), bots_initial);
    assert!(!active_before_estop.iter().any(|b| b["botId"] == bot_1_id));
    assert!(!active_before_estop.iter().any(|b| b["botId"] == bot_2_id));
    assert_eq!(
        db.get_bot(&bot_1_id).expect("archived bot 1 before estop")["state"],
        "archived"
    );
    assert_eq!(
        db.get_bot(&bot_2_id).expect("archived bot 2 before estop")["state"],
        "archived"
    );
    let all_before_estop = db
        .list_bots_with_archived(true)
        .expect("all bots before estop");
    assert_eq!(all_before_estop.len(), bots_total_initial + 2);
    assert_eq!(
        all_before_estop
            .iter()
            .filter(|b| b["state"] == "archived")
            .count(),
        archived_initial + 2
    );

    let epoch_pre_estop = db.current_policy_epoch().expect("epoch before estop");
    let intent_3 = db
        .upsert_p45_install_intent(&intent_input)
        .expect("preview before estop");
    let appr_estop = db
        .create_owner_install_approval(&intent_3.intent_id, &preview_sha, Some(epoch_pre_estop))
        .expect("create approval before estop")["approval"]["approvalId"]
        .as_str()
        .expect("appr_estop")
        .to_string();
    db.approve_owner_install_approval(&appr_estop, "desktop_owner:local-human")
        .expect("approve before estop");

    db.set_estop(true).expect("enable estop");
    let estop_commit_err = db
        .commit_owner_install_pack(&make_commit(
            &intent_3.intent_id,
            &appr_estop,
            epoch_pre_estop,
        ))
        .expect_err("estop active must block commit");
    assert!(matches!(
        estop_commit_err,
        DbError::Forbidden {
            code: "estop_active",
            ..
        }
    ));
    let estop_appr_err = db
        .create_owner_install_approval(&intent_3.intent_id, &preview_sha, Some(epoch_pre_estop))
        .expect_err("estop active must block approval creation");
    assert!(matches!(
        estop_appr_err,
        DbError::Forbidden {
            code: "estop_active",
            ..
        }
    ));
    assert_eq!(
        db.list_bots().expect("active bots after estop deny").len(),
        bots_initial
    );
    assert_eq!(
        db.list_bots_with_archived(true)
            .expect("all bots after estop deny")
            .len(),
        bots_total_initial + 2
    );

    db.set_estop(false).expect("release estop");
    let epoch_after = db.current_policy_epoch().expect("epoch after estop");
    assert!(epoch_after > epoch_pre_estop);
    let stale_commit_err = db
        .commit_owner_install_pack(&make_commit(
            &intent_3.intent_id,
            &appr_estop,
            epoch_pre_estop,
        ))
        .expect_err("pre-estop approval must fail with policy_epoch_mismatch");
    assert!(matches!(
        stale_commit_err,
        DbError::Conflict {
            code: "policy_epoch_mismatch",
            ..
        }
    ));
    let active_before_post_estop = db.list_bots().expect("active bots before post-estop retry");
    assert_eq!(active_before_post_estop.len(), bots_initial);
    assert!(
        !active_before_post_estop
            .iter()
            .any(|b| b["botId"] == bot_1_id || b["botId"] == bot_2_id)
    );
    let all_before_post_estop = db
        .list_bots_with_archived(true)
        .expect("all bots before post-estop retry");
    assert_eq!(all_before_post_estop.len(), bots_total_initial + 2);
    assert_eq!(
        all_before_post_estop
            .iter()
            .filter(|b| b["state"] == "archived")
            .count(),
        archived_initial + 2
    );
    assert_eq!(
        db.get_bot(&bot_1_id)
            .expect("archived bot 1 after stale deny")["state"],
        "archived"
    );
    assert_eq!(
        db.get_bot(&bot_2_id)
            .expect("archived bot 2 after stale deny")["state"],
        "archived"
    );

    let appr_post = db
        .create_owner_install_approval(&intent_3.intent_id, &preview_sha, Some(epoch_after))
        .expect("create post-estop approval")["approval"]["approvalId"]
        .as_str()
        .expect("appr_post")
        .to_string();
    db.approve_owner_install_approval(&appr_post, "desktop_owner:local-human")
        .expect("approve post-estop");
    let commit_3 = db
        .commit_owner_install_pack(&make_commit(&intent_3.intent_id, &appr_post, epoch_after))
        .expect("post-estop commit succeeds");
    assert_eq!(commit_3["status"], "committed");
    let bot_3_id = commit_3["botId"].as_str().expect("bot_3_id").to_string();
    assert_ne!(bot_3_id, bot_1_id);
    assert_ne!(bot_3_id, bot_2_id);
    let active_after_post_estop = db.list_bots().expect("active bots after post-estop commit");
    assert_eq!(active_after_post_estop.len(), bots_initial + 1);
    assert!(
        active_after_post_estop
            .iter()
            .any(|b| b["botId"] == bot_3_id)
    );
    assert!(
        !active_after_post_estop
            .iter()
            .any(|b| b["botId"] == bot_1_id || b["botId"] == bot_2_id)
    );
    assert_eq!(
        db.get_bot(&bot_1_id)
            .expect("archived bot 1 after commit 3")["state"],
        "archived"
    );
    assert_eq!(
        db.get_bot(&bot_2_id)
            .expect("archived bot 2 after commit 3")["state"],
        "archived"
    );
    assert_eq!(
        db.get_bot(&bot_3_id).expect("active bot 3 after commit 3")["state"],
        "active"
    );
    let all_after_post_estop = db
        .list_bots_with_archived(true)
        .expect("all bots after post-estop commit");
    assert_eq!(all_after_post_estop.len(), bots_total_initial + 3);
    assert_eq!(
        all_after_post_estop
            .iter()
            .filter(|b| b["state"] == "archived")
            .count(),
        archived_initial + 2
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bot_templates_db_composite_epoch_detects_estop_and_bot_changes_bidirectionally() {
    let (db_fwd, dir_fwd) = open_temp_db("epoch-fwd");
    let bot = db_fwd
        .create_bot(&serde_json::json!({
            "slug": "epoch-seed-fwd",
            "displayName": "Epoch Seed Fwd",
            "role": "seed",
        }))
        .expect("create seed bot");
    let seed_bot_id = bot["botId"].as_str().expect("seed botId").to_string();
    for i in 1..=3 {
        db_fwd
            .update_bot(
                &seed_bot_id,
                &serde_json::json!({ "role": format!("seed-{i}") }),
            )
            .expect("bump bot policy_epoch");
    }
    let seeded = db_fwd.get_bot(&seed_bot_id).expect("get seeded bot");
    assert_eq!(seeded["policyEpoch"], 4);
    assert_eq!(db_fwd.get_estop_epoch().expect("estop epoch 0"), 0);
    let epoch_before_estop = db_fwd.current_policy_epoch().expect("epoch before estop");
    assert_eq!(epoch_before_estop, 4);

    let bundle_sha = "7".repeat(64);
    let preview_sha = "8".repeat(64);
    let pack_sha = "9".repeat(64);
    let intent = db_fwd
        .upsert_p45_install_intent(&UpsertInstallIntentInput {
            format: "bot_md".to_string(),
            bundle_sha256: bundle_sha.clone(),
            preview_sha256: preview_sha.clone(),
            pack_sha256: Some(pack_sha.clone()),
            pack_json: Some("{\"title\":\"양방향 검증 봇\"}".to_string()),
            loss_report_json: "{}".to_string(),
            findings_json: "[]".to_string(),
            has_blockers: false,
        })
        .expect("upsert intent fwd");
    let appr_id = db_fwd
        .create_owner_install_approval(&intent.intent_id, &preview_sha, Some(epoch_before_estop))
        .expect("create approval at epoch 4")["approval"]["approvalId"]
        .as_str()
        .expect("appr_id")
        .to_string();
    db_fwd
        .approve_owner_install_approval(&appr_id, "desktop_owner:local-human")
        .expect("approve fwd");

    db_fwd.set_estop(true).expect("estop on");
    db_fwd.set_estop(false).expect("estop off");
    assert_eq!(db_fwd.get_estop_epoch().expect("estop epoch 2"), 2);
    let epoch_after_estop = db_fwd.current_policy_epoch().expect("epoch after estop");
    assert!(epoch_after_estop > epoch_before_estop);

    let bots_before_fwd = db_fwd.list_bots().expect("bots before fwd").len();
    let stale_fwd = db_fwd
        .commit_owner_install_pack(&CommitPackInstallInput {
            intent_id: intent.intent_id.clone(),
            preview_sha256: preview_sha.clone(),
            approval_id: appr_id,
            policy_epoch: epoch_before_estop,
            bundle_sha256: bundle_sha.clone(),
            pack_sha256: pack_sha.clone(),
            display_name: "양방향 검증 봇".to_string(),
            slug: "bidir-fwd".to_string(),
            role: "test".to_string(),
            instructions_md: "# test".to_string(),
            origin_template_id: None,
        })
        .expect_err("estop 0->2 with bot_epoch=4 must invalidate prior approval");
    assert!(matches!(
        stale_fwd,
        DbError::Conflict {
            code: "policy_epoch_mismatch",
            ..
        }
    ));
    assert_eq!(
        db_fwd.list_bots().expect("bots unchanged fwd").len(),
        bots_before_fwd
    );

    let fresh_fwd_appr = db_fwd
        .create_owner_install_approval(&intent.intent_id, &preview_sha, Some(epoch_after_estop))
        .expect("create fresh fwd approval")["approval"]["approvalId"]
        .as_str()
        .expect("fresh_fwd_appr")
        .to_string();
    db_fwd
        .approve_owner_install_approval(&fresh_fwd_appr, "desktop_owner:local-human")
        .expect("approve fresh fwd");
    let ok_fwd = db_fwd
        .commit_owner_install_pack(&CommitPackInstallInput {
            intent_id: intent.intent_id,
            preview_sha256: preview_sha.clone(),
            approval_id: fresh_fwd_appr,
            policy_epoch: epoch_after_estop,
            bundle_sha256: bundle_sha.clone(),
            pack_sha256: pack_sha.clone(),
            display_name: "양방향 검증 봇".to_string(),
            slug: "bidir-fwd".to_string(),
            role: "test".to_string(),
            instructions_md: "# test".to_string(),
            origin_template_id: None,
        })
        .expect("fresh fwd commit succeeds");
    assert_eq!(ok_fwd["status"], "committed");
    let _ = fs::remove_dir_all(dir_fwd);

    let (db_rev, dir_rev) = open_temp_db("epoch-rev");
    for _ in 0..2 {
        db_rev.set_estop(true).expect("estop on");
        db_rev.set_estop(false).expect("estop off");
    }
    assert_eq!(db_rev.get_estop_epoch().expect("estop epoch 4"), 4);
    let bot_rev = db_rev
        .create_bot(&serde_json::json!({
            "slug": "epoch-seed-rev",
            "displayName": "Epoch Seed Rev",
            "role": "seed",
        }))
        .expect("create rev seed bot");
    let rev_bot_id = bot_rev["botId"].as_str().expect("rev botId").to_string();
    assert_eq!(
        db_rev.get_bot(&rev_bot_id).expect("rev bot")["policyEpoch"],
        1
    );
    let epoch_before_bot_bump = db_rev
        .current_policy_epoch()
        .expect("epoch before bot bump");
    assert_eq!(epoch_before_bot_bump, 5);

    let intent_rev = db_rev
        .upsert_p45_install_intent(&UpsertInstallIntentInput {
            format: "bot_md".to_string(),
            bundle_sha256: bundle_sha.clone(),
            preview_sha256: preview_sha.clone(),
            pack_sha256: Some(pack_sha.clone()),
            pack_json: Some("{\"title\":\"역방향 검증 봇\"}".to_string()),
            loss_report_json: "{}".to_string(),
            findings_json: "[]".to_string(),
            has_blockers: false,
        })
        .expect("upsert intent rev");
    let appr_rev = db_rev
        .create_owner_install_approval(
            &intent_rev.intent_id,
            &preview_sha,
            Some(epoch_before_bot_bump),
        )
        .expect("create approval rev")["approval"]["approvalId"]
        .as_str()
        .expect("appr_rev")
        .to_string();
    db_rev
        .approve_owner_install_approval(&appr_rev, "desktop_owner:local-human")
        .expect("approve rev");

    for i in 1..=2 {
        db_rev
            .update_bot(
                &rev_bot_id,
                &serde_json::json!({ "role": format!("rev-{i}") }),
            )
            .expect("bump rev bot epoch");
    }
    assert_eq!(
        db_rev.get_bot(&rev_bot_id).expect("rev bot after")["policyEpoch"],
        3
    );
    assert_eq!(db_rev.get_estop_epoch().expect("estop still 4"), 4);
    let epoch_after_bot_bump = db_rev.current_policy_epoch().expect("epoch after bot bump");
    assert!(epoch_after_bot_bump > epoch_before_bot_bump);

    let bots_before_rev = db_rev.list_bots().expect("bots before rev").len();
    let stale_rev = db_rev
        .commit_owner_install_pack(&CommitPackInstallInput {
            intent_id: intent_rev.intent_id.clone(),
            preview_sha256: preview_sha.clone(),
            approval_id: appr_rev,
            policy_epoch: epoch_before_bot_bump,
            bundle_sha256: bundle_sha.clone(),
            pack_sha256: pack_sha.clone(),
            display_name: "역방향 검증 봇".to_string(),
            slug: "bidir-rev".to_string(),
            role: "test".to_string(),
            instructions_md: "# test".to_string(),
            origin_template_id: None,
        })
        .expect_err("bot_epoch delta 0->2 with estop_epoch=4 must invalidate prior approval");
    assert!(matches!(
        stale_rev,
        DbError::Conflict {
            code: "policy_epoch_mismatch",
            ..
        }
    ));
    assert_eq!(
        db_rev.list_bots().expect("bots unchanged rev").len(),
        bots_before_rev
    );

    let fresh_rev_appr = db_rev
        .create_owner_install_approval(
            &intent_rev.intent_id,
            &preview_sha,
            Some(epoch_after_bot_bump),
        )
        .expect("create fresh rev approval")["approval"]["approvalId"]
        .as_str()
        .expect("fresh_rev_appr")
        .to_string();
    db_rev
        .approve_owner_install_approval(&fresh_rev_appr, "desktop_owner:local-human")
        .expect("approve fresh rev");
    let ok_rev = db_rev
        .commit_owner_install_pack(&CommitPackInstallInput {
            intent_id: intent_rev.intent_id,
            preview_sha256: preview_sha,
            approval_id: fresh_rev_appr,
            policy_epoch: epoch_after_bot_bump,
            bundle_sha256: bundle_sha,
            pack_sha256: pack_sha,
            display_name: "역방향 검증 봇".to_string(),
            slug: "bidir-rev".to_string(),
            role: "test".to_string(),
            instructions_md: "# test".to_string(),
            origin_template_id: None,
        })
        .expect("fresh rev commit succeeds");
    assert_eq!(ok_rev["status"], "committed");
    let _ = fs::remove_dir_all(dir_rev);
}

#[test]
fn bot_templates_db_commit_provisions_pack_routines_paused_atomically() {
    let (db, dir) = open_temp_db("pack-routines");
    let bundle_sha = "5".repeat(64);
    let preview_sha = "6".repeat(64);
    let pack_sha = "a".repeat(64);
    let pack_json = serde_json::json!({
        "packId": "research_watch",
        "packVersion": 1,
        "title": "Research & Watch Bot",
        "summary": "Monitors allowlisted feeds",
        "instructionsMd": "# Research & Watch",
        "routines": [
            {
                "routineId": "daily_watch_brief",
                "title": "Daily Watch Brief",
                "triggerKind": "watch",
                "promptMd": "Summarize verified watch changes.",
                "paused": false,
                "authorityCeiling": 1
            }
        ]
    })
    .to_string();
    let intent = db
        .upsert_p45_install_intent(&UpsertInstallIntentInput {
            format: "native_recipe_v2".to_string(),
            bundle_sha256: bundle_sha.clone(),
            preview_sha256: preview_sha.clone(),
            pack_sha256: Some(pack_sha.clone()),
            pack_json: Some(pack_json),
            loss_report_json: "{}".to_string(),
            findings_json: "[]".to_string(),
            has_blockers: false,
        })
        .expect("upsert intent with routines");
    assert!(
        db.list_all_bot_routines()
            .expect("list routines before commit")
            .is_empty()
    );
    let epoch = db.current_policy_epoch().expect("epoch");
    let appr_id = db
        .create_owner_install_approval(&intent.intent_id, &preview_sha, Some(epoch))
        .expect("create approval")["approval"]["approvalId"]
        .as_str()
        .expect("appr_id")
        .to_string();
    db.approve_owner_install_approval(&appr_id, "desktop_owner:local-human")
        .expect("approve");
    let committed = db
        .commit_owner_install_pack(&CommitPackInstallInput {
            intent_id: intent.intent_id,
            preview_sha256: preview_sha,
            approval_id: appr_id,
            policy_epoch: epoch,
            bundle_sha256: bundle_sha,
            pack_sha256: pack_sha,
            display_name: "Research & Watch Bot".to_string(),
            slug: "research-watch".to_string(),
            role: "Monitors allowlisted feeds".to_string(),
            instructions_md: "# Research & Watch".to_string(),
            origin_template_id: None,
        })
        .expect("commit pack with routines");
    let bot_id = committed["botId"].as_str().expect("botId");
    let routines = db.list_bot_routines(bot_id).expect("list bot routines");
    assert_eq!(routines.len(), 1);
    assert_eq!(
        routines[0]["routineId"].as_str(),
        Some(format!("{bot_id}:daily_watch_brief").as_str())
    );
    assert_eq!(routines[0]["state"], "paused");
    assert_eq!(routines[0]["watchDisabled"], true);
    assert_eq!(routines[0]["meta"]["title"], "Daily Watch Brief");
    assert_eq!(routines[0]["meta"]["triggerKind"], "watch");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn commit_rejects_email_channel_and_corrupted_install_intent_metadata() {
    let (db, dir) = open_temp_db("integrity-guards");
    let bundle_sha = "1".repeat(64);
    let preview_sha = "2".repeat(64);
    let pack_sha = "3".repeat(64);
    let intent = db
        .upsert_p45_install_intent(&UpsertInstallIntentInput {
            format: "native_recipe_v2".to_string(),
            bundle_sha256: bundle_sha.clone(),
            preview_sha256: preview_sha.clone(),
            pack_sha256: Some(pack_sha.clone()),
            pack_json: Some("{\"title\":\"Guarded\"}".to_string()),
            loss_report_json: "{}".to_string(),
            findings_json: "[]".to_string(),
            has_blockers: false,
        })
        .expect("upsert intent");
    let epoch = db.current_policy_epoch().expect("epoch");
    let appr_id = db
        .create_owner_install_approval(&intent.intent_id, &preview_sha, Some(epoch))
        .expect("create approval")["approval"]["approvalId"]
        .as_str()
        .expect("appr_id")
        .to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE owner_install_approvals SET channel = 'email' WHERE approval_id = ?1",
            [&appr_id],
        )?;
        Ok(())
    })
    .expect("force email channel");
    let err = db
        .approve_owner_install_approval(&appr_id, "desktop_owner:local-human")
        .expect_err("email channel must fail closed");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "email_approval_channel_forbidden",
            ..
        }
    ));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE owner_install_approvals SET channel = 'desk' WHERE approval_id = ?1",
            [&appr_id],
        )?;
        conn.execute(
            "UPDATE p45_install_intents SET importer_version = 0 WHERE intent_id = ?1",
            [&intent.intent_id],
        )?;
        Ok(())
    })
    .expect("restore desk channel and zero importer_version");
    db.approve_owner_install_approval(&appr_id, "desktop_owner:local-human")
        .expect("approve desk channel");
    let reapprove_err = db
        .approve_owner_install_approval(&appr_id, "desktop_owner:local-human")
        .expect_err("re-approving approved row must fail");
    assert!(matches!(
        reapprove_err,
        DbError::Conflict {
            code: "approval_not_pending",
            ..
        }
    ));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE owner_install_approvals SET created_at = created_at - 2, expires_at = created_at - 1 WHERE approval_id = ?1",
            [&appr_id],
        )?;
        Ok(())
    })
    .expect("expire approved row");
    let expired_err = db
        .approve_owner_install_approval(&appr_id, "desktop_owner:local-human")
        .expect_err("expired approval must report approval_expired first");
    assert!(matches!(
        expired_err,
        DbError::Conflict {
            code: "approval_expired",
            ..
        }
    ));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE owner_install_approvals SET expires_at = created_at + 600000 WHERE approval_id = ?1",
            [&appr_id],
        )?;
        Ok(())
    })
    .expect("restore expiry");
    let input = CommitPackInstallInput {
        intent_id: intent.intent_id.clone(),
        preview_sha256: preview_sha,
        approval_id: appr_id,
        policy_epoch: epoch,
        bundle_sha256: bundle_sha,
        pack_sha256: pack_sha,
        display_name: "Guarded Bot".to_string(),
        slug: "guarded-bot".to_string(),
        role: "Checks install integrity".to_string(),
        instructions_md: "# Guarded".to_string(),
        origin_template_id: None,
    };
    let err = db
        .commit_owner_install_pack(&input)
        .expect_err("importer_version=0 must fail closed");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "invalid_install_intent_metadata",
            ..
        }
    ));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE p45_install_intents SET importer_version = 1, findings_json = 'not-json' WHERE intent_id = ?1",
            [&intent.intent_id],
        )?;
        Ok(())
    })
    .expect("corrupt findings_json");
    let err = db
        .commit_owner_install_pack(&input)
        .expect_err("corrupt findings_json must fail closed");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "invalid_install_intent_report",
            ..
        }
    ));
    let _ = fs::remove_dir_all(dir);
}
