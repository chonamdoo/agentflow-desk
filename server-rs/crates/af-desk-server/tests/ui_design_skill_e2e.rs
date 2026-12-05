#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::fs;
use std::path::PathBuf;

use af_desk_db::DeskDb;
use af_desk_server::routes_batch3::bots_platform::{
    backfill_default_bot_skills_on_boot, compare_stable_first, ensure_default_skills_for_bot,
    is_ui_design_bot,
};
use af_skill_bundle::registry::find_reviewed_release;
use serde_json::{Value, json};

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "af-ui-design-skill-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("create temp root");
        Self { path }
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn ui_design_bot_matcher_handles_slug_prefix_and_origin_template() {
    assert!(is_ui_design_bot("ui-design", None));
    assert!(is_ui_design_bot("ui-design-2", None));
    assert!(is_ui_design_bot("ui-design-bot", None));
    assert!(is_ui_design_bot("ui-design-bot-2", None));
    assert!(is_ui_design_bot("custom-slug", Some("ui-design")));
    assert!(is_ui_design_bot("custom-slug", Some("ui_design")));
    assert!(is_ui_design_bot(
        "custom-slug",
        Some("multi-platform-ui-design")
    ));
    assert!(!is_ui_design_bot("coding-lead", None));
    assert!(!is_ui_design_bot(
        "market-research",
        Some("market-research")
    ));
}

