#[path = "../../../../tests/property/legacy_mcp_db.rs"]
mod legacy_mcp_db;
#[path = "../../../../tests/property/runner.rs"]
mod runner;
#[path = "../../../../tests/property/temp_dir.rs"]
mod temp_dir;

use std::fs;
use std::io::Read;

use af_desk_db::qa_nodes_leases::now_mono_ms;
use af_desk_db::rusqlite::Connection;
use af_desk_db::write::normalize_mcp_catalog_entry_effective_surface;
use af_desk_db::{DbError, DeskDb, ProjectionWriter};
use serde_json::{Value, json};

struct QaEvidenceFixture {
    root: temp_dir::TempDirGuard,
    artifacts: Vec<(&'static str, String, String, i64)>,
}

impl QaEvidenceFixture {
    fn new() -> Self {
        use sha2::{Digest, Sha256};
        let root = temp_dir::TempDirGuard::new("qa-evidence");
        let mut artifacts = Vec::new();
        for (artifact_id, bytes) in [
            ("summary.json", br#"{"status":"done"}"#.as_slice()),
            ("report.html", b"<p>report</p>".as_slice()),
        ] {
            let rel = format!("req/android/1/{artifact_id}");
            let file = root.path().join(&rel);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, bytes).unwrap();
            artifacts.push((
                artifact_id,
                rel,
                format!("{:x}", Sha256::digest(bytes)),
                i64::try_from(bytes.len()).unwrap(),
            ));
        }
        Self { root, artifacts }
    }

    fn root(&self) -> &std::path::Path {
        self.root.path()
    }

    fn attach(&self, db: &DeskDb) {
        for (artifact_id, rel, sha256, bytes) in &self.artifacts {
            db.record_qa_artifact_idempotent(af_desk_db::write::QaArtifactInput {
                request_id: "req",
                platform: "android",
                attempt: 1,
                artifact_id,
                rel_path: rel,
                sha256,
                bytes: *bytes,
            })
            .unwrap();
        }
    }
}

struct TempDb {
    db: Option<DeskDb>,
    path: std::path::PathBuf,
}

impl TempDb {
    fn open(
        dir: &std::path::Path,
        migrations: &std::path::Path,
        seq: &std::sync::atomic::AtomicU64,
    ) -> Self {
        let id = seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = dir.join(format!("iter-{id}.db"));
        let db = DeskDb::open(&path, Some(migrations)).unwrap();
        Self { db: Some(db), path }
    }

    fn db(&self) -> &DeskDb {
        self.db.as_ref().unwrap()
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        drop(self.db.take());
        let _ = fs::remove_file(&self.path);
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut name = self.path.as_os_str().to_owned();
            name.push(suffix);
            let _ = fs::remove_file(name);
        }
    }
}

#[test]
fn p03_catalog_risk() {
    runner::check(
        "P-03",
        (0..5).flat_map(|n| (0..3).map(move |tier| [n, tier, 0])),
        [5, 3, 1000],
        64,
        |[kind, tier, version]| {
            let package = format!("@modelcontextprotocol/server-filesystem@1.{version}.0");
            let raw_tier = ["read_only", "mutating_requires_approval", "unknown"][tier as usize];
            let mut entry = json!({"id": "external", "riskTier": raw_tier});
            match kind {
                0 => entry["id"] = json!("filesystem"),
                1 => entry["pinnedPackage"] = json!({"name": format!("alias@npm:{package}")}),
                2 => {
                    entry["commandTemplate"] =
                        json!({"command": "npx", "args": [format!("--package={package}")]})
                }
                3 => {
                    entry["pinnedPackage"] =
                        json!({"name": format!("https://registry.npmjs.org/{package}")})
                }
                _ => entry["commandTemplate"] = json!({"command": "/bin/mcp-server-filesystem"}),
            }
            let normalized = normalize_mcp_catalog_entry_effective_surface(&entry);
            if normalized["riskTier"] != "mutating_requires_approval"
                || normalize_mcp_catalog_entry_effective_surface(&normalized) != normalized
            {
                return Err(format!("catalog entry {entry} became {normalized}"));
            }
            Ok(())
        },
    );
}

