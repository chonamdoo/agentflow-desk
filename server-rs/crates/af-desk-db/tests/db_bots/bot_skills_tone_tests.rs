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
}