#[test]
fn ui_design_bot_auto_equips_and_backfills_multi_platform_ui_design_release() {
    let tmp = TempRoot::new("auto-equip");
    let data_dir = tmp.path.join("data");
    fs::create_dir_all(&data_dir).expect("create data dir");
    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

    let expected_release = find_reviewed_release("multi-platform-ui-design", "1.0.1")
        .expect("load reviewed releases")
        .expect("multi-platform-ui-design@1.0.1 must exist");

    let bot = db
        .create_bot(&json!({
            "slug": "ui-design",
            "displayName": "UI 디자인",
            "kind": "assistant",
            "role": "4플랫폼 UI 설계",
            "autonomyLevel": 0,
            "originTemplateId": "ui-design"
        }))
        .expect("create ui-design bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();

    let bots_root = data_dir.join("bots");
    assert!(
        ensure_default_skills_for_bot(&db, &bots_root, &bot_id, "ui-design", Some("ui-design"))
            .expect("auto equip")
    );
    assert!(
        !ensure_default_skills_for_bot(&db, &bots_root, &bot_id, "ui-design", Some("ui-design"))
            .expect("idempotent second call")
    );

    let skills = db.list_bot_skills(&bot_id).expect("list bot skills");
    let installed = skills
        .iter()
        .find(|s| s.get("skillId").and_then(Value::as_str) == Some("multi-platform-ui-design"))
        .expect("multi-platform-ui-design installed");
    assert_eq!(installed["version"], "1.0.1");
    assert_eq!(
        installed["treeSha256"],
        expected_release.release.tree.sha256
    );

    let room_bot = db
        .create_bot(&json!({
            "slug": "ui-design-bot",
            "displayName": "UI 디자인 봇",
            "kind": "assistant",
            "role": "4플랫폼 시안·프리뷰 생성",
            "autonomyLevel": 0
        }))
        .expect("create room ui-design-bot");
    let room_bot_id = room_bot["botId"].as_str().expect("room botId").to_string();

    let equipped = backfill_default_bot_skills_on_boot(&db, &data_dir).expect("boot backfill");
    assert_eq!(equipped, 1);

    let room_skills = db
        .list_bot_skills(&room_bot_id)
        .expect("list room bot skills");
    assert!(
        room_skills
            .iter()
            .any(|s| s.get("skillId").and_then(Value::as_str) == Some("multi-platform-ui-design"))
    );
}

#[test]
fn boot_backfill_moves_a_bot_off_a_revoked_default_release() {
    let tmp = TempRoot::new("revoked-upgrade");
    let data_dir = tmp.path.join("data");
    fs::create_dir_all(&data_dir).expect("create data dir");
    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let revoked = find_reviewed_release("multi-platform-ui-design", "1.0.0")
        .expect("load reviewed releases")
        .expect("multi-platform-ui-design@1.0.0 must exist");
    assert!(revoked.release.revoked);
    let live = find_reviewed_release("multi-platform-ui-design", "1.0.1")
        .expect("load reviewed releases")
        .expect("multi-platform-ui-design@1.0.1 must exist");

    let bot = db
        .create_bot(&json!({
            "slug": "ui-design",
            "displayName": "UI 디자인",
            "kind": "assistant",
            "role": "4플랫폼 UI 설계",
            "autonomyLevel": 0,
            "originTemplateId": "ui-design"
        }))
        .expect("create ui-design bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    let bots_root = data_dir.join("bots");
    assert!(
        ensure_default_skills_for_bot(&db, &bots_root, &bot_id, "ui-design", Some("ui-design"))
            .expect("auto equip")
    );
    db.with_conn(|conn| {
        for table in ["bot_skills", "bot_skill_catalog"] {
            conn.execute(
                &format!(
                    "UPDATE {table} SET git_commit = ?1, tree_sha256 = ?2 WHERE bot_id = ?3 AND skill_id = ?4"
                ),
                [
                    revoked.release.source.base_commit.as_str(),
                    revoked.release.tree.sha256.as_str(),
                    bot_id.as_str(),
                    "multi-platform-ui-design",
                ],
            )?;
        }
        conn.execute(
            "UPDATE bot_skill_catalog SET version = '1.0.0' WHERE bot_id = ?1 AND skill_id = ?2",
            [bot_id.as_str(), "multi-platform-ui-design"],
        )?;
        Ok(())
    })
    .expect("pin the bot to the revoked release");
    let installed_dir = bots_root
        .join(&bot_id)
        .join("skills/multi-platform-ui-design");
    fs::remove_dir_all(&installed_dir).expect("remove installed skill dir");
    for (rel, bytes) in &revoked.files {
        let path = installed_dir.join(rel);
        fs::create_dir_all(path.parent().expect("file parent")).expect("create stale dir");
        fs::write(&path, bytes).expect("write stale revoked file");
    }
    assert!(
        fs::read_to_string(installed_dir.join("references/platform-token-mapping.md"))
            .expect("read stale reference")
            .contains("`env(safe-area-inset-*)`")
    );

    let installed_tree = |db: &DeskDb| {
        db.list_bot_skills(&bot_id)
            .expect("list bot skills")
            .iter()
            .find(|s| s.get("skillId").and_then(Value::as_str) == Some("multi-platform-ui-design"))
            .map(|s| (s["version"].clone(), s["treeSha256"].clone()))
            .expect("multi-platform-ui-design installed")
    };
    assert_eq!(
        installed_tree(&db),
        (json!("1.0.0"), json!(revoked.release.tree.sha256))
    );

    let equipped = backfill_default_bot_skills_on_boot(&db, &data_dir).expect("boot backfill");
    assert_eq!(equipped, 1);
    assert_eq!(
        installed_tree(&db),
        (json!("1.0.1"), json!(live.release.tree.sha256))
    );
    assert_eq!(
        backfill_default_bot_skills_on_boot(&db, &data_dir).expect("second boot backfill"),
        0
    );

    let canon_bots_root = fs::canonicalize(&data_dir)
        .expect("canon data")
        .join("bots");
    let resolved = db
        .resolve_pinned_bot_skill_for_turn(&bot_id, &canon_bots_root, "multi-platform-ui-design")
        .expect("resolve upgraded skill from disk");
    let binding = resolved.release_binding.expect("verified release binding");
    assert_eq!(binding.version, "1.0.1");
    assert_eq!(binding.tree_sha256, live.release.tree.sha256);
    let reference = fs::read_to_string(
        canon_bots_root
            .join(&bot_id)
            .join("skills/multi-platform-ui-design/references/platform-token-mapping.md"),
    )
    .expect("read installed reference");
    assert!(reference.contains("CSS `env()` + `safe-area-inset-*`"));
    assert!(!reference.contains("`env(safe-area-inset-*)`"));
}

#[test]
fn default_skill_upgrade_prefers_stable_releases() {
    assert_eq!(
        compare_stable_first("1.0.0", "1.0.0-rc.1"),
        Ordering::Greater
    );
    assert_eq!(
        compare_stable_first("1.0.1", "1.0.2-rc.1"),
        Ordering::Greater
    );
    assert_eq!(compare_stable_first("1.0.1", "1.0.0"), Ordering::Greater);
    assert_eq!(
        compare_stable_first("1.0.0-rc.2", "1.0.0-rc.10"),
        Ordering::Less
    );
    let picked = ["1.0.0", "1.0.2-rc.1", "1.0.1", "1.0.0-rc.1"]
        .into_iter()
        .max_by(|a, b| compare_stable_first(a, b));
    assert_eq!(picked, Some("1.0.1"));
}
