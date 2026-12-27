#[cfg(test)]
mod bot_archive_tests {
    use serde_json::json;

    use af_desk_db::DeskDb;

    #[test]
    fn list_bots_excludes_archived_by_default_and_preserves_archived_lookups() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        db.create_bot(&json!({
            "botId": "bot-active",
            "slug": "bot-active",
            "displayName": "Active Bot",
            "role": "assistant"
        }))
        .expect("create active bot");
        db.create_bot(&json!({
            "botId": "bot-archive-me",
            "slug": "bot-archive-me",
            "displayName": "Archive Target",
            "role": "assistant"
        }))
        .expect("create target bot");

        assert_eq!(db.list_bots().expect("initial list").len(), 2);

        let archived = db.archive_bot("bot-archive-me").expect("archive bot");
        assert_eq!(archived["state"], "archived");

        let default_list = db.list_bots().expect("list after archive");
        let default_ids: Vec<&str> = default_list
            .iter()
            .filter_map(|bot| bot["botId"].as_str())
            .collect();
        assert_eq!(default_ids, vec!["bot-active"]);

        let excluded_list = db
            .list_bots_with_archived(false)
            .expect("list excluding archived");
        assert_eq!(excluded_list.len(), 1);
        assert_eq!(excluded_list[0]["botId"], "bot-active");

        let all_list = db
            .list_bots_with_archived(true)
            .expect("list including archived");
        assert_eq!(all_list.len(), 2);
        let archived_entry = all_list
            .iter()
            .find(|bot| bot["botId"] == "bot-archive-me")
            .expect("archived entry present when requested");
        assert_eq!(archived_entry["state"], "archived");

        let direct = db.get_bot("bot-archive-me").expect("direct get_bot");
        assert_eq!(direct["state"], "archived");

        let detail = db
            .get_bot_detail_payload("bot-archive-me")
            .expect("direct detail payload");
        assert_eq!(detail["bot"]["state"], "archived");

