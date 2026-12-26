#[cfg(test)]
mod tests {
    use af_desk_db::bot_skills_tone::*;
    use af_desk_db::migrate::DeskDb;
    use af_desk_db::write::new_uuid;
    use rusqlite::params;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    fn test_db() -> (PathBuf, DeskDb) {
        let root = std::env::temp_dir().join(format!("af-db-skills-tone-{}", new_uuid()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        let migrations = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/migrations");
        let db = DeskDb::open(&data_dir.join("desk.sqlite"), Some(&migrations)).expect("db");
        (root, db)
    }

    #[test]
    fn g4_import_skill_tree_and_unpin_cleans_db_and_disk() {
        let (root, db) = test_db();
        let bots_root = root.join("data").join("bots");
        let bot = db
            .create_bot(&json!({ "displayName": "Skill Bot", "role": "researcher" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let skill_md = b"---\nname: zip-brief\ndescription: Summarize releases\n---\n\n# Zip Brief\nRun step by step.\n";
        let imported = db
            .install_imported_bot_skill(
                &bot_id,
                &bots_root,
                ImportBotSkillInput {
                    skill_id: "zip-brief".to_string(),
                    name: "zip-brief".to_string(),
                    description: "Summarize releases".to_string(),
                    triggers: vec!["/skill:zip-brief".to_string()],
                    allowed_tools: vec!["Read".to_string()],
                    version: Some("1.0.0".to_string()),
                    instructions_bytes: skill_md.len() as i64,
                    files: vec![
                        ImportBotSkillFile {
                            rel_path: "SKILL.md".to_string(),
                            bytes: skill_md.to_vec(),
                        },
                        ImportBotSkillFile {
                            rel_path: "references/notes.md".to_string(),
                            bytes: b"Ref note".to_vec(),
                        },
                    ],
                },
            )
            .expect("install imported skill");
        assert_eq!(imported["skillId"], "zip-brief");
        assert_eq!(imported["origin"], "imported");
        assert!(
            bots_root
                .join(&bot_id)
                .join("skills/zip-brief/SKILL.md")
                .is_file()
        );

        let v1_tree = imported["treeSha256"]
            .as_str()
            .expect("v1 tree")
            .to_string();
        let resolved = db
            .resolve_pinned_bot_skill_for_turn(&bot_id, &bots_root, "zip-brief")
            .expect("resolve pinned imported skill");
        assert_eq!(resolved.skill_id, "zip-brief");
        assert!(resolved.instructions_md.contains("Zip Brief"));

        let v2_skill_md =
            b"---\nname: zip-brief\ndescription: Replacement v2\n---\n\n# Zip Brief V2\n";
        let v2_input = ImportBotSkillInput {
            skill_id: "zip-brief".to_string(),
            name: "zip-brief".to_string(),
            description: "Replacement v2".to_string(),
            triggers: vec!["/skill:zip-brief".to_string()],
            allowed_tools: vec![],
            version: Some("2.0.0".to_string()),
            instructions_bytes: v2_skill_md.len() as i64,
            files: vec![ImportBotSkillFile {
                rel_path: "SKILL.md".to_string(),
                bytes: v2_skill_md.to_vec(),
            }],
        };

        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', 'true', 1)",
                [],
            )?;
            Ok(())
        })
        .expect("set estop");
        assert!(
            db.install_imported_bot_skill(&bot_id, &bots_root, v2_input.clone())
                .is_err()
        );
        db.with_conn(|conn| {
            conn.execute("DELETE FROM desk_flags WHERE key = 'estop'", [])?;
            Ok(())
        })
        .expect("clear estop");

        let disk_md = fs::read(bots_root.join(&bot_id).join("skills/zip-brief/SKILL.md"))
            .expect("active v1 SKILL.md readable after estop reject");
        assert_eq!(disk_md.as_slice(), skill_md);
        let after_estop = db
            .resolve_pinned_bot_skill_for_turn(&bot_id, &bots_root, "zip-brief")
            .expect("resolve after estop reject");
        assert_eq!(after_estop.tree_sha256, v1_tree);

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bot_skill_catalog SET tree_sha256 = '0000000000000000000000000000000000000000000000000000000000000000' WHERE bot_id = ?1 AND skill_id = 'zip-brief'",
                [&bot_id],
            )?;
            Ok(())
        })
        .expect("simulate catalog conflict");
        assert!(
            db.install_imported_bot_skill(&bot_id, &bots_root, v2_input)
                .is_err()
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bot_skill_catalog SET tree_sha256 = ?2 WHERE bot_id = ?1 AND skill_id = 'zip-brief'",
                params![bot_id, v1_tree],
            )?;
            Ok(())
        })
        .expect("restore catalog tree_sha256");
        let disk_md_after_pin_err =
            fs::read(bots_root.join(&bot_id).join("skills/zip-brief/SKILL.md"))
                .expect("active v1 SKILL.md readable after pin rejection");
        assert_eq!(disk_md_after_pin_err.as_slice(), skill_md);
        assert!(
            bots_root
                .join(&bot_id)
                .join("skills/zip-brief/references/notes.md")
                .is_file()
        );
        let after_pin_err = db
            .resolve_pinned_bot_skill_for_turn(&bot_id, &bots_root, "zip-brief")
            .expect("resolve after post-swap pin rejection");
        assert_eq!(after_pin_err.tree_sha256, v1_tree);

        let unpinned = db
            .unpin_bot_skill(&bot_id, "zip-brief")
            .expect("unpin skill");
        assert_eq!(unpinned["unpinned"], true);
        assert!(db.list_bot_skills(&bot_id).expect("list").is_empty());
        assert!(!bots_root.join(&bot_id).join("skills/zip-brief").exists());
        assert!(db.unpin_bot_skill(&bot_id, "zip-brief").is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn g1_tone_file_persists_validates_merges_and_removes() {
        let (root, db) = test_db();
        let bot = db
            .create_bot(&json!({
                "displayName": "Tone Bot",
                "role": "assistant",
                "instructionsMd": "Always cite sources."
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        assert!(db.set_bot_tone_file(&bot_id, "../bad.md", "hi").is_err());
        assert!(db.set_bot_tone_file(&bot_id, "tone.sh", "echo hi").is_err());
        assert!(db.set_bot_tone_file(&bot_id, "tone.md", "   ").is_err());
        assert!(
            db.set_bot_tone_file(&bot_id, "tone.md", "token: ghp_1234567890abcdef1234567890")
                .is_err()
        );

        let saved = db
            .set_bot_tone_file(&bot_id, "formal-ko.md", "항상 정중한 존댓말로 답합니다.")
            .expect("save tone");
        assert_eq!(saved.file_name, "formal-ko.md");

        let detail = db.get_bot_detail_payload(&bot_id).expect("detail");
        assert_eq!(detail["toneFile"]["fileName"], "formal-ko.md");
        assert_eq!(
            db.get_bot_instructions_md(&bot_id)
                .expect("raw instructions")
                .as_deref(),
            Some("Always cite sources.")
        );

        let effective = db
            .get_bot_effective_instructions_md(&bot_id)
            .expect("effective")
            .expect("merged");
        assert!(effective.contains("Always cite sources."));
        assert!(effective.contains("[Bot Tone (formal-ko.md)]"));
        assert!(effective.contains("항상 정중한 존댓말로 답합니다."));

        assert!(db.delete_bot_tone_file(&bot_id).expect("delete tone"));
        assert!(!db.delete_bot_tone_file(&bot_id).expect("idempotent delete"));
        assert_eq!(
            db.get_bot_effective_instructions_md(&bot_id)
                .expect("effective after delete")
                .as_deref(),
            Some("Always cite sources.")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn g4_archived_bot_rejects_skill_mutations_and_concurrent_imports_stay_consistent() {
        let (root, db) = test_db();
        let bots_root = root.join("data").join("bots");
        let bot = db
            .create_bot(&json!({ "displayName": "Race Bot", "role": "researcher" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let make_input = |tag: &str| {
            let body =
                format!("---\nname: race-skill\ndescription: Version {tag}\n---\n\n# Race {tag}\n");
            let bytes = body.into_bytes();
            ImportBotSkillInput {
                skill_id: "race-skill".to_string(),
                name: "race-skill".to_string(),
                description: format!("Version {tag}"),
                triggers: vec!["/skill:race-skill".to_string()],
                allowed_tools: vec![],
                version: Some(tag.to_string()),
                instructions_bytes: bytes.len() as i64,
                files: vec![ImportBotSkillFile {
                    rel_path: "SKILL.md".to_string(),
                    bytes,
                }],
            }
        };

        let a = make_input("1.0.0");
        let b = make_input("2.0.0");
        std::thread::scope(|s| {
            let db1 = db.clone();
            let r1 = bots_root.clone();
            let id1 = bot_id.clone();
            let t1 = s.spawn(move || db1.install_imported_bot_skill(&id1, &r1, a));

            let db2 = db.clone();
            let r2 = bots_root.clone();
            let id2 = bot_id.clone();
            let t2 = s.spawn(move || db2.install_imported_bot_skill(&id2, &r2, b));

            t1.join().expect("join 1").expect("import 1");
            t2.join().expect("join 2").expect("import 2");
        });

        let skills_dir = bots_root.join(&bot_id).join("skills");
        let dest_dir = skills_dir.join("race-skill");
        let (disk_tree, _) = af_desk_db::bot_home_skills::compute_skill_tree_sha256(&dest_dir)
            .expect("compute disk tree");
        let db_skills = db.list_bot_skills(&bot_id).expect("list skills");
        let db_tree = db_skills
            .iter()
            .find(|s| s["skillId"] == "race-skill")
            .and_then(|s| s["treeSha256"].as_str())
            .expect("db tree");
        assert_eq!(db_tree, disk_tree);
        for entry in fs::read_dir(&skills_dir).expect("read skills dir") {
            let name = entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .to_string();
            assert!(!name.starts_with('.'), "leftover temp dir: {name}");
        }

        db.archive_bot(&bot_id).expect("archive bot");

        assert!(matches!(
            db.install_imported_bot_skill(&bot_id, &bots_root, make_input("3.0.0")),
            Err(af_desk_db::DbError::Conflict {
                code: "bot_archived",
                ..
            })
        ));
        assert!(matches!(
            db.pin_bot_skill(af_desk_db::write_bots::PinBotSkillInput {
                bot_id: &bot_id,
                skill_id: "race-skill",
                git_commit: IMPORTED_SKILL_GIT_COMMIT,
                tree_sha256: &disk_tree,
                name: "race-skill",
                description: "Version 3",
                triggers: &[],
                allowed_tools: &[],
                version: Some("3.0.0"),
                manifest: &json!([]),
                instructions_bytes: 32,
                origin: "imported",
            }),
            Err(af_desk_db::DbError::Conflict {
                code: "bot_archived",
                ..
            })
        ));
        assert!(matches!(
            db.unpin_bot_skill(&bot_id, "race-skill"),
            Err(af_desk_db::DbError::Conflict {
                code: "bot_archived",
                ..
            })
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn g4_unpin_rejects_symlinked_parent_bot_dir_and_symlinked_skill_dir() {
        let (root, db) = test_db();
        let bots_root = root.join("data").join("bots");
        let outside = root.join("outside-secret");
        let outside_skill = outside.join("escape-skill");
        fs::create_dir_all(&outside_skill).expect("outside skill dir");
        fs::write(outside_skill.join("SKILL.md"), "keep me").expect("outside sentinel");

        let bot = db
            .create_bot(&json!({ "displayName": "Sym Bot", "role": "researcher" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let skill_md = b"---\nname: escape-skill\ndescription: Sym test\n---\n\n# Escape\n";
        db.install_imported_bot_skill(
            &bot_id,
            &bots_root,
            ImportBotSkillInput {
                skill_id: "escape-skill".to_string(),
                name: "escape-skill".to_string(),
                description: "Sym test".to_string(),
                triggers: vec!["/skill:escape-skill".to_string()],
                allowed_tools: vec![],
                version: Some("1.0.0".to_string()),
                instructions_bytes: skill_md.len() as i64,
                files: vec![ImportBotSkillFile {
                    rel_path: "SKILL.md".to_string(),
                    bytes: skill_md.to_vec(),
                }],
            },
        )
        .expect("install skill");

        let real_skill_dir = bots_root.join(&bot_id).join("skills").join("escape-skill");
        let backup_skill_dir = bots_root.join(&bot_id).join("skills").join("backup-skill");
        fs::rename(&real_skill_dir, &backup_skill_dir).expect("move real skill dir");
        std::os::unix::fs::symlink(&outside_skill, &real_skill_dir).expect("symlink skill dir");
        assert!(matches!(
            db.unpin_bot_skill(&bot_id, "escape-skill"),
            Err(af_desk_db::DbError::Forbidden {
                code: "symlink_rejected",
                ..
            })
        ));
        assert!(outside_skill.join("SKILL.md").exists());
        fs::remove_file(&real_skill_dir).expect("remove skill symlink");
        fs::rename(&backup_skill_dir, &real_skill_dir).expect("restore real skill dir");

        let bot_dir = bots_root.join(&bot_id);
        let backup_bot_dir = root.join("backup-bot-dir");
        let outside_bot = root.join("outside-bot");
        let outside_bot_skill = outside_bot.join("skills").join("escape-skill");
        fs::create_dir_all(&outside_bot_skill).expect("outside bot skill dir");
        fs::write(outside_bot_skill.join("SKILL.md"), "keep bot").expect("outside bot sentinel");
        fs::rename(&bot_dir, &backup_bot_dir).expect("move real bot dir");
        std::os::unix::fs::symlink(&outside_bot, &bot_dir).expect("symlink bot dir");
        assert!(matches!(
            db.unpin_bot_skill(&bot_id, "escape-skill"),
            Err(af_desk_db::DbError::Forbidden {
                code: "symlink_rejected",
                ..
            })
        ));
        assert!(outside_bot_skill.join("SKILL.md").exists());
        fs::remove_file(&bot_dir).expect("remove bot symlink");
        fs::rename(&backup_bot_dir, &bot_dir).expect("restore real bot dir");

        let _ = fs::remove_dir_all(&root);
    }
}
