#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use chrono::{DateTime, FixedOffset, Utc};

    use af_desk_db::budget_periods::BudgetPeriods;
    use af_desk_db::migrate::DeskDb;
    use af_desk_db::models::InboxItemRecord;
    use af_desk_db::write_usage::RecordTurnUsageInput;
    use serde_json::{Value, json};
    use std::collections::HashMap;

    struct Fixture {
        dir: PathBuf,
        db: DeskDb,
        storage_ids: HashMap<String, String>,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("af-budget-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).expect("temp dir");
            let db = DeskDb::open(
                &dir.join("test.sqlite"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("db");
            for (id, name) in [("p-shop", "Shop"), ("p-other", "Other")] {
                db.create_project(&json!({ "id": id, "name": name, "path": dir.join(id) }))
                    .expect("project");
            }
            Self {
                dir,
                db,
                storage_ids: HashMap::from([("af-shop".to_string(), "p-shop".to_string())]),
            }
        }

        fn budgets(&self, budgets: &Value) {
            let settings = json!({ "timezone": null, "prices": [], "budgets": budgets });
            fs::write(self.dir.join("usage-settings.json"), settings.to_string())
                .expect("usage settings");
        }

        fn spend(&self, turn: &str, provider: &str, project: &str, usd: Option<f64>, ts: &str) {
            self.db
                .record_turn_usage(RecordTurnUsageInput {
                    session_id: format!("s-{turn}"),
                    turn_id: turn.to_string(),
                    thread_id: "root".to_string(),
                    project_id: Some(project.to_string()),
                    provider: provider.to_string(),
                    model: "model-without-a-price".to_string(),
                    input_tokens: 1_000,
                    output_tokens: 1_000,
                    reported_cost_usd: usd,
                    ts: Some(ts.to_string()),
                    ..Default::default()
                })
                .expect("usage");
        }

        fn check(&self, day: u32) -> usize {
            self.check_at(&format!("2026-11-{day:02}T12:00:00+00:00"))
        }

        fn check_at(&self, local_time: &str) -> usize {
            let now = DateTime::parse_from_rfc3339(local_time).expect("time");
            let zone: FixedOffset = *now.offset();
            let periods = BudgetPeriods::at(&zone, now.with_timezone(&Utc)).expect("periods");
            self.db
                .raise_budget_alerts(&self.dir, &periods, &self.storage_ids)
                .expect("budget alerts")
        }

        fn inbox(&self, status: &str) -> Vec<InboxItemRecord> {
            let mut items = self.db.list_inbox(Some(status), None, 100).expect("inbox");
            items.sort_by(|a, b| a.id.cmp(&b.id));
            items
        }

        fn open_ids(&self) -> Vec<String> {
            self.inbox("open").into_iter().map(|item| item.id).collect()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn budget(id: &str, project: Option<&str>, period: &str, limit: f64) -> Value {
        json!({
            "id": id, "projectId": project, "period": period,
            "limitUsd": limit, "warnAtPercent": 80, "enabled": true
        })
    }

    #[test]
    fn a_budget_is_announced_once_per_period_and_level_even_after_it_was_dismissed() {
        let fx = Fixture::new();
        fx.budgets(&json!([budget("day", None, "daily", 10.0)]));
        fx.spend("t1", "claude", "p-shop", Some(7.99), "2026-11-10T01:00:00Z");
        assert_eq!(fx.check(10), 0, "below the alert level");
        fx.spend("t2", "claude", "p-shop", Some(0.01), "2026-11-10T02:00:00Z");
        assert_eq!(fx.check(10), 1);
        assert_eq!(fx.check(10), 0, "the same level again");
        let warned = &fx.inbox("open")[0];
        assert_eq!(warned.id, "budget:day:2026-11-10:warn@8");
        assert_eq!(warned.kind, "message");
        assert_eq!(warned.notify, "needs_you");
        assert_eq!(
            warned.title,
            "11월 10일 예산의 80% 이상을 썼어요 · 전체 프로젝트 · $8.00 / $10.00"
        );

        let dismissed = [warned.id.clone()];
        fx.db
            .mutate_inbox_items(&dismissed, "dismissed", None)
            .expect("dismiss");
        assert_eq!(fx.check(10), 0, "dismissed stays dismissed");

        fx.spend("t3", "claude", "p-shop", Some(2.0), "2026-11-10T03:00:00Z");
        assert_eq!(fx.check(10), 1);
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-10:exceeded@10"]);
        let exceeded = [fx.open_ids().remove(0)];
        fx.db
            .mutate_inbox_items(&exceeded, "resolved", None)
            .expect("resolve");
        fx.spend("t4", "claude", "p-shop", Some(50.0), "2026-11-10T04:00:00Z");
        assert_eq!(fx.check(10), 0, "handled stays handled");
        assert!(fx.open_ids().is_empty());

        fx.spend("t5", "claude", "p-shop", Some(11.0), "2026-11-11T01:00:00Z");
        assert_eq!(fx.check(11), 1, "a new day is announced again");
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-11:exceeded@10"]);
    }

    #[test]
    fn a_changed_limit_is_a_new_level_and_closes_the_notice_of_the_old_one() {
        let fx = Fixture::new();
        let with_limit = |limit| fx.budgets(&json!([budget("day", None, "daily", limit)]));
        with_limit(10.0);
        fx.spend("t1", "claude", "p-shop", Some(12.0), "2026-11-10T01:00:00Z");
        assert_eq!(fx.check(10), 1);
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-10:exceeded@10"]);

        with_limit(50.0);
        assert_eq!(fx.check(10), 0);
        assert!(fx.open_ids().is_empty(), "the old limit no longer applies");
        fx.spend("t2", "claude", "p-shop", Some(33.0), "2026-11-10T02:00:00Z");
        assert_eq!(fx.check(10), 1);
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-10:warn@40"]);
        fx.spend("t3", "claude", "p-shop", Some(15.0), "2026-11-10T03:00:00Z");
        assert_eq!(fx.check(10), 1);
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-10:exceeded@50"]);

        with_limit(10.0);
        assert_eq!(fx.check(10), 0, "the first limit was already announced");
        assert!(fx.open_ids().is_empty());
        with_limit(0.1);
        assert_eq!(fx.check(10), 1);
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-10:exceeded@0.1"]);
    }

    #[test]
    fn each_budget_keeps_one_open_notice_and_a_removed_budget_keeps_none() {
        let fx = Fixture::new();
        fx.budgets(&json!([
            budget("a:b", None, "daily", 10.0),
            budget("month", None, "monthly", 10.0)
        ]));
        fx.spend("t1", "codex", "p-shop", Some(9.0), "2026-11-10T01:00:00Z");
        assert_eq!(fx.check(10), 2);
        fx.spend("t2", "codex", "p-shop", Some(9.0), "2026-11-10T02:00:00Z");
        assert_eq!(fx.check(10), 2);
        assert_eq!(
            fx.open_ids(),
            [
                "budget:a:b:2026-11-10:exceeded@10",
                "budget:month:2026-11-01:exceeded@10"
            ]
        );
        assert_eq!(fx.inbox("resolved").len(), 2, "both warnings were replaced");
        assert_eq!(fx.check(11), 0);
        assert_eq!(fx.open_ids().len(), 2, "the end of a day clears nothing");

        let mut off = budget("month", None, "monthly", 10.0);
        off["enabled"] = json!(false);
        fx.budgets(&json!([budget("a:b", None, "daily", 10.0), off]));
        assert_eq!(fx.check(11), 0);
        assert_eq!(fx.open_ids(), ["budget:a:b:2026-11-10:exceeded@10"]);
        fx.budgets(&json!([]));
        assert_eq!(fx.check(11), 0);
        assert!(fx.open_ids().is_empty());
        fx.spend("t3", "codex", "p-shop", Some(90.0), "2026-11-11T02:00:00Z");
        assert_eq!(fx.check(11), 0, "no budget, no notice");
    }

    #[test]
    fn a_project_budget_counts_only_that_project_and_carries_its_id() {
        let fx = Fixture::new();
        fx.budgets(&json!([
            budget("shop", Some("p-shop"), "monthly", 10.0),
            budget("all", None, "monthly", 100.0)
        ]));
        fx.spend("t1", "agy", "p-other", Some(60.0), "2026-11-02T01:00:00Z");
        assert_eq!(fx.check(10), 0);
        fx.spend("t2", "agy", "p-shop", Some(12.5), "2026-11-03T01:00:00Z");
        assert_eq!(fx.check(10), 1);
        let item = fx.inbox("open").remove(0);
        assert_eq!(item.project_id.as_deref(), Some("p-shop"));
        assert_eq!(item.title, "11월 예산을 다 썼어요 · Shop · $12.50 / $10.00");
        fx.spend("t3", "agy", "p-other", Some(60.0), "2026-11-04T01:00:00Z");
        assert_eq!(fx.check(10), 1);
        let all = fx.inbox("open").remove(0);
        assert_eq!(all.id, "budget:all:2026-11-01:exceeded@100");
        assert_eq!(all.project_id, None);
    }

    #[test]
    fn a_project_budget_finds_its_usage_under_the_registered_and_the_stored_id() {
        let fx = Fixture::new();
        fx.budgets(&json!([
            budget("registered", Some("af-shop"), "monthly", 10.0),
            budget("stored", Some("p-shop"), "monthly", 10.0),
            budget("other", Some("p-other"), "monthly", 10.0)
        ]));
        fx.spend("t1", "claude", "p-shop", Some(12.5), "2026-11-03T01:00:00Z");
        assert_eq!(fx.check(10), 2);
        for item in fx.inbox("open") {
            assert_eq!(item.project_id.as_deref(), Some("p-shop"), "{}", item.id);
            assert_eq!(item.title, "11월 예산을 다 썼어요 · Shop · $12.50 / $10.00");
        }
        assert_eq!(
            fx.open_ids(),
            [
                "budget:registered:2026-11-01:exceeded@10",
                "budget:stored:2026-11-01:exceeded@10"
            ]
        );
    }

    #[test]
    fn usage_without_a_price_is_named_and_never_counted_as_zero_for_every_provider() {
        for provider in ["claude", "codex", "agy", "never-seen-provider"] {
            let fx = Fixture::new();
            fx.budgets(&json!([budget("day", None, "daily", 10.0)]));
            fx.spend("t1", provider, "p-shop", None, "2026-11-10T01:00:00Z");
            assert_eq!(fx.check(10), 0, "{provider}: nothing is known yet");
            fx.spend("t2", provider, "p-shop", Some(30.0), "2026-11-10T02:00:00Z");
            assert_eq!(fx.check(10), 1, "{provider}");
            assert_eq!(
                fx.inbox("open")[0].title,
                "11월 10일 예산을 다 썼어요 · 전체 프로젝트 · $30.00 / $10.00 · 가격을 모르는 사용량이 더 있어요",
                "{provider}"
            );
        }
    }

    #[test]
    fn a_korean_day_turns_at_midnight_and_not_at_nine_in_the_morning() {
        let fx = Fixture::new();
        fx.budgets(&json!([budget("day", None, "daily", 10.0)]));
        fx.spend("t1", "claude", "p-shop", Some(30.0), "2026-11-09T14:59:59Z");
        assert_eq!(fx.check_at("2026-11-09T23:59:59+09:00"), 1);
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-09:exceeded@10"]);
        assert_eq!(fx.check_at("2026-11-10T00:00:00+09:00"), 0);

        fx.spend("t2", "claude", "p-shop", Some(12.0), "2026-11-09T23:00:00Z");
        assert_eq!(fx.check_at("2026-11-10T08:00:00+09:00"), 1);
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-10:exceeded@10"]);
        assert_eq!(
            fx.inbox("open")[0].title,
            "11월 10일 예산을 다 썼어요 · 전체 프로젝트 · $12.00 / $10.00"
        );
        fx.spend("t3", "claude", "p-shop", Some(12.0), "2026-11-10T00:00:00Z");
        assert_eq!(
            fx.check_at("2026-11-10T09:00:00+09:00"),
            0,
            "still the same Korean day"
        );
        assert_eq!(fx.open_ids(), ["budget:day:2026-11-10:exceeded@10"]);
    }
}
