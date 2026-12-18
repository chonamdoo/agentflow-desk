use super::*;
use crate::diff_pane::{DiffPaneCallbacks, DiffScopeChoice};
use desk_protocol::{DeskConfig, StartSessionOutcome, StartSessionRequest};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Entity, EntityInputHandler,
    WindowOptions,
};
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SOURCE: &str = "한😀target\nsecond\n";
const FILE: &str = "example.rs";
const MISSING_SERVER_FILE: &str = "other.ts";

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
            "initialize" => json!({"capabilities":{
                "positionEncoding":"utf-16","definitionProvider":true,"referencesProvider":true,
                "diagnosticProvider":{"interFileDependencies":false,"workspaceDiagnostics":false}
            }}),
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
                let message = if text.contains("수정") {
                    "changed"
                } else {
                    "original"
                };
                json!({"kind":"full","items":[{"message":message,"range":range}]})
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

impl Fixture {
    fn source(&self, path: &str) -> String {
        fs::read_to_string(self.root.join("repo").join(path)).unwrap()
    }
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
    for path in [FILE, MISSING_SERVER_FILE] {
        fs::write(repo.join(path), SOURCE).unwrap();
    }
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

fn report(view: &DiffPane) -> &Report {
    view.analysis.outcome.as_ref().unwrap().as_ref().unwrap()
}

fn error(view: &DiffPane) -> &'static str {
    match view.analysis.outcome {
        Some(Err(message)) => message,
        _ => panic!("analysis error expected"),
    }
}

fn confirmed(view: &DiffPane) -> i64 {
    view.analysis.confirmed[FILE].version
}

fn replace_line(view: &mut DiffPane, text: &str) {
    let draft = view.analysis.draft.as_mut().unwrap();
    draft.select_all();
    draft.replace_text_in_range(None, text);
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
    let capabilities = runtime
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
            view.set_capabilities(capabilities, cx);
            assert!(view.analysis_enabled());
            view.select_analysis_line(0, 7);
            view.start_analysis(Operation::Definition, cx);
        });
        cx.spawn(async move |cx| {
            check_queries(cx, &pane, window, &probe).await;
            check_lost_reply_and_revert(cx, &pane).await;
            check_drafts_and_navigation(cx, &pane).await;
            check_editing_without_server(cx, &pane, window).await;
            check_connection(cx, &pane, &client);
            for path in [FILE, MISSING_SERVER_FILE] {
                assert_eq!(fixture.source(path), SOURCE);
            }
            drop(fixture);
            println!(
                "lsp_real_server_journey: PASSED (hidden GPUI, real server, external LSP fixture, UTF-8/16, server-confirmed versions, lost reply, revert, edit+move, line break guard, drafts across files, source unchanged, no-server editing, project and connection guard)"
            );
            std::process::exit(0);
        })
        .detach();
    });
}

