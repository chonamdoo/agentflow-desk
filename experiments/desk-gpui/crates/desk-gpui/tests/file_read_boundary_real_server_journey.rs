use std::fs;
use std::io::{BufRead, BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use desk_protocol::{DeskClient, DeskConfig, DiffScope};
use gpui::observe::ObservedNode;
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Bounds, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, WindowBounds, WindowOptions,
    point, px, size,
};
use serde_json::{Value, json};

use crate::backend::BackendMsg;
use crate::bots_pane::LayoutProbe;
use crate::diff_pane::{
    DiffPane, DiffPaneCallbacks, DiffScopeChoice, FileOpenTarget, InspectorTab,
};
use crate::theme::ThemeMode;

const SUMMARY_TILE_PROBE_KEYS: [&str; 4] = [
    "summary-changed-file[0]",
    "summary-changed-file[1]",
    "summary-changed-file[2]",
    "summary-changed-file[3]",
];

struct Fixture {
    root: PathBuf,
    url: String,
    token: String,
    server: Option<Child>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut server) = self.server.take() {
            let _ = server.kill();
            let _ = server.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn start_server() -> Fixture {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("af-gpui-file-boundary-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir(&root).unwrap();
    for dir in ["bin", "data", "lock", "home"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let token = format!(
        "gpui-file-boundary-local-owner-{}-test-only",
        std::process::id()
    );
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env_clear()
        .current_dir(&root)
        .env("HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("AFDESK_HOME", root.join("home"))
        .env("AFDESK_TOKEN", &token)
        .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .args(["--host", "127.0.0.1", "--port", "0", "--attach-port", "0"])
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let url = ready["url"].as_str().unwrap().to_owned();
    Fixture {
        root,
        url,
        token,
        server: Some(child),
    }
}

pub fn run() {
    let fixture = start_server();
    Application::new().run(move |cx: &mut App| {
        cx.spawn(async move |cx: &mut AsyncApp| {
            check_changed_file_click_boundaries(cx, &fixture).await;
            drop(fixture);
            println!(
                "file_read_boundary_real_server_journey: PASSED (hidden GPUI, real af-desk-server, gallery-observe clicks, nested same-name projectPath, sibling disabled, separate worktree sessionPath, begin_session_load origin reset while file open, toggle_dir verbatim keys, Dark+Light project markdown/image preview lifecycle, image release, project switch isolation)"
            );
            std::process::exit(0);
        })
        .detach();
    });
}

async fn check_changed_file_click_boundaries(cx: &mut AsyncApp, fixture: &Fixture) {
    let mono = fixture.root.join("mono-click-4630");
    let api_dir = mono.join("packages/api");
    let nested_dir = api_dir.join("packages/api/src");
    let api_v2_dir = mono.join("packages/api-v2/src");
    let wt_dir = fixture.root.join("wt-click-4630");
    fs::create_dir_all(api_dir.join("src")).unwrap();
    fs::create_dir_all(&nested_dir).unwrap();
    fs::create_dir_all(&api_v2_dir).unwrap();

    run_git(&mono, &["init", "-b", "main"]);
    fs::write(api_dir.join("src/lib.rs"), "REAL-API-BASE-4630\n").unwrap();
    fs::write(nested_dir.join("lib.rs"), "NESTED-API-BASE-4630\n").unwrap();
    fs::write(api_v2_dir.join("lib.rs"), "SIBLING-V2-BASE-4630\n").unwrap();
    run_git(&mono, &["add", "."]);
    run_git(&mono, &["commit", "-m", "base"]);
    run_git(
        &mono,
        &["worktree", "add", "-b", "wt-4630", wt_dir.to_str().unwrap()],
    );

    fs::write(api_dir.join("src/lib.rs"), "REAL-API-MOD-4630\n").unwrap();
    fs::write(nested_dir.join("lib.rs"), "NESTED-API-MOD-4630\n").unwrap();
    fs::write(api_v2_dir.join("lib.rs"), "SIBLING-V2-MOD-4630\n").unwrap();
    fs::write(wt_dir.join("packages/api/src/lib.rs"), "WT-ONLY-MOD-4630\n").unwrap();
    fs::write(
        api_dir.join("README.md"),
        "# REAL-MD-PREVIEW-4477\n\n실서버 마크다운 본문 4477\n",
    )
    .unwrap();
    fs::write(api_dir.join("session-note.txt"), "SESSION-BODY-4477\n").unwrap();
    fs::write(
        api_dir.join("img-a.png"),
        encode_solid_png([220, 40, 40, 255]),
    )
    .unwrap();
    fs::write(
        api_dir.join("img-b.png"),
        encode_solid_png([40, 90, 230, 255]),
    )
    .unwrap();

    let url = fixture.url.as_str();
    let token = fixture.token.as_str();
    let post_json = |path: &str, body: Value| -> Value {
        let out = Command::new("curl")
            .args([
                "--disable",
                "--noproxy",
                "*",
                "-fsS",
                "-H",
                "Content-Type: application/json",
                "-H",
            ])
            .arg(format!("Authorization: Bearer {token}"))
            .arg("-d")
            .arg(body.to_string())
            .arg(format!("{url}{path}"))
            .output()
            .unwrap();
        assert!(out.status.success(), "POST {path}: {out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let get_raw = |path: &str| -> String {
        let out = Command::new("curl")
            .args(["--disable", "--noproxy", "*", "-fsS", "-H"])
            .arg(format!("Authorization: Bearer {token}"))
            .arg(format!("{url}{path}"))
            .output()
            .unwrap();
        assert!(out.status.success(), "GET {path}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };

    let sub_proj = post_json(
        "/api/projects",
        json!({ "source": { "type": "local", "path": api_dir } }),
    )["project"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let root_proj = post_json(
        "/api/projects",
        json!({ "source": { "type": "local", "path": mono } }),
    )["project"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let sub_sid = post_json(
        "/api/sessions",
        json!({
            "projectId": sub_proj,
            "role": "agent",
            "provider": "claude",
            "cwd": api_dir,
        }),
    )["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let wt_sid = post_json(
        "/api/sessions",
        json!({
            "projectId": root_proj,
            "role": "agent",
            "provider": "claude",
            "cwd": wt_dir,
            "worktreePath": wt_dir,
        }),
    )["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    let click_client = DeskClient::new(DeskConfig::new(url, token).unwrap()).unwrap();
    let sub_diff = runtime
        .block_on(click_client.post_session_diff(&sub_sid, &DiffScope::Uncommitted))
        .unwrap();
    let sub_git = runtime
        .block_on(click_client.get_session_git_status(&sub_sid))
        .unwrap();
    let sub_files = runtime
        .block_on(click_client.list_session_files(&sub_sid))
        .unwrap();
    let wt_diff = runtime
        .block_on(click_client.post_session_diff(&wt_sid, &DiffScope::Uncommitted))
        .unwrap();
    let wt_git = runtime
        .block_on(click_client.get_session_git_status(&wt_sid))
        .unwrap();
    let wt_files = runtime
        .block_on(click_client.list_session_files(&wt_sid))
        .unwrap();

    let fv_events: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let read_events: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let fv_sink = fv_events.clone();
    let read_sink = read_events.clone();
    let probe = LayoutProbe::default();
    let click_pane = cx
        .new(|cx| {
            let mut pane = DiffPane::new(
                cx,
                DiffScopeChoice::Uncommitted,
                runtime.clone(),
                DiffPaneCallbacks {
                    on_browser_request: Arc::new(|_, _| {}),
                    on_reload: Arc::new(|_, _| {}),
                    on_refresh_all: Arc::new(|_, _| {}),
                    on_read_file: Arc::new(move |sid, path| {
                        read_sink.lock().unwrap().push((sid, path));
                    }),
                },
            );
            pane.set_on_file_viewer_action(Arc::new(move |msg| {
                if let BackendMsg::FileViewerOpenRequested {
                    project_id, path, ..
                } = msg
                {
                    fv_sink.lock().unwrap().push((project_id, path));
                }
            }));
            pane
        })
        .unwrap();
    let click_window: AnyWindowHandle = cx
        .open_window(
            WindowOptions {
                show: false,
                focus: false,
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(420.0), px(820.0)),
                ))),
                ..Default::default()
            },
            |_, _| click_pane.clone(),
        )
        .unwrap()
        .into();

    let click_tile = |cx: &mut AsyncApp, ix: usize| {
        let key = SUMMARY_TILE_PROBE_KEYS[ix];
        let tile_id = format!("summary-changed-file-{ix}");
        click_window
            .update(cx, |_, window, cx| {
                probe.lock().unwrap().clear();
                window.observe_begin();
                window.draw(cx).clear();
                let nodes = window.observe_take();
                let probed = probe.lock().unwrap().get(key).copied();
                let bounds = probed
                    .or_else(|| {
                        nodes
                            .iter()
                            .find(|n| {
                                n.id.as_deref() == Some(tile_id.as_str())
                                    || n.id.as_deref() == Some("summary-changed-file")
                            })
                            .map(|n| n.bounds)
                    })
                    .unwrap_or_else(|| {
                        let pkeys: Vec<&str> = probe.lock().unwrap().keys().copied().collect();
                        let nids: Vec<&str> = nodes
                            .iter()
                            .filter_map(|n| n.id.as_deref())
                            .take(40)
                            .collect();
                        panic!("missing probe {key}; probe_keys={pkeys:?}; node_ids={nids:?}")
                    });
                let center = bounds.center();
                let modifiers = Modifiers::default();
                window.observe_dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: center,
                        pressed_button: None,
                        modifiers,
                    }),
                    cx,
                );
                window.observe_dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: center,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                window.observe_dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: center,
                        modifiers,
                        click_count: 1,
                    }),
                    cx,
                );
            })
            .unwrap();
    };

    click_pane
        .update(cx, |view, cx| {
            view.layout_probe = Some(probe.clone());
            view.set_inspector_context(true, Some(&sub_proj), cx);
            view.begin_session_load(&sub_sid);
            view.set_tab(InspectorTab::Files, cx);
            view.apply_file_list(sub_files.clone());
            view.apply_result(sub_sid.clone(), sub_diff.clone());
            view.apply_git_status(sub_git.clone());
        })
        .unwrap();

    let (nested_ix, sibling_ix) = click_pane
        .read_with(cx, |view, _| {
            let changed = view.changed_files();
            let nested = changed
                .iter()
                .position(|f| f.path == "packages/api/packages/api/src/lib.rs")
                .expect("nested changed entry");
            let sibling = changed
                .iter()
                .position(|f| f.path == "packages/api-v2/src/lib.rs")
                .expect("sibling changed entry");
            (nested, sibling)
        })
        .unwrap();

    click_tile(cx, nested_ix);
    let fv_nested = fv_events
        .lock()
        .unwrap()
        .pop()
        .expect("project viewer open");
    assert_eq!(fv_nested.0, sub_proj);
    assert_eq!(fv_nested.1, "packages/api/src/lib.rs");
    assert!(read_events.lock().unwrap().is_empty());
    let raw_nested = get_raw(&format!(
        "/api/projects/{}/files/raw?path=packages%2Fapi%2Fsrc%2Flib.rs",
        fv_nested.0
    ));
    assert!(raw_nested.contains("NESTED-API-MOD-4630"), "{raw_nested}");
    assert!(!raw_nested.contains("REAL-API-MOD-4630"), "{raw_nested}");

    click_pane
        .update(cx, |view, cx| {
            assert_eq!(
                view.pipe_inspector_refresh().2,
                Some(FileOpenTarget::Project(
                    "packages/api/src/lib.rs".to_string()
                ))
            );
            view.begin_session_load("fresh-session-4630");
            assert_eq!(view.selected_file_path, None);
            assert_eq!(view.pipe_inspector_refresh().2, None);
            view.selected_file_path = Some("src/lib.rs".to_string());
            assert_eq!(
                view.pipe_inspector_refresh().2,
                Some(FileOpenTarget::Project("src/lib.rs".to_string()))
            );
            view.set_inspector_context(true, Some(&sub_proj), cx);
            view.begin_session_load(&sub_sid);
            view.set_tab(InspectorTab::Files, cx);
            view.apply_file_list(sub_files);
            view.apply_result(sub_sid.clone(), sub_diff);
            view.apply_git_status(sub_git);
        })
        .unwrap();

    click_tile(cx, sibling_ix);
    assert!(fv_events.lock().unwrap().is_empty());
    assert!(read_events.lock().unwrap().is_empty());

    click_tile(cx, nested_ix);
    fv_events.lock().unwrap().clear();
    click_pane
        .update(cx, |view, cx| {
            assert_eq!(
                view.pipe_inspector_refresh().2,
                Some(FileOpenTarget::Project(
                    "packages/api/src/lib.rs".to_string()
                ))
            );
            view.set_inspector_context(true, Some(&root_proj), cx);
            view.begin_session_load(&wt_sid);
            assert_eq!(view.selected_file_path, None);
            assert_eq!(view.pipe_inspector_refresh().2, None);
            view.set_workspace_context(None, None, Some(wt_dir.to_string_lossy().into_owned()));
            view.selected_file_path = Some("packages/api/src/lib.rs".to_string());
            assert_eq!(
                view.pipe_inspector_refresh().2,
                Some(FileOpenTarget::Session(
                    "packages/api/src/lib.rs".to_string()
                ))
            );
            view.selected_file_path = None;
            view.set_tab(InspectorTab::Files, cx);
            view.apply_file_list(wt_files);
            view.apply_result(wt_sid.clone(), wt_diff);
            view.apply_git_status(wt_git);
        })
        .unwrap();

    let wt_ix = click_pane
        .read_with(cx, |view, _| {
            view.changed_files()
                .iter()
                .position(|f| f.path == "packages/api/src/lib.rs")
                .expect("wt changed entry")
        })
        .unwrap();
    click_tile(cx, wt_ix);
    assert!(fv_events.lock().unwrap().is_empty());
    let read_wt = read_events.lock().unwrap().pop().expect("session read");
    assert_eq!(read_wt.0, wt_sid);
    assert_eq!(read_wt.1, "packages/api/src/lib.rs");
    let wt_content = runtime
        .block_on(click_client.read_session_file(&read_wt.0, &read_wt.1))
        .unwrap();
    assert!(wt_content.content.contains("WT-ONLY-MOD-4630"));
    assert!(!wt_content.content.contains("REAL-API-MOD-4630"));

    click_pane
        .update(cx, |view, cx| {
            view.toggle_dir("back\\slash_dir", cx);
            assert!(view.expanded_dirs.contains("back\\slash_dir"));
            assert!(!view.expanded_dirs.contains("back/slash_dir"));
            view.toggle_dir("back\\slash_dir", cx);
            assert!(!view.expanded_dirs.contains("back\\slash_dir"));
            view.toggle_dir(" lead_dir", cx);
            assert!(view.expanded_dirs.contains(" lead_dir"));
            assert!(!view.expanded_dirs.contains("lead_dir"));
            view.toggle_dir(" lead_dir", cx);
            assert!(!view.expanded_dirs.contains(" lead_dir"));
        })
        .unwrap();

    check_project_preview_lifecycle_and_image_release(
        cx,
        PreviewJourneyCtx {
            window: &click_window,
            pane: &click_pane,
            client: &click_client,
            runtime: &runtime,
            sub_proj: &sub_proj,
            root_proj: &root_proj,
            sub_sid: &sub_sid,
        },
    )
    .await;
}

