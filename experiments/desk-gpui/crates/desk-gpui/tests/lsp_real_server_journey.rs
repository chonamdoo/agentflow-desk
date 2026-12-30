use super::*;
use crate::diff_pane::{DiffPaneCallbacks, DiffScopeChoice, build_tree_rows};
use desk_protocol::types::{
    SessionFileListResponse, SessionGitStatusFile, SessionGitStatusResponse,
};
use desk_protocol::{
    DeskConfig, DiffChange, DiffFile, DiffResult, DiffScope, StartSessionOutcome,
    StartSessionRequest,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Entity, EntityInputHandler,
    WindowOptions,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SOURCE: &str = "한😀target\nsecond\n";
const FILE: &str = "example.rs";
const MISSING_SERVER_FILE: &str = "other.ts";
const LINKED_FILE: &str = "linked.rs";
const LINKED_SOURCE: &str = "    target\nsecond\n";
const FILES: [(&str, &str); 3] = [
    (FILE, SOURCE),
    (MISSING_SERVER_FILE, SOURCE),
    (LINKED_FILE, LINKED_SOURCE),
];

type Documents = BTreeMap<String, (String, i64)>;

fn fixture_bin() -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}

fn record_document(documents: &mut Documents, document: &Value, text: &Value) {
    let uri = document["uri"].as_str().unwrap();
    let text = text.as_str().unwrap();
    let version = document["version"].as_i64().unwrap();
    documents.insert(uri.to_owned(), (text.to_owned(), version));
    fs::write(
        fixture_bin().join("documents"),
        serde_json::to_vec(documents).unwrap(),
    )
    .unwrap();
}

fn server_document(bin: &Path, path: &str) -> Option<(String, i64)> {
    let documents: Documents =
        serde_json::from_slice(&fs::read(bin.join("documents")).unwrap()).unwrap();
    let suffix = format!("/repo/{path}");
    documents
        .into_iter()
        .find(|(uri, _)| uri.ends_with(&suffix))
        .map(|(_, document)| document)
}