async fn check_queries(
    cx: &mut AsyncApp,
    pane: &Entity<DiffPane>,
    window: AnyWindowHandle,
    probe: &crate::bots_pane::LayoutProbe,
) {
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(report(view).rows[0].byte, 7);
        assert_eq!(report(view).rows[0].column, 3);
        assert!(view.analysis.confirmed.is_empty());
        view.start_analysis(Operation::References, cx);
        view.select_analysis_line(0, 0);
        assert!(!view.analysis.pending && view.analysis.outcome.is_none());
        view.select_analysis_line(0, 7);
        view.start_analysis(Operation::References, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(report(view).rows[0].byte, 7);
        view.start_analysis(Operation::Diagnostics, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.read_with(cx, |view, _| {
        assert_eq!(report(view).rows[0].message, "original");
        assert_eq!(report(view).reply.document_version, Some(confirmed(view)));
    })
    .unwrap();
    window
        .update(cx, |_, window, cx| window.draw(cx).clear())
        .unwrap();
    let measurements = probe.lock().unwrap();
    let body = measurements["diff-body"];
    let panel = measurements["lsp-panel"];
    assert!(panel.size.width > px(0.0) && panel.size.height > px(0.0));
    assert!(panel.size.width <= body.size.width && panel.size.height <= body.size.height);
}

async fn check_lost_reply_and_revert(cx: &mut AsyncApp, pane: &Entity<DiffPane>) {
    let first = pane
        .update(cx, |view, cx| {
            let first = confirmed(view);
            replace_line(view, "한😀target수정");
            view.start_analysis(Operation::Diagnostics, cx);
            view.analysis.task.as_ref().unwrap().abort();
            first
        })
        .unwrap();
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(error(view), INTERRUPTED);
        assert!(view.analysis.task.is_none());
        assert_eq!(confirmed(view), first);
        replace_line(view, "한😀target");
        view.start_analysis(Operation::Diagnostics, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(report(view).rows[0].message, "original");
        assert_eq!(confirmed(view), first);
        replace_line(view, "한😀target수정");
        view.start_analysis(Operation::Diagnostics, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    let changed = pane
        .update(cx, |view, cx| {
            assert_eq!(report(view).rows[0].message, "changed");
            let changed = confirmed(view);
            assert!(changed > first);
            replace_line(view, "한😀target");
            view.start_analysis(Operation::Diagnostics, cx);
            changed
        })
        .unwrap();
    settled(pane, cx).await;
    pane.read_with(cx, |view, _| {
        assert_eq!(report(view).rows[0].message, "original");
        assert!(confirmed(view) > changed);
    })
    .unwrap();
}

async fn check_drafts_and_navigation(cx: &mut AsyncApp, pane: &Entity<DiffPane>) {
    pane.update(cx, |view, cx| {
        replace_line(view, "x");
        view.start_analysis(Operation::Diagnostics, cx);
        view.follow_location(FILE.into(), 1, 0, cx);
        assert!(!view.analysis.pending && view.analysis.outcome.is_none());
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "second");
        assert_eq!(
            view.analysis_request(Operation::Diagnostics)
                .unwrap()
                .preview,
            "x\nsecond\n"
        );
        replace_line(view, "a\rb");
        view.start_analysis(Operation::Diagnostics, cx);
        assert!(!view.analysis.pending);
        assert_eq!(error(view), LINE_BREAK);
        view.follow_location(MISSING_SERVER_FILE.into(), 0, 7, cx);
        assert!(!view.analysis.pending);
        assert_eq!(error(view), LINE_BREAK);
        view.select_analysis_line(0, 0);
        assert_eq!(view.analysis.line, 1);
        view.open_file(MISSING_SERVER_FILE.into(), cx);
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
        replace_line(view, "second");

        let file = view.loaded_file.clone().unwrap();
        view.analysis.drafts.set(&file, 0, "x\ry");
        view.start_analysis(Operation::Diagnostics, cx);
        assert!(!view.analysis.pending);
        assert_eq!(error(view), LINE_BREAK);
        view.analysis.drafts.set(&file, 0, "x");
        view.select_analysis_line(0, 1);
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "x");

        view.follow_location(MISSING_SERVER_FILE.into(), 0, 5, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(error(view), UNREACHABLE);
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
        view.follow_location(MISSING_SERVER_FILE.into(), 0, 7, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(
            view.selected_file_path.as_deref(),
            Some(MISSING_SERVER_FILE)
        );
        assert!(view.analysis.outcome.is_none());
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "한😀target");
        view.follow_location(FILE.into(), 0, 1, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "x");
        view.follow_location(MISSING_SERVER_FILE.into(), 0, 7, cx);
    })
    .unwrap();
    settled(pane, cx).await;
}

async fn check_editing_without_server(
    cx: &mut AsyncApp,
    pane: &Entity<DiffPane>,
    window: AnyWindowHandle,
) {
    pane.update(cx, |view, cx| {
        view.start_analysis(Operation::Diagnostics, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    window
        .update(cx, |_, window, cx| {
            pane.update(cx, |view, cx| {
                assert_eq!(error(view), NO_SERVER);
                assert!(!view.analysis.confirmed.contains_key(MISSING_SERVER_FILE));
                view.focus_filter(window, cx);
                view.replace_text_in_range(None, "변경", window, cx);
                assert!(view.analysis.outcome.is_none());
                assert_eq!(view.active_filter_composer().text(), "한😀변경target");
                for text in ["a\rb", "a\nb", "a\r\nb"] {
                    view.replace_text_in_range(None, text, window, cx);
                    assert_eq!(error(view), LINE_BREAK);
                    assert_eq!(view.active_filter_composer().text(), "한😀변경target");
                }
            });
            window.draw(cx).clear();
        })
        .unwrap();
}

fn check_connection(cx: &mut AsyncApp, pane: &Entity<DiffPane>, client: &DeskClient) {
    pane.update(cx, |view, cx| {
        view.start_analysis(Operation::Definition, cx);
        assert!(view.analysis.pending);
        client.gate().advance_connection_cycle();
        view.sync_analysis_connection();
        assert!(!view.analysis.pending && view.analysis.confirmed.is_empty());
        assert!(view.analysis_enabled());
        assert_eq!(
            view.analysis.draft.as_ref().unwrap().text(),
            "한😀변경target"
        );
        view.set_inspector_context(true, Some("other"), cx);
        assert!(view.analysis.drafts.0.is_empty());
        assert!(view.analysis.outcome.is_none() && view.analysis.draft.is_none());
        client.gate().revoke();
        assert!(!view.analysis_enabled());
        view.close_file(cx);
        assert!(view.selected_file_path.is_none());
    })
    .unwrap();
}