fn encode_solid_png(rgba: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba(rgba));
    let mut bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("encode png");
    bytes
}

fn observe_window_nodes(window: &AnyWindowHandle, cx: &mut AsyncApp) -> Vec<ObservedNode> {
    window
        .update(cx, |_, window, cx| {
            window.observe_begin();
            window.draw(cx).clear();
            window.observe_take()
        })
        .unwrap()
}

fn node_has_text(nodes: &[ObservedNode], needle: &str) -> bool {
    nodes.iter().any(|n| {
        n.text
            .as_ref()
            .is_some_and(|t| t.text.contains(needle) || t.shown.contains(needle))
    })
}

fn node_has_id(nodes: &[ObservedNode], id: &str) -> bool {
    nodes.iter().any(|n| n.id.as_deref() == Some(id))
}

fn sample_texts(nodes: &[ObservedNode]) -> Vec<String> {
    nodes
        .iter()
        .filter_map(|n| n.text.as_ref().map(|t| t.shown.clone()))
        .take(40)
        .collect()
}

fn assert_no_empty_placeholder(nodes: &[ObservedNode], label: &str) {
    assert!(
        !node_has_text(nodes, "볼 것이 없어요.") && !node_has_text(nodes, "Nothing to show."),
        "{label}: rendered empty placeholder instead of viewer content; texts={:?}",
        sample_texts(nodes)
    );
}

