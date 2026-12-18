use super::*;
use crate::diff_pane::{DiffPaneCallbacks, DiffScopeChoice};
use desk_protocol::{DeskConfig, StartSessionOutcome, StartSessionRequest};
use gpui::{AnyWindowHandle, App, AppContext, Application, AsyncApp, Entity, WindowOptions};
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn fixture_server() {
    if std::env::args().any(|arg| arg == "--version") {
        println!("rust-analyzer 1.0.0");
        return;
    }
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut text = String::new();
    loop {
        let mut header = String::new();
        if input.read_line(&mut header).unwrap() == 0 {
            return;
        }
        let size: usize = header
            .trim()
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse()
            .unwrap();
        header.clear();
        input.read_line(&mut header).unwrap();
        let mut body = vec![0; size];
        input.read_exact(&mut body).unwrap();
        let request: Value = serde_json::from_slice(&body).unwrap();
        let params = &request["params"];
        let position = json!({"line":0,"character":3});
        let range = json!({"start":position,"end":position});
        let reply = match request["method"].as_str().unwrap() {
            "initialize" => {
                json!({"capabilities":{"positionEncoding":"utf-16","definitionProvider":true,"referencesProvider":true,"diagnosticProvider":{"interFileDependencies":false,"workspaceDiagnostics":false}}})
            }
            "textDocument/didOpen" => {
                text = params["textDocument"]["text"].as_str().unwrap().to_owned();
                continue;
            }
            "textDocument/didChange" => {
                text = params["contentChanges"][0]["text"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                continue;
            }
            "textDocument/definition" | "textDocument/references" => {
                assert_eq!(params["position"], position);
                json!([{"uri":params["textDocument"]["uri"],"range":range}])
            }
            "textDocument/diagnostic" => {
                json!({"kind":"full","items":[{"message":if text.contains("수정") {"changed"} else {"original"},"range":range}]})
            }
            "shutdown" => Value::Null,
            "exit" => return,
            _ => continue,
        };
        let response = json!({"jsonrpc":"2.0","id":request["id"],"result":reply}).to_string();
        write!(
            output,
            "Content-Length: {}\r\n\r\n{response}",
            response.len()
        )
        .unwrap();
        output.flush().unwrap();
    }
}

struct Fixture {
    root: PathBuf,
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

const SOURCE: &str = "한😀target\nsecond\n";
const FILE: &str = "example.rs";
const MISSING_SERVER_FILE: &str = "other.ts";

fn host() -> (Fixture, DeskClient, String) {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("af-gpui-ls5-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut fixture = Fixture {
        root: root.clone(),
        server: None,
    };
    for dir in ["bin", "repo", "data", "lock", "home"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let repo = root.join("repo");
    fs::write(repo.join(FILE), SOURCE).unwrap();
    fs::write(repo.join(MISSING_SERVER_FILE), SOURCE).unwrap();
    fs::write(
        root.join("data/settings.json"),
        json!({"lsp":{"enabled":true}}).to_string(),
    )
    .unwrap();
    fs::copy(
        std::env::current_exe().unwrap(),
        root.join("bin/rust-analyzer"),
    )
    .unwrap();
    let token = format!("gpui-ls5-local-owner-{}-test-only", std::process::id());
    let child = Command::new(crate::test_server_bin::af_desk_server_bin())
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
        .env("AFDESK_LSP_ENABLED", "1")
        .args(["--host", "127.0.0.1", "--port", "0", "--attach-port", "0"])
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    fixture.server = Some(child);
    let mut line = String::new();
    BufReader::new(fixture.server.as_mut().unwrap().stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let url = ready["url"].as_str().unwrap();
    let project = Command::new("curl")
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
        .arg(json!({"source":{"type":"local","path":repo}}).to_string())
        .arg(format!("{url}/api/projects"))
        .output()
        .unwrap();
    assert!(project.status.success());
    let project: Value = serde_json::from_slice(&project.stdout).unwrap();
    let client = DeskClient::new(DeskConfig::new(url, token).unwrap()).unwrap();
    (
        fixture,
        client,
        project["project"]["id"].as_str().unwrap().to_owned(),
    )
}

async fn settled(pane: &Entity<DiffPane>, cx: &mut AsyncApp) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while pane.read_with(cx, |view, _| view.analysis.pending).unwrap() {
        assert!(Instant::now() < deadline, "analysis timed out");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

pub fn run() {
    if std::env::args()
        .next()
        .is_some_and(|arg| arg.ends_with("rust-analyzer"))
    {
        fixture_server();
        return;
    }
    let (fixture, client, project) = host();
    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    let outcome = runtime
        .block_on(client.start_session(&StartSessionRequest {
            project_id: Some(project.clone()),
            create_worktree: Some(false),
            ..Default::default()
        }))
        .unwrap();
    let StartSessionOutcome::Started { session_id, .. } = outcome else {
        panic!("session creation failed")
    };
    let files = runtime
        .block_on(client.list_session_files(&session_id))
        .unwrap();
    let file = runtime
        .block_on(client.read_session_file(&session_id, FILE))
        .unwrap();
    let other = runtime
        .block_on(client.read_session_file(&session_id, MISSING_SERVER_FILE))
        .unwrap();
    let caps = runtime
        .block_on(client.get_snapshot())
        .unwrap()
        .capabilities;
    let probe = crate::bots_pane::LayoutProbe::default();
    Application::new().run(move |cx: &mut App| {
        let pane = cx.new(|cx| {
            DiffPane::new(
                cx,
                DiffScopeChoice::Session,
                runtime.clone(),
                DiffPaneCallbacks {
                    on_browser_request: Arc::new(|_, _| {}),
                    on_reload: Arc::new(|_, _| {}),
                    on_refresh_all: Arc::new(|_, _| {}),
                    on_read_file: Arc::new(|_, _| {}),
                },
            )
        });
        let window: AnyWindowHandle = cx
            .open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                |_, _| pane.clone(),
            )
            .unwrap()
            .into();
        pane.update(cx, |view, cx| {
            view.layout_probe = Some(probe.clone());
            view.set_browser_backend_context(
                Arc::new(Mutex::new(Some(client.clone()))),
                runtime,
                cx,
            );
            view.set_workbench_client(Some(client.clone()), cx);
            view.set_inspector_context(true, Some(&project), cx);
            view.begin_session_load(&session_id);
            view.apply_file_list(files);
            view.open_file(FILE.into(), cx);
            view.apply_file_content(FILE, file);
            assert!(!view.analysis_enabled());
            view.set_capabilities(caps, cx);
            assert!(view.analysis_enabled());
            view.select_analysis_line(0, 7);
            view.start_analysis(Operation::Definition, cx);
        });
        cx.spawn(async move |cx| {
            check_analysis(cx, pane, window, probe, fixture, client, other).await;
            std::process::exit(0);
        })
        .detach();
    });
}

async fn check_analysis(
    cx: &mut AsyncApp,
    pane: Entity<DiffPane>,
    window: AnyWindowHandle,
    probe: crate::bots_pane::LayoutProbe,
    fixture: Fixture,
    client: DeskClient,
    other: desk_protocol::types::SessionFileContentResponse,
) {
    settled(&pane, cx).await;
    pane.update(cx, |view, cx| {
        let result = view.analysis.result.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(result.locations[0].range.start_character, 7);
        assert_eq!(column_in_line(SOURCE, 7), Some(3));
        view.start_analysis(Operation::References, cx);
        let stale = view.analysis.generation;
        view.select_analysis_line(0, 0);
        assert!(!view.analysis.accepts(stale));
        assert!(view.analysis.result.is_none());
        view.select_analysis_line(0, 7);
        view.start_analysis(Operation::References, cx);
    })
    .unwrap();
    settled(&pane, cx).await;
    pane.update(cx, |view, cx| {
        let result = view.analysis.result.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(result.locations[0].range.start_character, 7);
        view.start_analysis(Operation::Diagnostics, cx);
    })
    .unwrap();
    settled(&pane, cx).await;
    let version = pane
        .update(cx, |view, cx| {
            let result = view.analysis.result.as_ref().unwrap().as_ref().unwrap();
            assert_eq!(result.diagnostics[0].message, "original");
            let version = result.document_version.unwrap();
            let draft = view.analysis.draft.as_mut().unwrap();
            draft.move_end();
            draft.replace_text_in_range(None, "수정");
            view.start_analysis(Operation::Diagnostics, cx);
            version
        })
        .unwrap();
    settled(&pane, cx).await;
    window
        .update(cx, |_, window, cx| window.draw(cx).clear())
        .unwrap();
    {
        let measurements = probe.lock().unwrap();
        let body = measurements["diff-body"];
        let panel = measurements["lsp-panel"];
        assert!(panel.size.width > px(0.0) && panel.size.height > px(0.0));
        assert!(panel.size.width <= body.size.width && panel.size.height <= body.size.height);
    }
    pane.update(cx, |view, cx| {
        let result = view.analysis.result.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(result.diagnostics[0].message, "changed");
        assert!(result.document_version.unwrap() > version);
        assert_eq!(
            fs::read_to_string(fixture.root.join("repo").join(FILE)).unwrap(),
            SOURCE
        );
        let draft = view.analysis.draft.as_mut().unwrap();
        draft.set_selection_utf8(0, draft.text().len());
        draft.replace_text_in_range(None, "x");
        view.follow_location(FILE.into(), 1, 0, cx);
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "second");
        assert_eq!(
            view.analysis_request(Operation::Diagnostics)
                .unwrap()
                .preview,
            "x\nsecond\n"
        );
        view.follow_location(FILE.into(), 0, 1, cx);
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "x");
        view.reset_analysis();
        view.select_analysis_line(0, 1);
        view.select_analysis_line(0, 7);
        view.select_analysis_line(4, 0);
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "x");
        view.follow_location(MISSING_SERVER_FILE.to_string(), 0, 7, cx);
        view.file_loading = true;
    })
    .unwrap();
    settled(&pane, cx).await;
    pane.update(cx, |view, cx| {
        assert!(!view.analysis.pending && view.analysis.task.is_none());
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
        view.file_loading = false;
        view.select_analysis_line(0, 1);
        view.follow_location(MISSING_SERVER_FILE.to_string(), 0, 5, cx);
    })
    .unwrap();
    settled(&pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "x");
        view.follow_location(MISSING_SERVER_FILE.to_string(), 0, 7, cx);
    })
    .unwrap();
    settled(&pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(
            view.selected_file_path.as_deref(),
            Some(MISSING_SERVER_FILE)
        );
        assert_eq!(view.loaded_file.as_ref(), Some(&other));
        view.follow_location(FILE.into(), 0, 1, cx);
    })
    .unwrap();
    settled(&pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "x");
        view.follow_location(MISSING_SERVER_FILE.into(), 0, 7, cx);
    })
    .unwrap();
    settled(&pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(
            view.selected_file_path.as_deref(),
            Some(MISSING_SERVER_FILE)
        );
        view.reset_analysis();
        assert!(view.analysis.result.is_none() && view.analysis.draft.is_none());
        view.select_analysis_line(0, 7);
        view.start_analysis(Operation::Definition, cx);
    })
    .unwrap();
    settled(&pane, cx).await;
    window
        .update(cx, |_, window, cx| {
            pane.update(cx, |view, cx| {
                assert_eq!(
                    view.analysis.result.as_ref().unwrap().as_ref().unwrap_err(),
                    &NO_SERVER
                );
                view.focus_filter(window, cx);
                gpui::EntityInputHandler::replace_text_in_range(view, None, "변경", window, cx);
                assert!(view.analysis.result.is_none());
                assert_eq!(view.active_filter_composer().text(), "한😀변경target");
                assert_eq!(
                    fs::read_to_string(fixture.root.join("repo").join(MISSING_SERVER_FILE))
                        .unwrap(),
                    SOURCE
                );
                view.set_inspector_context(true, Some("other"), cx);
                assert!(view.analysis.edits.is_empty() && view.analysis.revisions.is_empty());
                assert!(view.analysis.result.is_none() && view.analysis.draft.is_none());
                view.select_analysis_line(0, 7);
                view.start_analysis(Operation::Definition, cx);
            });
            window.draw(cx).clear();
        })
        .unwrap();
    settled(&pane, cx).await;
    pane.update(cx, |view, cx| {
        assert!(view.analysis.result.as_ref().unwrap().is_err());
        client.gate().advance_connection_cycle();
        assert!(!view.analysis_enabled());
        view.reset_analysis();
        assert!(view.analysis_enabled());
        client.gate().revoke();
        assert!(!view.analysis_enabled());
        view.close_file(cx);
        assert!(view.selected_file_path.is_none());
    })
    .unwrap();
    drop(fixture);
    println!(
        "LS5 PASS hidden GPUI, real server, external LSP fixture, UTF-8/16, preview version, source unchanged, no-server editing, project guard"
    );
}