#[test]
fn p06_qa_lease_evidence() {
    let db_dir = temp_dir::TempDirGuard::new("p06-qa-db");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db_seq = std::sync::atomic::AtomicU64::new(0);
    let evidence_fixture = QaEvidenceFixture::new();
    let finite = (0..12).map(|evidence| [0, 0, evidence, 0]).chain([
        [0, 1, 0, 0],
        [0, 1, 1, 0],
        [0, 2, 0, 0],
        [0, 2, 11, 0],
        [1, 0, 0, 0],
        [1, 0, 1, 0],
        [1, 1, 0, 0],
        [1, 1, 1, 0],
        [1, 2, 0, 0],
        [1, 2, 5, 0],
    ]);
    runner::check(
        "P-06",
        finite,
        [2, 3, 12, u64::MAX],
        8,
        |[late, lease, evidence, salt]| {
            let temp_db = TempDb::open(db_dir.path(), &migrations, &db_seq);
            let db = temp_db.db();
            let sha = format!("a{salt:039x}");
            db.register_qa_node(&json!({
                "nodeId": "node",
                "sessionId": "session",
                "platforms": ["android"],
                "simulators": [{ "platform": "android", "udidOrAvd": "device-a" }]
            }))
            .unwrap();
            db.create_qa_request(&json!({"requestId":"req","projectId":"project","afRun":"run","commitSha":sha,"requiredPlatforms":["android"]})).unwrap();
            db.approve_qa_request("req", "owner", None).unwrap();
            let job = db
                .claim_qa_job(&json!({"nodeId":"node","leaseTtlMs":60000}))
                .unwrap();
            let lid = job["job"]["leaseId"].as_str().unwrap();
            db.start_qa_job_lease(
                Some("req"),
                Some("android"),
                Some(1),
                &json!({"nodeId":"node","leaseId":lid,"deviceId":"device-a","leaseTtlMs":60000}),
            )
            .unwrap();
            if late == 1 {
                assert_eq!(
                    db.sweep_expired_qa_leases_at(now_mono_ms() + 100_000)
                        .unwrap(),
                    (0, 1)
                );
            }
            let mut report = json!({"nodeId":"node", "afRun":"run", "verdict":"PASS"});
            match lease {
                0 => report["leaseId"] = json!(lid),
                1 => report["leaseId"] = json!("stale"),
                _ => {}
            }
            if evidence != 4 {
                let digest = "a".repeat(64);
                let fields = json!({
                    "builtCommitSha": sha,
                    "checkoutSha": sha,
                    "artifactSha256": digest,
                    "installedSha256": digest,
                    "appQaRunId": "dq-req-android-1",
                    "deviceId": "device-a",
                    "devices": [{ "id": "device-a", "platform": "android" }],
                    "requiredTestIds": ["smoke.launch"],
                    "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "device-a" }]
                });
                report
                    .as_object_mut()
                    .unwrap()
                    .extend(fields.as_object().unwrap().clone());
                match evidence {
                    1 => report["builtCommitSha"] = json!("deadbeef"),
                    2 => report["checkoutSha"] = json!("deadbeef"),
                    3 => report["installedSha256"] = Value::Null,
                    5 => report["installedSha256"] = json!("b".repeat(64)),
                    6 => report["appQaRunId"] = json!("other-run"),
                    7 => {
                        report["tests"] =
                            json!([{"id":"smoke.launch","status":"FAIL","deviceId":"device-a"}])
                    }
                    8 => report["tests"] = json!([]),
                    9 => report["deviceId"] = json!("device-b"),
                    10 => {
                        report["devices"] = json!([
                            { "id": "device-a", "platform": "android" },
                            { "id": "device-b", "platform": null }
                        ])
                    }
                    11 => {
                        report["devices"] = json!([
                            { "id": "device-a", "platform": "android" },
                            { "platform": "android" }
                        ])
                    }
                    _ => {}
                }
            }
            evidence_fixture.attach(db);
            let result = db.report_qa_attempt_with_evidence_files(
                Some("req"),
                Some("android"),
                Some(1),
                &report,
                evidence_fixture.root(),
            );
            let request = db.get_qa_request("req").unwrap();
            let stored = &request["attempts"][0];
            let valid = late == 0 && lease == 0 && evidence == 0;
            if valid {
                if !result
                    .is_ok_and(|r| r["verdict"] == "PASS" && r["bindingChain"]["matched"] == true)
                    || stored["state"] != "reported"
                    || stored["verdict"] != "PASS"
                {
                    return Err(format!(
                        "matching lease and evidence: state={}, verdict={}",
                        stored["state"], stored["verdict"]
                    ));
                }
            } else if stored["verdict"] == "PASS"
                || result.as_ref().is_ok_and(|r| r["verdict"] == "PASS")
                || ((lease != 0 || late == 1)
                    && (result.is_ok()
                        || stored["state"] != if late == 1 { "unknown" } else { "running" }))
            {
                return Err(format!("invalid lease or evidence accepted: {stored}"));
            }
            Ok(())
        },
    );
}

