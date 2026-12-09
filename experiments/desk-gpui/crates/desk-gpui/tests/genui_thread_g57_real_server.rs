#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../src/banners.rs"]
mod banners;
#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/bot_genui_skills_view.rs"]
mod bot_genui_skills_view;
#[path = "../src/bots_pane.rs"]
mod bots_pane;
#[path = "../src/channels_ops_view.rs"]
mod channels_ops_view;
#[path = "../src/cli.rs"]
mod cli;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/connections_pane.rs"]
mod connections_pane;
#[path = "../src/evidence_decision_card.rs"]
mod evidence_decision_card;
#[path = "../src/genui_view.rs"]
mod genui_view;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/inbox_pane.rs"]
mod inbox_pane;
#[path = "../src/media_preview.rs"]
mod media_preview;
#[path = "../src/model_picker.rs"]
mod model_picker;
#[path = "../src/features"]
mod features {
    pub mod qa;
    pub mod workflows {
        pub mod review_slots_panel;
        pub mod workflow_progress;
    }
}
#[path = "../src/remote_attach.rs"]
mod remote_attach;
#[path = "../src/selectable_text.rs"]
mod selectable_text;
#[path = "../src/slash_commands.rs"]
mod slash_commands;
#[path = "../src/surface_state.rs"]
mod surface_state;
#[path = "../src/task_pane.rs"]
mod task_pane;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/thread_pane.rs"]
mod thread_pane;
#[path = "../src/ui_components.rs"]
mod ui_components;
#[path = "../src/working_card.rs"]
mod working_card;

mod backend {
    #[derive(Debug, Clone)]
    pub enum BackendMsg {
        RemoteTunnelExited { reason: String },
    }

    #[derive(Debug, Default)]
    pub struct BotChatSettings {
        pub execution_mode: Option<String>,
        pub instructions_md: Option<String>,
    }

    pub fn is_allowed_local_browser_url(raw: &str) -> bool {
        let trimmed = raw.trim();
        !trimmed.is_empty()
            && (trimmed.starts_with("http://127.0.0.1:")
                || trimmed.starts_with("http://localhost:"))
    }
}

mod add_bot_modal {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotRunEntry {
        pub title: String,
        pub state_label: String,
        pub running: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotMessageEntry {
        pub preview: String,
        pub timestamp_label: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotEntry {
        pub bot_id: String,
        pub slug: String,
        pub name: String,
        pub role: String,
        pub avatar_seed: Option<String>,
        pub origin_template_id: Option<String>,
        pub state: String,
        pub autonomy_level: u8,
        pub exec_host_id: Option<String>,
        pub provider_badge: Option<String>,
        pub active_runs: Vec<PickerBotRunEntry>,
        pub last_message: Option<PickerBotMessageEntry>,
    }

    pub fn resolve_latest_template_instructions(
        _slug: &str,
        _origin_template_id: Option<&str>,
        _display_name: &str,
    ) -> Option<&'static str> {
        None
    }

    pub fn is_legacy_or_empty_bot_instructions(_current: Option<&str>) -> bool {
        false
    }
}

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::decision_evidence::TriangulationOutcome;
use desk_protocol::{
    CreateBotRequest, DeskClient, DeskConfig, Item, SessionSnapshot, StartSessionOutcome,
    StartSessionRequest, TurnStatus, WhenBusy,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, ClipboardItem, Context, Entity,
    IntoElement, KeyBinding, Keystroke, Modifiers, ParentElement, Render, Styled, Window,
    WindowBounds, WindowOptions, div, point, px, size,
};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::time::timeout;

use crate::genui_view::{
    CoreInlineBlock, GenUiCallbacks, GenUiClickProbe, GenUiLayoutProbe, GenUiRenderContext,
    clear_form_draft_values, get_form_draft_values, parse_inline_a2ui_block, render_genui_block,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::thread_pane::{
    ComposerPaste, ThreadCopySelection, ThreadCutSelection, ThreadItemView, ThreadPane,
    ThreadRoleKind, ThreadSelectAll,
};

const TEST_TOKEN: &str = "g57-real-server-token-0123456789abcdef0123456789abcdef012345";
const POSIX_UTILITY_ALLOWLIST: &str =
    "sh cat sed sleep env mkdir rmdir rm dirname basename kill printf";
const ALLOWED_PASSTHROUGH_ENV_KEYS: [&str; 3] = ["TMPDIR", "LANG", "LC_ALL"];
const VIEWPORT_W: f32 = 1024.0;
const VIEWPORT_H: f32 = 700.0;
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct IsolatedFormRoot {
    block: desk_protocol::GenUiBlock,
    layout_probe: GenUiLayoutProbe,
    click_probe: GenUiClickProbe,
    render_seq: Arc<AtomicU64>,
}

impl Render for IsolatedFormRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.render_seq.fetch_add(1, Ordering::SeqCst);
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let mut callbacks = GenUiCallbacks::default();
        callbacks.on_submit_form = Some(Arc::new(|_, _| {}));
        let mut ctx = GenUiRenderContext::new("AgentFlow", palette, &callbacks);
        ctx.scope_key = Some("b1-scope");
        ctx.banner_override = Some("스레드 인터랙티브 폼");
        ctx.layout_probe = Some(Arc::clone(&self.layout_probe));
        ctx.click_probe = Some(Arc::clone(&self.click_probe));
        div()
            .w(px(640.0))
            .h(px(400.0))
            .child(render_genui_block(&self.block, &ctx))
    }
}

struct IsolatedDecisionBlockRoot {
    block: desk_protocol::GenUiBlock,
    layout_probe: GenUiLayoutProbe,
}

impl Render for IsolatedDecisionBlockRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let mut ctx = GenUiRenderContext::new("G57 비교 봇", palette, &callbacks);
        ctx.scope_key = Some("g57-tri-scope");
        ctx.provenance = evidence_decision_card::BlockProvenance::HostStored;
        ctx.layout_probe = Some(Arc::clone(&self.layout_probe));
        div()
            .w(px(640.0))
            .h(px(600.0))
            .child(render_genui_block(&self.block, &ctx))
    }
}

fn http_post_json(base_url: &str, token: &str, path: &str, body: &Value) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("http url");
    let mut stream = TcpStream::connect(addr).expect("connect");
    let payload = serde_json::to_vec(body).expect("serialize");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    stream.write_all(req.as_bytes()).expect("write header");
    stream.write_all(&payload).expect("write body");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_str) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let parsed = serde_json::from_str(body_str.trim()).unwrap_or(Value::Null);
    (status, parsed)
}

struct ThreadRoot {
    pane: Entity<ThreadPane>,
    width: f32,
    height: f32,
    render_seq: Arc<AtomicU64>,
}

impl Render for ThreadRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.render_seq.fetch_add(1, Ordering::SeqCst);
        div()
            .w(px(self.width))
            .h(px(self.height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(self.pane.clone())
    }
}

fn resolve_server_and_migrations() -> (PathBuf, PathBuf) {
    static SERVER_BIN: OnceLock<PathBuf> = OnceLock::new();
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .join("../../../../")
        .canonicalize()
        .expect("canonicalize repo root");
    let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "missing migrations_dir: {}",
        migrations_dir.display()
    );

    let bin = SERVER_BIN
        .get_or_init(|| {
            if let Some(explicit) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty())
            {
                let p = PathBuf::from(explicit);
                assert!(p.is_file(), "AF_DESK_SERVER_BIN missing: {}", p.display());
                return p;
            }
            let target_dir = std::env::var_os("CARGO_TARGET_DIR")
                .filter(|v| !v.is_empty())
                .map(|v| {
                    let p = PathBuf::from(v);
                    if p.is_absolute() {
                        p
                    } else {
                        repo_root.join(p)
                    }
                })
                .unwrap_or_else(|| repo_root.join("server-rs/target"));
            let manifest = repo_root.join("server-rs/Cargo.toml");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
            let status = Command::new(cargo)
                .current_dir(&repo_root)
                .args([
                    "build",
                    "--locked",
                    "--quiet",
                    "--manifest-path",
                    &manifest.display().to_string(),
                    "--target-dir",
                    &target_dir.display().to_string(),
                    "-p",
                    "af-desk-server",
                    "--bin",
                    "af-desk-server",
                ])
                .status()
                .expect("build af-desk-server");
            assert!(status.success(), "cargo build af-desk-server failed");
            let exe = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            let built = target_dir.join("debug").join(exe);
            assert!(built.is_file(), "built binary missing: {}", built.display());
            built
        })
        .clone();

    (bin, migrations_dir)
}

