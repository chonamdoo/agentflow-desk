#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use serde_json::json;

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-w-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn project_slugs_fit_the_wire_contract_without_rewriting_legacy_paths() {
    let dir = temp_dir("project-slugs");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open");
    let create = |path: &str, name: &str| {
        let (project, created) = db
            .create_project(&json!({"name": name, "path": dir.join(path)}))
            .expect("create project");
        assert!(created);
        assert_eq!(project.name, name);
        project
    };
    let prefix = "a".repeat(40);
    let first = create("first", &prefix);
    assert_eq!(first.slug, prefix);
    assert_eq!(
        create("second", &format!("{prefix}b")).slug,
        format!("{}-1", "a".repeat(38))
    );
    assert_eq!(create("korean", "자료집 교정").slug, "project");
    assert_eq!(create("more", "회의록").slug, "project-1");
    assert_eq!(
        create("separator", &format!("{} abc", "b".repeat(39))).slug,
        "b".repeat(39)
    );

    let legacy = "longprojectname".repeat(4);
    let old = create("old", "기존 프로젝트");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE projects SET slug = ?1 WHERE id = ?2",
            [&legacy, &old.id],
        )?;
        let mut insert = conn.prepare(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES (?1, 'local', ?1, ?2, ?1, '2026-01-01', '2026-01-01')",
        )?;
        for index in 2..500 {
            let suffix = format!("-{index}");
            insert.execute([
                format!("reserved-{index}"),
                format!("{}{suffix}", &prefix[..40 - suffix.len()]),
            ])?;
        }
        Ok(())
    })
    .expect("seed legacy and duplicate projects");
    let fallback = create("fallback", &format!("{prefix}c"));
    assert_eq!(fallback.slug.len(), 40);
    assert!(fallback.slug.starts_with(&format!("{}-", "a".repeat(31))));
    assert!(fallback.slug[32..].bytes().all(|b| b.is_ascii_hexdigit()));

    let stored = db.get_project(&old.id).expect("old project");
    let serialized = json!(stored);
    let alias = serialized["slug"].as_str().expect("wire slug");
    assert!(alias.len() <= 40 && alias.starts_with("p--"));
    assert!(
        alias
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    );
    assert_eq!(serialized["name"], old.name);
    assert_eq!(serialized["path"], old.path);
    assert_eq!(serialized["id"], old.id);
    for key in [&legacy[..], alias] {
        let matches = db
            .find_active_projects_by_name(key)
            .expect("resolve project");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].id, old.id);
        assert!(matches[0].matches_slug(key));
    }
    assert_eq!(db.get_project(&old.id).expect("unchanged").slug, legacy);
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn project_slugs_round_trip_only_their_own_raw_and_wire_addresses() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open");
    let korean = "한".repeat(20);
    let boundary = "9".repeat(40);
    let slugs = [
        ("digit", "0", true),
        ("hyphens", "a--z-", true),
        ("boundary", boundary.as_str(), true),
        ("empty", "", false),
        ("leading", "-bad", false),
        ("uppercase", "AbC", false),
        ("underscore", "a_b", false),
        ("short", "한글", false),
        ("multibyte", korean.as_str(), false),
        ("nul", "nul\0tail", false),
    ];
    db.with_conn(|conn| {
        let mut insert = conn.prepare(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES (?1, 'local', ?1, ?2, ?1, '2026-01-01', '2026-01-01')",
        )?;
        for (id, slug, _) in slugs {
            insert.execute([id, slug])?;
        }
        Ok(())
    })
    .expect("seed slugs");
    for (id, slug, valid) in slugs {
        let stored = db.get_project(id).expect("project");
        let project = json!(stored);
        let wire = project["slug"].as_str().expect("wire slug");
        if valid {
            assert_eq!(wire, slug);
        } else {
            let hash = wire.strip_prefix("p--").expect("legacy alias");
            assert_eq!(hash.len(), 37);
            assert!(
                hash.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
            assert!(!stored.matches_slug(&wire.to_ascii_uppercase()));
        }
        assert!(stored.matches_slug(slug));
        assert!(stored.matches_slug(wire));
        for key in [slug, wire] {
            let hits = db.find_active_projects_by_name(key).expect("lookup");
            if key.is_empty() {
                assert!(hits.is_empty());
            } else {
                assert_eq!(hits.len(), 1, "{id}");
                assert_eq!(hits[0].id, id);
                assert_eq!(hits[0].slug, slug);
            }
        }
    }
}