#[test]
fn p06_projection_recovery() {
    let guard = temp_dir::TempDirGuard::new("projection");
    let dir = guard.path();
    let writer = ProjectionWriter::for_data_dir(dir);
    let board = json!({"schema":"af-board/1","projects":[]}).to_string();
    let path = writer.db_path();

    let finite = (0..4).flat_map(|table| (0..8).map(move |mask| [table, mask]));
    runner::check("P-06", finite, [4, 8], 4, |[table, mask]| {
        for entry in fs::read_dir(dir).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        writer.apply_snapshot_json(&board).unwrap();
        let conn = Connection::open(path).unwrap();
        let table = ["projects", "cards", "runs", "meta"][table as usize];
        let page: u32 = conn
            .query_row(
                "SELECT rootpage FROM sqlite_master WHERE name=?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        let size: u32 = conn
            .query_row("PRAGMA page_size", [], |r| r.get(0))
            .unwrap();
        drop(conn);
        let mut damaged = fs::read(path).unwrap();
        damaged[((page - 1) * size) as usize] = 0xff;
        fs::write(path, &damaged).unwrap();
        let integrity = Connection::open_with_flags(
            path,
            af_desk_db::rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap()
        .query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0));
        let corrupt = match &integrity {
            Ok(message) => message != "ok",
            Err(error) => matches!(
                error.sqlite_error_code(),
                Some(
                    af_desk_db::rusqlite::ErrorCode::DatabaseCorrupt
                        | af_desk_db::rusqlite::ErrorCode::NotADatabase
                )
            ),
        };
        if !corrupt {
            return Err(format!(
                "expected structural corruption of {table}, got {integrity:?}"
            ));
        }
        let strict = writer.apply_snapshot_json_without_corrupt_rebuild(&board);
        if !matches!(
            strict,
            Err(DbError::InvalidInput {
                code: "corrupt_projection_db",
                ..
            })
        ) || fs::read(path).unwrap() != damaged
        {
            return Err(format!(
                "{table} corruption survived the startup integrity check"
            ));
        }
        if mask != 0 {
            damaged[0] = 0;
            fs::write(path, &damaged).unwrap();
        }
        let mut reader = fs::File::open(path).unwrap();
        let sidecars =
            ["-wal", "-shm", "-journal"].map(|suffix| dir.join(format!("projection.db{suffix}")));
        for (i, sidecar) in sidecars.iter().enumerate() {
            if mask & (1 << i) != 0 {
                fs::write(sidecar, b"stale").unwrap();
            }
        }
        let report = writer.apply_snapshot_json(&board).unwrap();
        let mut old = Vec::new();
        reader.read_to_end(&mut old).unwrap();
        let intact: String = Connection::open(path)
            .unwrap()
            .query_row("PRAGMA quick_check", [], |r| r.get(0))
            .unwrap();
        if !report.rebuilt
            || !report.is_complete()
            || old != damaged
            || intact != "ok"
            || sidecars.iter().any(|s| s.exists())
        {
            return Err(format!(
                "failed atomic replacement of {table}, sidecars={mask}"
            ));
        }
        Ok(())
    });
}