fn build_fake_claude_script(root: &Path) -> String {
    let r = root.display();
    let inline_result = concat!(
        "설정을 입력해 주세요.\n\n",
        "```a2ui\n",
        r#"{"kind":"form","title":"대상 입력","submitLabel":"적용 보내기","fields":[{"id":"repo","label":"저장소","placeholder":"owner/repo","required":true},{"id":"count","label":"횟수","type":"integer","value":"3"}]}"#,
        "\n```\n\n",
        "```a2ui\n",
        r#"{"kind":"toggle_group","title":"실행 옵션","toggles":[{"id":"dry_run","label":"미리보기 실행","enabled":false},{"id":"verbose","label":"상세 로그","enabled":true}]}"#,
        "\n```\n\n",
        "```a2ui\n",
        r#"{"kind":"choice_list","title":"배포 방식 선택","options":[{"id":"a","title":"점진 배포","impact":[{"text":"영향 범위가 작습니다"}]},{"id":"b","label":"일괄 배포"}]}"#,
        "\n```"
    );
    let result_json = serde_json::to_string(&json!({
        "type": "result",
        "subtype": "success",
        "session_id": "cl-g57-real-1",
        "result": inline_result,
    }))
    .expect("encode fake claude json");
    let choice_result = concat!(
        "배포 방식을 골라 주세요.\n\n",
        "```a2ui\n",
        r#"{"kind":"choice_list","title":"배포 방식 선택","options":[{"id":"a","title":"점진 배포","impact":[{"text":"고스트 근거 주장","evidence":[{"kind":"file_line","path":"src/ghost-g57.rs","line":9}]}]},{"id":"b","label":"일괄 배포"}]}"#,
        "\n```"
    );
    let choice_json = serde_json::to_string(&json!({
        "type": "result",
        "subtype": "success",
        "session_id": "cl-g57-real-1",
        "result": choice_result,
    }))
    .expect("encode fake claude choice json");
    let conv_ref_result = concat!(
        "예산 제약을 기준으로 안을 비교했습니다.\n\n",
        "```a2ui\n",
        r#"{"kind":"choice_list","title":"예산 기준안 선택","options":[{"id":"a","title":"월 5만원 상한 준수","pros":[{"text":"예산 제약 충족","evidence":[{"kind":"conversation_ref","quote":"월 5만원을 넘으면 안 돼요"}]}],"cons":[{"text":"위조된 예산 상향 주장","evidence":[{"kind":"conversation_ref","quote":"월 50만원까지 써도 돼요"}]}]},{"id":"b","title":"대안 재검토"}]}"#,
        "\n```"
    );
    let conv_ref_json = serde_json::to_string(&json!({
        "type": "result",
        "subtype": "success",
        "session_id": "cl-g57-real-1",
        "result": conv_ref_result,
    }))
    .expect("encode fake claude conv_ref json");

    format!(
        "#!/bin/sh\n\
         set -eu\n\
         COUNT_FILE=\"{r}/logs/count.txt\"\n\
         LOG_DIR=\"{r}/logs\"\n\
         case \"$*\" in\n\
           *triangulation_vote*)\n\
             printf '%s\\n' \"$@\" > \"$LOG_DIR/tri-call.log\"\n\
             CONV_REF=$(printf '%s\\n' \"$@\" | sed -n 's/.*\\(conv:verified:[^\"\\\\]*\\).*/\\1/p')\n\
             if [ -n \"$CONV_REF\" ]; then\n\
               TRI_REF=\"\\\\\\\"$CONV_REF\\\\\\\"\"\n\
             else\n\
               TRI_REF=\"\"\n\
             fi\n\
             printf '%s\\n' \"{{\\\"type\\\":\\\"result\\\",\\\"subtype\\\":\\\"success\\\",\\\"session_id\\\":\\\"cl-g57-tri-1\\\",\\\"result\\\":\\\"<triangulation_vote>{{\\\\\\\"optionId\\\\\\\":\\\\\\\"b\\\\\\\",\\\\\\\"reason\\\\\\\":\\\\\\\"교차 검토 의견\\\\\\\",\\\\\\\"evidenceRefs\\\\\\\":[$TRI_REF]}}</triangulation_vote>\\\"}}\"\n\
             exit 0\n\
             ;;\n\
         esac\n\
         N=0\n\
         if [ -f \"$COUNT_FILE\" ]; then\n\
           N=$(cat \"$COUNT_FILE\")\n\
         fi\n\
         N=$((N + 1))\n\
         printf '%s' \"$N\" > \"$COUNT_FILE\"\n\
         printf '%s\\n' \"$@\" > \"$LOG_DIR/call-$N.log\"\n\
         if [ \"$N\" = \"1\" ]; then\n\
           printf '%s\\n' '{result_json}'\n\
         elif [ \"$N\" = \"2\" ] || [ \"$N\" = \"3\" ]; then\n\
           printf '%s\\n' '{choice_json}'\n\
         elif [ \"$N\" = \"4\" ]; then\n\
           printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-g57-real-1\",\"result\":\"FORM_CONFIRMED\"}}'\n\
         elif [ \"$N\" = \"5\" ]; then\n\
           printf '%s\\n' '{conv_ref_json}'\n\
         else\n\
           printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-g57-real-1\",\"result\":\"BOT_TURN_OK\"}}'\n\
         fi\n"
    )
}

fn prepare_isolated_root() -> (PathBuf, TempDirGuard) {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-gpui-g57-real-{}-{seq}-{nanos}",
        std::process::id()
    ));
    let guard = TempDirGuard(root.clone());
    for sub in [
        "afdesk-home",
        "home/.config",
        "home/.cache",
        "home/.local/share",
        "data",
        "lock",
        "bin",
        "logs",
        "proj",
    ] {
        fs::create_dir_all(root.join(sub)).expect("create isolated dir");
    }

    let bin_dir = root.join("bin");
    for util in POSIX_UTILITY_ALLOWLIST.split_ascii_whitespace() {
        let src = ["/bin", "/usr/bin"]
            .into_iter()
            .map(|d| Path::new(d).join(util))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("missing POSIX utility '{util}'"));
        symlink(src, bin_dir.join(util)).expect("symlink POSIX utility");
    }

    let claude_bin = bin_dir.join("claude");
    fs::write(&claude_bin, build_fake_claude_script(&root)).expect("write fake claude");
    fs::set_permissions(&claude_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake claude");

    let token_file = root.join("install-token");
    fs::write(&token_file, format!("{TEST_TOKEN}\n")).expect("write token file");
    fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600)).expect("chmod token file");

    fs::write(
        root.join("data/settings.json"),
        serde_json::to_vec_pretty(&json!({
            "providers": {
                "default": "claude"
            }
        }))
        .expect("encode settings"),
    )
    .expect("write settings.json");

    (root, guard)
}

