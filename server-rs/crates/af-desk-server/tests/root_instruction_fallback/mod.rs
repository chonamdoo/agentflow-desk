use super::*;

const ROOT_FILES: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"];

struct Desk {
    root: PathBuf,
    project: PathBuf,
    calls_dir: PathBuf,
    provider: &'static str,
    server: ChildServer,
    project_id: String,
    calls: usize,
}

impl Desk {
    async fn start(label: &str, provider: &'static str, extra_env: &[(&str, &str)]) -> Self {
        let root = unique_temp_dir(&format!("root-file-{label}-{provider}"));
        let home = root.join("home");
        let project = root.join("proj");
        let calls_dir = root.join("calls");
        for dir in [&home, &project, &calls_dir] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let mode_file = root.join("mode.txt");
        fs::write(&mode_file, "normal").expect("mode file");
        let fake_cli = root.join(format!("fake-{provider}"));
        write_fake_provider(provider, &fake_cli, &calls_dir, &mode_file);
        let server =
            spawn_isolated_server_with_env(&root, &home, Some(&fake_cli), None, extra_env).await;
        let (st, created) = http_req(
            server.port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "RootFileProj", "path": project.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {created}");
        let project_id = created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        Self {
            root,
            project,
            calls_dir,
            provider,
            server,
            project_id,
            calls: 0,
        }
    }

    fn set_root_files(&self, files: &[&str]) {
        for name in ROOT_FILES {
            let path = self.project.join(name);
            if files.contains(&name) {
                fs::write(&path, format!("ROOT_RULE_{name}\n@docs/EXTRA.md\n")).expect("root file");
            } else if path.exists() {
                fs::remove_file(&path).expect("remove root file");
            }
        }
    }

    fn next_call(&mut self) -> String {
        self.calls += 1;
        read_captured_turn_text(
            self.provider,
            &self.calls_dir.join(format!("call-{}.txt", self.calls)),
        )
    }

    async fn new_session(&mut self) -> (String, String) {
        let (st, created) = http_req(
            self.server.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": self.project_id,
                "provider": self.provider,
                "role": "agent",
                "text": "first turn",
                "cwd": self.project.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{}: {created}", self.provider);
        let sid = created["sessionId"]
            .as_str()
            .expect("session id")
            .to_string();
        wait_for_turns_settled(self.server.port, &sid, 1).await;
        (sid, self.next_call())
    }

    async fn next_turn(&mut self, sid: &str, turn: usize) -> String {
        let (st, sent) = http_req(
            self.server.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": format!("turn {turn}") })),
        )
        .await;
        assert!(st.is_success(), "{}: {st} {sent}", self.provider);
        wait_for_turns_settled(self.server.port, sid, turn).await;
        self.next_call()
    }

    async fn bot_turn(&mut self, bot_id: &str, project_id: Option<&str>) -> String {
        let (st, created) = http_req(
            self.server.port,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "role": "assistant",
                "executionMode": "single_pass",
                "writeMode": "read_only",
                "agentHarness": self.provider,
                "projectId": project_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{}: {created}", self.provider);
        let (st, sent) = http_req(
            self.server.port,
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({ "content": "bot turn", "clientMessageId": format!("{bot_id}-1") })),
        )
        .await;
        assert!(st.is_success(), "{}: {st} {sent}", self.provider);
        wait_for_bot_chat_done(self.server.port, bot_id, 1).await;
        self.next_call()
    }

    fn finish(self) {
        drop(self.server);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn assert_only_inserted(text: &str, want: Option<&str>, context: &str) {
    for name in ROOT_FILES {
        let section = format!("[Project {name}]\nROOT_RULE_{name}\n@docs/EXTRA.md");
        let expected = usize::from(want == Some(name));
        assert_eq!(
            text.matches(&section).count(),
            expected,
            "{context}: section for {name}: {text}"
        );
        assert_eq!(
            text.matches(&format!("ROOT_RULE_{name}")).count(),
            expected,
            "{context}: content of {name}: {text}"
        );
    }
}

async fn check_session_matrix(provider: &'static str, expected: [Option<&str>; 8]) {
    const COMBINATIONS: [&[&str]; 8] = [
        &[],
        &["AGENTS.md"],
        &["CLAUDE.md"],
        &["GEMINI.md"],
        &["AGENTS.md", "CLAUDE.md"],
        &["AGENTS.md", "GEMINI.md"],
        &["CLAUDE.md", "GEMINI.md"],
        &["AGENTS.md", "CLAUDE.md", "GEMINI.md"],
    ];
    let mut desk = Desk::start("matrix", provider, &[]).await;
    for (files, want) in COMBINATIONS.into_iter().zip(expected) {
        desk.set_root_files(files);
        let (_, text) = desk.new_session().await;
        assert!(
            text.contains(RESPONSE_STYLE_SECTION_HEADER),
            "{provider}: {text}"
        );
        assert_only_inserted(&text, want, &format!("{provider} with {files:?}"));
    }
    desk.finish();
}

#[tokio::test]
async fn claude_session_receives_only_the_root_file_its_cli_cannot_read() {
    let gemini = Some("GEMINI.md");
    check_session_matrix("claude", [None, None, None, gemini, None, None, None, None]).await;
}

#[tokio::test]
async fn codex_session_receives_only_the_root_file_its_cli_cannot_read() {
    let claude = Some("CLAUDE.md");
    let gemini = Some("GEMINI.md");
    check_session_matrix(
        "codex",
        [None, None, claude, gemini, None, None, claude, None],
    )
    .await;
}

#[tokio::test]
async fn agy_session_receives_only_the_root_file_its_cli_cannot_read() {
    let claude = Some("CLAUDE.md");
    check_session_matrix("agy", [None, None, claude, None, None, None, None, None]).await;
}

async fn check_change_across_turns(provider: &'static str, file: &str) {
    let mut desk = Desk::start("change", provider, &[]).await;
    let path = desk.project.join(file);
    fs::write(&path, "ROOT_RULE_V1\n").expect("v1");
    let (sid, first) = desk.new_session().await;
    assert_eq!(
        first.matches("ROOT_RULE_V1").count(),
        1,
        "{provider}: {first}"
    );

    let sent_every_turn = provider == "claude";
    let unchanged = desk.next_turn(&sid, 2).await;
    assert_eq!(
        unchanged.matches("ROOT_RULE_V1").count(),
        usize::from(sent_every_turn),
        "{provider}: {unchanged}"
    );

    fs::write(&path, "ROOT_RULE_V2\n").expect("v2");
    let changed = desk.next_turn(&sid, 3).await;
    assert_eq!(
        changed.matches("ROOT_RULE_V2").count(),
        1,
        "{provider}: {changed}"
    );
    assert!(!changed.contains("ROOT_RULE_V1"), "{provider}: {changed}");
    assert_eq!(
        changed.contains(ACTIVE_INSTRUCTIONS_SUPERSEDES_LINE),
        !sent_every_turn,
        "{provider}: {changed}"
    );

    fs::remove_file(&path).expect("delete");
    let deleted = desk.next_turn(&sid, 4).await;
    assert!(!deleted.contains("ROOT_RULE_"), "{provider}: {deleted}");
    assert_eq!(
        deleted.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE),
        !sent_every_turn,
        "{provider}: {deleted}"
    );
    desk.finish();
}

#[tokio::test]
async fn claude_session_reflects_root_file_changes_on_the_next_turn() {
    check_change_across_turns("claude", "GEMINI.md").await;
}

#[tokio::test]
async fn codex_session_reflects_root_file_changes_and_does_not_resend_unchanged_text() {
    check_change_across_turns("codex", "CLAUDE.md").await;
}

#[tokio::test]
async fn agy_session_reflects_root_file_changes_and_does_not_resend_unchanged_text() {
    check_change_across_turns("agy", "CLAUDE.md").await;
}

#[tokio::test]
async fn class_b_off_server_still_answers_and_inserts_no_root_file() {
    let mut desk = Desk::start("off", "codex", &[("AFDESK_B_OFF", "1")]).await;
    desk.set_root_files(&["CLAUDE.md", "GEMINI.md"]);
    let (_, text) = desk.new_session().await;
    assert!(text.contains(RESPONSE_STYLE_SECTION_HEADER), "{text}");
    assert_only_inserted(&text, None, "codex with Class B off");
    desk.finish();
}

#[tokio::test]
async fn project_bot_receives_the_root_file_its_cli_cannot_read_and_unbound_bot_does_not() {
    for (provider, want) in [("claude", Some("AGENTS.md")), ("codex", None)] {
        let mut desk = Desk::start("bot", provider, &[]).await;
        desk.set_root_files(&["AGENTS.md", "CLAUDE.md"]);
        let project_id = desk.project_id.clone();
        let bound = desk.bot_turn("bot-bound", Some(&project_id)).await;
        assert_only_inserted(&bound, want, &format!("{provider} project bot"));
        let unbound = desk.bot_turn("bot-unbound", None).await;
        assert_only_inserted(&unbound, None, &format!("{provider} unbound bot"));
        desk.finish();
    }
}