fn hold_changed_reply() {
    let bin = fixture_bin();
    if !bin.join("hold").exists() {
        return;
    }
    fs::write(bin.join("seen"), "").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while bin.join("hold").exists() {
        assert!(Instant::now() < deadline, "held reply was not released");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn fixture_server() {
    if std::env::args().any(|arg| arg == "--version") {
        println!("rust-analyzer 1.0.0");
        return;
    }
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut documents = Documents::new();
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
                let document = &params["textDocument"];
                assert!(!documents.contains_key(document["uri"].as_str().unwrap()));
                record_document(&mut documents, document, &document["text"]);
                continue;
            }
            "textDocument/didChange" => {
                let document = &params["textDocument"];
                let (_, version) = &documents[document["uri"].as_str().unwrap()];
                assert!(document["version"].as_i64().unwrap() > *version);
                let text = &params["contentChanges"][0]["text"];
                record_document(&mut documents, document, text);
                continue;
            }
            "textDocument/definition" | "textDocument/references" => {
                assert_eq!(params["position"], position);
                let uri = params["textDocument"]["uri"].as_str().unwrap();
                let mut locations = vec![json!({"uri":uri,"range":range})];
                if request["method"] == "textDocument/references"
                    && let Some(folder) = uri.strip_suffix(FILE)
                {
                    let linked = format!("{folder}{LINKED_FILE}");
                    locations.push(json!({"uri":linked,"range":range}));
                }
                Value::Array(locations)
            }
            "textDocument/diagnostic" => {
                let (text, _) = &documents[params["textDocument"]["uri"].as_str().unwrap()];
                let message = if text.contains("수정") {
                    hold_changed_reply();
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
    url: String,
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
        url: String::new(),
        server: None,
    };
    for dir in ["bin", "repo", "data", "lock", "home"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let repo = root.join("repo");
    for (path, source) in FILES {
        fs::write(repo.join(path), source).unwrap();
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
        .expect("spawn af-desk-server");
    fixture.server = Some(child);
    let mut line = String::new();
    BufReader::new(fixture.server.as_mut().unwrap().stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let url = ready["url"].as_str().unwrap().to_owned();
    fixture.url = url.clone();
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
    match view.analysis.outcome.as_ref() {
        Some(Err(
            AnalysisFailure::Text(message) | AnalysisFailure::Unavailable { message, .. },
        )) => message,
        _ => panic!("analysis error expected"),
    }
}

fn proofs(view: &DiffPane) -> Proofs {
    let root = &view.file_list.as_ref().unwrap().root;
    view.analysis.ledger.proofs(root, view.analysis.epoch)
}

fn confirmed(view: &DiffPane) -> i64 {
    proofs(view)[FILE].version
}

fn local(text: &str) -> Proof {
    Ok(Held {
        preview: fingerprint(text),
        revision: None,
    })
}

fn preview(proof: &Proof) -> Vec<u8> {
    proof.as_ref().unwrap().preview.clone()
}

fn read(view: &DiffPane, path: &str) -> SessionFileContentResponse {
    let client = view.workbench_client.as_ref().unwrap();
    let session = view.session_id.as_ref().unwrap();
    let runtime = view.live_runtime.as_ref().unwrap();
    runtime
        .block_on(client.read_session_file(session, path))
        .unwrap()
}

fn open(cx: &mut AsyncApp, pane: &Entity<DiffPane>, path: &str, byte: usize) {
    pane.update(cx, |view, cx| {
        let file = read(view, path);
        view.open_file(path.into(), cx);
        view.apply_file_content(path, file);
        view.select_analysis_line(0, byte);
        assert_eq!(view.selected_file_path.as_deref(), Some(path));
        assert!(view.analysis.draft.is_some());
    })
    .unwrap();
}

fn overshadow(cx: &mut AsyncApp, pane: &Entity<DiffPane>, path: &str) -> i64 {
    pane.update(cx, |view, _| {
        let root = &view.file_list.as_ref().unwrap().root;
        let client = view.workbench_client.as_ref().unwrap();
        let runtime = view.live_runtime.as_ref().unwrap();
        let reply = runtime
            .block_on(client.query_lsp(ReadQuery {
                worktree_root: root,
                operation: Operation::Diagnostics,
                path,
                line: 0,
                character: 0,
                buffer_text: "other\n",
            }))
            .unwrap();
        let version = reply.document_version.unwrap();
        assert!(version > proofs(view)[path].version);
        version
    })
    .unwrap()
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
    let file_fresh = file.clone();
    let probe_path = fixture.root.join("repo").join("cache_probe.rs");
    fs::write(&probe_path, "line-one\nline-two\n").unwrap();
    let probe_list = runtime
        .block_on(client.list_session_files(&session_id))
        .unwrap();
    let probe_v1 = runtime
        .block_on(client.read_session_file(&session_id, "cache_probe.rs"))
        .unwrap();
    fs::write(&probe_path, "alpha\nbeta\ngamma\n").unwrap();
    let probe_v2 = runtime
        .block_on(client.read_session_file(&session_id, "cache_probe.rs"))
        .unwrap();
    fs::remove_file(&probe_path).unwrap();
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
        });
        cx.spawn(async move |cx| {
            window
                .update(cx, |_, window, cx| window.draw(cx).clear())
                .unwrap();
            assert!(!probe.lock().unwrap().contains_key("lsp-panel"));
            pane.update(cx, |view, cx| {
                view.set_capabilities(capabilities.clone(), cx);
                assert!(view.analysis_enabled());
                view.select_analysis_line(0, 7);
                view.start_analysis(Operation::Definition, cx);
            })
            .unwrap();
            check_queries(cx, &pane, window, &probe).await;
            let bin = fixture.root.join("bin");
            check_abort_before_request(cx, &pane).await;
            check_lost_reply_and_revert(cx, &pane, &bin).await;
            check_late_reply(cx, &pane, &bin).await;
            let linked = fixture.root.join("repo").join(LINKED_FILE);
            check_linked_draft(cx, &pane, &linked, &bin).await;
            check_drafts_and_navigation(cx, &pane).await;
            check_editing_without_server(cx, &pane, window).await;
            check_connection(cx, &pane, window, &probe, capabilities, &client);
            check_tree_and_viewer_caches(
                cx,
                &pane,
                &session_id,
                probe_list,
                probe_v1,
                probe_v2,
                file_fresh,
            );
            #[cfg(feature = "gallery-observe")]
            check_changed_file_click_boundaries(cx, &fixture, &client).await;
            for (path, source) in FILES {
                assert_eq!(fixture.source(path), source);
            }
            drop(fixture);
            println!(
                "lsp_real_server_journey: PASSED (hidden GPUI, real af-desk-server, external LSP fixture, UTF-8/16, server-confirmed versions, abort before request, lost reply after didChange, hidden draft input guard, late reply, shortened line click, unsynced draft navigation guard, unproven target guard, server-confirmed cross-file navigation, cancelled navigation, newer server text kept after stale navigation, external target change guard, revert, edit+move, line break guard, drafts across files, source unchanged, no-server editing, project and connection guard, tree and viewer cache invalidation, monorepo nested same-name & separate worktree changed-file click boundaries)"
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
        assert!(proofs(view).is_empty());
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

async fn start_held_change(cx: &mut AsyncApp, pane: &Entity<DiffPane>, bin: &Path) -> i64 {
    let _ = fs::remove_file(bin.join("seen"));
    fs::write(bin.join("hold"), "").unwrap();
    let before = pane
        .update(cx, |view, cx| {
            let before = confirmed(view);
            replace_line(view, "한😀target수정");
            view.start_analysis(Operation::Diagnostics, cx);
            before
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !bin.join("seen").exists() {
        assert!(Instant::now() < deadline, "didChange was not observed");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    before
}

async fn check_abort_before_request(cx: &mut AsyncApp, pane: &Entity<DiffPane>) {
    let idle = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let first = pane
        .update(cx, |view, cx| {
            let first = confirmed(view);
            let runtime = view.live_runtime.replace(idle.clone());
            replace_line(view, "한😀target수정");
            view.start_analysis(Operation::Diagnostics, cx);
            assert!(view.analysis.pending);
            view.analysis.task.as_ref().unwrap().abort();
            view.live_runtime = runtime;
            first
        })
        .unwrap();
    idle.block_on(tokio::task::yield_now());
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(error(view), INTERRUPTED);
        replace_line(view, "한😀target");
        view.start_analysis(Operation::Diagnostics, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.read_with(cx, |view, _| {
        assert_eq!(report(view).rows[0].message, "original");
        assert_eq!(report(view).reply.document_version, Some(first));
        assert_eq!(confirmed(view), first);
    })
    .unwrap();
}

async fn check_lost_reply_and_revert(cx: &mut AsyncApp, pane: &Entity<DiffPane>, bin: &Path) {
    let first = start_held_change(cx, pane, bin).await;
    pane.read_with(cx, |view, _| {
        assert!(view.analysis.pending);
        view.analysis.task.as_ref().unwrap().abort();
    })
    .unwrap();
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(error(view), INTERRUPTED);
        assert!(view.analysis.task.is_none());
        assert!(!proofs(view).contains_key(FILE));
        replace_line(view, "한😀target");
        view.start_analysis(Operation::Diagnostics, cx);
    })
    .unwrap();
    cx.background_executor()
        .timer(Duration::from_millis(100))
        .await;
    pane.read_with(cx, |view, _| {
        assert!(view.analysis.pending);
        assert!(!proofs(view).contains_key(FILE));
    })
    .unwrap();
    fs::remove_file(bin.join("hold")).unwrap();
    settled(pane, cx).await;
    pane.update(cx, |view, cx| {
        assert_eq!(report(view).rows[0].message, "original");
        assert_eq!(confirmed(view), first + 2);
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
            let edited = "한😀target수정\nsecond\n".to_owned();
            assert_eq!(server_document(bin, FILE), Some((edited, changed)));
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

async fn check_late_reply(cx: &mut AsyncApp, pane: &Entity<DiffPane>, bin: &Path) {
    let before = start_held_change(cx, pane, bin).await;
    let late = pane
        .update(cx, |view, cx| {
            let late = view.analysis.task.take().unwrap();
            replace_line(view, "한😀target");
            view.start_analysis(Operation::Diagnostics, cx);
            late
        })
        .unwrap();
    assert!(!late.is_finished());
    fs::remove_file(bin.join("hold")).unwrap();
    settled(pane, cx).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !late.is_finished() {
        assert!(Instant::now() < deadline, "late reply did not arrive");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    cx.background_executor()
        .timer(Duration::from_millis(50))
        .await;
    pane.read_with(cx, |view, _| {
        assert_eq!(report(view).rows[0].message, "original");
        assert_eq!(confirmed(view), before + 2);
        assert_eq!(proofs(view)[FILE].preview, fingerprint(SOURCE));
        assert_eq!(
            server_document(bin, FILE),
            Some((SOURCE.to_owned(), before + 2))
        );
    })
    .unwrap();
}

fn assert_blocked(cx: &mut AsyncApp, pane: &Entity<DiffPane>, proof: Proof, reason: &'static str) {
    pane.update(cx, |view, cx| {
        view.follow_location(LINKED_FILE.into(), 0, 3, proof, cx);
        assert!(!view.analysis.pending && view.analysis.task.is_none());
        assert_eq!(error(view), reason);
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
    })
    .unwrap();
}

async fn follow_linked(cx: &mut AsyncApp, pane: &Entity<DiffPane>, proof: Proof) {
    pane.update(cx, |view, cx| {
        view.follow_location(LINKED_FILE.into(), 0, 3, proof, cx);
        assert!(view.analysis.pending);
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
    })
    .unwrap();
    settled(pane, cx).await;
}

async fn assert_refused(
    cx: &mut AsyncApp,
    pane: &Entity<DiffPane>,
    proof: Proof,
    reason: &'static str,
) {
    follow_linked(cx, pane, proof).await;
    pane.read_with(cx, |view, _| {
        assert_eq!(error(view), reason);
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
    })
    .unwrap();
}

async fn assert_followed(cx: &mut AsyncApp, pane: &Entity<DiffPane>, proof: Proof, text: &str) {
    follow_linked(cx, pane, proof).await;
    pane.read_with(cx, |view, _| {
        assert_eq!(view.selected_file_path.as_deref(), Some(LINKED_FILE));
        assert!(view.analysis_enabled() && view.analysis.outcome.is_none());
        let draft = view.analysis.draft.as_ref().unwrap();
        assert_eq!(view.analysis.line, 0);
        assert_eq!((draft.text(), draft.cursor_utf8()), (text, 3));
    })
    .unwrap();
}

async fn diagnose_linked(cx: &mut AsyncApp, pane: &Entity<DiffPane>) {
    pane.update(cx, |view, cx| {
        assert_eq!(view.selected_file_path.as_deref(), Some(LINKED_FILE));
        view.start_analysis(Operation::Diagnostics, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.read_with(cx, |view, _| {
        assert_eq!(report(view).rows[0].message, "original");
    })
    .unwrap();
}

async fn linked_reference(cx: &mut AsyncApp, pane: &Entity<DiffPane>) -> Proof {
    pane.update(cx, |view, cx| {
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
        view.select_analysis_line(0, 7);
        view.start_analysis(Operation::References, cx);
    })
    .unwrap();
    settled(pane, cx).await;
    pane.read_with(cx, |view, _| {
        let rows = &report(view).rows;
        let row = rows.iter().find(|row| row.path == LINKED_FILE).unwrap();
        assert_eq!((row.line, row.byte), (0, 3));
        row.proof.clone()
    })
    .unwrap()
}

async fn check_linked_draft(cx: &mut AsyncApp, pane: &Entity<DiffPane>, linked: &Path, bin: &Path) {
    let edited = "  edit\nsecond\n";
    let shifted = "new line\n    target\nsecond\n";
    let proof = linked_reference(cx, pane).await;
    assert_eq!(proof, Err(UNPROVEN));
    assert_blocked(cx, pane, proof, UNPROVEN);

    assert_blocked(cx, pane, local(LINKED_SOURCE), UNVERIFIABLE);
    assert_eq!(server_document(bin, LINKED_FILE), None);

    open(cx, pane, LINKED_FILE, 3);
    diagnose_linked(cx, pane).await;
    assert_eq!(
        server_document(bin, LINKED_FILE),
        Some((LINKED_SOURCE.to_owned(), 1))
    );
    open(cx, pane, FILE, 7);
    let proof = linked_reference(cx, pane).await;
    assert_eq!(preview(&proof), fingerprint(LINKED_SOURCE));
    pane.update(cx, |view, cx| {
        view.follow_location(LINKED_FILE.into(), 0, 3, proof.clone(), cx);
        assert!(view.analysis.pending);
        view.select_analysis_line(1, 0);
        assert!(!view.analysis.pending && view.analysis.outcome.is_none());
        view.select_analysis_line(0, 7);
    })
    .unwrap();
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    assert_followed(cx, pane, proof, "    target").await;
    assert_eq!(
        server_document(bin, LINKED_FILE),
        Some((LINKED_SOURCE.to_owned(), 1))
    );
    open(cx, pane, FILE, 7);
    let proof = linked_reference(cx, pane).await;
    let newer = overshadow(cx, pane, LINKED_FILE);
    let held = Some(("other\n".to_owned(), newer));
    assert_eq!(server_document(bin, LINKED_FILE), held);
    assert_refused(cx, pane, proof, UNVERIFIABLE).await;
    assert_eq!(server_document(bin, LINKED_FILE), held);
    let proof = linked_reference(cx, pane).await;
    assert_eq!(server_document(bin, LINKED_FILE), held);
    assert_eq!(overshadow(cx, pane, LINKED_FILE), newer);
    assert_eq!(server_document(bin, LINKED_FILE), held);
    assert_eq!(preview(&proof), fingerprint(LINKED_SOURCE));
    fs::write(linked, shifted).unwrap();
    assert_refused(cx, pane, proof, MISMATCH).await;
    let proof = linked_reference(cx, pane).await;
    assert_eq!(proof, Err(MISMATCH));
    assert_blocked(cx, pane, proof, MISMATCH);
    fs::write(linked, LINKED_SOURCE).unwrap();

    open(cx, pane, LINKED_FILE, 3);
    pane.update(cx, |view, _| {
        let cursor = |view: &DiffPane| {
            let draft = view.analysis.draft.as_ref().unwrap();
            (view.analysis.line, draft.cursor_utf8())
        };
        view.select_analysis_row(0);
        assert_eq!(cursor(view), (0, 4));
        replace_line(view, "x");
        assert_eq!(cursor(view), (0, 1));
        view.select_analysis_row(0);
        assert_eq!(cursor(view), (0, 0));
        view.select_analysis_row(1);
        assert_eq!(cursor(view), (1, 0));
        view.select_analysis_row(0);
        assert_eq!(cursor(view), (0, 0));
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "x");
        replace_line(view, "  edit");
        view.select_analysis_row(0);
        assert_eq!(cursor(view), (0, 2));
    })
    .unwrap();

    open(cx, pane, FILE, 7);
    let proof = linked_reference(cx, pane).await;
    assert_eq!(proof, Err(MISMATCH));
    assert_blocked(cx, pane, proof, MISMATCH);

    open(cx, pane, LINKED_FILE, 3);
    diagnose_linked(cx, pane).await;
    assert_eq!(
        server_document(bin, LINKED_FILE),
        Some((edited.to_owned(), newer + 1))
    );
    open(cx, pane, FILE, 7);
    let proof = linked_reference(cx, pane).await;
    assert_eq!(preview(&proof), fingerprint(edited));
    assert_followed(cx, pane, proof, "  edit").await;
    assert_eq!(
        server_document(bin, LINKED_FILE),
        Some((edited.to_owned(), newer + 1))
    );
    open(cx, pane, FILE, 7);
}

async fn check_drafts_and_navigation(cx: &mut AsyncApp, pane: &Entity<DiffPane>) {
    let original = local(SOURCE);
    let edited = local("x\nsecond\n");
    pane.update(cx, |view, cx| {
        replace_line(view, "x");
        view.follow_location(FILE.into(), 1, 0, original.clone(), cx);
        assert_eq!(error(view), MISMATCH);
        assert_eq!(view.analysis.line, 0);
        view.start_analysis(Operation::Diagnostics, cx);
        view.follow_location(FILE.into(), 1, 0, edited.clone(), cx);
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
        view.follow_location(MISSING_SERVER_FILE.into(), 0, 7, original.clone(), cx);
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

        view.follow_location(MISSING_SERVER_FILE.into(), 0, 7, original.clone(), cx);
        assert!(!view.analysis.pending);
        assert_eq!(error(view), UNVERIFIABLE);
        assert_eq!(view.selected_file_path.as_deref(), Some(FILE));
    })
    .unwrap();
    open(cx, pane, MISSING_SERVER_FILE, 7);
    pane.read_with(cx, |view, _| {
        assert!(view.analysis.outcome.is_none());
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "한😀target");
    })
    .unwrap();
    open(cx, pane, FILE, 1);
    pane.read_with(cx, |view, _| {
        assert_eq!(view.analysis.draft.as_ref().unwrap().text(), "x");
    })
    .unwrap();
    open(cx, pane, MISSING_SERVER_FILE, 7);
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
                assert!(!proofs(view).contains_key(MISSING_SERVER_FILE));
                view.focus_filter(window, cx);
                assert!(view.input_focused());
                assert!(!view.file_filter_focused());
                view.replace_text_in_range(None, "변경", window, cx);
                assert!(view.analysis.outcome.is_none());
                assert_eq!(view.active_filter_composer().text(), "한😀변경target");
                for text in ["a\rb", "a\nb", "a\r\nb"] {
                    view.replace_text_in_range(None, text, window, cx);
                    assert_eq!(error(view), LINE_BREAK);
                    assert_eq!(view.active_filter_composer().text(), "한😀변경target");
                }

                let texts = |view: &DiffPane| {
                    let draft = view.analysis.draft.as_ref().unwrap();
                    (
                        view.filter_composer.text().to_owned(),
                        draft.text().to_owned(),
                    )
                };
                let kept = "한😀변경target".to_owned();
                view.file_loading = true;
                assert!(!view.analysis_enabled());
                view.replace_text_in_range(None, "숨김", window, cx);
                view.replace_and_mark_text_in_range(None, "숨김", None, window, cx);
                assert_eq!(texts(view), (String::new(), kept.clone()));
                view.focus_filter(window, cx);
                assert!(view.file_filter_focused());
                view.replace_text_in_range(None, "찾기", window, cx);
                assert_eq!(view.active_filter_composer().text(), "찾기");
                assert_eq!(texts(view), ("찾기".to_owned(), kept.clone()));
                view.file_loading = false;
                assert!(view.analysis_enabled());
                view.replace_text_in_range(None, "숨김", window, cx);
                assert_eq!(texts(view), ("찾기".to_owned(), kept.clone()));
                view.file_loading = true;
                view.clear_filter(cx);
                assert_eq!(texts(view), (String::new(), kept.clone()));
                view.file_loading = false;
                view.focus_filter(window, cx);
                assert_eq!(view.active_filter_composer().text(), kept);
            });
            window.draw(cx).clear();
        })
        .unwrap();
}

fn check_connection(
    cx: &mut AsyncApp,
    pane: &Entity<DiffPane>,
    window: AnyWindowHandle,
    probe: &crate::bots_pane::LayoutProbe,
    capabilities: Option<desk_protocol::Capabilities>,
    client: &DeskClient,
) {
    probe.lock().unwrap().clear();
    pane.update(cx, |view, cx| {
        view.set_capabilities(None, cx);
        assert!(!view.analysis_enabled());
    })
    .unwrap();
    window
        .update(cx, |_, window, cx| window.draw(cx).clear())
        .unwrap();
    assert!(!probe.lock().unwrap().contains_key("lsp-panel"));
    pane.update(cx, |view, cx| {
        view.set_capabilities(capabilities, cx);
        assert!(view.analysis_enabled());
        view.select_analysis_line(0, 7);
        view.start_analysis(Operation::Definition, cx);
        assert!(view.analysis.pending);
        client.gate().advance_connection_cycle();
        view.sync_analysis_connection();
        assert!(!view.analysis.pending && proofs(view).is_empty());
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

fn check_tree_and_viewer_caches(
    cx: &mut AsyncApp,
    pane: &Entity<DiffPane>,
    session_id: &str,
    probe_list: SessionFileListResponse,
    probe_v1: SessionFileContentResponse,
    probe_v2: SessionFileContentResponse,
    file_fresh: SessionFileContentResponse,
) {
    pane.update(cx, |view, cx| {
        let assert_tree_matches = |view: &mut DiffPane| {
            let changed = view.changed_files();
            let entries = view
                .file_list
                .as_ref()
                .map(|list| list.entries.as_slice())
                .unwrap_or(&[]);
            let expected = build_tree_rows(
                entries,
                &changed,
                &view.expanded_dirs,
                view.active_filter_composer().text(),
                view.only_changed,
            );
            let actual = view.cached_tree_rows(&changed);
            assert_eq!(actual.as_slice(), expected.as_slice());
            actual
        };
        fn viewer_text(lines: &[gpui::SharedString]) -> Vec<&str> {
            lines.iter().map(gpui::SharedString::as_ref).collect()
        }

        let t0 = assert_tree_matches(view);
        assert!(t0.iter().any(|r| r.path == FILE));
        assert!(!t0.iter().any(|r| r.path == "cache_probe.rs"));
        let t1 = view.cached_tree_rows(&view.changed_files());
        assert!(Arc::ptr_eq(&t0, &t1));

        view.apply_file_list(probe_list.clone());
        let t2 = assert_tree_matches(view);
        assert!(!Arc::ptr_eq(&t1, &t2));
        assert!(t2.iter().any(|r| r.path == "cache_probe.rs"));
        assert!(Arc::ptr_eq(
            &t2,
            &view.cached_tree_rows(&view.changed_files())
        ));

        view.apply_git_status(SessionGitStatusResponse {
            branch: Some("main".to_string()),
            base_branch: None,
            ahead: 0,
            behind: 0,
            files: vec![SessionGitStatusFile {
                path: "cache_probe.rs".to_string(),
                status: "??".to_string(),
                session_path: Some("cache_probe.rs".to_string()),
                project_path: Some("cache_probe.rs".to_string()),
            }],
        });
        let t3 = assert_tree_matches(view);
        assert!(!Arc::ptr_eq(&t2, &t3));
        assert!(t3.iter().any(|r| r.path == "cache_probe.rs" && r.dirty));

        view.apply_result(
            session_id.to_string(),
            DiffResult {
                scope: DiffScope::Uncommitted,
                files: vec![DiffFile {
                    path: LINKED_FILE.to_string(),
                    previous_path: None,
                    session_path: Some(LINKED_FILE.to_string()),
                    project_path: Some(LINKED_FILE.to_string()),
                    change: DiffChange::Modify,
                    additions: 1,
                    deletions: 0,
                    binary: false,
                    patch: String::new(),
                }],
                turns: Vec::new(),
                against: None,
            },
        );
        let t4 = assert_tree_matches(view);
        assert!(!Arc::ptr_eq(&t3, &t4));
        assert!(
            t4.iter()
                .any(|r| r.path == LINKED_FILE && r.dirty && r.change == Some(DiffChange::Modify))
        );

        view.open_file("cache_probe.rs".to_string(), cx);
        let v_empty = view.cached_viewer_lines();
        assert!(v_empty.is_empty());

        view.apply_file_content("cache_probe.rs", probe_v1.clone());
        let v0 = view.cached_viewer_lines();
        assert!(!Arc::ptr_eq(&v_empty, &v0));
        assert_eq!(viewer_text(&v0), vec!["line-one", "line-two"]);
        assert!(Arc::ptr_eq(&v0, &view.cached_viewer_lines()));

        view.apply_file_content("cache_probe.rs", probe_v1);
        assert!(Arc::ptr_eq(&v0, &view.cached_viewer_lines()));

        view.apply_file_content("cache_probe.rs", probe_v2);
        let v1 = view.cached_viewer_lines();
        assert!(!Arc::ptr_eq(&v0, &v1));
        assert_eq!(viewer_text(&v1), vec!["alpha", "beta", "gamma"]);

        view.open_file(FILE.to_string(), cx);
        let v2 = view.cached_viewer_lines();
        assert!(!Arc::ptr_eq(&v1, &v2));
        assert!(v2.is_empty());

        view.apply_file_content(FILE, file_fresh.clone());
        let v3 = view.cached_viewer_lines();
        assert!(!Arc::ptr_eq(&v2, &v3));
        assert_eq!(viewer_text(&v3), SOURCE.lines().collect::<Vec<_>>());

        view.close_file(cx);
        let v4 = view.cached_viewer_lines();
        assert!(!Arc::ptr_eq(&v3, &v4));
        assert!(v4.is_empty());

        view.open_file(FILE.to_string(), cx);
        view.apply_file_content(FILE, file_fresh.clone());
        let t_pre_switch = assert_tree_matches(view);
        let v_pre_switch = view.cached_viewer_lines();
        assert!(!t_pre_switch.is_empty());
        assert!(!v_pre_switch.is_empty());

        view.begin_session_load("other-session-cache-check");
        let t_after_switch = assert_tree_matches(view);
        let v_after_switch = view.cached_viewer_lines();
        assert!(!Arc::ptr_eq(&t_pre_switch, &t_after_switch));
        assert!(t_after_switch.is_empty());
        assert!(!Arc::ptr_eq(&v_pre_switch, &v_after_switch));
        assert!(v_after_switch.is_empty());

        view.apply_file_list(probe_list);
        view.open_file(FILE.to_string(), cx);
        view.apply_file_content(FILE, file_fresh);
        let t_pre_clear = assert_tree_matches(view);
        let v_pre_clear = view.cached_viewer_lines();
        assert!(!t_pre_clear.is_empty());
        assert!(!v_pre_clear.is_empty());

        view.clear_session();
        let t_after_clear = assert_tree_matches(view);
        let v_after_clear = view.cached_viewer_lines();
        assert!(!Arc::ptr_eq(&t_pre_clear, &t_after_clear));
        assert!(t_after_clear.is_empty());
        assert!(!Arc::ptr_eq(&v_pre_clear, &v_after_clear));
        assert!(v_after_clear.is_empty());
    })
    .unwrap();
}

#[cfg(feature = "gallery-observe")]
async fn check_changed_file_click_boundaries(
    cx: &mut AsyncApp,
    fixture: &Fixture,
    client: &DeskClient,
) {
    use gpui::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    };

    let mono = fixture.root.join("mono-click-4630");
    let api_dir = mono.join("packages/api");
    let nested_dir = api_dir.join("packages/api/src");
    let api_v2_dir = mono.join("packages/api-v2/src");
    let wt_dir = fixture.root.join("wt-click-4630");
    fs::create_dir_all(api_dir.join("src")).unwrap();
    fs::create_dir_all(&nested_dir).unwrap();
    fs::create_dir_all(&api_v2_dir).unwrap();

    let run_git = |cwd: &Path, args: &[&str]| {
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
    };
    run_git(&mono, &["init", "-b", "main"]);
    fs::write(api_dir.join("src/lib.rs"), "REAL-API-BASE-4630\n").unwrap();
    fs::write(nested_dir.join("lib.rs"), "NESTED-API-BASE-4630\n").unwrap();
    fs::write(api_v2_dir.join("lib.rs"), "SIBLING-V2-BASE-4630\n").unwrap();
    run_git(&mono, &["add", "."]);
    run_git(&mono, &["commit", "-m", "base"]);
    run_git(
        &mono,
        &[
            "worktree",
            "add",
            "-b",
            "wt-4630",
            wt_dir.to_str().unwrap(),
        ],
    );

    fs::write(api_dir.join("src/lib.rs"), "REAL-API-MOD-4630\n").unwrap();
    fs::write(nested_dir.join("lib.rs"), "NESTED-API-MOD-4630\n").unwrap();
    fs::write(api_v2_dir.join("lib.rs"), "SIBLING-V2-MOD-4630\n").unwrap();
    fs::write(wt_dir.join("packages/api/src/lib.rs"), "WT-ONLY-MOD-4630\n").unwrap();

    let url = fixture.url.as_str();
    let token = format!("gpui-ls5-local-owner-{}-test-only", std::process::id());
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
    let click_client = DeskClient::new(DeskConfig::new(url, &token).unwrap()).unwrap();
    let _ = client;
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
    let probe = crate::bots_pane::LayoutProbe::default();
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
                if let crate::backend::BackendMsg::FileViewerOpenRequested {
                    project_id,
                    path,
                    ..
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
                window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                    gpui::point(gpui::px(0.0), gpui::px(0.0)),
                    gpui::size(gpui::px(420.0), gpui::px(820.0)),
                ))),
                ..Default::default()
            },
            |_, _| click_pane.clone(),
        )
        .unwrap()
        .into();

    const SUMMARY_TILE_PROBE_KEYS: [&str; 4] = [
        "summary-changed-file[0]",
        "summary-changed-file[1]",
        "summary-changed-file[2]",
        "summary-changed-file[3]",
    ];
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
            view.set_tab(crate::diff_pane::InspectorTab::Files, cx);
            view.apply_file_list(sub_files);
            view.apply_result(sub_sid.clone(), sub_diff);
            view.apply_git_status(sub_git);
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
    let fv_nested = fv_events.lock().unwrap().pop().expect("project viewer open");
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
        .update(cx, |view, cx| view.close_file(cx))
        .unwrap();
    click_tile(cx, sibling_ix);
    assert!(fv_events.lock().unwrap().is_empty());
    assert!(read_events.lock().unwrap().is_empty());

    click_pane
        .update(cx, |view, cx| {
            view.set_inspector_context(true, Some(&root_proj), cx);
            view.begin_session_load(&wt_sid);
            assert_eq!(view.pipe_inspector_refresh().2, None);
            view.set_workspace_context(None, None, Some(wt_dir.to_string_lossy().into_owned()));
            view.set_tab(crate::diff_pane::InspectorTab::Files, cx);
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
        .update(cx, |view, _| {
            view.begin_session_load("fresh-session-4630");
            assert_eq!(view.pipe_inspector_refresh().2, None);
        })
        .unwrap();
    let _ = fs::remove_dir_all(&mono);
    let _ = fs::remove_dir_all(&wt_dir);
}