struct PreviewJourneyCtx<'a> {
    window: &'a AnyWindowHandle,
    pane: &'a gpui::Entity<DiffPane>,
    client: &'a DeskClient,
    runtime: &'a Arc<tokio::runtime::Runtime>,
    sub_proj: &'a str,
    root_proj: &'a str,
    sub_sid: &'a str,
}

async fn load_project_file_via_server(
    cx: &mut AsyncApp,
    ctx: &PreviewJourneyCtx<'_>,
    project_id: &str,
    path: &str,
    theme_label: &str,
) {
    let req_gen = ctx
        .pane
        .update(cx, |view, cx| {
            view.open_file_with_target(FileOpenTarget::Project(path.to_string()), cx);
            view.file_viewer_state.request_generation
        })
        .unwrap();

    let loading_nodes = observe_window_nodes(ctx.window, cx);
    assert_no_empty_placeholder(&loading_nodes, &format!("{theme_label} loading {path}"));
    assert!(
        node_has_text(&loading_nodes, "파일을 불러오는 중이에요..."),
        "{theme_label} loading {path}: missing loading text; texts={:?}",
        sample_texts(&loading_nodes)
    );

    let meta = ctx
        .runtime
        .block_on(ctx.client.file_viewer_meta(project_id, path))
        .unwrap();
    let expected_etag = meta.etag.clone();
    let max_bytes = meta.max_preview_bytes;
    ctx.pane
        .update(cx, |view, cx| {
            let _ = view.file_viewer_state.apply_meta_result(req_gen, Ok(meta));
            view.clear_loaded_file_cache();
            cx.notify();
        })
        .unwrap();

    let raw = ctx
        .runtime
        .block_on(ctx.client.file_viewer_raw(
            project_id,
            path,
            &expected_etag,
            max_bytes,
            None,
            false,
        ))
        .unwrap();
    ctx.pane
        .update(cx, |view, cx| {
            let _ = view.file_viewer_state.apply_raw_result_and_take_pending(
                req_gen,
                &expected_etag,
                Ok((raw.etag, raw.bytes)),
                false,
            );
            cx.notify();
        })
        .unwrap();
}

