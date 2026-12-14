use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, ProjectRemoveBlocker, ProjectRemoveErrorCode, ProviderRegistry,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::time::timeout;

use crate::genui_view::{
    GenUiCallbacks, GenUiLayoutProbe, GenUiRenderContext, parse_inline_a2ui_block,
    render_genui_block,
};
use crate::new_session_modal::{NewSessionModal, ProjectOption};
use crate::theme::{SPACE_SCALE, ThemeMode, ThemePalette, space};
use crate::ui_components::home_project_request::{
    HomeProjectRequestUiState, HomeProjectTarget, render_home_project_request_card,
    render_home_target_bar,
};
use crate::ui_components::{
    UserMessageBubbleStyle, render_bot_model_badge, render_delete_blocker_banner,
    render_modal_scrim, render_user_message_bubble,
};

const TEST_TOKEN: &str = "ds3-spacing-real-server-token-0123456789abcdef0123456789abcdef";
const ALLOWED_PASSTHROUGH_ENV_KEYS: [&str; 3] = ["TMPDIR", "LANG", "LC_ALL"];
const VIEWPORTS: [(f32, f32); 2] = [(900.0, 640.0), (1280.0, 800.0)];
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

struct Ds3AuditRoot {
    project_id: String,
    project_name: String,
    providers: Vec<String>,
    registry: ProviderRegistry,
    server_slot: Arc<Mutex<Option<ChildGuard>>>,
    tmp_slot: Arc<Mutex<Option<TempDirGuard>>>,
}

impl Render for Ds3AuditRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let project_id = self.project_id.clone();
        let project_name = self.project_name.clone();
        let providers = self.providers.clone();
        let live_registry = self.registry.clone();
        let server_slot = Arc::clone(&self.server_slot);
        let tmp_slot = Arc::clone(&self.tmp_slot);

        canvas(
            move |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    run_surface_layout_checks(
                        window,
                        cx,
                        &project_id,
                        &project_name,
                        &providers,
                        &live_registry,
                    )
                }));
                if let Some(mut guard) = server_slot.lock().expect("server slot").take() {
                    guard.shutdown();
                }
                let _ = tmp_slot.lock().expect("tmp slot").take();
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!(
                            "PASSED ds3_spacing_real_server_journey live_project_id={} themes=dark,light viewports=900x640,1280x800 surfaces=genui_view,new_session_modal,ui_components,home_project_request",
                            project_id
                        );
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for failure in &failures {
                            eprintln!("FAIL: {failure}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during ds3_spacing_real_server_journey");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn prepare_isolated_root() -> (PathBuf, TempDirGuard) {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-ds3-spacing-e2e-{}-{nanos}-{seq}",
        std::process::id()
    ));
    for sub in ["home", "afdesk-home", "data", "lock", "project-repo/.git"] {
        fs::create_dir_all(root.join(sub)).expect("create isolated subdir");
    }
    let token_path = root.join("install-token");
    fs::write(&token_path, TEST_TOKEN).expect("write install-token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600));
    }
    (root.clone(), TempDirGuard(root))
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
            let exe = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            let existing = target_dir.join("debug").join(&exe);
            if existing.is_file() {
                return existing;
            }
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
            let built = target_dir.join("debug").join(exe);
            assert!(built.is_file(), "built binary missing: {}", built.display());
            built
        })
        .clone();

    (bin, migrations_dir)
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
        ("PATH", "/usr/bin:/bin".to_string()),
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

async fn spawn_isolated_server(root: &Path) -> (String, ChildGuard) {
    let (server_bin, migrations_dir) = resolve_server_and_migrations();
    let token_file = root.join("install-token");
    let stderr_path = root.join("server-ds3.stderr");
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
            "0.1.0-ds3-e2e",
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
        .arg("ds3-spacing-e2e")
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

fn measure_first_child(
    window: &mut Window,
    cx: &mut App,
    width: f32,
    height: f32,
    elem: impl IntoElement,
) -> Bounds<Pixels> {
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let cap = Rc::clone(&slot);
    let mut root = div()
        .w(px(width))
        .h(px(height))
        .relative()
        .child(elem)
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *cap.borrow_mut() = Some(first);
            }
        })
        .into_any_element();
    let available = size(
        AvailableSpace::Definite(px(width)),
        AvailableSpace::Definite(px(height)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);
    slot.borrow().expect("child bounds captured")
}

