use std::hash::{DefaultHasher, Hash, Hasher};

use af_desk_server::providers::SupportedProvider;

use super::*;

const LEVELS: [&str; 4] = ["read_only", "supervised", "auto", "full"];

fn coding_providers() -> Vec<SupportedProvider> {
    SupportedProvider::ALL
        .into_iter()
        .filter(|provider| provider.descriptor().capabilities.af_coding_delegation)
        .collect()
}

fn permission_arguments(provider: SupportedProvider, level: &str) -> Vec<&'static str> {
    match (provider.id(), level) {
        (_, "read_only" | "supervised") => Vec::new(),
        ("claude", "auto") => vec!["--permission-mode", "auto"],
        ("claude", "full") => vec!["--dangerously-skip-permissions"],
        ("codex", "auto") => vec![
            "-c",
            "sandbox_mode=\"workspace-write\"",
            "-c",
            "approval_policy=\"never\"",
        ],
        ("codex", "full") => vec!["--dangerously-bypass-approvals-and-sandbox"],
        (other, _) => panic!("write down the af start arguments of {other} at {level}"),
    }
}

fn request_id(card: &str) -> String {
    let mut hasher = DefaultHasher::new();
    card.hash(&mut hasher);
    format!(
        "0190a1b2-c3d4-7e5f-8a9b-{:012x}",
        hasher.finish() & 0xffff_ffff_ffff
    )
}

fn start_argv(provider: SupportedProvider, card: &str, level: &str) -> Vec<String> {
    let origin = format!("card:{card}");
    let id = request_id(card);
    let mut argv = vec![
        "start",
        "--request-id",
        &id,
        "--origin",
        &origin,
        "--host",
        FAKE_HOST_ID,
    ];
    for argument in permission_arguments(provider, level) {
        argv.extend(["--exec-arg", argument]);
    }
    argv.extend(["--provider", provider.id(), "hello"]);
    argv.into_iter().map(ToString::to_string).collect()
}

struct CapFixture {
    fx: AttachFixture,
    repo: PathBuf,
    project: String,
}