#[test]
fn p05_room_queue_rollback() {
    use af_desk_db::room_summary::RoomGrantFlags;
    let db_dir = temp_dir::TempDirGuard::new("p05-room-db");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db_seq = std::sync::atomic::AtomicU64::new(0);
    let finite = (0..2).flat_map(|steer| (0..4).map(move |step| [step, 0, steer]));
    runner::check("P-05", finite, [4, 4, 2], 8, |[step, prefix, steer]| {
        let temp_db = TempDb::open(db_dir.path(), &migrations, &db_seq);
        let db = temp_db.db();
        af_desk_db::test_support::seed_room_bots(db, &["member"]);
        db.create_or_upsert_p4_room(
            &json!({"roomId":"room","name":"Room","mode":"coordinator","memberBotIds":["member"]}),
        )
        .unwrap();
        db.send_p4_room_message("room", &json!({"content":"start"}))
            .unwrap();
        let flags = RoomGrantFlags {
            queue_key_prefix: "room_queue_grant:room:".into(),
            queue_value: "owner".into(),
            steer_key: "room_steer_grant:room".into(),
            steer_value: Box::new(|_| "owner".into()),
        };
        for n in 0..prefix {
            db.enqueue_p4_room_queue_recording("room", &json!({"content":n.to_string()}), &flags)
                .unwrap();
        }
        let first_table = if steer == 0 {
            "p4_room_meta"
        } else {
            "p4_room_messages"
        };
        let tables = [first_table, "desk_flags", "events"];
        if let Some(table) = tables.get(step as usize) {
            db.with_conn(|conn| Ok(conn.execute_batch(&format!("CREATE TEMP TRIGGER inject BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT,'property fault'); END;"))?)).unwrap();
        }
        let image = || {
            db.with_conn(|conn| Ok(conn.serialize("main")?.to_vec()))
                .unwrap()
        };
        let before = image();
        let content = if step == 3 { "" } else { "next" };
        let result = if steer == 0 {
            db.enqueue_p4_room_queue_recording("room", &json!({"content":content}), &flags)
        } else {
            db.send_p4_room_request(
                "room",
                &json!({"content":content, "sendMode":"steer"}),
                &flags,
                None,
                None,
            )
        };
        if result.is_ok()
            || before != image()
            || (step < 3 && !result.unwrap_err().to_string().contains("property fault"))
        {
            return Err(format!("queue mutation was not rolled back at step {step}"));
        }
        Ok(())
    });
}

#[test]
fn p03_external_descriptor_actions() {
    let classes = [
        ("read_local", false),
        ("read_remote_verified", false),
        ("browser_read", false),
        ("write_scoped", true),
        ("write_external", true),
        ("send_message", true),
        ("browser_interact", true),
        ("destructive", true),
    ];
    let finite =
        (0..classes.len() as u64).flat_map(|action| (0..2).map(move |tier| [action, tier]));
    runner::check(
        "P-03",
        finite,
        [classes.len() as u64, 2],
        0,
        |[action, tier]| {
            let (class, mutating) = classes[action as usize];
            let raw = if tier == 0 {
                "read_only"
            } else {
                "mutating_requires_approval"
            };
            let entry = json!({"id":"remote","riskTier":raw,
            "defaultActionClasses":["read_remote_verified", class]});
            let actual = normalize_mcp_catalog_entry_effective_surface(&entry);
            if actual["riskTier"]
                != if mutating {
                    "mutating_requires_approval"
                } else {
                    raw
                }
                || normalize_mcp_catalog_entry_effective_surface(&actual) != actual
            {
                return Err(format!("incorrect external action tier: {actual}"));
            }
            Ok(())
        },
    );
}

