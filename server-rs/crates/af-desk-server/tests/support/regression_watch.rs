use super::*;
use af_desk_server::providers::SupportedProvider;
use af_factory_core::{HumanReason, PostMergeRecord, SignalSource, WatchResult};

pub(super) const START: Timestamp = 1_764_892_800;
pub(super) const DEFAULT_WATCH_SECONDS: i64 = 7_200;

pub(super) fn run(id: u64, conclusion: &str) -> WorkflowRun {
    WorkflowRun {
        id,
        attempt: 1,
        status: "completed".to_string(),
        conclusion: Some(conclusion.to_string()),
    }
}

pub(super) fn merge_sha(num: u64) -> String {
    format!("{num:040}")
}

pub(super) fn watch_on() -> Value {
    json!({ "dailyBudgetUsd": 20.0, "postMergeWatch": { "enabled": true } })
}

pub(super) async fn save_limits(env: &BuildEnv, token: &str, limits: Value) -> (StatusCode, Value) {
    http_req(
        env.srv.port(),
        token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", env.pid),
        Some(json!({ "mode": "software_factory", "limits": limits })),
    )
    .await
}

pub(super) fn open_watch(env: &BuildEnv, open: bool) {
    env.srv
        .factory_supervisor()
        .expect("supervisor")
        .set_post_merge_watch_open(open);
}

async fn plain_env(label: &str) -> BuildEnv {
    BuildEnv::new_with_db_inbox(label, json!({ "dailyBudgetUsd": 20.0 })).await
}

async fn turn_on(env: &BuildEnv, limits: Value) {
    open_watch(env, true);
    let (status, body) = save_limits(env, &env.token, limits).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

pub(super) async fn watching_env(label: &str, limits: Value) -> BuildEnv {
    let env = plain_env(label).await;
    turn_on(&env, limits).await;
    env
}

pub(super) async fn merge(env: &BuildEnv, num: u64) {
    let head = "e".repeat(40);
    seed_gates_item(env, num, &head);
    env.gh.upsert_pr(
        &env.repo,
        merged_pr_snapshot(num, &head, Some(&merge_sha(num))),
    );
    env.pass().await;
}

pub(super) fn set_runs(env: &BuildEnv, num: u64, runs: Vec<WorkflowRun>) {
    env.gh.set_commit_runs(&env.repo, merge_sha(num), runs);
}

pub(super) async fn merge_and_fail(env: &BuildEnv, num: u64) {
    merge(env, num).await;
    set_runs(env, num, vec![run(num, "failure")]);
    env.pass().await;
    assert_eq!(result(env, num), WatchResult::Failed);
}

pub(super) async fn resume(env: &BuildEnv) {
    env.post_ok(
        &format!("/api/projects/{}/factory/resume", env.pid),
        json!({}),
    )
    .await;
}

pub(super) fn record(env: &BuildEnv, num: u64) -> PostMergeRecord {
    env.item(num).state.post_merge.expect("watch record")
}

pub(super) fn result(env: &BuildEnv, num: u64) -> WatchResult {
    record(env, num).outcome.result
}

pub(super) fn stage(env: &BuildEnv, num: u64) -> ItemStage {
    env.item(num).state.stage()
}

pub(super) fn loop_field(env: &BuildEnv, field: &str) -> Value {
    env.db()
        .get_factory_project_state(&env.pid)
        .expect("project state")["loop"]["loop"][field]
        .clone()
}

fn ci_reads(env: &BuildEnv) -> Vec<String> {
    env.gh
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            GithubCall::CommitRuns { sha, .. } => Some(sha),
            _ => None,
        })
        .collect()
}

fn decisions(env: &BuildEnv, num: u64) -> usize {
    env.event_types(&format!("item-{num}"))
        .iter()
        .filter(|kind| *kind == "watch_decided")
        .count()
}

pub(super) async fn notices(env: &BuildEnv, num: u64) -> Vec<Value> {
    let item = json!(format!("item-{num}"));
    get_inbox(env, "open")
        .await
        .into_iter()
        .filter(|row| row["itemId"] == item)
        .collect()
}

