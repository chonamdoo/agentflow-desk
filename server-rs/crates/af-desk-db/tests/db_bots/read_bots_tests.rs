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
}