fn assert_spacing_scale_invariants() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let spacing_json_path = manifest_dir
        .join("../../../../design/tokens/spacing.json")
        .canonicalize()
        .expect("canonicalize design/tokens/spacing.json");
    let raw = fs::read_to_string(&spacing_json_path).expect("read design/tokens/spacing.json");
    let parsed: Value = serde_json::from_str(&raw).expect("parse design/tokens/spacing.json");
    assert_eq!(parsed["schema"], "agentflow.design.spacing.v1");
    let tokens = parsed["tokens"]
        .as_array()
        .expect("spacing.json tokens array");
    assert_eq!(tokens.len(), SPACE_SCALE.len());
    let expected: Vec<f32> = tokens
        .iter()
        .map(|entry| entry["px"].as_f64().expect("token px") as f32)
        .collect();
    assert_eq!(expected.as_slice(), &SPACE_SCALE);
    assert_eq!(space::S0_5U, 2.0);
    assert_eq!(space::S1U, 4.0);
    assert_eq!(space::S1_5U, 6.0);
    assert_eq!(space::S2U, 8.0);
    assert_eq!(space::S2_5U, 10.0);
    assert_eq!(space::S3U, 12.0);
    assert_eq!(space::S3_5U, 14.0);
    assert_eq!(space::S4U, 16.0);
    assert_eq!(space::S6U, 24.0);
}

fn assert_surface_fit(
    label: &str,
    bounds: Bounds<Pixels>,
    max_w: f32,
    max_h: f32,
    failures: &mut Vec<String>,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let left = f32::from(bounds.left());
    let right = f32::from(bounds.right());
    let bottom = f32::from(bounds.bottom());
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        failures.push(format!("{label}: invalid size w={w:.1} h={h:.1}"));
    }
    if left < -0.5 || right > max_w + 0.5 || bottom > max_h + 0.5 {
        failures.push(format!(
            "{label}: overflow left={left:.1} right={right:.1}/{max_w:.1} bottom={bottom:.1}/{max_h:.1}"
        ));
    }
}

