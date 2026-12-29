use super::regression_revert::{FakeGh, drafts, parent_sha, reason, revertable};
use super::regression_watch::{
    DEFAULT_WATCH_SECONDS, START, get, listed_post_merge, loop_field, merge, merge_sha, notices,
    open_watch, patch_project, phone_token, record, result, resume, run, save_limits, set_runs,
    stage, stored, watch_on, watching_env,
};
use super::*;
use af_desk_server::factory::deployment_port::DeploymentCall;
use af_desk_server::factory::health_port::FakeHealth;
use af_desk_server::providers::SupportedProvider;
use af_factory_core::{
    Deployment, DeploymentStatus, HumanReason, SignalSource, WatchResult, commit_has_no_deployment,
};

const SHOP: &str = "https://shop.example.com/health";
const OTHER_SHOP: &str = "https://status.example.com/ready";

fn limits(environments: &[&str], address: Option<&str>) -> Value {
    json!({
        "dailyBudgetUsd": 20.0,
        "postMergeWatch": {
            "enabled": true,
            "environments": environments,
            "healthUrl": address,
        }
    })
}

fn deployment(id: u64, environment: &str, states: &[&str]) -> Deployment {
    let statuses = (1_u64..)
        .zip(states)
        .map(|(status, state)| DeploymentStatus {
            id: status,
            created_at: START,
            state: (*state).to_string(),
        })
        .collect();
    Deployment {
        id,
        created_at: START,
        environment: environment.to_string(),
        statuses: Some(statuses),
    }
}

fn set_production(env: &BuildEnv, sha: &str, id: u64, state: &str) {
    env.gh
        .deployment_data
        .set(sha, vec![deployment(id, "production", &[state])]);
}

fn watch_health(env: &BuildEnv) -> Arc<FakeHealth> {
    let health = Arc::new(FakeHealth::default());
    env.srv
        .factory_supervisor()
        .expect("supervisor")
        .set_health_port(health.clone());
    health
}

async fn health_env(label: &str, limits: Value) -> (BuildEnv, Arc<FakeHealth>) {
    let env = watching_env(label, limits).await;
    let health = watch_health(&env);
    (env, health)
}

async fn merge_with_green_ci(env: &BuildEnv, num: u64) {
    merge(env, num).await;
    set_runs(env, num, vec![run(num, "success")]);
}

async fn only_notice(env: &BuildEnv, num: u64) -> Value {
    let mut open = notices(env, num).await;
    assert_eq!(open.len(), 1, "{open:?}");
    open.remove(0)
}

