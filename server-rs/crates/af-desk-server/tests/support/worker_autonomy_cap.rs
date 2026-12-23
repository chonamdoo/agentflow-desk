use af_desk_server::providers::SupportedProvider;

use super::*;

const REQUEST_ID: &str = "0190a1b2-c3d4-7e5f-8a9b-0000000028a4";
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

fn start_argv(provider: SupportedProvider, card: &str, level: &str) -> Vec<String> {
    let origin = format!("card:{card}");
    let mut argv = vec![
        "start",
        "--request-id",
        REQUEST_ID,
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
        let (status, project) = fx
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
        assert_eq!(status, StatusCode::CREATED, "{project}");
        Self { fx, repo }
    }

    async fn patch(&self, path: &str, body: Value) {
        let (status, patched) = self.fx.request(Method::PATCH, path, body).await;
        assert_eq!(status, StatusCode::OK, "{patched}");
    }

    async fn set_project_autonomy(&self, level: &str) {
        self.patch("/api/projects/proj-cap", json!({ "autonomy": level }))
            .await;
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
                    "requestId": REQUEST_ID,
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
                    json!({ "projectId": "proj-cap", "task": "hello", "provider": provider.id() })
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
        ("read_only", "full", "supervised"),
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
async fn work_capped_to_supervised_starts_and_says_it_needs_a_person() {
    let mut cap = CapFixture::start("cap-needs").await;
    cap.set_project_autonomy("full").await;
    cap.set_caps(json!("supervised"), json!("full")).await;
    let mut refusals = Vec::new();
    for provider in coding_providers() {
        let card = format!("needs-{}", provider.id());
        cap.screen_start_argv(provider, &card).await;
        refusals.push(format!("fake:card:{card}"));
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
    cap.fx.shutdown_server().await;
}

#[tokio::test]
async fn both_caps_narrow_work_a_bot_starts() {
    let mut cap = CapFixture::start("cap-bot").await;
    for (round, (owner, unattended, expected)) in [
        ("full", "full", "auto"),
        ("full", "auto", "auto"),
        ("full", "supervised", "supervised"),
        ("full", "read_only", "supervised"),
        ("supervised", "full", "supervised"),
    ]
    .into_iter()
    .enumerate()
    {
        cap.set_caps(json!(owner), json!(unattended)).await;
        for provider in coding_providers() {
            let bot = format!("bot-cap-{round}-{}", provider.id());
            let run = cap.delegate(provider, &bot, 3).await;
            assert_eq!(
                cap.fx.af.board_run(&run)["exec_args"],
                json!(permission_arguments(provider, expected)),
                "ownerCap={owner} unattendedCap={unattended} {}",
                provider.id()
            );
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