fn run_surface_layout_checks(
    window: &mut Window,
    cx: &mut App,
    project_id: &str,
    project_name: &str,
    providers: &[String],
    live_registry: &ProviderRegistry,
) -> Vec<String> {
    let mut failures: Vec<String> = Vec::new();
    let choice_block = parse_inline_a2ui_block(
        "ds3-choice-1",
        r#"{"kind":"choice_list","title":"DS3 배포 방식 선택","subtitle":"라이브 서버 프로젝트 기준 옵션 비교","options":[{"id":"a","title":"점진 배포","impact":[{"text":"영향 범위가 작습니다"}]},{"id":"b","title":"일괄 배포"}]}"#,
    )
    .expect("parse choice block");
    let form_block = parse_inline_a2ui_block(
        "ds3-form-1",
        r#"{"kind":"form","title":"실행 파라미터 입력","submitLabel":"적용 보내기","fields":[{"id":"repo","label":"대상 저장소","placeholder":"owner/repo","required":true},{"id":"count","label":"반복 횟수","type":"integer","value":"2"}]}"#,
    )
    .expect("parse form block");
    let toggles_block = parse_inline_a2ui_block(
        "ds3-toggles-1",
        r#"{"kind":"toggle_group","title":"실행 옵션","subtitle":"첫 번째 안내 줄\n두 번째 안내 줄","toggles":[{"id":"dry_run","label":"미리보기 실행","enabled":false},{"id":"strict","label":"엄격 검증","enabled":true}]}"#,
    )
    .expect("parse toggle block");

    for (mode, mode_label) in [(ThemeMode::Dark, "dark"), (ThemeMode::Light, "light")] {
        let palette = ThemePalette::for_mode(mode);
        let modal = cx.new(|cx| {
            let mut m = NewSessionModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
            m.theme_mode = mode;
            m.state.set_registry(live_registry.clone());
            m.state.sync_options(
                vec![ProjectOption {
                    id: project_id.to_string(),
                    name: project_name.to_string(),
                }],
                providers.to_vec(),
            );
            m.state
                .composer
                .replace_text_in_range(None, "DS3 라이브 프로젝트 새 대화 초안");
            m
        });

        let targets = vec![HomeProjectTarget {
            project_id: project_id.to_string(),
            project_name: project_name.to_string(),
            target_epoch: Some("epoch-1".to_string()),
        }];
        let delivered_state = HomeProjectRequestUiState::Delivered {
            binding_id: "bind-ds3-1".to_string(),
            project_id: project_id.to_string(),
            project_name: project_name.to_string(),
            session_id: "sess-ds3-1".to_string(),
            content: "DS3 홈 직접 요청 상태 카드 검증".to_string(),
        };
        let blocker = ProjectRemoveBlocker {
            error_code: Some(ProjectRemoveErrorCode::PendingCleanup),
            message: "활성 세션이 있어 즉시 삭제할 수 없습니다.".to_string(),
            path: Some(format!("/projects/{project_id}")),
            can_force_cleanup: true,
        };

        for &(win_w, win_h) in &VIEWPORTS {
            let callbacks = GenUiCallbacks::default();
            let card_w = (win_w - space::S6U * 2.0).min(680.0);
            for (block_name, block) in [
                ("choice", &choice_block),
                ("form", &form_block),
                ("toggles", &toggles_block),
            ] {
                let layout_probe: GenUiLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
                let mut render_ctx = GenUiRenderContext::new(project_name, palette, &callbacks);
                render_ctx.scope_key = Some("ds3-live-scope");
                render_ctx.layout_probe = Some(Arc::clone(&layout_probe));
                let b = measure_first_child(
                    window,
                    cx,
                    card_w,
                    win_h,
                    div()
                        .w(px(card_w))
                        .child(render_genui_block(block, &render_ctx)),
                );
                assert_surface_fit(
                    &format!("genui_view:{block_name}[{mode_label}]@{win_w}x{win_h}"),
                    b,
                    card_w,
                    win_h,
                    &mut failures,
                );
            }

            let modal_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let modal_cap = Rc::clone(&modal_slot);
            let scrim = render_modal_scrim(palette, modal.clone()).on_children_prepainted(
                move |children, _, _| {
                    if let Some(first) = children.first().copied() {
                        *modal_cap.borrow_mut() = Some(first);
                    }
                },
            );
            let _ = measure_first_child(window, cx, win_w, win_h, scrim);
            let modal_bounds = modal_slot
                .borrow()
                .expect("new_session_modal bounds captured");
            assert_surface_fit(
                &format!("new_session_modal[{mode_label}]@{win_w}x{win_h}"),
                modal_bounds,
                win_w,
                win_h,
                &mut failures,
            );

            let bubble_bounds = measure_first_child(
                window,
                cx,
                card_w,
                win_h,
                render_user_message_bubble(
                    UserMessageBubbleStyle::THREAD,
                    palette,
                    div().child(format!(
                        "{project_name}에서 DS3 여백 토큰 실측을 확인합니다."
                    )),
                ),
            );
            assert_surface_fit(
                &format!("ui_components:bubble[{mode_label}]@{win_w}x{win_h}"),
                bubble_bounds,
                card_w,
                win_h,
                &mut failures,
            );

            let badge_bounds = measure_first_child(
                window,
                cx,
                card_w,
                win_h,
                render_bot_model_badge(
                    providers.first().map(String::as_str).unwrap_or("claude"),
                    palette,
                ),
            );
            assert_surface_fit(
                &format!("ui_components:badge[{mode_label}]@{win_w}x{win_h}"),
                badge_bounds,
                card_w,
                win_h,
                &mut failures,
            );

            let blocker_bounds = measure_first_child(
                window,
                cx,
                card_w,
                win_h,
                render_delete_blocker_banner(
                    project_name,
                    &blocker,
                    false,
                    palette,
                    |_| {},
                    |_| {},
                    |_| {},
                    |_, _| {},
                ),
            );
            assert_surface_fit(
                &format!("ui_components:blocker[{mode_label}]@{win_w}x{win_h}"),
                blocker_bounds,
                card_w,
                win_h,
                &mut failures,
            );

            let target_bar_bounds = measure_first_child(
                window,
                cx,
                card_w,
                win_h,
                render_home_target_bar(&targets, Some(project_id), palette, Arc::new(|_| {})),
            );
            assert_surface_fit(
                &format!("home_project_request:target_bar[{mode_label}]@{win_w}x{win_h}"),
                target_bar_bounds,
                card_w,
                win_h,
                &mut failures,
            );

            let request_card = render_home_project_request_card(
                &delivered_state,
                palette,
                Arc::new(|_| {}),
                Arc::new(|| {}),
                Arc::new(|_| {}),
            )
            .expect("delivered state renders card");
            let request_card_bounds = measure_first_child(window, cx, card_w, win_h, request_card);
            assert_surface_fit(
                &format!("home_project_request:card[{mode_label}]@{win_w}x{win_h}"),
                request_card_bounds,
                card_w,
                win_h,
                &mut failures,
            );
        }
    }
    failures
}