#[test]
fn normalized_literal_slug_does_not_hide_another_projects_alias() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('old', 'local', 'Original', '비정상', '/old', '2026-01-01', '2026-01-01')",
            [],
        )?;
        Ok(())
    })
    .expect("legacy project");
    let wire = json!(db.get_project("old").expect("old"));
    let alias = wire["slug"].as_str().expect("alias");
    let literal = format!(" {} ", alias.to_ascii_uppercase());
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('literal', 'local', 'Literal', ?1, '/literal', '2026-01-01', '2026-01-01')",
            [&literal],
        )?;
        Ok(())
    })
    .expect("literal project");
    let hits = db.find_active_projects_by_name(&literal).expect("lookup");
    let ids: Vec<_> = hits.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["literal", "old"]);
    assert!(!hits[0].matches_slug(alias));
    assert!(hits[1].matches_slug(alias));
}

#[test]
fn writes_projects_settings_accounts_mcp_automations_github_and_qa_transactionally() {
    let dir = temp_dir("batch2");
    let data_dir = dir.join("data");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open");

    let proj_path = dir.join("repo1");
    fs::create_dir_all(proj_path.join(".git")).expect("mkdir .git");
    let (p, created) = db
        .create_project(&json!({ "path": proj_path.display().to_string(), "name": "Repo One" }))
        .expect("create_project");
    assert!(created);
    assert_eq!(p.slug, "repo-one");
    assert!(p.is_git_repo);

    let updated = db
        .update_project(
            &p.id,
            &json!({ "pinned": true, "defaultProvider": "codex" }),
        )
        .expect("update_project");
    assert!(updated.pinned);
    assert_eq!(updated.default_provider.as_deref(), Some("codex"));

    let patched_settings = db
        .patch_settings_json(&data_dir, &json!({ "theme": "light", "locale": "en" }))
        .expect("patch settings");
    assert_eq!(patched_settings["theme"], "light");

    let acc = db
        .create_provider_account(&json!({
            "providerKind": "claude",
            "label": "Personal",
            "authMode": "api_key",
            "profileIsolation": "isolated_dir"
        }))
        .expect("create provider account");
    let aid = acc["id"].as_str().expect("id");
    assert!(
        acc["vaultSecretRef"]
            .as_str()
            .expect("vault")
            .starts_with("vault:")
    );
    db.update_provider_account(aid, &json!({ "enabled": false }))
        .expect("update account");
    db.reorder_provider_accounts(&[aid.to_string()])
        .expect("reorder accounts");

    let mcp = db
        .upsert_mcp_install(&json!({
            "catalogId": "fs",
            "name": "filesystem",
            "trustTier": "verified_official",
            "category": "dev_code",
            "transport": "stdio",
            "riskTier": "read_only"
        }))
        .expect("upsert mcp");
    let iid = mcp["installId"].as_str().expect("installId");
    db.update_mcp_install(iid, &json!({ "enabled": false }))
        .expect("update mcp");

    let auto = db
        .create_automation(&json!({
            "name": "Daily Audit",
            "trigger": { "kind": "cron", "expr": "0 9 * * *" },
            "action": { "kind": "prompt", "text": "audit" }
        }))
        .expect("create automation");
    db.set_automation_schedule_flag(&auto.id, &p.id, Some(true), Some(true), false)
        .expect("schedule flag");
    let run = db
        .create_automation_run(&auto.id, Some(&p.id))
        .expect("create run");
    let cancelled = db.cancel_automation_run(&run.id).expect("cancel run");
    assert_eq!(cancelled.status, "cancelled");

    let issue = db
        .upsert_github_issue(
            &p.id,
            &json!({
                "number": 1,
                "title": "Fix bug",
                "url": "https://github.com/acme/demo/issues/1",
                "labels": ["bug"]
            }),
        )
        .expect("upsert issue");
    assert_eq!(issue["number"], 1);
    assert!(
        db.upsert_github_issue(&p.id, &json!({ "title": "Missing number" }))
            .is_err()
    );
    assert!(
        db.upsert_github_issue(
            &p.id,
            &json!({
                "number": 2,
                "title": "Fake local url",
                "url": "https://github.com/local/issues/2"
            })
        )
        .is_err()
    );

    let qa = db
        .create_qa_request(&json!({
            "projectId": p.id,
            "afRun": "run-qa",
            "cardKey": "c1",
            "commitSha": "abc1234",
            "requiredPlatforms": ["android", "ios"]
        }))
        .expect("create qa");
    let qid = qa["requestId"].as_str().expect("qid");
    let approved = db
        .approve_qa_request(qid, "tester", None)
        .expect("approve qa");
    assert_eq!(approved["state"], "approved");
    assert_eq!(approved["attempts"].as_array().expect("attempts").len(), 2);

    assert!(db.head_seq().expect("head_seq") >= 4);

    db.delete_provider_account(aid).expect("delete account");
    db.delete_mcp_install(iid).expect("delete mcp");
    db.delete_automation(&auto.id).expect("delete automation");
    db.archive_project(&p.id).expect("archive project");

    db.close().expect("close");
    let _ = fs::remove_dir_all(&dir);
}