#[tokio::test]
async fn regression_deploy_failed_deployment_pauses_and_tells_the_owner() {
    let num = 2_101;
    let env = watching_env("deploy-failed", limits(&["production"], None)).await;
    merge_with_green_ci(&env, num).await;
    env.gh.deployment_data.set(
        &merge_sha(num),
        vec![
            deployment(1, "production", &["success"]),
            deployment(2, "production", &["in_progress", "failure"]),
            deployment(3, "preview", &["success"]),
        ],
    );
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Failed);
    assert_eq!(
        record(&env, num).outcome.failed_signals,
        vec![SignalSource::Deployment]
    );
    assert_eq!(
        listed_post_merge(&env, num).await["source"],
        json!("deployment")
    );
    assert_eq!(loop_field(&env, "pausedReason"), "regression");
    let notice = only_notice(&env, num).await;
    assert_eq!(notice["title"], format!("배포 실패: #{num} Seeded #{num}"));
    assert_eq!(
        env.gh.deployment_data.calls(),
        vec![
            DeploymentCall::List(merge_sha(num)),
            DeploymentCall::Statuses(2)
        ]
    );
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_unfinished_or_unread_deployment_never_decides() {
    let num = 2_102;
    let env = watching_env("deploy-unknown", limits(&["production"], None)).await;
    merge_with_green_ci(&env, num).await;
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Watching);
    for (id, state) in (10..).zip(["inactive", "pending", "queued", "in_progress", "later"]) {
        set_production(&env, &merge_sha(num), id, state);
        env.pass().await;
        assert_eq!(result(&env, num), WatchResult::Watching, "{state}");
    }
    set_production(&env, &merge_sha(num), 20, "failure");
    env.gh
        .deployment_data
        .set_list_error(Some(PortError::TimedOut("gh api".into())));
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Watching);
    env.clock.advance(DEFAULT_WATCH_SECONDS);
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Unknown);
    assert_eq!(stage(&env, num), ItemStage::Merged);
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_passes_only_when_every_named_environment_passed() {
    let num = 2_103;
    let env = watching_env("deploy-passed", limits(&["staging", "production"], None)).await;
    merge_with_green_ci(&env, num).await;
    let staging = deployment(1, "staging", &["success"]);
    env.gh
        .deployment_data
        .set(&merge_sha(num), vec![staging.clone()]);
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Watching);
    let production = deployment(2, "production", &["success"]);
    env.gh
        .deployment_data
        .set(&merge_sha(num), vec![staging, production]);
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Passed);
    assert_eq!(stage(&env, num), ItemStage::Merged);
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_failure_drafts_a_revert_only_after_a_passed_deployment() {
    let env = watching_env("deploy-previous", limits(&["production"], None)).await;
    for (num, previous) in [
        (2_104, None),
        (2_105, Some("failure")),
        (2_106, Some("success")),
    ] {
        revertable(&env, num);
        merge_with_green_ci(&env, num).await;
        set_production(&env, &merge_sha(num), num, "error");
        if let Some(state) = previous {
            set_production(&env, &parent_sha(num), num + 100, state);
        }
        env.pass().await;
        assert_eq!(result(&env, num), WatchResult::Failed);
        env.pass().await;
        let (drafted, asked) = if previous == Some("success") {
            (1, None)
        } else {
            (0, Some(HumanReason::PreviousNotGreen))
        };
        assert_eq!(drafts(&env).len(), drafted, "{previous:?}");
        assert_eq!(reason(&env, num), asked, "{previous:?}");
        resume(&env).await;
        env.pass().await;
    }
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_health_fails_only_on_the_third_broken_answer_in_a_row() {
    let num = 2_107;
    let (env, health) = health_env("deploy-health", limits(&[], Some(SHOP))).await;
    revertable(&env, num);
    merge_with_green_ci(&env, num).await;
    for answer in [
        Some(503),
        Some(200),
        Some(503),
        Some(500),
        None,
        Some(503),
        Some(502),
    ] {
        health.set_answer(answer);
        env.pass().await;
        assert_eq!(result(&env, num), WatchResult::Watching, "{answer:?}");
        env.clock.advance(60);
    }
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    health.set_answer(Some(504));
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Failed);
    assert_eq!(
        listed_post_merge(&env, num).await["source"],
        json!("health")
    );
    assert_eq!(loop_field(&env, "pausedReason"), "regression");
    let notice = only_notice(&env, num).await;
    assert_eq!(
        notice["title"],
        format!("서비스 응답 오류: #{num} Seeded #{num}")
    );
    assert_eq!(health.calls(), vec![SHOP.to_string(); 8]);

    env.clock.advance(60);
    env.pass().await;
    assert_eq!(reason(&env, num), Some(HumanReason::PreviousNotGreen));
    assert_eq!(drafts(&env), Vec::new());
    assert_eq!(health.calls().len(), 8);
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_health_is_asked_at_most_once_a_minute() {
    let num = 2_108;
    let (env, health) = health_env("deploy-minute", limits(&[], Some(SHOP))).await;
    merge_with_green_ci(&env, num).await;
    health.set_answer(Some(503));
    env.pass().await;
    let checked = env.item(num);
    assert_eq!(health.calls().len(), 1);
    for _ in 0..2 {
        env.clock.advance(29);
        env.pass().await;
    }
    assert_eq!(health.calls().len(), 1);
    assert_eq!(env.item(num).rev, checked.rev);
    env.clock.advance(2);
    env.pass().await;
    assert_eq!(health.calls().len(), 2);
    let saved = record(&env, num).health.expect("health");
    assert_eq!(saved.consecutive_failures, 2);
    assert_eq!(saved.last_checked_at, Some(START + 60));
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_health_asks_one_address_once_for_all_watching_items() {
    let num = 2_117;
    let (env, health) = health_env("deploy-shared", limits(&[], Some(SHOP))).await;
    health.set_answer(Some(503));
    merge_with_green_ci(&env, num).await;
    merge_with_green_ci(&env, num + 1).await;
    env.clock.advance(60);
    health.clear_calls();
    env.pass().await;
    assert_eq!(health.calls(), vec![SHOP]);
    for (item, failures) in [(num, 2), (num + 1, 1)] {
        let saved = record(&env, item).health.expect("health");
        assert_eq!(
            (saved.consecutive_failures, saved.last_checked_at),
            (failures, Some(START + 60)),
            "{item}"
        );
    }
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_health_never_counts_two_answers_less_than_a_minute_apart() {
    let num = 2_121;
    let (env, health) = health_env("deploy-restart", limits(&[], Some(SHOP))).await;
    health.set_answer(Some(503));
    merge_with_green_ci(&env, num).await;
    env.pass().await;
    env.srv
        .factory_supervisor()
        .expect("supervisor")
        .forget_health_answers();
    env.clock.advance(5);
    merge_with_green_ci(&env, num + 1).await;
    env.pass().await;
    assert_eq!(health.calls().len(), 2);
    let counted = |env: &BuildEnv| {
        let saved = record(env, num).health.expect("health");
        (saved.consecutive_failures, saved.last_checked_at)
    };
    env.clock.advance(55);
    env.pass().await;
    assert_eq!(counted(&env), (1, Some(START)));
    env.clock.advance(5);
    env.pass().await;
    assert_eq!(counted(&env), (2, Some(START + 65)));
    assert_eq!(health.calls().len(), 3);
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_health_stops_when_the_project_moves_to_another_repository() {
    let num = 2_119;
    let (env, health) = health_env("deploy-moved", limits(&[], Some(SHOP))).await;
    health.set_answer(Some(503));
    merge_with_green_ci(&env, num).await;
    env.pass().await;
    assert_eq!(health.calls().len(), 1);
    env.post_ok(
        &format!("/api/projects/{}/disconnect-github", env.pid),
        json!({}),
    )
    .await;
    fs::write(
        env.root.join("repo/.git/config"),
        "[remote \"origin\"]\n\turl = https://github.com/acme/other.git\n",
    )
    .expect("new origin");
    for _ in 0..3 {
        env.clock.advance(60);
        env.pass().await;
        assert_eq!(result(&env, num), WatchResult::Watching);
    }
    assert_eq!(health.calls().len(), 1);
    env.clock.advance(DEFAULT_WATCH_SECONDS);
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Unknown);
    assert_eq!(stage(&env, num), ItemStage::Merged);
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_health_passes_only_when_every_answer_was_good_to_the_deadline() {
    for (num, middle, expected) in [
        (2_109, Some(204), WatchResult::Passed),
        (2_110, None, WatchResult::Unknown),
        (2_111, Some(302), WatchResult::Unknown),
        (2_112, Some(503), WatchResult::Unknown),
    ] {
        let mut short = limits(&[], Some(SHOP));
        short["mainCiWatchSeconds"] = json!(240);
        let (env, health) = health_env(&format!("deploy-deadline-{num}"), short).await;
        merge_with_green_ci(&env, num).await;
        for answer in [Some(200), middle] {
            health.set_answer(answer);
            env.pass().await;
            assert_eq!(result(&env, num), WatchResult::Watching, "{middle:?}");
            env.clock.advance(120);
        }
        health.set_answer(Some(200));
        env.pass().await;
        assert_eq!(result(&env, num), expected, "{middle:?}");
        assert_eq!(stage(&env, num), ItemStage::Merged, "{middle:?}");
        assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
        env.finish().await;
    }
}

#[tokio::test]
async fn regression_deploy_saves_nothing_when_everything_stops_during_a_health_check() {
    let num = 2_113;
    let (env, health) = health_env("deploy-stop", limits(&[], Some(SHOP))).await;
    merge_with_green_ci(&env, num).await;
    let before = env.item(num).rev;
    let db = env.db();
    health.on_call(move || {
        db.set_estop(true).expect("estop");
    });
    assert_eq!(env.pass().await.stop_reason, Some(StopReason::Estop));
    assert_eq!(health.calls().len(), 1);
    assert_eq!(env.item(num).rev, before);
    assert_eq!(record(&env, num).health, None);
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_reads_only_what_is_set_and_turned_on() {
    let num = 2_114;
    let (env, health) = health_env("deploy-unset", watch_on()).await;
    merge_with_green_ci(&env, num).await;
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Passed);

    let both = limits(&["production"], Some(SHOP));
    let (status, body) = save_limits(&env, &env.token, both).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    merge_with_green_ci(&env, num + 1).await;
    open_watch(&env, false);
    env.pass().await;
    assert_eq!(result(&env, num + 1), WatchResult::Unknown);
    assert_eq!(env.gh.deployment_data.calls(), Vec::new());
    assert_eq!(health.calls(), Vec::<String>::new());
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_says_when_the_named_environments_have_no_deployment_record() {
    let num = 2_122;
    let env = watching_env("deploy-no-record", limits(&["production"], None)).await;
    merge_with_green_ci(&env, num).await;
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Watching);
    let shown = listed_post_merge(&env, num).await;
    assert_eq!(shown["deploymentRecord"], Value::Null);
    env.clock.advance(DEFAULT_WATCH_SECONDS);
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Unknown);
    let shown = listed_post_merge(&env, num).await;
    assert_eq!(shown["deploymentRecord"], json!("none"));
    assert_eq!(drafts(&env), Vec::new());
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);

    merge_with_green_ci(&env, num + 1).await;
    env.gh
        .deployment_data
        .set_list_error(Some(PortError::TimedOut("gh api".into())));
    env.pass().await;
    env.clock.advance(DEFAULT_WATCH_SECONDS);
    env.pass().await;
    assert_eq!(result(&env, num + 1), WatchResult::Unknown);
    let shown = listed_post_merge(&env, num + 1).await;
    assert_eq!(shown["deploymentRecord"], Value::Null);
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_health_still_fails_when_there_is_no_deployment_record() {
    let num = 2_124;
    let both = limits(&["production"], Some(SHOP));
    let (env, health) = health_env("deploy-no-record-health", both).await;
    revertable(&env, num);
    merge_with_green_ci(&env, num).await;
    health.set_answer(Some(503));
    for _ in 0..3 {
        env.pass().await;
        env.clock.advance(60);
    }
    assert_eq!(result(&env, num), WatchResult::Failed);
    let shown = listed_post_merge(&env, num).await;
    assert_eq!(shown["source"], json!("health"));
    assert_eq!(shown["deploymentRecord"], json!("none"));
    env.pass().await;
    assert_eq!(reason(&env, num), Some(HumanReason::PreviousNotGreen));
    assert_eq!(drafts(&env), Vec::new());
    env.finish().await;
}

async fn record_at_deadline(env: &BuildEnv, num: u64) -> Value {
    env.pass().await;
    env.clock.advance(DEFAULT_WATCH_SECONDS);
    env.pass().await;
    assert_eq!(result(env, num), WatchResult::Unknown);
    assert_eq!(drafts(env), Vec::new());
    assert_eq!(loop_field(env, "pausedReason"), Value::Null);
    listed_post_merge(env, num).await["deploymentRecord"].clone()
}

#[tokio::test]
async fn regression_deploy_record_is_none_when_only_other_environments_have_one() {
    let num = 2_126;
    let env = watching_env("deploy-record-elsewhere", limits(&["production"], None)).await;
    merge_with_green_ci(&env, num).await;
    env.gh.deployment_data.set(
        &merge_sha(num),
        vec![deployment(1, "preview", &["success"])],
    );
    env.gh.deployment_data.set(
        &merge_sha(num + 1),
        vec![deployment(2, "staging", &["success"])],
    );
    assert_eq!(record_at_deadline(&env, num).await, json!("none"));
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_record_is_unknown_when_only_another_commit_has_one() {
    let num = 2_128;
    let env = watching_env("deploy-record-other-commit", limits(&["production"], None)).await;
    merge_with_green_ci(&env, num).await;
    set_production(&env, &merge_sha(num + 1), 3, "success");
    assert_eq!(record_at_deadline(&env, num).await, Value::Null);
    assert!(
        env.gh
            .deployment_data
            .calls()
            .contains(&DeploymentCall::Environment("production".to_string()))
    );
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_record_is_unknown_when_a_list_cannot_be_read() {
    let num = 2_130;
    let env = watching_env("deploy-record-unread", limits(&["production"], None)).await;
    let failed = |message: &str| PortError::CommandFailed {
        code: Some(1),
        message: message.to_string(),
    };
    let errors = [
        failed("HTTP 403: Resource not accessible by integration"),
        failed("error connecting to api.github.com"),
    ];
    let cases = errors
        .iter()
        .flat_map(|error| [(Some(error), None), (None, Some(error))]);
    for (num, (commit_list, environment_list)) in (num..).zip(cases) {
        merge_with_green_ci(&env, num).await;
        env.gh.deployment_data.set_list_error(commit_list.cloned());
        env.gh
            .deployment_data
            .set_environment_error(environment_list.cloned());
        assert_eq!(
            record_at_deadline(&env, num).await,
            Value::Null,
            "{commit_list:?} {environment_list:?}"
        );
        env.pass().await;
        assert_eq!(stage(&env, num), ItemStage::Merged);
    }
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_gh_never_takes_a_partly_read_list_for_an_empty_one() {
    let sha = "1".repeat(40);
    let cut = "2".repeat(40);
    let row = |id: u64, commit: &str, environment: &str| {
        json!({
            "id": id,
            "sha": commit,
            "environment": environment,
            "created_at": "2025-12-05T00:00:00Z"
        })
    };
    let preview_page = |commit: &str| -> Value {
        (1..=100)
            .map(|id| row(id, commit, "preview"))
            .collect::<Vec<Value>>()
            .into()
    };
    let list = |commit: &str, page: u8| {
        format!("api repos/acme/demo/deployments?sha={commit}&per_page=100&page={page}")
    };
    let filtered = |environment: &str| {
        format!("api repos/acme/demo/deployments?environment={environment}&per_page=1")
    };
    let fake = FakeGh::new(
        "deploy-gh-record",
        &[
            (&list(&sha, 1), preview_page(&sha)),
            (&list(&sha, 2), json!([row(101, &sha, "production")])),
            (&list(&cut, 1), preview_page(&cut)),
            (
                &filtered("production"),
                json!([row(101, &sha, "production")]),
            ),
            (&filtered("qa%20%26%20eu"), json!([])),
            (&filtered("broken"), json!({ "message": "Not Found" })),
        ],
    );
    let port: &dyn DeploymentPort = &fake.gh;
    let repo = &fake.repo;
    let named = vec!["production".to_string()];
    let listed = port.deployments(repo, &sha).await.expect("both pages");
    assert!(commit_has_no_deployment(&named, Some(&listed[..100])));
    assert!(!commit_has_no_deployment(&named, Some(&listed)));
    assert!(port.deployments(repo, &cut).await.is_err());
    let named_has = port.environment_has_deployment(repo, "production").await;
    assert!(named_has.expect("record"));
    let spaced_has = port.environment_has_deployment(repo, "qa & eu").await;
    assert!(!spaced_has.expect("no record"));
    assert!(
        port.environment_has_deployment(repo, "broken")
            .await
            .is_err()
    );
    assert!(
        port.environment_has_deployment(repo, "unlisted")
            .await
            .is_err()
    );
    assert!(
        fake.log()
            .lines()
            .all(|line| line.starts_with("[api][repos/"))
    );
}

async fn read_settings(env: &BuildEnv) -> Value {
    let snapshot = get(env, "/api/snapshot").await;
    snapshot["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|project| project["id"] == json!(env.pid))
        .expect("project")["factoryLimits"]["postMergeWatch"]
        .clone()
}

#[tokio::test]
async fn regression_deploy_settings_are_kept_checked_and_used_for_the_next_check() {
    let num = 2_116;
    let first = limits(&["production"], Some(SHOP));
    let (env, health) = health_env("deploy-settings", first.clone()).await;
    assert_eq!(read_settings(&env).await, first["postMergeWatch"]);

    let before = stored(&env);
    let phone = phone_token(&env).await;
    let moved = limits(&["production"], Some(OTHER_SHOP));
    for (status, body) in [
        save_limits(&env, &phone, moved.clone()).await,
        patch_project(&env, &phone, moved.clone()).await,
    ] {
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["error"]["code"], "owner_required");
    }
    for address in [
        "http://shop.example.com/health",
        "https://10.0.0.5/health",
        "https://localhost/health",
        "https://user:secret@shop.example.com/health",
    ] {
        let refused = limits(&["production"], Some(address));
        for (status, body) in [
            save_limits(&env, &env.token, refused.clone()).await,
            patch_project(&env, &env.token, refused).await,
        ] {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{address}: {body}");
            assert_eq!(body["error"]["code"], "invalid_request");
        }
    }
    assert_eq!(stored(&env), before);

    merge_with_green_ci(&env, num).await;
    health.set_answer(Some(503));
    for _ in 0..2 {
        env.pass().await;
        env.clock.advance(60);
    }
    let (status, body) = save_limits(&env, &env.token, moved.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(read_settings(&env).await, moved["postMergeWatch"]);
    env.pass().await;
    assert_eq!(result(&env, num), WatchResult::Watching);
    assert_eq!(health.calls(), vec![SHOP, SHOP, OTHER_SHOP]);
    let saved = record(&env, num).health.expect("health");
    assert_eq!(
        (saved.url.as_str(), saved.consecutive_failures),
        (OTHER_SHOP, 1)
    );
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_behaves_the_same_for_every_provider() {
    let both = limits(&["production"], Some(SHOP));
    let (env, health) = health_env("deploy-providers", both).await;
    health.set_answer(Some(503));
    let mut seen: Vec<(&str, String)> = Vec::new();
    let providers = SupportedProvider::ALL.map(SupportedProvider::id);
    for (num, provider) in (2_201..).zip(providers.into_iter().chain(["first-seen"])) {
        if provider == "first-seen" {
            seed_legacy_default_provider(&env, provider);
        } else {
            set_default_provider(&env, Some(provider));
        }
        env.clock.advance(60);
        merge_with_green_ci(&env, num).await;
        set_production(&env, &merge_sha(num), num, "failure");
        let already = env.gh.deployment_data.calls().len();
        health.clear_calls();
        env.pass().await;
        let notice = only_notice(&env, num).await;
        let outcome = format!(
            "{:?} {:?} {:?} {} {} {} {}",
            env.gh.deployment_data.calls().split_off(already),
            health.calls(),
            record(&env, num)
                .health
                .map(|saved| saved.consecutive_failures),
            listed_post_merge(&env, num).await["source"],
            notice["kind"],
            notice["title"],
            notice["body"],
        );
        seen.push((provider, outcome.replace(&num.to_string(), "N")));
        resume(&env).await;
        env.pass().await;
        assert_eq!(stage(&env, num), ItemStage::Merged, "{provider}");
    }
    assert_eq!(seen.len(), providers.len() + 1);
    for (provider, outcome) in &seen {
        assert_eq!(outcome, &seen[0].1, "{provider}");
    }
    assert_eq!(env.starts(), Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn regression_deploy_gh_reads_every_page_of_one_commit_with_get_requests() {
    let sha = "1".repeat(40);
    let other = "2".repeat(40);
    let row = |id: u64, commit: &str| {
        json!({
            "id": id,
            "sha": commit,
            "environment": "production",
            "created_at": "2025-12-05T00:00:00Z"
        })
    };
    let list = format!("api repos/acme/demo/deployments?sha={sha}&per_page=100&page=");
    let first_page: Vec<Value> = (1..=100).map(|id| row(id, &sha)).collect();
    let fake = FakeGh::new(
        "deploy-gh-reads",
        &[
            (&format!("{list}1"), Value::Array(first_page)),
            (&format!("{list}2"), json!([row(101, &sha)])),
            (
                &format!("api repos/acme/demo/deployments?sha={other}&per_page=100&page=1"),
                json!([row(102, &sha)]),
            ),
            (
                "api repos/acme/demo/deployments/101/statuses?per_page=100&page=1",
                json!([{ "id": 7, "state": "success", "created_at": "2025-12-05T00:00:01Z" }]),
            ),
            (
                "api repos/acme/demo/deployments/102/statuses?per_page=100&page=1",
                json!([{ "id": 8, "created_at": "2025-12-05T00:00:01Z" }]),
            ),
        ],
    );
    let port: &dyn DeploymentPort = &fake.gh;
    let repo = &fake.repo;
    let listed = port.deployments(repo, &sha).await.expect("deployments");
    assert_eq!(listed.len(), 101);
    assert_eq!(
        listed[100],
        Deployment {
            id: 101,
            created_at: START,
            environment: "production".to_string(),
            statuses: None,
        }
    );
    assert_eq!(
        port.deployment_statuses(repo, 101).await.expect("statuses"),
        vec![DeploymentStatus {
            id: 7,
            created_at: START + 1,
            state: "success".to_string(),
        }]
    );
    assert!(port.deployments(repo, &other).await.is_err());
    assert!(port.deployment_statuses(repo, 102).await.is_err());
    assert!(port.deployments(repo, "main").await.is_err());
    let log = fake.log();
    assert_eq!(log.lines().count(), 5);
    assert!(log.lines().all(|line| line.starts_with("[api][repos/")));
}