fn build_sanitized_env(root: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (k, v) in std::env::vars() {
        if ALLOWED_PASSTHROUGH_ENV_KEYS.contains(&k.as_str()) {
            env.insert(k, v);
        }
    }
    let r = root.display();
    for (k, v) in [
        ("PATH", format!("{r}/bin")),
        ("HOME", format!("{r}/home")),
        ("AFDESK_HOME", format!("{r}/afdesk-home")),
        ("AF_DESK_HOME", format!("{r}/afdesk-home")),
        ("AFDESK_DATA_DIR", format!("{r}/data")),
        ("XDG_CONFIG_HOME", format!("{r}/home/.config")),
        ("XDG_CACHE_HOME", format!("{r}/home/.cache")),
        ("XDG_DATA_HOME", format!("{r}/home/.local/share")),
        ("AFDESK_TEST", "1".to_string()),
        ("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1".to_string()),
        ("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1".to_string()),
        ("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1".to_string()),
        ("NO_PROXY", "127.0.0.1,localhost,::1".to_string()),
        ("no_proxy", "127.0.0.1,localhost,::1".to_string()),
    ] {
        env.insert(k.to_string(), v);
    }
    env
}

async fn spawn_isolated_server(root: &Path, tag: &str) -> (String, ChildGuard) {
    let (server_bin, migrations_dir) = resolve_server_and_migrations();
    let token_file = root.join("install-token");
    let stderr_path = root.join(format!("server-{tag}.stderr"));
    let stderr_file = File::create(&stderr_path).expect("create stderr file");
    let env = build_sanitized_env(root);

    let mut cmd = Command::new(&server_bin);
    cmd.env_clear()
        .envs(&env)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--version",
            "0.1.0-g57-e2e",
        ])
        .arg("--token-file")
        .arg(&token_file)
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .arg("--instance-id")
        .arg(format!("g57-e2e-{tag}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr_file));

    let spawned = cmd.spawn().expect("spawn af-desk-server");
    let mut guard = ChildGuard(Some(spawned));
    let stdout = guard
        .0
        .as_mut()
        .and_then(|c| c.stdout.take())
        .expect("capture server stdout");
    let (tx, rx) = oneshot::channel::<Result<String, String>>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut tx = Some(tx);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    if let Some(sender) = tx.take() {
                        let _ = sender.send(Err("server exited before ready".to_string()));
                    }
                    break;
                }
                Ok(_) => {
                    if tx.is_some()
                        && let Ok(v) = serde_json::from_str::<Value>(line.trim())
                        && v["ready"] == true
                        && let Some(u) = v["url"].as_str()
                        && let Some(sender) = tx.take()
                    {
                        let _ = sender.send(Ok(u.to_string()));
                    }
                }
                Err(err) => {
                    if let Some(sender) = tx.take() {
                        let _ = sender.send(Err(err.to_string()));
                    }
                    break;
                }
            }
        }
    });

    match timeout(Duration::from_secs(15), rx).await {
        Ok(Ok(Ok(url))) => (url, guard),
        other => {
            guard.shutdown();
            let err_log = fs::read_to_string(&stderr_path).unwrap_or_default();
            panic!("af-desk-server startup failed ({other:?}): {err_log}");
        }
    }
}