pub fn run() {
    assert_spacing_scale_invariants();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let (root, tmp_guard) = prepare_isolated_root();

    let (server_guard, live_project_id, live_project_name, live_providers, live_registry) = rt
        .block_on(async {
            let (base_url, guard) = spawn_isolated_server(&root).await;
            let repo_dir = root.join("project-repo");
            let (status, created) = http_post_json(
                &base_url,
                TEST_TOKEN,
                "/api/projects",
                &json!({
                    "id": "ds3-live-project",
                    "name": "DS3 라이브 프로젝트",
                    "path": repo_dir.display().to_string()
                }),
            );
            assert!(
                (200..300).contains(&status),
                "POST /api/projects failed status={status} body={created}"
            );

            let client =
                DeskClient::new(DeskConfig::new(&base_url, TEST_TOKEN).expect("DeskConfig"))
                    .expect("DeskClient");
            let health = client.health().await.expect("GET /api/health");
            assert!(health.ok, "server health must be ok");
            let snapshot = client.get_snapshot().await.expect("GET /api/snapshot");
            let project = snapshot
                .projects
                .iter()
                .find(|p| p.id == "ds3-live-project")
                .expect("created project present in live snapshot");
            let providers: Vec<String> = if snapshot.providers.is_empty() {
                vec!["claude".to_string(), "codex".to_string()]
            } else {
                snapshot.providers.iter().map(|p| p.id.clone()).collect()
            };
            let registry = ProviderRegistry::default();
            (
                guard,
                project.id.clone(),
                project.name.clone(),
                providers,
                registry,
            )
        });

    let server_slot = Arc::new(Mutex::new(Some(server_guard)));
    let tmp_slot = Arc::new(Mutex::new(Some(tmp_guard)));

    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| Ds3AuditRoot {
                    project_id: live_project_id.clone(),
                    project_name: live_project_name.clone(),
                    providers: live_providers.clone(),
                    registry: live_registry.clone(),
                    server_slot: Arc::clone(&server_slot),
                    tmp_slot: Arc::clone(&tmp_slot),
                })
            },
        ) {
            if let Some(mut guard) = server_slot.lock().expect("server slot").take() {
                guard.shutdown();
            }
            let _ = tmp_slot.lock().expect("tmp slot").take();
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