async fn register_project(fx: &AttachFixture, repo: &Path) -> String {
    let (status, registered) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-cap",
                "name": "Cap Repo",
                "path": repo.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{registered}");
    registered["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string()
}

impl CapFixture {
    async fn start(tag: &str) -> Self {
        let fx = AttachFixture::start_with(
            tag,
            HostMode::Normal,
            Some(manual_attach_config()),
            "exit 0",
            "exit 0",
        )
        .await;
        let repo = fx.create_git_repo("repo-cap");
        let project = register_project(&fx, &repo).await;
        Self { fx, repo, project }
    }

    async fn patch(&self, path: &str, body: Value) {
        let (status, patched) = self.fx.request(Method::PATCH, path, body).await;
        assert_eq!(status, StatusCode::OK, "{patched}");
    }

    async fn set_project_autonomy(&self, level: &str) {
        let path = format!("/api/projects/{}", self.project);
        self.patch(&path, json!({ "autonomy": level })).await;
    }

    async fn set_caps(&self, owner: Value, unattended: Value) {
        self.patch(
            "/api/settings",
            json!({ "autonomy": { "ownerCap": owner, "unattendedCap": unattended } }),
        )
        .await;
    }

    async fn screen_start(&self, provider: &str, card: &str) -> (StatusCode, Value) {
        self.fx
            .request(
                Method::POST,
                "/api/af/start",
                json!({
                    "project": self.repo.display().to_string(),
                    "requestId": request_id(card),
                    "card": card,
                    "provider": provider,
                    "task": "hello"
                }),
            )
            .await
    }

    async fn screen_start_argv(&self, provider: SupportedProvider, card: &str) -> Vec<String> {
        let before = self.fx.af.calls_of(("start", "")).len();
        let (status, started) = self.screen_start(provider.id(), card).await;
        assert_eq!(status, StatusCode::OK, "{started}");
        let mut starts = self.fx.af.calls_of(("start", ""));
        assert_eq!(starts.len(), before + 1, "{starts:?}");
        starts.pop().expect("af start call").argv
    }

    async fn delegate(&self, provider: SupportedProvider, bot: &str, level: u8) -> String {
        let (status, created) = self
            .fx
            .request(
                Method::POST,
                "/api/bots",
                json!({ "botId": bot, "slug": bot, "displayName": bot, "role": "coding" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        self.patch(
            &format!("/api/bots/{bot}"),
            json!({ "approvalMode": "do_not_ask", "autonomyLevel": level }),
        )
        .await;
        let (status, delegated) = self
            .fx
            .request(
                Method::POST,
                &format!("/api/bots/{bot}/delegate-af"),
                approved_delegation_body!(
                    self.fx,
                    bot,
                    json!({ "projectId": self.project, "task": "hello", "provider": provider.id() })
                ),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{delegated}");
        assert_eq!(delegated["delegated"], true, "{delegated}");
        delegated["afRunId"].as_str().expect("run id").to_string()
    }
}

#[tokio::test]
async fn caps_that_were_never_lowered_keep_af_start_byte_for_byte() {
    let mut cap = CapFixture::start("cap-same").await;
    for (round, caps) in [None, Some(json!("full")), Some(Value::Null)]
        .into_iter()
        .enumerate()
    {
        if let Some(caps) = caps {
            cap.set_caps(caps.clone(), caps).await;
        }
        for level in LEVELS {
            cap.set_project_autonomy(level).await;
            for provider in coding_providers() {
                let card = format!("same-{round}-{level}-{}", provider.id());
                assert_eq!(
                    cap.screen_start_argv(provider, &card).await,
                    start_argv(provider, &card, level),
                    "round {round}"
                );
            }
        }
    }
    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn the_owner_cap_narrows_work_started_on_a_screen() {
    let mut cap = CapFixture::start("cap-screen").await;
    cap.set_project_autonomy("full").await;
    let mut already_started = Vec::new();
    for provider in coding_providers() {
        let card = format!("before-{}", provider.id());
        let (status, started) = cap.screen_start(provider.id(), &card).await;
        assert_eq!(status, StatusCode::OK, "{started}");
        already_started.push((provider, format!("card:{card}")));
    }

    for (owner, unattended, expected) in [
        ("auto", "full", "auto"),
        ("supervised", "full", "supervised"),
        ("full", "read_only", "full"),
    ] {
        cap.set_caps(json!(owner), json!(unattended)).await;
        for provider in coding_providers() {
            let card = format!("{owner}-{unattended}-{}", provider.id());
            assert_eq!(
                cap.screen_start_argv(provider, &card).await,
                start_argv(provider, &card, expected),
                "ownerCap={owner} unattendedCap={unattended}"
            );
        }
    }

    cap.set_caps(json!("read_only"), json!("full")).await;
    for provider in coding_providers() {
        let before = cap.fx.af.calls_of(("start", "")).len();
        let card = format!("read-only-full-{}", provider.id());
        let (status, denied) = cap.screen_start(provider.id(), &card).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
        assert_eq!(
            denied["error"]["code"], "owner_autonomy_cap_read_only",
            "{denied}"
        );
        assert!(
            denied["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("settings.autonomy.ownerCap")),
            "{denied}"
        );
        assert_eq!(cap.fx.af.calls_of(("start", "")).len(), before);
    }

    cap.set_project_autonomy("auto").await;
    cap.set_caps(json!("full"), json!("full")).await;
    for provider in coding_providers() {
        let card = format!("not-widened-{}", provider.id());
        assert_eq!(
            cap.screen_start_argv(provider, &card).await,
            start_argv(provider, &card, "auto")
        );
    }

    let board = cap.fx.af.run(&["status", "--board", "--all"]);
    let board: Value = serde_json::from_slice(&board.stdout).expect("board json");
    let runs = board["projects"][0]["board"]["runs"]
        .as_array()
        .expect("runs");
    for (provider, origin) in already_started {
        let run = runs
            .iter()
            .find(|run| run["origin"] == json!(origin))
            .expect("started run");
        assert_eq!(
            run["exec_args"],
            json!(permission_arguments(provider, "full")),
            "{run}"
        );
    }
    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn owner_cap_read_only_refuses_screen_and_bot_delegation() {
    let mut cap = CapFixture::start("cap-ro-deny").await;
    cap.set_project_autonomy("full").await;
    cap.set_caps(json!("read_only"), json!("full")).await;

    for provider in coding_providers() {
        let (status, denied) = cap
            .screen_start(provider.id(), &format!("ro-screen-{}", provider.id()))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
        assert_eq!(
            denied["error"]["code"], "owner_autonomy_cap_read_only",
            "{denied}"
        );
        assert!(
            denied["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("settings.autonomy.ownerCap")),
            "{denied}"
        );

        let bot = format!("bot-ro-{}", provider.id());
        let (status, created) = cap
            .fx
            .request(
                Method::POST,
                "/api/bots",
                json!({ "botId": bot, "slug": bot, "displayName": bot, "role": "coding" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        cap.patch(
            &format!("/api/bots/{bot}"),
            json!({ "approvalMode": "do_not_ask", "autonomyLevel": 3 }),
        )
        .await;
        let (status, delegated) = cap
            .fx
            .request(
                Method::POST,
                &format!("/api/bots/{bot}/delegate-af"),
                approved_delegation_body!(
                    cap.fx,
                    &bot,
                    json!({
                        "projectId": cap.project,
                        "task": "hello",
                        "provider": provider.id()
                    })
                ),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{delegated}");
        assert_eq!(delegated["delegated"], false, "{delegated}");
        assert_eq!(
            delegated["fallbackReasonCode"], "owner_autonomy_cap_read_only",
            "{delegated}"
        );
        assert!(
            delegated["reason"]
                .as_str()
                .is_some_and(|m| m.contains("settings.autonomy.ownerCap")),
            "{delegated}"
        );
    }

    assert!(cap.fx.af.calls_of(("start", "")).is_empty());
    cap.fx.shutdown_server().await;
}

async fn request_with_bearer(
    fx: &AttachFixture,
    method: Method,
    path: &str,
    bearer: &str,
    body: Value,
) -> (StatusCode, Value) {
    let port = fx.server().port();
    let socket = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .expect("handshake");
    tokio::spawn(conn);
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    if !bearer.is_empty() {
        builder = builder.header("authorization", format!("Bearer {bearer}"));
    }
    let req = builder
        .body(Full::new(Bytes::from(body.to_string())))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).expect("parse json"))
}

#[tokio::test]
async fn work_capped_to_supervised_starts_and_says_it_needs_a_person() {
    let fx = AttachFixture::start_with(
        "cap-needs",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    init_git_repo_with_fixed_commit(&fx.af.state);
    let repo = fx.af.state.clone();
    let project = register_project(&fx, &repo).await;
    let mut cap = CapFixture { fx, repo, project };
    cap.set_project_autonomy("full").await;
    cap.set_caps(json!("supervised"), json!("full")).await;
    let mut refusals = Vec::new();
    let mut cards = Vec::new();
    for provider in coding_providers() {
        let card = format!("needs-{}", provider.id());
        let argv = cap.screen_start_argv(provider, &card).await;
        for bypass in provider.descriptor().af_worker.exec_args.full_bypass {
            assert!(
                !argv.iter().any(|arg| arg == bypass),
                "{} leaked bypass {bypass}: {argv:?}",
                provider.id()
            );
        }
        refusals.push(format!("fake:card:{card}"));
        cards.push(format!("card:{card}"));
    }

    let attach = cap.fx.server().af_attach().expect("attach supervisor");
    wait_until_async("every capped card says it needs a person", || {
        let status = attach.attach_status();
        refusals.iter().all(|refusal| {
            status.self_refusals.get(refusal).map(String::as_str)
                == Some("needs_interactive_session")
        })
    })
    .await;
    let report = attach.tick_once().await;
    assert!(report.attached_runs.is_empty(), "{report:?}");
    assert!(cap.fx.af.calls_of(("scope", "exec")).is_empty());

    let (st, first_inbox) = cap.fx.request(Method::GET, "/api/inbox", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{first_inbox}");
    let first_items = first_inbox.as_array().expect("inbox items");
    for card in &cards {
        let id = format!("af:fake:{card}:attach_needs_interactive");
        let matches: Vec<&Value> = first_items
            .iter()
            .filter(|item| item["id"].as_str() == Some(id.as_str()))
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected single dedup item for {id}: {first_items:?}"
        );
        let item = matches[0];
        assert_eq!(item["kind"], "attach_needs_interactive", "{item}");
        assert_eq!(item["status"], "open", "{item}");
        assert_eq!(item["priority"], "high", "{item}");
        assert_eq!(item["notify"], "needs_you", "{item}");
        assert_eq!(item["projectId"], "fake", "{item}");
        assert_eq!(
            item["resolution"]["af"]["reason"], "needs_interactive_session",
            "{item}"
        );
        assert_eq!(item["resolution"]["af"]["cause"], "owner_cap", "{item}");
        assert_eq!(item["resolution"]["af"]["restartRequired"], true, "{item}");
        assert_eq!(
            item["resolution"]["af"]["nextActions"],
            json!(["raise_owner_cap", "continue_interactively_on_desktop"]),
            "{item}"
        );
        assert!(
            item["body"]
                .as_str()
                .is_some_and(|b| b.contains("새 run") && b.contains("ownerCap")),
            "{item}"
        );
        let (st, one) = cap
            .fx
            .request(Method::GET, &format!("/api/inbox/{id}"), json!({}))
            .await;
        assert_eq!(st, StatusCode::OK, "{one}");
        assert_eq!(one["id"], id, "{one}");
        let (st, resolved) = cap
            .fx
            .request(Method::POST, &format!("/api/inbox/{id}/resolve"), json!({}))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{resolved}");
        assert_eq!(
            resolved["error"]["code"], "af_inbox_read_only",
            "{resolved}"
        );
        assert!(
            resolved["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("resolution.af.cause") && m.contains("new run")),
            "{resolved}"
        );
    }

    let first_timestamps: Vec<(String, Value, Value)> = cards
        .iter()
        .map(|card| {
            let id = format!("af:fake:{card}:attach_needs_interactive");
            let item = first_items
                .iter()
                .find(|item| item["id"].as_str() == Some(id.as_str()))
                .expect("item");
            (id, item["createdAt"].clone(), item["updatedAt"].clone())
        })
        .collect();
    attach.tick_once().await;
    let (_, second_inbox) = cap.fx.request(Method::GET, "/api/inbox", json!({})).await;
    let second_items = second_inbox.as_array().expect("inbox items");
    for (id, created_at, updated_at) in first_timestamps {
        let matches: Vec<&Value> = second_items
            .iter()
            .filter(|item| item["id"].as_str() == Some(id.as_str()))
            .collect();
        assert_eq!(matches.len(), 1, "{second_items:?}");
        assert_eq!(matches[0]["createdAt"], created_at);
        assert_eq!(matches[0]["updatedAt"], updated_at);
    }

    let (_, snap) = cap
        .fx
        .request(Method::GET, "/api/snapshot", json!({}))
        .await;
    let snap_items = snap["inbox"].as_array().expect("snapshot inbox");
    for card in &cards {
        let id = format!("af:fake:{card}:attach_needs_interactive");
        assert!(
            snap_items
                .iter()
                .any(|item| item["id"].as_str() == Some(id.as_str())),
            "{snap_items:?}"
        );
    }

    async fn pair_scoped_mobile(
        fx: &AttachFixture,
        device_id: &str,
        project_ids: &[&str],
    ) -> String {
        let (st, issued) = fx
            .request(
                Method::POST,
                "/api/network/mobile-pair",
                json!({
                    "allowLoopback": true,
                    "scope": "mobile:standard",
                    "projectIds": project_ids,
                }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{issued}");
        let (st, exchanged) = request_with_bearer(
            fx,
            Method::POST,
            "/api/auth/pair/exchange",
            "",
            json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": device_id,
                "deviceName": device_id,
                "platform": "ios",
                "projectIds": project_ids,
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("mobile sessionToken")
            .to_string()
    }
    let other_token = pair_scoped_mobile(&cap.fx, "cap-other-phone", &["other-project"]).await;
    let same_token = pair_scoped_mobile(&cap.fx, "cap-same-phone", &["fake"]).await;

    let target_id = format!("af:fake:{}:attach_needs_interactive", cards[0]);
    let (st, other_list) =
        request_with_bearer(&cap.fx, Method::GET, "/api/inbox", &other_token, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{other_list}");
    assert!(
        other_list
            .as_array()
            .expect("other items")
            .iter()
            .all(|item| item["id"].as_str() != Some(target_id.as_str())),
        "{other_list}"
    );
    let (st, _) = request_with_bearer(
        &cap.fx,
        Method::GET,
        &format!("/api/inbox/{target_id}"),
        &other_token,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, same_list) =
        request_with_bearer(&cap.fx, Method::GET, "/api/inbox", &same_token, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{same_list}");
    assert!(
        same_list
            .as_array()
            .expect("same items")
            .iter()
            .any(|item| item["id"].as_str() == Some(target_id.as_str())),
        "{same_list}"
    );

    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn both_caps_narrow_work_a_bot_starts() {
    let mut cap = CapFixture::start("cap-bot").await;
    let attach = cap.fx.server().af_attach().expect("attach supervisor");
    for (round, (owner, unattended, expected, expected_cause)) in [
        ("full", "full", "auto", None),
        ("full", "auto", "auto", None),
        ("full", "supervised", "supervised", Some("unattended_cap")),
        ("full", "read_only", "supervised", Some("unattended_cap")),
        ("supervised", "full", "supervised", Some("owner_cap")),
    ]
    .into_iter()
    .enumerate()
    {
        cap.set_caps(json!(owner), json!(unattended)).await;
        let mut delegated_runs = Vec::new();
        for provider in coding_providers() {
            let bot = format!("bot-cap-{round}-{}", provider.id());
            let run = cap.delegate(provider, &bot, 3).await;
            assert_eq!(
                cap.fx.af.board_run(&run)["exec_args"],
                json!(permission_arguments(provider, expected)),
                "ownerCap={owner} unattendedCap={unattended} {}",
                provider.id()
            );
            delegated_runs.push(run);
        }
        if let Some(expected_cause) = expected_cause {
            wait_until_async("delegated runs report needs_interactive_session", || {
                let status = attach.attach_status();
                delegated_runs.iter().all(|run| {
                    status.runs.get(run).and_then(|s| s.reason.as_deref())
                        == Some("needs_interactive_session")
                })
            })
            .await;
            let (st, inbox) = cap.fx.request(Method::GET, "/api/inbox", json!({})).await;
            assert_eq!(st, StatusCode::OK, "{inbox}");
            let items = inbox.as_array().expect("inbox items");
            for run in delegated_runs {
                let item = items
                    .iter()
                    .find(|item| {
                        item["kind"] == "attach_needs_interactive"
                            && item["resolution"]["af"]["run"] == run.as_str()
                    })
                    .unwrap_or_else(|| {
                        panic!("missing attach_needs_interactive for run={run}: {items:?}")
                    });
                assert_eq!(
                    item["resolution"]["af"]["cause"], expected_cause,
                    "ownerCap={owner} unattendedCap={unattended} item={item}"
                );
            }
        }
    }
    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn settings_that_cannot_be_read_start_work_without_permission() {
    let mut cap = CapFixture::start("cap-broken").await;
    cap.set_project_autonomy("full").await;
    for provider in coding_providers() {
        fs::write(cap.fx.data_dir.join("settings.json"), "{").expect("break settings");
        let card = format!("broken-{}", provider.id());
        assert_eq!(
            cap.screen_start_argv(provider, &card).await,
            start_argv(provider, &card, "supervised")
        );
    }
    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn providers_that_cannot_code_are_refused_the_same_with_or_without_caps() {
    let mut cap = CapFixture::start("cap-refused").await;
    cap.set_project_autonomy("full").await;
    let refused: Vec<(&str, &str)> = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| !provider.descriptor().capabilities.af_coding_delegation)
        .map(|provider| (provider.id(), "unsupported_af_coding_provider"))
        .chain([("acme-local", "invalid_provider")])
        .collect();
    for level in ["full", "supervised"] {
        cap.set_caps(json!(level), json!(level)).await;
        for (provider, code) in &refused {
            let (status, body) = cap.screen_start(provider, "refused").await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{provider}: {body}");
            assert_eq!(body["error"]["code"], *code, "{provider}: {body}");
        }
    }
    assert_eq!(
        cap.fx
            .af
            .calls_of(("start", ""))
            .into_iter()
            .map(|call| call.argv)
            .collect::<Vec<_>>(),
        Vec::<Vec<String>>::new()
    );
    cap.fx.shutdown_server().await;
}

async fn queued_under_full(tag: &str) -> (CapFixture, Vec<(SupportedProvider, String)>) {
    let fx = AttachFixture::start_with(
        tag,
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    init_git_repo_with_fixed_commit(&fx.af.state);
    let repo = fx.af.state.clone();
    let project = register_project(&fx, &repo).await;
    let cap = CapFixture { fx, repo, project };
    cap.set_project_autonomy("full").await;
    cap.fx.af.knob("turns_to_done", "1000");
    cap.fx.af.knob("max_live_runs", "2");
    for card in ["first", "second"] {
        cap.fx.start_card(card, "claude").await;
    }
    let mut queued = Vec::new();
    for provider in coding_providers() {
        let card = format!("queued-{}", provider.id());
        cap.fx.start_card(&card, provider.id()).await;
        queued.push((provider, format!("card:{card}")));
    }
    assert_eq!(cap.fx.queued(), queued.len());
    (cap, queued)
}

fn end_the_running_cards(fx: &AttachFixture) {
    fx.end_run("card:first");
    fx.end_run("card:second");
}

fn request_id_of(call: &[String]) -> String {
    call.iter()
        .find_map(|arg| arg.strip_prefix("--request-id "))
        .filter(|id| !id.is_empty())
        .expect("--request-id")
        .to_string()
}

fn cancelled_requests(fx: &AttachFixture) -> Vec<String> {
    fx.af
        .calls_of(("abort", "--request"))
        .into_iter()
        .map(|call| call.argv[2].clone())
        .collect()
}

#[tokio::test]
async fn a_start_queued_before_the_cap_was_lowered_is_recorded_again_with_the_lower_permission() {
    let (mut cap, queued) = queued_under_full("cap-queued").await;
    let old: Vec<(String, usize)> = queued
        .iter()
        .map(|(provider, origin)| {
            let calls = cap.fx.start_calls(origin);
            let sent = calls.last().expect("the call that was queued");
            for argument in permission_arguments(*provider, "full") {
                assert!(sent.iter().any(|arg| arg == argument), "{origin}: {sent:?}");
            }
            (request_id_of(sent), calls.len())
        })
        .collect();

    cap.set_caps(json!("supervised"), json!("full")).await;
    end_the_running_cards(&cap.fx);
    for (_, origin) in &queued {
        cap.fx.tick_until_origin_runs(origin).await;
    }

    for ((_, origin), (old_id, seen)) in queued.iter().zip(&old) {
        let calls = &cap.fx.start_calls(origin)[*seen..];
        assert!(!calls.is_empty(), "{origin} was not called again");
        for call in calls {
            assert_ne!(&request_id_of(call), old_id, "{origin}: {call:?}");
            assert!(
                !call.iter().any(|arg| arg.starts_with("--exec-arg")),
                "{origin}: {call:?}"
            );
            assert_eq!(call.last(), Some(&format!("work on {}", &origin[5..])));
        }
    }
    let old_ids: Vec<String> = old.into_iter().map(|(id, _)| id).collect();
    assert_eq!(cancelled_requests(&cap.fx), old_ids);
    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn a_queued_start_that_the_caps_still_allow_keeps_its_request() {
    let (mut cap, queued) = queued_under_full("cap-queued-kept").await;
    let old: Vec<Vec<String>> = queued
        .iter()
        .map(|(_, origin)| cap.fx.start_calls(origin).pop().expect("queued call"))
        .collect();

    cap.set_caps(json!("full"), json!("supervised")).await;
    end_the_running_cards(&cap.fx);
    for (_, origin) in &queued {
        cap.fx.tick_until_origin_runs(origin).await;
    }

    for ((_, origin), old) in queued.iter().zip(old) {
        assert_eq!(cap.fx.start_calls(origin).pop(), Some(old), "{origin}");
    }
    assert!(cancelled_requests(&cap.fx).is_empty());
    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn a_queued_start_that_is_no_longer_queued_is_not_cancelled() {
    let (mut cap, queued) = queued_under_full("cap-queued-running").await;
    let seen: Vec<usize> = queued
        .iter()
        .map(|(_, origin)| cap.fx.start_calls(origin).len())
        .collect();
    cap.fx.af.knob("project_board_running", "1");
    cap.set_caps(json!("supervised"), json!("full")).await;
    end_the_running_cards(&cap.fx);

    let attach = cap.fx.server().af_attach().expect("attach supervisor");
    let deadline = Instant::now() + WAIT_LIMIT;
    while cap.fx.af.calls_of(("status", "--board")).len() < 2 {
        assert!(Instant::now() < deadline, "the queue was not read again");
        attach.tick_once().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    cap.fx.tick_and_settle().await;

    assert!(cancelled_requests(&cap.fx).is_empty());
    for ((_, origin), seen) in queued.iter().zip(seen) {
        assert_eq!(cap.fx.start_calls(origin).len(), seen, "{origin}");
    }
    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn a_cancelled_start_that_could_not_be_recorded_again_starts_once_when_the_ledger_is_free() {
    let (mut cap, queued) = queued_under_full("cap-queued-lost").await;
    let old: Vec<(String, usize)> = queued
        .iter()
        .map(|(_, origin)| {
            let calls = cap.fx.start_calls(origin);
            let sent = calls.last().expect("the call that was queued");
            (request_id_of(sent), calls.len())
        })
        .collect();
    let runs_before = cap.fx.origins();
    cap.fx.af.knob("start_busy_unrecorded", "1");
    cap.set_caps(json!("supervised"), json!("full")).await;
    end_the_running_cards(&cap.fx);

    let attach = cap.fx.server().af_attach().expect("attach supervisor");
    let deadline = Instant::now() + WAIT_LIMIT;
    while cancelled_requests(&cap.fx).len() < queued.len() {
        assert!(
            Instant::now() < deadline,
            "the queued starts were not cancelled"
        );
        attach.tick_once().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    cap.fx.tick_and_settle().await;
    assert_eq!(cap.fx.origins(), runs_before);

    fs::remove_file(cap.fx.af.state.join("start_busy_unrecorded")).expect("free the lock");
    for (_, origin) in &queued {
        cap.fx.tick_until_origin_runs(origin).await;
    }
    let called: Vec<usize> = queued
        .iter()
        .map(|(_, origin)| cap.fx.start_calls(origin).len())
        .collect();
    cap.fx.af.knob("max_live_runs", "10");
    cap.fx.tick_and_settle().await;

    let runs = cap.fx.runs_by_origin();
    assert_eq!(runs.len(), runs_before.len() + queued.len(), "{runs:?}");
    let board: Value =
        serde_json::from_slice(&cap.fx.af.run(&["status", "--board"]).stdout).expect("board json");
    for (((_, origin), (old_id, seen)), called) in queued.iter().zip(&old).zip(called) {
        let calls = cap.fx.start_calls(origin);
        assert_eq!(calls.len(), called, "{origin} was called after it started");
        let new_id = request_id_of(calls.get(*seen).expect("called again"));
        assert_ne!(&new_id, old_id, "{origin}");
        for call in &calls[*seen..] {
            assert_eq!(request_id_of(call), new_id, "{origin}: {call:?}");
            assert!(
                !call.iter().any(|arg| arg.starts_with("--exec-arg")),
                "{origin}: {call:?}"
            );
            assert_eq!(call.last(), Some(&format!("work on {}", &origin[5..])));
        }
        let mut of_origin = runs.iter().filter(|(found, _)| found == origin);
        let (_, run) = of_origin.next().expect("run of the origin");
        assert!(
            of_origin.next().is_none(),
            "{origin} started twice: {runs:?}"
        );
        assert_eq!(cap.fx.af.run_file(run, "request"), new_id, "{origin}");
        assert_eq!(cap.fx.af.run_file(run, "exec_args"), "", "{origin}");
        assert!(
            board["requests"].as_array().is_some_and(|requests| {
                requests.iter().any(|request| {
                    request["request_id"] == old_id.as_str() && request["state"] == "cancelled"
                })
            }),
            "{origin}: {board}"
        );
    }
    let old_ids: Vec<String> = old.into_iter().map(|(id, _)| id).collect();
    assert_eq!(cancelled_requests(&cap.fx), old_ids);
    cap.fx.shutdown_server().await;
}