async fn wait_for_completed_turn(
    client: &DeskClient,
    session_id: &str,
    min_completed: usize,
) -> SessionSnapshot {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let snap = client
            .get_session_snapshot(session_id, None)
            .await
            .expect("get_session_snapshot");
        if snap.turns.iter().any(|t| t.status == TurnStatus::Failed) {
            panic!("turn failed unexpectedly: {snap:?}");
        }
        let completed_count = snap
            .turns
            .iter()
            .filter(|t| t.status == TurnStatus::Completed)
            .count();
        if completed_count >= min_completed
            && matches!(snap.session.status, desk_protocol::SessionStatus::Idle)
        {
            return snap;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {min_completed} completed turns on {session_id}: {snap:?}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn read_call_log(root: &Path, call_index: usize) -> String {
    let path = root.join(format!("logs/call-{call_index}.log"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "missing fake-claude log {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::read_to_string(&path).expect("read fake-claude call log")
}

fn core_blocks_for(
    item_id: &str,
    blocks: &[desk_protocol::InlineGenUiBlock],
) -> Option<Arc<Vec<CoreInlineBlock>>> {
    let resolved: Vec<_> = blocks
        .iter()
        .map(|entry| CoreInlineBlock::resolve(item_id, entry))
        .collect();
    (!resolved.is_empty()).then(|| Arc::new(resolved))
}

fn snapshot_to_thread_items(snap: &SessionSnapshot) -> Vec<ThreadItemView> {
    let mut views = Vec::new();
    for (idx, rec) in snap.items.iter().enumerate() {
        let id = rec
            .item
            .id()
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("item-{idx}"));
        match &rec.item {
            Item::UserMessage(msg) => views.push(ThreadItemView {
                id,
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: msg.input.text.clone(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            }),
            Item::AssistantMessage(msg) => views.push(ThreadItemView {
                id: id.clone(),
                badge: "에이전트".to_string(),
                role_kind: ThreadRoleKind::Assistant,
                body: msg.text.clone(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: core_blocks_for(&id, &msg.genui_blocks),
            }),
            _ => {}
        }
    }
    views
}

struct AsyncExitCleanup {
    server_guard: Arc<Mutex<Option<ChildGuard>>>,
    tmp_guard: Arc<Mutex<Option<TempDirGuard>>>,
    passed: bool,
}

impl Drop for AsyncExitCleanup {
    fn drop(&mut self) {
        if let Ok(mut sg) = self.server_guard.lock()
            && let Some(mut child) = sg.take()
        {
            child.shutdown();
        }
        if let Ok(mut tg) = self.tmp_guard.lock() {
            drop(tg.take());
        }
        if !self.passed {
            std::process::exit(1);
        }
    }
}

fn draw_window(any_win: AnyWindowHandle, cx: &mut App) {
    let _ = any_win.update(cx, |_, window, cx| {
        window.draw(cx).clear();
    });
}

async fn pump_draw(any_win: AnyWindowHandle, cx: &mut gpui::AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(20))
        .await;
    let _ = any_win.update(cx, |_, window, cx| {
        window.draw(cx).clear();
    });
    cx.background_executor()
        .timer(Duration::from_millis(20))
        .await;
    let _ = any_win.update(cx, |_, window, cx| {
        window.draw(cx).clear();
    });
}

fn send_text(any_win: AnyWindowHandle, text: &str, cx: &mut gpui::AsyncApp) {
    for ch in text.chars() {
        let s = ch.to_string();
        let ks = Keystroke {
            modifiers: Modifiers::default(),
            key: s.clone(),
            key_char: Some(s),
        };
        let _ = any_win.update(cx, |_, window, cx| {
            window.dispatch_keystroke(ks, cx);
        });
    }
}

fn send_key(any_win: AnyWindowHandle, key: &str, platform: bool, cx: &mut gpui::AsyncApp) {
    let ks = Keystroke {
        modifiers: Modifiers {
            platform,
            ..Modifiers::default()
        },
        key: key.to_string(),
        key_char: None,
    };
    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(ks, cx);
    });
}

fn click_probe_key(
    any_win: AnyWindowHandle,
    layout_probe: &GenUiLayoutProbe,
    click_probe: &GenUiClickProbe,
    key: &str,
    cx: &mut gpui::AsyncApp,
) {
    let bounds = *layout_probe
        .lock()
        .expect("layout probe")
        .get(key)
        .unwrap_or_else(|| panic!("missing layout bounds for {key}"));
    assert!(
        f32::from(bounds.size.width) > 0.0 && f32::from(bounds.size.height) > 0.0,
        "collapsed bounds for {key}: {bounds:?}"
    );
    let handler = click_probe
        .lock()
        .expect("click probe")
        .get(key)
        .cloned()
        .unwrap_or_else(|| panic!("missing click handler for {key}"));
    let _ = any_win.update(cx, |_, window, cx| {
        handler(window, cx);
    });
}

fn invoke_click_handler(
    any_win: AnyWindowHandle,
    click_probe: &GenUiClickProbe,
    key: &str,
    cx: &mut gpui::AsyncApp,
) {
    let handler = click_probe
        .lock()
        .expect("click probe")
        .get(key)
        .cloned()
        .unwrap_or_else(|| panic!("missing click handler for {key}"));
    let _ = any_win.update(cx, |_, window, cx| {
        handler(window, cx);
    });
}

fn main() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let (root, tmp_guard) = prepare_isolated_root();

    let (base_url_1, server_guard_1, client_1, session_id, initial_snap) = rt.block_on(async {
        let (url, guard) = spawn_isolated_server(&root, "boot1").await;
        let client = DeskClient::new(DeskConfig::new(&url, TEST_TOKEN).expect("DeskConfig"))
            .expect("DeskClient");
        let outcome = client
            .start_session_with_input(
                &StartSessionRequest {
                    provider: Some("claude".to_string()),
                    purpose: Some("g57-e2e".to_string()),
                    create_worktree: Some(false),
                    ..Default::default()
                },
                Some("옵션 폼을 보내 주세요"),
                &[],
            )
            .await
            .expect("start_session_with_input");
        let sid = match outcome {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => panic!("unexpected StartSessionOutcome: {other:?}"),
        };
        let snap = wait_for_completed_turn(&client, &sid, 1).await;
        (url, guard, client, sid, snap)
    });

    let stored_blocks: Vec<&desk_protocol::InlineGenUiBlock> = initial_snap
        .items
        .iter()
        .filter_map(|rec| match &rec.item {
            Item::AssistantMessage(msg) => Some(msg.genui_blocks.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    let stored_choice = stored_blocks
        .iter()
        .find(|entry| entry.fence_index == 2)
        .expect("server must store the decision fence as genuiBlocks[fenceIndex=2]");
    assert_eq!(stored_choice.block["kind"], "choice_list");
    assert!(
        stored_choice.a2ui.is_some(),
        "choice_list genuiBlocks entry must carry the core a2ui surface"
    );

    let server_guard_exit = Arc::new(Mutex::new(Some(server_guard_1)));
    let tmp_guard_exit = Arc::new(Mutex::new(Some(tmp_guard)));
    let root_clone = root.clone();
    let rt = Arc::new(rt);
    let rt_run = Arc::clone(&rt);

    Application::new().run(move |cx: &mut App| {
        let iso_block = parse_inline_a2ui_block(
            "b1-blk:a2ui:0",
            r#"{"kind":"form","title":"B1 체크","fields":[{"id":"repo","label":"저장소","required":true}]}"#,
        )
        .expect("b1 inline form");
        let iso_lp: GenUiLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let iso_cp: GenUiClickProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let iso_seq = Arc::new(AtomicU64::new(0));
        let iso_lp_win = Arc::clone(&iso_lp);
        let iso_cp_win = Arc::clone(&iso_cp);
        let iso_seq_win = Arc::clone(&iso_seq);
        let iso_win: AnyWindowHandle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(640.0), px(400.0)),
                    ))),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(|_| IsolatedFormRoot {
                        block: iso_block,
                        layout_probe: iso_lp_win,
                        click_probe: iso_cp_win,
                        render_seq: iso_seq_win,
                    })
                },
            )
            .expect("open isolated b1 window")
            .into();
        draw_window(iso_win, cx);
        let focus_handler = iso_cp
            .lock()
            .expect("iso_cp")
            .get("genui-form-field:b1-blk:a2ui:0:repo")
            .cloned()
            .expect("iso repo field click handler");
        let _ = iso_win.update(cx, |_, window, cx| {
            focus_handler(window, cx);
        });
        draw_window(iso_win, cx);
        let seq_idle_0 = iso_seq.load(Ordering::SeqCst);
        let _ = iso_win.update(cx, |_, window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::default(),
                    key: "f12".to_string(),
                    key_char: None,
                },
                cx,
            );
        });
        assert_eq!(
            iso_seq.load(Ordering::SeqCst),
            seq_idle_0,
            "unhandled key before typing must not trigger extra draw"
        );
        let _ = iso_win.update(cx, |_, window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::default(),
                    key: "x".to_string(),
                    key_char: Some("x".to_string()),
                },
                cx,
            );
        });
        let seq_before_f12 = iso_seq.load(Ordering::SeqCst);
        let _ = iso_win.update(cx, |_, window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::default(),
                    key: "f12".to_string(),
                    key_char: None,
                },
                cx,
            );
        });
        let seq_after_f12 = iso_seq.load(Ordering::SeqCst);
        assert!(
            seq_after_f12 > seq_before_f12,
            "replace_text_in_range must call window.refresh() so next frame draws (before={seq_before_f12}, after={seq_after_f12})"
        );
        let _ = iso_win.update(cx, |_, window, _| {
            window.remove_window();
        });
        clear_form_draft_values("b1-scope", "b1-blk:a2ui:0");

        cx.bind_keys([
            KeyBinding::new("secondary-v", ComposerPaste, Some("ThreadPane")),
            KeyBinding::new("secondary-c", ThreadCopySelection, Some("ThreadPane")),
            KeyBinding::new("secondary-x", ThreadCutSelection, Some("ThreadPane")),
            KeyBinding::new("secondary-a", ThreadSelectAll, Some("ThreadPane")),
        ]);
        let a2ui_probe: GenUiLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let a2ui_click_probe: GenUiClickProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let sent_texts: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let simulate_fail_next = Arc::new(Mutex::new(false));
        let (send_done_tx, send_done_rx) = async_channel::unbounded::<(
            u64,
            Result<(), crate::thread_pane::chat_send::SendFailure>,
        )>();

        let client_for_send = client_1.clone();
        let sid_for_send = session_id.clone();
        let sent_for_send = Arc::clone(&sent_texts);
        let fail_for_send = Arc::clone(&simulate_fail_next);
        let rt_for_send = Arc::clone(&rt_run);

        let thread_pane = cx.new(|cx| {
            let mut pane = ThreadPane::new(
                cx,
                Arc::new(move |intent| {
                    let text = intent.content.text.to_string();
                    let should_fail = {
                        let mut flag = fail_for_send.lock().expect("fail flag");
                        let val = *flag;
                        *flag = false;
                        val
                    };
                    if should_fail {
                        let _ = send_done_tx.try_send((
                            intent.id,
                            Err(crate::thread_pane::chat_send::SendFailure::Rejected(
                                "simulated send failure".to_string(),
                            )),
                        ));
                        return;
                    }
                    if let Ok(mut guard) = sent_for_send.lock() {
                        guard.push(text.clone());
                    }
                    let client = client_for_send.clone();
                    let sid = sid_for_send.clone();
                    let rt_inner = Arc::clone(&rt_for_send);
                    let done_tx = send_done_tx.clone();
                    std::thread::spawn(move || {
                        let res = rt_inner.block_on(client.send_session_message(
                            &sid,
                            &text,
                            WhenBusy::Queue,
                        ));
                        let status = res.map(|_| ()).map_err(|err| {
                            crate::thread_pane::chat_send::SendFailure::Rejected(err.to_string())
                        });
                        let _ = done_tx.try_send((intent.id, status));
                    });
                }),
                Arc::new(|| {}),
                Arc::new(|| {}),
            );
            pane.theme_mode = ThemeMode::Dark;
            pane.set_send_connection(1, Arc::from(base_url_1.as_str()));
            pane.a2ui_layout_probe = Some(Arc::clone(&a2ui_probe));
            pane.a2ui_click_probe = Some(Arc::clone(&a2ui_click_probe));
            pane.begin_session_load(&session_id);
            pane.session_status = "idle".to_string();
            pane.set_items(session_id.clone(), snapshot_to_thread_items(&initial_snap));
            pane
        });

        let pane_for_finish = thread_pane.clone();
        cx.spawn(async move |cx| {
            while let Ok((id, status)) = send_done_rx.recv().await {
                let _ = pane_for_finish.update(cx, |pane, cx| {
                    pane.finish_send(id, status, cx);
                });
            }
        })
        .detach();

        let pane_for_win = thread_pane.clone();
        let render_seq = Arc::new(AtomicU64::new(0));
        let render_seq_win = Arc::clone(&render_seq);
        let win_bounds = Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(VIEWPORT_W), px(VIEWPORT_H)),
        );
        let root_handle = match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| ThreadRoot {
                    pane: pane_for_win,
                    width: VIEWPORT_W,
                    height: VIEWPORT_H,
                    render_seq: render_seq_win,
                })
            },
        ) {
            Ok(h) => h,
            Err(err) => {
                eprintln!("FAIL: open_window: {err}");
                if let Ok(mut sg) = server_guard_exit.lock()
                    && let Some(mut child) = sg.take()
                {
                    child.shutdown();
                }
                if let Ok(mut tg) = tmp_guard_exit.lock() {
                    drop(tg.take());
                }
                std::process::exit(1);
            }
        };

        let any_win: AnyWindowHandle = root_handle.into();
        draw_window(any_win, cx);

        let server_guard_task = Arc::clone(&server_guard_exit);
        let tmp_guard_task = Arc::clone(&tmp_guard_exit);
        cx.spawn(async move |cx| {
            let mut cleanup = AsyncExitCleanup {
                server_guard: Arc::clone(&server_guard_task),
                tmp_guard: Arc::clone(&tmp_guard_task),
                passed: false,
            };
            pump_draw(any_win, cx).await;
            let initial_items = snapshot_to_thread_items(&initial_snap);
            let asst_id = initial_items
                .iter()
                .find(|it| it.role_kind == ThreadRoleKind::Assistant)
                .expect("assistant message")
                .id
                .clone();
            let form_block_id = format!("{asst_id}:a2ui:0");
            let toggle_block_id = format!("{asst_id}:a2ui:1");
            let choice_block_id = format!("{asst_id}:a2ui:2");
            let choice_pick_key = format!("genui-choice-pick:{choice_block_id}:a");
            let choice_confirm_key = format!("genui-choice-confirm:{choice_block_id}");
            assert!(
                initial_items
                    .iter()
                    .any(|it| it.genui_blocks.as_ref().is_some_and(|b| !b.is_empty())),
                "server genuiBlocks must reach the thread item"
            );
            assert!(
                a2ui_click_probe
                    .lock()
                    .expect("cp")
                    .contains_key(&choice_pick_key),
                "core choice surface must render a pickable option"
            );
            assert!(
                !a2ui_click_probe
                    .lock()
                    .expect("cp")
                    .contains_key(&choice_confirm_key),
                "confirm must stay disabled before a selection"
            );
            let repo_key = format!("genui-form-field:{form_block_id}:repo");
            let count_key = format!("genui-form-field:{form_block_id}:count");
            let submit_key = format!("genui-form-submit:{form_block_id}");
            let dry_run_key = format!("genui-toggle:{toggle_block_id}:dry_run");

            click_probe_key(any_win, &a2ui_probe, &a2ui_click_probe, &dry_run_key, cx);
            pump_draw(any_win, cx).await;
            thread_pane
                .read_with(cx, |pane, _| {
                    let saved = pane
                        .a2ui_toggle_overrides_by_session
                        .get(&session_id)
                        .and_then(|b| b.get(&toggle_block_id))
                        .and_then(|t| t.get("dry_run"))
                        .copied();
                    assert_eq!(
                        saved,
                        Some(true),
                        "toggle click must update session override"
                    );
                })
                .expect("read toggle override");

            let _ = thread_pane.update(cx, |pane, cx| {
                pane.begin_session_load("sess-other");
                pane.session_status = "idle".to_string();
                pane.set_items("sess-other".to_string(), Vec::new());
                cx.notify();
            });
            pump_draw(any_win, cx).await;
            thread_pane
                .read_with(cx, |pane, _| {
                    assert_eq!(
                        pane.a2ui_toggle_overrides_by_session
                            .get("sess-other")
                            .and_then(|b| b.get(&toggle_block_id))
                            .and_then(|t| t.get("dry_run"))
                            .copied(),
                        None
                    );
                    assert_eq!(
                        pane.a2ui_toggle_overrides_by_session
                            .get(&session_id)
                            .and_then(|b| b.get(&toggle_block_id))
                            .and_then(|t| t.get("dry_run"))
                            .copied(),
                        Some(true)
                    );
                })
                .expect("read toggle isolation");

            let _ = thread_pane.update(cx, |pane, cx| {
                pane.begin_session_load("sess-archived");
                pane.session_status = "idle".to_string();
                pane.session_archived = true;
                pane.set_items("sess-archived".to_string(), initial_items.clone());
                cx.notify();
            });
            a2ui_probe.lock().expect("lp").clear();
            a2ui_click_probe.lock().expect("cp").clear();
            pump_draw(any_win, cx).await;
            assert!(
                a2ui_probe
                    .lock()
                    .expect("lp")
                    .keys()
                    .all(|k| !k.starts_with("genui-form-field:")),
                "archived session form must render read-only without interactive field elements"
            );
            assert!(
                a2ui_click_probe.lock().expect("cp").is_empty(),
                "archived session must not register interactive form or toggle click handlers"
            );

            let _ = thread_pane.update(cx, |pane, cx| {
                pane.begin_new_task_draft(None);
                pane.begin_session_load(&session_id);
                pane.session_status = "idle".to_string();
                pane.set_items(session_id.clone(), initial_items.clone());
                pane.composer
                    .replace_text_in_range(None, "keep-composer-untouched");
                cx.notify();
            });
            pump_draw(any_win, cx).await;
            thread_pane
                .read_with(cx, |pane, _| {
                    assert_eq!(
                        pane.a2ui_toggle_overrides_by_session
                            .get(&session_id)
                            .and_then(|b| b.get(&toggle_block_id))
                            .and_then(|t| t.get("dry_run"))
                            .copied(),
                        Some(true),
                        "session toggle override must survive switch and draft"
                    );
                })
                .expect("read toggle survival");

            click_probe_key(any_win, &a2ui_probe, &a2ui_click_probe, &submit_key, cx);
            pump_draw(any_win, cx).await;
            assert!(
                sent_texts.lock().expect("sent").is_empty(),
                "required empty form must not fire on_send"
            );
            thread_pane
                .read_with(cx, |pane, _| {
                    assert!(
                        pane.error_message
                            .as_deref()
                            .is_some_and(|m| m.contains("저장소")),
                        "expected validation error for required field, got {:?}",
                        pane.error_message
                    );
                })
                .expect("read validation error");

            click_probe_key(any_win, &a2ui_probe, &a2ui_click_probe, &repo_key, cx);
            pump_draw(any_win, cx).await;
            send_text(any_win, "o", cx);
            let seq_after_o = render_seq.load(Ordering::SeqCst);
            send_text(any_win, "c", cx);
            let seq_after_c = render_seq.load(Ordering::SeqCst);
            assert!(
                seq_after_c > seq_after_o,
                "live character input must trigger window.refresh() without manual window.draw() (after_o={seq_after_o}, after_c={seq_after_c})"
            );
            send_text(any_win, "tocat/g57-repx", cx);
            send_key(any_win, "backspace", false, cx);
            send_text(any_win, "o", cx);
            pump_draw(any_win, cx).await;

            click_probe_key(any_win, &a2ui_probe, &a2ui_click_probe, &count_key, cx);
            pump_draw(any_win, cx).await;
            let _ = cx.update(|cx| {
                cx.write_to_clipboard(ClipboardItem::new_string("42".to_string()));
            });
            send_key(any_win, "a", true, cx);
            send_key(any_win, "v", true, cx);
            let _ = cx.update(|cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
            });
            send_key(any_win, "a", true, cx);
            send_key(any_win, "c", true, cx);
            let copied_val = cx
                .update(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
                .expect("read clipboard after Cmd+C");
            assert_eq!(copied_val.as_deref(), Some("42"));
            send_key(any_win, "a", true, cx);
            send_key(any_win, "x", true, cx);
            let cut_val = cx
                .update(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
                .expect("read clipboard after Cmd+X");
            assert_eq!(cut_val.as_deref(), Some("42"));
            send_text(any_win, "7", cx);
            pump_draw(any_win, cx).await;
            thread_pane
                .read_with(cx, |pane, _| {
                    assert_eq!(
                        pane.composer.text(),
                        "keep-composer-untouched",
                        "ThreadPane Cmd+A/C/X/V shortcuts must not hijack or mutate main composer"
                    );
                })
                .expect("read composer preserved");

            *simulate_fail_next.lock().expect("fail lock") = true;
            click_probe_key(any_win, &a2ui_probe, &a2ui_click_probe, &submit_key, cx);
            pump_draw(any_win, cx).await;
            pump_draw(any_win, cx).await;
            let preserved_draft = get_form_draft_values(&session_id, &form_block_id);
            assert_eq!(
                preserved_draft.get("repo").map(String::as_str),
                Some("octocat/g57-repo"),
                "failed send must preserve edited form draft for retry"
            );
            assert_eq!(
                preserved_draft.get("count").map(String::as_str),
                Some("7")
            );
            assert!(
                a2ui_click_probe
                    .lock()
                    .expect("cp")
                    .contains_key(&submit_key),
                "form submit button must re-appear after send failure"
            );

            click_probe_key(any_win, &a2ui_probe, &a2ui_click_probe, &submit_key, cx);
            pump_draw(any_win, cx).await;
            pump_draw(any_win, cx).await;
            assert!(
                get_form_draft_values(&session_id, &form_block_id).is_empty(),
                "successful form send must clear form draft store"
            );

            let sent_now = sent_texts.lock().expect("sent").clone();
            assert_eq!(sent_now.len(), 1, "expected 1 form submit: {sent_now:?}");
            assert!(
                sent_now[0].contains("저장소: octocat/g57-repo") && sent_now[0].contains("횟수: 7"),
                "unexpected submitted payload: {:?}",
                sent_now[0]
            );

            let snap_after_submit =
                rt_run.block_on(wait_for_completed_turn(&client_1, &session_id, 2));
            assert!(
                snap_after_submit.items.iter().any(|rec| matches!(
                    &rec.item,
                    Item::UserMessage(u)
                        if u.input.text.contains("저장소: octocat/g57-repo")
                            && u.input.text.contains("횟수: 7")
                )),
                "submitted form user message missing from server snapshot"
            );
            let call2 = read_call_log(&root_clone, 2);
            assert!(
                call2.contains("octocat/g57-repo") && call2.contains("7"),
                "fake-claude turn 2 did not receive edited form values: {call2}"
            );

            let mut snap_cur = snap_after_submit;
            for (turn_no, pick_id, display) in
                [(3usize, "a", "점진 배포"), (4usize, "b", "일괄 배포")]
            {
                let items = snapshot_to_thread_items(&snap_cur);
                let asst_id = items
                    .iter()
                    .rev()
                    .find(|it| it.role_kind == ThreadRoleKind::Assistant)
                    .expect("assistant item")
                    .id
                    .clone();
                let block_id = format!("{asst_id}:a2ui:0");
                let last_msg = snap_cur
                    .items
                    .iter()
                    .rev()
                    .find_map(|rec| match &rec.item {
                        Item::AssistantMessage(msg) => Some(msg),
                        _ => None,
                    })
                    .expect("assistant message");
                let stored = last_msg
                    .genui_blocks
                    .iter()
                    .find(|entry| entry.fence_index == 0)
                    .expect("server must store the choice fence");
                let stored_unverified = stored.block["content"]
                    .get("unverified")
                    .or_else(|| stored.block.get("unverified"))
                    .and_then(Value::as_array)
                    .unwrap_or_else(|| {
                        panic!("server must store the unverified claim: {}", stored.block)
                    });
                assert!(
                    stored_unverified.iter().any(|item| item["code"] == "file_not_found"
                        && item["text"] == "고스트 근거 주장"),
                    "missing file_line must be stored as file_not_found: {stored_unverified:?}"
                );
                let surface = stored
                    .choice_surface(&block_id)
                    .expect("core choice surface");
                let heading = surface.node("unv_head").expect("unv_head node");
                assert_eq!(
                    surface.text(heading, &surface.data_model(None)),
                    "[미확인]"
                );
                let block = stored.to_genui_block(&block_id).expect("stored block");
                let labels = evidence_decision_card::build_genui_option_labels(&block.options());
                let rows: Vec<String> = block
                    .decision_evidence()
                    .unverified
                    .iter()
                    .filter_map(|item| evidence_decision_card::format_unverified_row(item, &labels))
                    .map(|row| row.text)
                    .collect();
                assert!(
                    rows.iter()
                        .any(|t| t.contains("고스트 근거 주장") && t.ends_with("(파일 없음)")),
                    "unverified row must render the missing file claim: {rows:?}"
                );

                let _ = thread_pane.update(cx, |pane, cx| {
                    pane.begin_session_load(&session_id);
                    pane.session_status = "idle".to_string();
                    pane.set_items(session_id.clone(), items.clone());
                    cx.notify();
                });
                a2ui_probe.lock().expect("lp").clear();
                a2ui_click_probe.lock().expect("cp").clear();
                pump_draw(any_win, cx).await;
                let unverified_key = format!("genui-unverified-heading:{block_id}");
                let heading_bounds = a2ui_probe
                    .lock()
                    .expect("lp")
                    .get(&unverified_key)
                    .copied()
                    .unwrap_or_else(|| {
                        panic!("[미확인] heading must be laid out: {unverified_key}")
                    });
                assert!(
                    heading_bounds.size.width > px(0.0) && heading_bounds.size.height > px(0.0),
                    "[미확인] heading must have a rendered size: {heading_bounds:?}"
                );
                let host_notice_key = evidence_decision_card::evidence_notice_probe_key(
                    &block_id,
                    evidence_decision_card::BlockProvenance::HostStored,
                );
                let old_notice_key = evidence_decision_card::evidence_notice_probe_key(
                    &block_id,
                    evidence_decision_card::BlockProvenance::ClientParsed,
                );
                {
                    let probe = a2ui_probe.lock().expect("lp");
                    let notice_bounds = probe.get(&host_notice_key).unwrap_or_else(|| {
                        panic!(
                            "host provenance notice must be laid out: {host_notice_key} in {:?}",
                            probe.keys().collect::<Vec<_>>()
                        )
                    });
                    assert!(
                        notice_bounds.size.width > px(0.0) && notice_bounds.size.height > px(0.0),
                        "host provenance notice must have a rendered size: {notice_bounds:?}"
                    );
                    assert!(
                        !probe.contains_key(&old_notice_key),
                        "host-stored block must not render the client-parsed notice"
                    );
                }
                let pick_key = format!("genui-choice-pick:{block_id}:{pick_id}");
                let confirm_key = format!("genui-choice-confirm:{block_id}");
                assert!(
                    a2ui_click_probe
                        .lock()
                        .expect("cp")
                        .contains_key(&pick_key),
                    "option {pick_id} must be pickable"
                );
                assert!(
                    !a2ui_click_probe
                        .lock()
                        .expect("cp")
                        .contains_key(&confirm_key),
                    "confirm must stay disabled before a pick"
                );
                let sent_before = sent_texts.lock().expect("sent").len();
                invoke_click_handler(any_win, &a2ui_click_probe, &pick_key, cx);
                pump_draw(any_win, cx).await;
                assert!(
                    a2ui_click_probe
                        .lock()
                        .expect("cp")
                        .contains_key(&confirm_key),
                    "confirm must enable after picking {pick_id}"
                );
                assert_eq!(
                    sent_texts.lock().expect("sent").len(),
                    sent_before,
                    "picking an option must not send"
                );
                invoke_click_handler(any_win, &a2ui_click_probe, &confirm_key, cx);
                pump_draw(any_win, cx).await;
                pump_draw(any_win, cx).await;
                assert_eq!(
                    sent_texts.lock().expect("sent").last().map(String::as_str),
                    Some(display),
                    "confirm must send the option display name"
                );
                snap_cur = rt_run.block_on(wait_for_completed_turn(&client_1, &session_id, turn_no));
                let last_user = snap_cur
                    .items
                    .iter()
                    .rev()
                    .find_map(|rec| match &rec.item {
                        Item::UserMessage(u) => Some(u.input.text.clone()),
                        _ => None,
                    })
                    .expect("user message");
                assert_eq!(
                    last_user, display,
                    "server snapshot's next user message must equal the option display name"
                );
            }

            let conv_user_text = "이번 분기 예산은 월 5만원을 넘으면 안 돼요";
            rt_run
                .block_on(client_1.send_session_message(
                    &session_id,
                    conv_user_text,
                    WhenBusy::Queue,
                ))
                .expect("send conversation_ref owner message");
            let snap_conv = rt_run.block_on(wait_for_completed_turn(&client_1, &session_id, 5));
            let call5 = read_call_log(&root_clone, 5);
            assert!(
                call5.contains(conv_user_text),
                "fake-claude turn 5 did not receive owner constraint: {call5}"
            );
            let owner_user_item_id = snap_conv
                .items
                .iter()
                .rev()
                .find_map(|rec| match &rec.item {
                    Item::UserMessage(u) if u.input.text.contains(conv_user_text) => {
                        Some(u.id.clone())
                    }
                    _ => None,
                })
                .expect("owner UserMessage item id");
            let conv_items = snapshot_to_thread_items(&snap_conv);
            let conv_asst_id = conv_items
                .iter()
                .rev()
                .find(|it| it.role_kind == ThreadRoleKind::Assistant)
                .expect("conv_ref assistant item")
                .id
                .clone();
            let conv_block_id = format!("{conv_asst_id}:a2ui:0");
            let conv_last_msg = snap_conv
                .items
                .iter()
                .rev()
                .find_map(|rec| match &rec.item {
                    Item::AssistantMessage(msg) => Some(msg),
                    _ => None,
                })
                .expect("conv_ref assistant message");
            let conv_stored = conv_last_msg
                .genui_blocks
                .iter()
                .find(|entry| entry.fence_index == 0)
                .expect("server must store the conversation_ref choice fence");
            let conv_content = conv_stored.block.get("content").unwrap_or(&conv_stored.block);
            let valid_ev = &conv_content["options"][0]["pros"][0]["evidence"][0];
            assert_eq!(valid_ev["kind"], "conversation_ref");
            assert_eq!(valid_ev["quote"], "월 5만원을 넘으면 안 돼요");
            assert_eq!(
                valid_ev["messageId"].as_str(),
                Some(owner_user_item_id.as_str()),
                "host must populate messageId from owner UserMessage item id: {valid_ev}"
            );
            assert!(
                conv_content["options"][0]["cons"]
                    .as_array()
                    .is_none_or(|a| a.is_empty()),
                "forged conversation_ref claim must be removed from option cons: {}",
                conv_stored.block
            );
            let conv_stored_unverified = conv_content
                .get("unverified")
                .and_then(Value::as_array)
                .unwrap_or_else(|| {
                    panic!(
                        "server must store forged claim under unverified: {}",
                        conv_stored.block
                    )
                });
            assert!(
                conv_stored_unverified.iter().any(|item| {
                    item["code"] == "quote_not_found" && item["text"] == "위조된 예산 상향 주장"
                }),
                "forged quote must be in unverified with code quote_not_found: {conv_stored_unverified:?}"
            );
            assert!(
                conv_stored.a2ui.is_some(),
                "conversation_ref choice_list must carry core a2ui surface"
            );
            let conv_surface = conv_stored
                .choice_surface(&conv_block_id)
                .expect("core choice surface for conversation_ref");
            let conv_unv_head = conv_surface.node("unv_head").expect("unv_head node");
            assert_eq!(
                conv_surface.text(conv_unv_head, &conv_surface.data_model(None)),
                "[미확인]"
            );

            let conv_block = conv_stored
                .to_genui_block(&conv_block_id)
                .expect("conv_ref stored GenUiBlock");
            let conv_labels =
                evidence_decision_card::build_genui_option_labels(&conv_block.options());
            let pros_claims = evidence_decision_card::format_claims(&conv_block.options()[0].pros);
            assert_eq!(pros_claims.len(), 1, "pros claims: {pros_claims:?}");
            assert_eq!(pros_claims[0].evidence.len(), 1);
            assert_eq!(pros_claims[0].evidence[0].kind_label, "대화");
            assert_eq!(
                pros_claims[0].evidence[0].primary_line,
                "“월 5만원을 넘으면 안 돼요”"
            );
            let conv_unv_rows: Vec<String> = conv_block
                .decision_evidence()
                .unverified
                .iter()
                .filter_map(|item| {
                    evidence_decision_card::format_unverified_row(item, &conv_labels)
                })
                .map(|row| row.text)
                .collect();
            assert!(
                conv_unv_rows
                    .iter()
                    .any(|t| t.contains("위조된 예산 상향 주장") && t.ends_with("(대화에 없음)")),
                "forged conversation_ref row must contain (대화에 없음): {conv_unv_rows:?}"
            );

            let _ = thread_pane.update(cx, |pane, cx| {
                pane.begin_session_load(&session_id);
                pane.session_status = "idle".to_string();
                pane.set_items(session_id.clone(), conv_items.clone());
                cx.notify();
            });
            a2ui_probe.lock().expect("lp").clear();
            a2ui_click_probe.lock().expect("cp").clear();
            pump_draw(any_win, cx).await;
            let conv_block_key = format!("genui-block:{conv_block_id}");
            let conv_unv_key = format!("genui-unverified-heading:{conv_block_id}");
            let conv_host_notice_key = evidence_decision_card::evidence_notice_probe_key(
                &conv_block_id,
                evidence_decision_card::BlockProvenance::HostStored,
            );
            let conv_client_notice_key = evidence_decision_card::evidence_notice_probe_key(
                &conv_block_id,
                evidence_decision_card::BlockProvenance::ClientParsed,
            );
            {
                let probe = a2ui_probe.lock().expect("lp");
                for required_key in [&conv_block_key, &conv_unv_key, &conv_host_notice_key] {
                    let bounds = probe.get(required_key).unwrap_or_else(|| {
                        panic!(
                            "missing layout probe {required_key} in {:?}",
                            probe.keys().collect::<Vec<_>>()
                        )
                    });
                    assert!(
                        bounds.size.width > px(0.0) && bounds.size.height > px(0.0),
                        "zero-size bounds for {required_key}: {bounds:?}"
                    );
                }
                assert!(
                    !probe.contains_key(&conv_client_notice_key),
                    "core-stored conversation_ref block must not use client-parsed notice"
                );
            }

            let (acc_st, acc_body) = http_post_json(
                &base_url_1,
                TEST_TOKEN,
                "/api/provider-accounts",
                &json!({
                    "id": "acc-g57-claude",
                    "providerKind": "claude",
                    "label": "G57 Claude",
                    "authMode": "subscription_cli",
                    "defaultModel": "claude-sonnet-4-5"
                }),
            );
            assert_eq!(acc_st, 201, "{acc_body}");

            let (bot_conv_id, bot_user_msg_id, tri_res, tri_block) = rt_run.block_on(async {
                let tri_bot = client_1
                    .create_bot(&CreateBotRequest {
                        slug: "g57-convref-tri-bot".to_string(),
                        display_name: "G57 비교 봇".to_string(),
                        kind: "specialist".to_string(),
                        role: "ops".to_string(),
                        autonomy_level: 2,
                        write_mode: Some("workspace_write".to_string()),
                        ..Default::default()
                    })
                    .await
                    .expect("create tri bot");
                client_1
                    .send_bot_message(&tri_bot.bot_id, conv_user_text, None)
                    .await
                    .expect("send bot message");
                let page = timeout(Duration::from_secs(15), async {
                    loop {
                        let page = client_1
                            .list_bot_messages_page(&tri_bot.bot_id, None, None, 40)
                            .await
                            .expect("list_bot_messages_page");
                        if page.messages.iter().any(|m| m.role == "user")
                            && page.messages.iter().any(|m| m.role == "assistant")
                        {
                            return page;
                        }
                        tokio::time::sleep(Duration::from_millis(30)).await;
                    }
                })
                .await
                .expect("wait bot conversation turn");
                let conv_id = page.conversation_id.clone().expect("bot conversationId");
                let user_msg_id = page
                    .messages
                    .iter()
                    .find(|m| m.role == "user" && m.content.contains(conv_user_text))
                    .expect("bot user message")
                    .message_id
                    .clone();
                let (genui_st, genui_body) = http_post_json(
                    &base_url_1,
                    TEST_TOKEN,
                    &format!("/api/bots/{}/genui", tri_bot.bot_id),
                    &json!({
                        "blockId": "g57-tri-convref-blk",
                        "conversationId": conv_id,
                        "kind": "choice_list",
                        "title": "예산 기준안 비교",
                        "content": {
                            "options": [
                                {
                                    "id": "a",
                                    "title": "월 5만원 상한 준수",
                                    "pros": [{
                                        "text": "사용자 예산 제약 충족",
                                        "evidence": [{
                                            "kind": "conversation_ref",
                                            "quote": "월 5만원을 넘으면 안 돼요"
                                        }]
                                    }]
                                },
                                {
                                    "id": "b",
                                    "title": "추가 검토"
                                }
                            ],
                            "recommendation": {
                                "optionId": "a",
                                "reason": "예산 상한 준수",
                                "evidence": [{
                                    "kind": "conversation_ref",
                                    "quote": "월 5만원을 넘으면 안 돼요"
                                }]
                            }
                        }
                    }),
                );
                assert_eq!(genui_st, 201, "{genui_body}");
                assert_eq!(
                    genui_body["content"]["recommendation"]["evidence"][0]["messageId"].as_str(),
                    Some(user_msg_id.as_str()),
                    "bot genui POST must populate recommendation conversation_ref messageId: {genui_body}"
                );
                let tri_res = client_1
                    .triangulate_bot_genui(&tri_bot.bot_id, "g57-tri-convref-blk")
                    .await
                    .expect("triangulate_bot_genui");
                let blocks = client_1
                    .list_bot_genui(&tri_bot.bot_id)
                    .await
                    .expect("list_bot_genui");
                let block = blocks
                    .into_iter()
                    .find(|b| b.block_id == "g57-tri-convref-blk")
                    .expect("triangulated bot genui block");
                (conv_id, user_msg_id, tri_res, block)
            });

            let server_tri = tri_res
                .triangulation
                .as_ref()
                .expect("server triangulation result");
            assert_eq!(server_tri.outcome, "split", "{server_tri:?}");
            let expected_raw_conv_ref = format!("conv:verified:{bot_user_msg_id}");
            assert!(
                server_tri
                    .votes
                    .iter()
                    .all(|v| v.evidence_refs.contains(&expected_raw_conv_ref)),
                "real server triangulation votes must contain {expected_raw_conv_ref} (conv={bot_conv_id}): {server_tri:?}"
            );

            let tri_labels =
                evidence_decision_card::build_genui_option_labels(&tri_block.options());
            let tri_ev = tri_block.decision_evidence();
            let tri_view = evidence_decision_card::build_triangulation_view(&tri_ev, &tri_labels)
                .expect("triangulation view");
            assert_eq!(tri_view.outcome, TriangulationOutcome::Split);
            assert_eq!(tri_view.votes.len(), 2, "{tri_view:?}");
            for vote in &tri_view.votes {
                assert!(
                    vote.evidence_refs
                        .iter()
                        .any(|r| r.text == "대화 인용" && !r.is_diff),
                    "conv: vote ref must render as 대화 인용 without diff flag: {vote:?}"
                );
                assert!(
                    vote.evidence_refs
                        .iter()
                        .all(|r| !r.text.contains("conv:") && !r.text.contains(&bot_user_msg_id)),
                    "raw conv: ref or messageId must never appear in rendered view: {vote:?}"
                );
            }
            assert!(
                evidence_decision_card::render_triangulation_section(
                    &tri_ev,
                    &tri_labels,
                    crate::theme::ThemePalette::for_mode(ThemeMode::Dark),
                )
                .is_some()
            );

            let tri_probe: GenUiLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let tri_probe_win = Arc::clone(&tri_probe);
            let tri_win: AnyWindowHandle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.0), px(0.0)),
                            size(px(640.0), px(600.0)),
                        ))),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |_, cx| {
                        cx.new(|_| IsolatedDecisionBlockRoot {
                            block: tri_block,
                            layout_probe: tri_probe_win,
                        })
                    },
                )
                .expect("open triangulated bot genui window")
                .into();
            pump_draw(tri_win, cx).await;
            let tri_block_key = "genui-block:g57-tri-convref-blk";
            let tri_notice_key = evidence_decision_card::evidence_notice_probe_key(
                "g57-tri-convref-blk",
                evidence_decision_card::BlockProvenance::HostStored,
            );
            {
                let probe = tri_probe.lock().expect("tri_probe");
                for required_key in [tri_block_key, tri_notice_key.as_str()] {
                    let bounds = probe.get(required_key).unwrap_or_else(|| {
                        panic!(
                            "missing triangulated layout probe {required_key} in {:?}",
                            probe.keys().collect::<Vec<_>>()
                        )
                    });
                    assert!(
                        bounds.size.width > px(0.0) && bounds.size.height > px(0.0),
                        "zero-size bounds for {required_key}: {bounds:?}"
                    );
                }
            }
            let _ = tri_win.update(cx, |_, window, _| {
                window.remove_window();
            });

            if let Ok(mut sg) = server_guard_task.lock()
                && let Some(mut child) = sg.take()
            {
                child.shutdown();
            }

            let (base_url_2, server_guard_2) =
                rt_run.block_on(spawn_isolated_server(&root_clone, "boot2"));
            if let Ok(mut sg) = server_guard_task.lock() {
                *sg = Some(server_guard_2);
            }

            let client_2 = DeskClient::new(DeskConfig::new(&base_url_2, TEST_TOKEN).expect("cfg2"))
                .expect("client2");
            let reloaded_snap = rt_run.block_on(wait_for_completed_turn(&client_2, &session_id, 2));
            let reloaded_items = snapshot_to_thread_items(&reloaded_snap);
            assert!(
                reloaded_items
                    .iter()
                    .any(|it| it.role_kind == ThreadRoleKind::User
                        && it.body.contains("저장소: octocat/g57-repo")
                        && it.body.contains("횟수: 7")),
                "reloaded snapshot missing persisted form submission"
            );

            let reloaded_probe: GenUiLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let reloaded_pane = cx
                .new(|cx| {
                    let mut pane =
                        ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
                    pane.theme_mode = ThemeMode::Dark;
                    pane.set_send_connection(2, Arc::from(base_url_2.as_str()));
                    pane.a2ui_layout_probe = Some(Arc::clone(&reloaded_probe));
                    pane.begin_session_load(&session_id);
                    pane.session_status = "idle".to_string();
                    pane.set_items(session_id.clone(), reloaded_items);
                    pane
                })
                .expect("new reloaded_pane");
            let _ = root_handle.update(cx, |root, _, cx| {
                root.pane = reloaded_pane.clone();
                cx.notify();
            });
            pump_draw(any_win, cx).await;
            assert!(
                reloaded_probe
                    .lock()
                    .expect("reloaded probe")
                    .get(&format!("genui-form-submit:{form_block_id}"))
                    .is_none(),
                "submitted form must collapse after reload with later user message"
            );

            cleanup.passed = true;
            drop(cleanup);
            println!("genui_thread_g57_real_server: PASSED");
            std::process::exit(0);
        })
        .detach();
    });
}