#[test]
fn p03_action_class_evidence() {
    let declarations = [
        None,
        Some(Value::Null),
        Some(json!([])),
        Some(json!("read_local")),
        Some(json!([null])),
        Some(json!(["unknown"])),
    ];
    runner::check(
        "P-03",
        (0..declarations.len() as u64).map(|i| [i]),
        [declarations.len() as u64],
        0,
        |[i]| {
            let mut entry = json!({"id":"remote", "riskTier":"read_only"});
            if let Some(classes) = &declarations[i as usize] {
                entry["defaultActionClasses"] = classes.clone();
            }
            let actual = normalize_mcp_catalog_entry_effective_surface(&entry);
            if actual["riskTier"] != "mutating_requires_approval" {
                return Err(format!(
                    "unverified declaration retained read access: {entry}"
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn p03_legacy_install_tiers_after_reopen() {
    let dir = temp_dir::TempDirGuard::new("legacy-installs");
    let path = dir.path().join("desk.db");
    let migrations = af_desk_db::test_support::migrations_dir();
    let legacy = legacy_mcp_db::open(&path);
    let seed_legacy = |id: &str, catalog_id: &str, tier: &str, spec: &str| {
        legacy
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO mcp_marketplace_installs (
                        install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                        transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                        vault_refs_json, required_secrets_json, target_providers_json,
                        target_bot_ids_json, installed_at, updated_at
                    ) VALUES (
                        ?1, ?2, ?2, ?2, 'community', 'community_pinned', 'dev_code',
                        'stdio', ?3, '1.0.0', 1, ?4,
                        '{}', '[]', '[]', '[]', 1760000000000, 1760000000000
                    )",
                    [id, catalog_id, tier, spec],
                )?;
                Ok(())
            })
            .unwrap();
    };
    for (id, tier) in [
        ("old-read", "read_only"),
        ("old-write", "mutating_requires_approval"),
    ] {
        seed_legacy(id, "remote", tier, "{}");
    }
    let postgres = json!({"type":"stdio","command":"npx","args":["-y","@modelcontextprotocol/server-postgres@2025.1.14","postgresql://localhost/db"]});
    for (id, spec) in [
        ("builtin-postgres", postgres.clone()),
        (
            "unverified-postgres",
            json!({"type":"stdio","command":"other"}),
        ),
        ("extra-env", {
            let mut modified = postgres;
            modified["env"] = json!({"EXTRA":"value"});
            modified
        }),
    ] {
        seed_legacy(id, "postgres", "read_only", &spec.to_string());
    }
    drop(legacy);
    let upgraded = DeskDb::open(&path, Some(&migrations)).unwrap();
    upgraded
        .upsert_mcp_install(
            &json!({"installId":"new-read","catalogId":"remote","riskTier":"read_only"}),
        )
        .unwrap();
    drop(upgraded);
    let reopened = DeskDb::open(&path, Some(&migrations)).unwrap();
    runner::check("P-03", (0..6).map(|i| [i]), [6], 0, |[i]| {
        let id = [
            "old-read",
            "old-write",
            "new-read",
            "builtin-postgres",
            "unverified-postgres",
            "extra-env",
        ][i as usize];
        let expected = if matches!(i, 2 | 3) {
            "read_only"
        } else {
            "mutating_requires_approval"
        };
        let row = reopened.get_mcp_install(id).unwrap();
        if row["riskTier"] != expected {
            return Err(format!(
                "{id}: expected {expected}, got {}",
                row["riskTier"]
            ));
        }
        Ok(())
    });
}