        let restored = db
            .update_bot("bot-archive-me", &json!({ "state": "active" }))
            .expect("unarchive bot");
        assert_eq!(restored["state"], "active");
        assert_eq!(db.list_bots().expect("list after unarchive").len(), 2);
    }

    #[test]
    fn primary_runtime_subscription_check_uses_registered_providers() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        db.create_bot(&json!({
            "botId": "bot-sub-reg",
            "slug": "bot-sub-reg",
            "displayName": "Registry Subscription Bot"
        }))
        .expect("create bot");

        for provider in af_protocol::providers::ProviderId::ALL {
            let pid = provider.id();
            let account_id = format!("acc-api-{pid}");
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO provider_accounts \
                     (id, provider_kind, label, auth_mode, enabled, profile_isolation, vault_secret_ref, created_at, updated_at) \
                     VALUES (?1, ?2, 'API', 'api_key', 1, 'host_default', 'vault:k', 't', 't')",
                    rusqlite::params![&account_id, pid],
                )?;
                conn.execute(
                    "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1)",
                    rusqlite::params![
                        "bot_provider_pref:bot-sub-reg",
                        json!({ "harness": pid, "accountId": &account_id }).to_string(),
                    ],
                )?;
                assert!(
                    !af_desk_db_bots::read_bots::primary_runtime_uses_subscription_on_conn(
                        conn,
                        &[],
                        "bot-sub-reg",
                        af_desk_db::settings::is_provider_disabled,
                    )?,
                    "registered provider {pid} with verified api_key must not require subscription"
                );
                Ok(())
            })
            .expect("verify registered provider");
        }

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO provider_accounts \
                 (id, provider_kind, label, auth_mode, enabled, profile_isolation, vault_secret_ref, created_at, updated_at) \
                 VALUES ('acc-api-unreg', 'unregistered-provider', 'API', 'api_key', 1, 'host_default', 'vault:k', 't', 't')",
                [],
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1)",
                rusqlite::params![
                    "bot_provider_pref:bot-sub-reg",
                    json!({ "harness": "unregistered-provider", "accountId": "acc-api-unreg" }).to_string(),
                ],
            )?;
            assert!(af_desk_db_bots::read_bots::primary_runtime_uses_subscription_on_conn(
                conn,
                &[],
                "bot-sub-reg",
                af_desk_db::settings::is_provider_disabled,
            )?);
            Ok(())
        })
        .expect("verify unregistered provider fails closed");
    }

    #[test]
    fn preview_mcp_servers_uses_configured_default_provider_and_preserves_custom_provider_ids() {
        let dir = std::env::temp_dir().join(format!(
            "af-read-bots-parity-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string_pretty(&json!({
                "providers": { "default": "agy" }
            }))
            .expect("settings json"),
        )
        .expect("write settings");
        std::fs::write(
            dir.join("agent-config-mcp.json"),
            serde_json::to_string_pretty(&json!({
                "entries": [
                    {
                        "scope": "user",
                        "name": "fallback-entry",
                        "spec": { "type": "stdio", "command": "node", "args": ["a.js"] }
                    },
                    {
                        "provider": "newcli",
                        "scope": "user",
                        "name": "custom-entry",
                        "spec": { "type": "stdio", "command": "node", "args": ["b.js"] }
                    }
                ]
            }))
            .expect("mcp json"),
        )
        .expect("write mcp");

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let servers = db
            .preview_mcp_servers(&dir, None, None)
            .expect("preview mcp servers");
        let ids: Vec<&str> = servers
            .iter()
            .filter_map(|item| item.get("id").and_then(serde_json::Value::as_str))
            .collect();
        assert_eq!(
            ids,
            vec!["agy:user:fallback-entry", "newcli:user:custom-entry"]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn harness_progress_uses_binding_and_default_provider_without_hardcoded_fallback() {
        let dir = std::env::temp_dir().join(format!(
            "af-harness-progress-parity-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        db.create_bot(&json!({
            "botId": "bot-progress-default",
            "slug": "bot-progress-default",
            "displayName": "Default Bot"
        }))
        .expect("create bot");
        db.create_bot(&json!({
            "botId": "bot-progress-agy",
            "slug": "bot-progress-agy",
            "displayName": "Agy Bot"
        }))
        .expect("create agy bot");
        let proj = rusqlite::Connection::open(dir.join("projection.db")).expect("open projection");
        proj.execute_batch(
            "CREATE TABLE runs (origin TEXT, project TEXT, run TEXT, card_state TEXT, desired TEXT, row_json TEXT);",
        )
        .expect("create runs table");
        proj.execute(
            "INSERT INTO runs (origin, project, run, card_state, desired, row_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                "desk",
                "proj-1",
                "proj-run-custom",
                "running",
                "run",
                json!({ "provider": "newcli" }).to_string(),
            ],
        )
        .expect("insert custom projection run");
        proj.execute(
            "INSERT INTO runs (origin, project, run, card_state, desired, row_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                "desk",
                "proj-1",
                "proj-run-fallback",
                "running",
                "run",
                json!({}).to_string(),
            ],
        )
        .expect("insert fallback projection run");
        drop(proj);

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref) \
                 VALUES ('bind-agy-prog', 'agy', 'default', 'host_cli_login', NULL)",
                [],
            )?;
            conn.execute(
                "UPDATE bots SET binding_id = 'bind-agy-prog' WHERE bot_id = 'bot-progress-agy'",
                [],
            )?;
            conn.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                 VALUES ('run-prog-1', 'bot-progress-default', 'custom', 'chain-1', 'owner', 0, 1, 1, 'RUNNING', 1, 100, 200)",
                [],
            )?;
            conn.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                 VALUES ('run-prog-2', 'bot-progress-agy', 'custom', 'chain-2', 'owner', 0, 1, 1, 'RUNNING', 1, 100, 200)",
                [],
            )?;
            Ok(())
        })
        .expect("insert bot runs");

        let expected_default = af_desk_db::settings::resolve_default_provider_for_kind(
            af_desk_db::settings::DefaultProviderKind::Bot,
            &af_desk_db::settings::default_settings_json(),
        );
        let default_run = db
            .get_harness_progress("run-prog-1", None)
            .expect("get default run");
        assert_eq!(default_run["provider"], expected_default);

        let agy_run = db
            .get_harness_progress("run-prog-2", None)
            .expect("get agy run");
        assert_eq!(agy_run["provider"], "agy");

        let custom_proj = db
            .get_harness_progress("proj-run-custom", None)
            .expect("get custom projection run");
        assert_eq!(custom_proj["provider"], "newcli");

        let fallback_proj = db
            .get_harness_progress("proj-run-fallback", None)
            .expect("get fallback projection run");
        assert_eq!(fallback_proj["provider"], expected_default);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