pub(super) async fn get(env: &BuildEnv, path: &str) -> Value {
    let (status, body) = http_req(env.srv.port(), &env.token, Method::GET, path, None).await;
    assert_eq!(status, StatusCode::OK, "GET {path} -> {body}");
    body
}

pub(super) async fn listed_post_merge(env: &BuildEnv, num: u64) -> Value {
    let state = get(env, &format!("/api/projects/{}/factory", env.pid)).await;
    let id = json!(format!("item-{num}"));
    let listed = state["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|row| row["id"] == id)
        .expect("listed item");
    let fields = listed["item"].as_object().expect("item");
    assert!(fields.contains_key("postMerge"));
    let path = format!("/api/projects/{}/factory/items/item-{num}", env.pid);
    let single = get(env, &path).await;
    assert_eq!(single["item"]["postMerge"], fields["postMerge"]);
    fields["postMerge"].clone()
}

#[tokio::test]
async fn regression_watch_failure_pauses_once_starts_nothing_and_survives_restart() {
    let env = watching_env("watch-failure", watch_on()).await;
    merge(&env, 950).await;
    assert_eq!(stage(&env, 950), ItemStage::Watching);
    assert_eq!(ci_reads(&env), Vec::<String>::new());
    assert_eq!(
        listed_post_merge(&env, 950).await,
        json!({
            "result": "watching",
            "source": null,
            "since": "2025-12-05T00:00:00Z",
            "until": "2025-12-05T02:00:00Z",
            "humanReason": null,
            "deploymentRecord": null,
            "revert": null
        })
    );

    env.seed(
        951,
        StageData::Queued {
            request_id: "req-951".to_string(),
            resume_required: false,
        },
        "req-951",
    );
    env.gh
        .upsert_issue(&env.repo, issue(951, "maintainer", "Next work", START + 20));
    set_runs(&env, 950, vec![run(1, "success"), run(2, "failure")]);
    let failing = env.pass().await;
    assert_eq!(failing.builds_started, 0);
    assert_eq!(failing.phase, LoopPhase::Paused);
    assert!(env.gh.calls().contains(&GithubCall::CommitRuns {
        repo: env.repo.clone(),
        sha: merge_sha(950),
        limit: 100,
    }));
    assert_eq!(stage(&env, 950), ItemStage::Watching);
    assert_eq!(
        record(&env, 950).outcome.failed_signals,
        vec![SignalSource::Ci]
    );
    let api = listed_post_merge(&env, 950).await;
    assert_eq!(
        (&api["result"], &api["source"]),
        (&json!("failed"), &json!("ci"))
    );
    assert_eq!(loop_field(&env, "pausedReason"), "regression");

    env.gh.clear_calls();
    env.pass().await;
    let inbox = Arc::new(DbInboxPort::new(env.db()));
    env.restarted_pass(HostMode::Normal, inbox, true).await;
    env.pass().await;
    assert_eq!(ci_reads(&env), Vec::<String>::new());
    assert_eq!(env.starts(), Vec::new());
    assert_eq!(decisions(&env, 950), 1);
    assert_eq!(loop_field(&env, "pausedReason"), "regression");
    let notices = notices(&env, 950).await;
    assert_eq!(notices.len(), 1);
    let notice = &notices[0];
    assert_eq!(notice["kind"], "message");
    assert_eq!(notice["priority"], "high");
    assert_eq!(notice["attempts"], 1);
    assert_eq!(notice["title"], "병합 뒤 CI 실패: #950 Seeded #950");
    assert_eq!(notice["pr"]["number"], 950);
    assert_eq!(notice["pr"]["state"], "merged");
    let body = notice["body"].as_str().expect("body");
    assert!(body.contains("공장을 재개하세요"), "{body}");
    assert!(body.contains(&merge_sha(950)), "{body}");
    assert!(body.contains("/pull/950"), "{body}");
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_resume_closes_the_item_and_never_pauses_for_it_again() {
    let env = watching_env("watch-resume", watch_on()).await;
    merge_and_fail(&env, 952).await;
    env.seed(
        953,
        StageData::Queued {
            request_id: "req-953".to_string(),
            resume_required: false,
        },
        "req-953",
    );
    env.gh
        .upsert_issue(&env.repo, issue(953, "maintainer", "Next work", START + 20));
    resume(&env).await;
    let resumed = env.pass().await;
    assert_eq!(resumed.builds_started, 1);
    assert_eq!(stage(&env, 952), ItemStage::Merged);
    assert_eq!(result(&env, 952), WatchResult::Failed);
    env.gh.clear_calls();
    env.pass().await;
    assert_eq!(ci_reads(&env), Vec::<String>::new());
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    assert_eq!(notices(&env, 952).await, Vec::<Value>::new());
    assert_eq!(decisions(&env, 952), 1);
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_each_failed_merge_adds_one_notice_and_a_new_failure_pauses_again() {
    let env = watching_env("watch-two", watch_on()).await;
    merge(&env, 954).await;
    merge(&env, 955).await;
    set_runs(&env, 954, vec![run(1, "failure")]);
    env.pass().await;
    assert_eq!(loop_field(&env, "pausedReason"), "regression");
    assert_eq!(stage(&env, 955), ItemStage::Watching);
    set_runs(&env, 955, vec![run(2, "failure")]);
    env.pass().await;
    env.pass().await;
    for num in [954, 955] {
        let notices = notices(&env, num).await;
        assert_eq!(notices.len(), 1, "{num}");
        assert_eq!(notices[0]["attempts"], 1, "{num}");
    }

    resume(&env).await;
    env.pass().await;
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    for num in [954, 955] {
        assert_eq!(stage(&env, num), ItemStage::Merged);
    }
    merge_and_fail(&env, 956).await;
    assert_eq!(loop_field(&env, "pausedReason"), "regression");
    assert_eq!(notices(&env, 956).await.len(), 1);
    assert_eq!(get_inbox(&env, "open").await.len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_closes_passed_early_and_unknown_only_at_the_deadline() {
    let limits = json!({
        "dailyBudgetUsd": 20.0,
        "mainCiWatchSeconds": 60,
        "postMergeWatch": { "enabled": true }
    });
    let env = watching_env("watch-unknown", limits).await;
    let full_page: Vec<WorkflowRun> = (1..=100).map(|id| run(id, "success")).collect();
    let unknown = [
        (957, Vec::new()),
        (958, vec![run(1, "success"), run(2, "cancelled")]),
        (959, full_page),
    ];
    for (num, runs) in &unknown {
        merge(&env, *num).await;
        set_runs(&env, *num, runs.clone());
    }
    merge(&env, 960).await;
    set_runs(&env, 960, vec![run(1, "success"), run(2, "skipped")]);
    env.clock.advance(59);
    env.pass().await;
    assert_eq!(stage(&env, 960), ItemStage::Merged);
    assert_eq!(result(&env, 960), WatchResult::Passed);
    for (num, _) in &unknown {
        assert_eq!(result(&env, *num), WatchResult::Watching, "{num}");
        assert_eq!(record(&env, *num).until, START + 60);
    }

    env.clock.advance(1);
    env.pass().await;
    env.gh.clear_calls();
    for (num, _) in &unknown {
        assert_eq!(stage(&env, *num), ItemStage::Merged, "{num}");
        assert_eq!(result(&env, *num), WatchResult::Unknown, "{num}");
        set_runs(&env, *num, vec![run(3, "failure")]);
    }
    set_runs(&env, 960, vec![run(3, "failure")]);
    env.pass().await;
    assert_eq!(ci_reads(&env), Vec::<String>::new());
    assert_eq!(result(&env, 960), WatchResult::Passed);
    assert_eq!(result(&env, 957), WatchResult::Unknown);
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    assert_eq!(get_inbox(&env, "open").await, Vec::<Value>::new());
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_unread_results_are_never_a_pass_or_a_failure() {
    let env = watching_env("watch-unread", watch_on()).await;
    merge(&env, 961).await;
    env.gh.clear_calls();
    env.gh
        .set_commit_runs_error(Some(PortError::GhUnauthenticated(None, "expired".into())));
    env.pass().await;
    assert_eq!(result(&env, 961), WatchResult::Watching);
    assert!(env.gh.calls().contains(&GithubCall::ViewerLogin));
    assert!(
        loop_field(&env, "lastError")
            .as_str()
            .is_some_and(|error| error.contains("expired"))
    );
    env.gh
        .set_commit_runs_error(Some(PortError::TimedOut("gh run".into())));
    env.clock.advance(DEFAULT_WATCH_SECONDS);
    env.pass().await;
    assert_eq!(stage(&env, 961), ItemStage::Merged);
    assert_eq!(result(&env, 961), WatchResult::Unknown);
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_waits_for_a_deployment_that_never_comes() {
    let limits = json!({
        "dailyBudgetUsd": 20.0,
        "postMergeWatch": { "enabled": true, "environments": ["production"] }
    });
    let env = watching_env("watch-other-signal", limits).await;
    merge(&env, 962).await;
    set_runs(&env, 962, vec![run(1, "success")]);
    env.pass().await;
    assert_eq!(result(&env, 962), WatchResult::Watching);
    env.clock.advance(DEFAULT_WATCH_SECONDS);
    env.pass().await;
    assert_eq!(result(&env, 962), WatchResult::Unknown);
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_off_projects_close_at_once_without_extra_reads() {
    let env = plain_env("watch-off").await;
    open_watch(&env, true);
    merge(&env, 963).await;
    assert_eq!(stage(&env, 963), ItemStage::Merged);
    assert_eq!(env.item(963).state.post_merge, None);
    assert_eq!(listed_post_merge(&env, 963).await, Value::Null);

    let (status, _) = save_limits(&env, &env.token, watch_on()).await;
    assert_eq!(status, StatusCode::OK);
    open_watch(&env, false);
    merge(&env, 964).await;
    assert_eq!(stage(&env, 964), ItemStage::Merged);
    assert_eq!(env.item(964).state.post_merge, None);
    env.pass().await;
    assert_eq!(ci_reads(&env), Vec::<String>::new());
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_turned_off_midway_closes_as_unknown_without_reading() {
    let env = watching_env("watch-turned-off", watch_on()).await;
    merge(&env, 965).await;
    set_runs(&env, 965, vec![run(1, "failure")]);
    open_watch(&env, false);
    env.pass().await;
    open_watch(&env, true);
    merge(&env, 966).await;
    set_runs(&env, 966, vec![run(1, "failure")]);
    let off = json!({ "dailyBudgetUsd": 20.0, "postMergeWatch": { "enabled": false } });
    let (status, _) = save_limits(&env, &env.token, off).await;
    assert_eq!(status, StatusCode::OK);
    env.pass().await;
    for num in [965, 966] {
        assert_eq!(stage(&env, num), ItemStage::Merged);
        assert_eq!(result(&env, num), WatchResult::Unknown);
    }
    assert_eq!(ci_reads(&env), Vec::<String>::new());
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_reads_nothing_while_stopped_and_reads_once_after_release() {
    let env = watching_env("watch-stops", watch_on()).await;
    merge(&env, 967).await;
    set_runs(&env, 967, vec![run(1, "failure")]);
    env.gh.clear_calls();
    let before = env.item(967).rev;
    env.clock.advance(DEFAULT_WATCH_SECONDS * 2);

    assert_eq!(
        env.boot_hold_pass().await.stop_reason,
        Some(StopReason::BootHold)
    );
    env.db().set_estop(true).expect("estop");
    assert_eq!(env.pass().await.stop_reason, Some(StopReason::Estop));
    env.db().set_estop(false).expect("release");
    env.db()
        .set_project_kill_switch(&env.pid, true)
        .expect("kill switch");
    assert_eq!(
        env.pass().await.stop_reason,
        Some(StopReason::ProjectKillSwitch)
    );
    env.db()
        .set_project_kill_switch(&env.pid, false)
        .expect("release");
    env.db()
        .set_project_factory_mode(&env.pid, "assisted", None)
        .expect("assisted");
    assert_eq!(
        env.pass().await.stop_reason,
        Some(StopReason::ManualOrAssisted)
    );
    assert_eq!(env.gh.calls(), Vec::new());
    assert_eq!(env.item(967).rev, before);

    env.db()
        .set_project_factory_mode(&env.pid, "software_factory", None)
        .expect("software factory");
    env.pass().await;
    assert_eq!(ci_reads(&env), vec![merge_sha(967)]);
    assert_eq!(result(&env, 967), WatchResult::Failed);
    assert_eq!(loop_field(&env, "pausedReason"), "regression");
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_saves_nothing_when_everything_stops_during_a_read() {
    let (env, port) = EstopDuringGithubRead::env("watch-stop-mid-read").await;
    turn_on(&env, watch_on()).await;
    merge(&env, 972).await;
    set_runs(&env, 972, vec![run(1, "failure")]);
    let before = env.item(972);
    env.gh.clear_calls();
    port.arm(&env);
    assert_eq!(env.pass().await.stop_reason, Some(StopReason::Estop));
    assert_eq!(ci_reads(&env), vec![merge_sha(972)]);
    assert_eq!(env.item(972).rev, before.rev);
    assert_eq!(notices(&env, 972).await, Vec::<Value>::new());

    env.db().set_estop(false).expect("release");
    env.pass().await;
    env.pass().await;
    assert_eq!(result(&env, 972), WatchResult::Failed);
    assert_eq!(decisions(&env, 972), 1);
    assert_eq!(notices(&env, 972).await.len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_ignores_a_closed_issue() {
    let env = watching_env("watch-issue-closed", watch_on()).await;
    merge(&env, 968).await;
    let closed = IssueSnapshot {
        state: IssueState::Closed,
        updated_at: START + 30,
        ..issue(968, "maintainer", "Seeded #968", START + 10)
    };
    env.gh.upsert_issue(&env.repo, closed);
    env.clock.advance(DEFAULT_INTAKE_INTERVAL_SECS + 1);
    env.gh.clear_calls();
    env.pass().await;
    assert!(
        env.gh
            .calls()
            .iter()
            .any(|call| matches!(call, GithubCall::ListIssues { .. }))
    );
    assert_eq!(stage(&env, 968), ItemStage::Watching);
    assert_eq!(result(&env, 968), WatchResult::Watching);
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_stops_reading_when_the_project_moves_to_another_repository() {
    let env = watching_env("watch-moved", watch_on()).await;
    merge(&env, 969).await;
    merge_and_fail(&env, 970).await;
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
    env.gh.clear_calls();
    env.pass().await;
    assert_eq!(result(&env, 969), WatchResult::Watching);
    assert_eq!(
        record(&env, 970).human_reason,
        Some(HumanReason::RepoChanged)
    );
    let moved = notices(&env, 970).await;
    assert_eq!(moved.len(), 1);
    assert!(
        moved[0]["body"]
            .as_str()
            .is_some_and(|body| body.contains("저장소가 바뀌어서"))
    );

    env.clock.advance(DEFAULT_WATCH_SECONDS);
    env.pass().await;
    assert_eq!(result(&env, 969), WatchResult::Unknown);
    assert_eq!(stage(&env, 970), ItemStage::Watching);
    assert_eq!(ci_reads(&env), Vec::<String>::new());
    resume(&env).await;
    env.pass().await;
    env.pass().await;
    assert_eq!(stage(&env, 970), ItemStage::Merged);
    assert_eq!(notices(&env, 970).await, Vec::<Value>::new());
    env.finish().await;
}

#[tokio::test]
async fn regression_watch_replaces_other_pauses_and_outlives_the_day() {
    for reason in ["failures", "daily_budget"] {
        let env = watching_env(&format!("watch-over-{reason}"), watch_on()).await;
        merge(&env, 971).await;
        env.db()
            .merge_factory_loop_state(
                &env.pid,
                "paused",
                &json!({ "pausedReason": reason, "consecutiveFailures": 3 }),
            )
            .expect("already paused");
        set_runs(&env, 971, vec![run(1, "failure")]);
        env.pass().await;
        assert_eq!(loop_field(&env, "pausedReason"), "regression", "{reason}");
        env.clock.advance(86_400);
        env.pass().await;
        assert_eq!(loop_field(&env, "pausedReason"), "regression", "{reason}");
        env.finish().await;
    }
}

#[tokio::test]
async fn regression_watch_behaves_the_same_for_every_provider() {
    let env = watching_env("watch-providers", watch_on()).await;
    let mut seen: Vec<(&str, Value)> = Vec::new();
    let providers = SupportedProvider::ALL.map(SupportedProvider::id);
    for (num, provider) in (1_001..).zip(providers.into_iter().chain(["first-seen"])) {
        if provider == "first-seen" {
            seed_legacy_default_provider(&env, provider);
        } else {
            set_default_provider(&env, Some(provider));
        }
        merge(&env, num).await;
        set_runs(&env, num, vec![run(1, "failure")]);
        env.gh.clear_calls();
        env.pass().await;
        let notice = notices(&env, num).await.remove(0);
        let outcome = json!({
            "stage": stage(&env, num).as_str(),
            "postMerge": listed_post_merge(&env, num).await,
            "paused": loop_field(&env, "pausedReason"),
            "reads": ci_reads(&env),
            "kind": notice["kind"],
            "title": notice["title"],
            "body": notice["body"],
        });
        let neutral = outcome.to_string().replace(&num.to_string(), "N");
        seen.push((provider, serde_json::from_str(&neutral).expect("neutral")));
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

pub(super) async fn phone_token(env: &BuildEnv) -> String {
    let issued = env
        .post_ok(
            "/api/network/mobile-pair",
            json!({ "scope": "mobile:standard", "allowLoopback": true }),
        )
        .await;
    let (status, session) = http_req(
        env.srv.port(),
        "",
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({
            "code": issued["code"],
            "deviceName": "Phone",
            "scope": "mobile:standard"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    session["sessionToken"]
        .as_str()
        .expect("session token")
        .to_string()
}

pub(super) async fn patch_project(
    env: &BuildEnv,
    token: &str,
    limits: Value,
) -> (StatusCode, Value) {
    http_req(
        env.srv.port(),
        token,
        Method::PATCH,
        &format!("/api/projects/{}", env.pid),
        Some(json!({ "name": "Renamed", "factoryLimits": limits })),
    )
    .await
}

pub(super) fn stored(env: &BuildEnv) -> (String, Option<Value>) {
    let project = env.db().get_project(&env.pid).expect("project");
    (project.name, project.factory_limits)
}

#[tokio::test]
async fn regression_watch_setting_is_saved_only_by_the_owner_and_only_when_open() {
    let env = plain_env("watch-owner").await;
    let phone = phone_token(&env).await;
    let before = stored(&env);

    for (status, body) in [
        save_limits(&env, &env.token, watch_on()).await,
        patch_project(&env, &env.token, watch_on()).await,
    ] {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body["error"]["code"], "capability_unavailable");
        assert_eq!(body["error"]["capability"], "factory.regression_watch");
    }
    open_watch(&env, true);
    for (status, body) in [
        save_limits(&env, &phone, watch_on()).await,
        patch_project(&env, &phone, watch_on()).await,
    ] {
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["error"]["code"], "owner_required");
    }
    let unknown_field = json!({
        "dailyBudgetUsd": 20.0,
        "postMergeWatch": { "enabled": true, "later": 1 }
    });
    for (status, body) in [
        save_limits(&env, &env.token, unknown_field.clone()).await,
        patch_project(&env, &env.token, unknown_field).await,
    ] {
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request");
    }
    assert_eq!(stored(&env), before);

    let (status, body) = save_limits(&env, &env.token, watch_on()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = save_limits(&env, &phone, json!({ "dailyBudgetUsd": 30.0 })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let kept = json!({ "dailyBudgetUsd": 30.0, "postMergeWatch": { "enabled": true } });
    assert_eq!(stored(&env).1, Some(kept.clone()));
    assert_eq!(loop_field(&env, "limits"), kept);
    let (status, body) = patch_project(&env, &phone, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let only_watch = json!({ "postMergeWatch": { "enabled": true } });
    assert_eq!(stored(&env), ("Renamed".to_string(), Some(only_watch)));

    let off = json!({ "dailyBudgetUsd": 20.0, "postMergeWatch": { "enabled": false } });
    let (status, body) = patch_project(&env, &env.token, off.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(stored(&env).1, Some(off));
    env.finish().await;
}