async fn check_project_preview_lifecycle_and_image_release(
    cx: &mut AsyncApp,
    ctx: PreviewJourneyCtx<'_>,
) {
    let window = ctx.window;
    let pane = ctx.pane;
    let client = ctx.client;
    let runtime = ctx.runtime;
    let sub_proj = ctx.sub_proj;
    let root_proj = ctx.root_proj;
    let sub_sid = ctx.sub_sid;
    for (theme, theme_label) in [(ThemeMode::Dark, "Dark"), (ThemeMode::Light, "Light")] {
        pane.update(cx, |view, cx| {
            view.theme_mode = theme;
            view.set_workspace_context(Some("api".to_string()), Some("main".to_string()), None);
            view.set_inspector_context(true, Some(sub_proj), cx);
            view.begin_session_load(sub_sid);
            view.set_tab(InspectorTab::Files, cx);
            view.open_file_with_target(FileOpenTarget::Session("session-note.txt".to_string()), cx);
        })
        .unwrap();
        let session_note = runtime
            .block_on(client.read_session_file(sub_sid, "session-note.txt"))
            .unwrap();
        pane.update(cx, |view, cx| {
            view.apply_file_content("session-note.txt", session_note);
            cx.notify();
        })
        .unwrap();
        let session_nodes = observe_window_nodes(window, cx);
        assert_no_empty_placeholder(&session_nodes, &format!("{theme_label} session file"));
        assert!(
            node_has_text(&session_nodes, "SESSION-BODY-4477"),
            "{theme_label} session file: missing body; texts={:?}",
            sample_texts(&session_nodes)
        );

        load_project_file_via_server(cx, &ctx, sub_proj, "README.md", theme_label).await;
        let md_nodes = observe_window_nodes(window, cx);
        assert_no_empty_placeholder(&md_nodes, &format!("{theme_label} project markdown"));
        assert!(
            node_has_text(&md_nodes, "REAL-MD-PREVIEW-4477")
                && node_has_text(&md_nodes, "실서버 마크다운 본문 4477"),
            "{theme_label} project markdown: missing body; texts={:?}",
            sample_texts(&md_nodes)
        );
        assert!(
            !node_has_text(&md_nodes, "SESSION-BODY-4477"),
            "{theme_label} project markdown: stale session body remained"
        );
        pane.update(cx, |view, cx| {
            view.apply_session_file_content(
                "README.md",
                desk_protocol::types::SessionFileContentResponse {
                    path: "README.md".to_string(),
                    content: "STALE-SESSION-REPLY-4477\n".to_string(),
                    size_bytes: 25,
                    binary: false,
                    truncated: false,
                },
            );
            view.apply_session_file_error("README.md", "STALE-SESSION-ERR-4477".to_string());
            assert!(view.loaded_file.is_none());
            assert!(view.file_error.is_none());
            cx.notify();
        })
        .unwrap();

        load_project_file_via_server(cx, &ctx, sub_proj, "img-a.png", theme_label).await;
        let weak_a = pane
            .read_with(cx, |view, _| {
                Arc::downgrade(
                    view.file_viewer_state
                        .decoded_image
                        .as_ref()
                        .expect("img-a decoded"),
                )
            })
            .unwrap();
        let img_a_nodes = observe_window_nodes(window, cx);
        assert_no_empty_placeholder(&img_a_nodes, &format!("{theme_label} project img-a"));
        assert!(
            node_has_id(&img_a_nodes, "fv-image-stage"),
            "{theme_label} project img-a: missing fv-image-stage"
        );
        assert!(weak_a.upgrade().is_some());

        load_project_file_via_server(cx, &ctx, sub_proj, "img-b.png", theme_label).await;
        let weak_b = pane
            .read_with(cx, |view, _| {
                Arc::downgrade(
                    view.file_viewer_state
                        .decoded_image
                        .as_ref()
                        .expect("img-b decoded"),
                )
            })
            .unwrap();
        let img_b_nodes = observe_window_nodes(window, cx);
        assert_no_empty_placeholder(&img_b_nodes, &format!("{theme_label} project img-b"));
        assert!(
            node_has_id(&img_b_nodes, "fv-image-stage"),
            "{theme_label} project img-b: missing fv-image-stage"
        );
        assert!(
            weak_a.upgrade().is_none(),
            "{theme_label} img-a Arc stayed retained after switching to img-b"
        );
        assert!(weak_b.upgrade().is_some());

        pane.update(cx, |view, cx| {
            view.close_file(cx);
        })
        .unwrap();
        let after_close_nodes = observe_window_nodes(window, cx);
        pane.read_with(cx, |view, _| {
            assert_eq!(view.selected_file_path, None);
            assert!(view.file_viewer_state.decoded_image.is_none());
        })
        .unwrap();
        assert!(
            weak_b.upgrade().is_none(),
            "{theme_label} img-b Arc stayed retained after close_file"
        );
        assert!(!node_has_id(&after_close_nodes, "fv-image-stage"));

        load_project_file_via_server(cx, &ctx, sub_proj, "img-a.png", theme_label).await;
        let weak_a_switch = pane
            .read_with(cx, |view, _| {
                Arc::downgrade(
                    view.file_viewer_state
                        .decoded_image
                        .as_ref()
                        .expect("img-a decoded before project switch"),
                )
            })
            .unwrap();
        let before_switch_nodes = observe_window_nodes(window, cx);
        assert!(node_has_id(&before_switch_nodes, "fv-image-stage"));

        pane.update(cx, |view, cx| {
            view.set_inspector_context(true, Some(root_proj), cx);
        })
        .unwrap();
        let after_switch_nodes = observe_window_nodes(window, cx);
        pane.read_with(cx, |view, _| {
            assert_eq!(
                view.selected_file_path, None,
                "{theme_label}: project switch left stale project file path"
            );
            assert!(view.file_viewer_state.decoded_image.is_none());
        })
        .unwrap();
        assert!(
            weak_a_switch.upgrade().is_none(),
            "{theme_label} img-a Arc stayed retained after project switch"
        );
        assert_no_empty_placeholder(
            &after_switch_nodes,
            &format!("{theme_label} project switch"),
        );
        assert!(!node_has_id(&after_switch_nodes, "fv-image-stage"));

        pane.update(cx, |view, cx| {
            view.set_inspector_context(true, Some(sub_proj), cx);
            view.open_file_with_target(FileOpenTarget::Session("session-note.txt".to_string()), cx);
        })
        .unwrap();
        let session_note_keep = runtime
            .block_on(client.read_session_file(sub_sid, "session-note.txt"))
            .unwrap();
        pane.update(cx, |view, cx| {
            view.apply_file_content("session-note.txt", session_note_keep);
            view.set_inspector_context(true, Some(root_proj), cx);
            cx.notify();
        })
        .unwrap();
        let keep_nodes = observe_window_nodes(window, cx);
        pane.read_with(cx, |view, _| {
            assert_eq!(view.selected_file_path.as_deref(), Some("session-note.txt"));
        })
        .unwrap();
        assert!(
            node_has_text(&keep_nodes, "SESSION-BODY-4477"),
            "{theme_label}: session file should stay visible on browser_project change"
        );
    }
}
