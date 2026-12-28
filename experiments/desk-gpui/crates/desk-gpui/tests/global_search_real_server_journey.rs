use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::recall::{MemoryStatus, QuoteRef};
use desk_protocol::{
    DeskClient, DeskConfig, DeskError, ServerTranscriptSearchHit, ServerTranscriptSearchQuery,
    StartSessionOutcome, StartSessionRequest, WhenBusy,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Bounds, Entity, EntityInputHandler,
    Keystroke, Modifiers, Window, WindowBounds, WindowOptions, point, px, size,
};

use crate::backend::BackendController;
use crate::global_search_modal::{
    GlobalSearchCallbacks, GlobalSearchClickProbe, GlobalSearchModal, SearchErrorKind,
    SearchSessionMeta,
};
use crate::theme::ThemeMode;
use crate::thread_pane::ThreadPane;

fn verify_project_picker(
    cx: &mut App,
    projects: &[desk_protocol::Project],
    expected_id: &str,
) -> Result<(), String> {
    for (mode, width, height) in [
        (ThemeMode::Light, 1440.0, 900.0),
        (ThemeMode::Dark, 900.0, 480.0),
    ] {
        let entries = crate::project_directory(projects, crate::ProjectPicker::Switch);
        if entries.len() != 100 {
            return Err(format!("expected 100 live projects, got {}", entries.len()));
        }
        let last = entries.last().expect("100 entries").id.clone();
        let picks = Rc::new(RefCell::new(Vec::<String>::new()));
        let callback = Rc::clone(&picks);
        let holder = Rc::new(RefCell::new(None));
        let output = Rc::clone(&holder);
        let picker = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(width), px(height)),
                    ))),
                    show: false,
                    focus: true,
                    ..Default::default()
                },
                move |_, cx| {
                    let entity = cx.new(|cx| {
                        let mut modal = GlobalSearchModal::new(
                            cx,
                            GlobalSearchCallbacks {
                                on_search: Arc::new(|_, _, _| {
                                    panic!("project names reached transcript search")
                                }),
                                on_jump: Arc::new(|_, _, _| {
                                    panic!("project selection jumped to a transcript")
                                }),
                                on_close: Arc::new(|| {}),
                            },
                        );
                        modal.set_theme_mode(mode, cx);
                        modal.open_directory(
                            "프로젝트 전환",
                            entries,
                            Some(Rc::new(move |id, _, _| {
                                callback.borrow_mut().push(id.to_owned())
                            })),
                            cx,
                        );
                        modal
                    });
                    *output.borrow_mut() = Some(entity.clone());
                    entity
                },
            )
            .map_err(|e| format!("open project picker: {e}"))?;
        let modal = holder.borrow_mut().take().ok_or("missing picker entity")?;
        let window: AnyWindowHandle = picker.into();
        window
            .update(cx, |_, window, cx| {
                let key = |name: &str, window: &mut Window, cx: &mut App| {
                    window.dispatch_keystroke(
                        Keystroke {
                            modifiers: Modifiers::default(),
                            key: name.to_owned(),
                            key_char: None,
                        },
                        cx,
                    );
                    window.draw(cx).clear();
                };
                modal.update(cx, |m, cx| m.open_and_focus(window, cx));
                window.draw(cx).clear();
                key("end", window, cx);
                key("enter", window, cx);
                modal.update(cx, |m, cx| {
                    let next = Rc::clone(&picks);
                    m.open_directory(
                        "프로젝트 전환",
                        crate::project_directory(projects, crate::ProjectPicker::Switch),
                        Some(Rc::new(move |id, _, _| {
                            next.borrow_mut().push(id.to_owned())
                        })),
                        cx,
                    );
                    m.open_and_focus(window, cx);
                    m.replace_text_in_range(None, "없는결과", window, cx);
                });
                window.draw(cx).clear();
                key("enter", window, cx);
                modal.update(cx, |m, cx| {
                    m.replace_text_in_range(Some(0..4), "한글끝번호100", window, cx);
                });
                window.draw(cx).clear();
                key("enter", window, cx);
                window.remove_window();
            })
            .map_err(|e| format!("drive project picker: {e}"))?;
        if picks.borrow().as_slice() != [last, expected_id.to_owned()] {
            return Err(format!(
                "End, empty and Korean selection: {:?}",
                picks.borrow()
            ));
        }
    }
    Ok(())
}

fn http_patch_json(
    base_url: &str,
    token: &str,
    path: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(base_url)
        .trim_end_matches('/');
    let body_bytes = serde_json::to_vec(body).map_err(|e| format!("serialize PATCH: {e}"))?;
    let mut stream =
        TcpStream::connect(host_port).map_err(|e| format!("connect PATCH {path}: {e}"))?;
    let req = format!(
        "PATCH {path} HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    stream
        .write_all(req.as_bytes())
        .and_then(|()| stream.write_all(&body_bytes))
        .map_err(|e| format!("write PATCH {path}: {e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read PATCH {path}: {e}"))?;
    let (head, resp_body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed PATCH response for {path}"))?;
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") && !status_line.contains(" 201 ") {
        return Err(format!(
            "PATCH {path} unexpected status={status_line} body={resp_body}"
        ));
    }
    serde_json::from_str(resp_body).map_err(|e| format!("parse PATCH {path}: {e}"))
}

fn http_delete_json(base_url: &str, token: &str, path: &str) -> Result<serde_json::Value, String> {
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(base_url)
        .trim_end_matches('/');
    let mut stream =
        TcpStream::connect(host_port).map_err(|e| format!("connect DELETE {path}: {e}"))?;
    let req = format!(
        "DELETE {path} HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write DELETE {path}: {e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read DELETE {path}: {e}"))?;
    let (head, resp_body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed DELETE response for {path}"))?;
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") && !status_line.contains(" 204 ") {
        return Err(format!(
            "DELETE {path} unexpected status={status_line} body={resp_body}"
        ));
    }
    if resp_body.trim().is_empty() {
        Ok(serde_json::json!({ "ok": true }))
    } else {
        serde_json::from_str(resp_body).map_err(|e| format!("parse DELETE {path}: {e}"))
    }
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_guarded_server(
    server_bin: &Path,
    root: &Path,
    token_file: &Path,
    migrations_dir: &Path,
    port: u16,
    version: &str,
) -> Result<(String, ChildGuard), String> {
    let port_str = port.to_string();
    let mut cmd = Command::new(server_bin);
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        &port_str,
        "--version",
        version,
    ])
    .arg("--token-file")
    .arg(token_file)
    .arg("--lock-home")
    .arg(root.join("lock"))
    .arg("--data-dir")
    .arg(root.join("data"))
    .arg("--migrations-dir")
    .arg(migrations_dir)
    .env_clear()
    .env("PATH", root.join("bin"))
    .env("HOME", root.join("home"))
    .env("AFDESK_HOME", root.join("afdesk-home"))
    .env("AFDESK_DATA_DIR", root.join("data"))
    .env("AFDESK_LOCK_HOME", root.join("lock"))
    .env("AFDESK_TEST", "1")
    .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
    .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
    .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
    .env_remove("AGY_HOME")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn af-desk-server ({version}): {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("missing af-desk-server stdout ({version})"))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    let _ = tx.send(Err(
                        "af-desk-server exited before emitting ready".to_string()
                    ));
                    break;
                }
                Ok(_) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim())
                        && v["ready"] == true
                        && let Some(u) = v["url"].as_str()
                    {
                        let _ = tx.send(Ok(u.to_string()));
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(format!("read ready line: {e}")));
                    break;
                }
            }
        }
    });
    match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(url)) => Ok((url, ChildGuard(Some(child)))),
        Ok(Err(err)) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(err)
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(format!(
                "timed out waiting 15s for af-desk-server ready ({version})"
            ))
        }
    }
}

fn verify_global_search_real_server_e2e(cx: &mut App) -> Result<RecallStage, String> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .ancestors()
        .find(|a| {
            a.join("server-rs/Cargo.toml").is_file()
                && a.join("server-rs/crates/af-desk-db/migrations").is_dir()
        })
        .ok_or_else(|| "locate repo root".to_string())?
        .to_path_buf();
    let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");
    let server_bin = if let Some(explicit) = std::env::var_os("AF_DESK_SERVER_BIN")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        explicit
    } else {
        let target_dir = std::env::var_os("CARGO_TARGET_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| repo_root.join("server-rs/target"));
        let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()))
            .current_dir(&repo_root)
            .args([
                "build",
                "--locked",
                "--quiet",
                "--manifest-path",
                &repo_root.join("server-rs/Cargo.toml").display().to_string(),
                "--target-dir",
                &target_dir.display().to_string(),
                "-p",
                "af-desk-server",
                "--bin",
                "af-desk-server",
            ])
            .status()
            .map_err(|e| format!("spawn cargo build af-desk-server: {e}"))?;
        if !status.success() {
            return Err("cargo build af-desk-server failed".to_string());
        }
        target_dir.join(format!(
            "debug/af-desk-server{}",
            std::env::consts::EXE_SUFFIX
        ))
    };
    if !server_bin.is_file() {
        return Err(format!(
            "af-desk-server missing at {}",
            server_bin.display()
        ));
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-g21-e2e-{}-{nanos}", std::process::id()));
    for sub in ["home", "afdesk-home", "data", "lock", "bin", "project"] {
        std::fs::create_dir_all(root.join(sub))
            .map_err(|e| format!("create temp dir {sub}: {e}"))?;
    }
    let dir_guard = TempDirGuard(root.clone());

    let claude_bin = root.join("bin/claude");
    std::fs::write(
        &claude_bin,
        "#!/bin/sh\nprintf '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\",\"session_id\":\"fake-res-1\"}\\n'\nexit 0\n",
    )
    .map_err(|e| format!("write fake claude: {e}"))?;
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod fake claude: {e}"))?;
    std::fs::write(
        root.join("data/tools.lock.json"),
        serde_json::json!({
            "schema": 1,
            "providers": {
                "claude": { "path": claude_bin.display().to_string() }
            }
        })
        .to_string(),
    )
    .map_err(|e| format!("write tools.lock.json: {e}"))?;

    std::fs::write(
        root.join("data/settings.json"),
        serde_json::json!({"sessions":{"conversationQuote":true}}).to_string(),
    )
    .map_err(|e| format!("write isolated conversation settings: {e}"))?;
    let token = "g21-e2e-token-0123456789abcdef0123456789abcdef";
    let token_file = root.join("install-token");
    std::fs::write(&token_file, format!("{token}\n"))
        .map_err(|e| format!("write token file: {e}"))?;
    std::fs::set_permissions(&token_file, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod token file: {e}"))?;

    let (base_url, child_guard) = spawn_guarded_server(
        &server_bin,
        &root,
        &token_file,
        &migrations_dir,
        0,
        "0.1.0-g21-e2e",
    )?;
    let bound_port: u16 = base_url
        .rsplit(':')
        .next()
        .and_then(|s| s.trim_end_matches('/').parse().ok())
        .ok_or_else(|| format!("parse server port from {base_url}"))?;

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("build tokio runtime: {e}"))?,
    );
    let client = DeskClient::new(
        DeskConfig::new(&base_url, token).map_err(|e| format!("desk config: {e}"))?,
    )
    .map_err(|e| format!("desk client: {e}"))?;
    let mut ids = HashSet::new();
    let mut last_id = String::new();
    for index in 1..=100 {
        let folder = root.join("project").join(format!("picker-{index:03}"));
        std::fs::create_dir_all(&folder).map_err(|e| format!("picker {index}: {e}"))?;
        let reply = super::composer_real_server_journey::http_post_json(
            &base_url,
            token,
            "/api/projects",
            &serde_json::json!({
                "name": format!("한글 프로젝트 이름이 긴 작업 공간의 선택 검증 · 한글끝번호{index:03}"),
                "path": folder,
            }),
        );
        last_id = reply["project"]["id"]
            .as_str()
            .ok_or_else(|| format!("missing project ID for {index}"))?
            .to_owned();
        ids.insert(last_id.clone());
    }
    let mut snapshot = rt
        .block_on(client.get_snapshot())
        .map_err(|e| format!("project snapshot: {e}"))?;
    snapshot.projects.retain(|p| ids.contains(&p.id));
    verify_project_picker(cx, &snapshot.projects, &last_id)?;
    let session_id = rt.block_on(async {
        let outcome = client
            .start_session_with_input(
                &StartSessionRequest {
                    provider: Some("claude".to_string()),
                    project_id: Some(last_id.clone()),
                    purpose: Some("Search E2E".to_string()),
                    title: Some("G21 Search Session".to_string()),
                    create_worktree: Some(false),
                    ..Default::default()
                },
                Some("G21-E2E-MATCH item #00"),
                &[],
            )
            .await
            .map_err(|e| format!("start_session_with_input: {e}"))?;
        let sid = match outcome {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => return Err(format!("unexpected StartSessionOutcome: {other:?}")),
        };
        for idx in 1..=54usize {
            let msg = format!("G21-E2E-MATCH item #{idx:02}");
            client
                .send_session_message(&sid, &msg, WhenBusy::Queue)
                .await
                .map_err(|e| format!("send_session_message #{idx}: {e}"))?;
        }
        Ok::<_, String>(sid)
    })?;

    rt.block_on(async {
        let result = client
            .search_owner_transcripts(&ServerTranscriptSearchQuery::new("G21-E2E-MATCH"))
            .await
            .map_err(|_| "owner search failed")?;
        let hit = result
            .hits
            .iter()
            .find(|h| h.message.session_id == session_id)
            .ok_or("owner hit missing")?;
        let source = client
            .owner_source(&session_id, &hit.message.item_id)
            .await
            .map_err(|_| "owner source failed")?;
        if !source.text.starts_with("G21-E2E-MATCH item #") {
            return Err("source did not match owner item");
        }
        let reference = source.quote_ref().map_err(|_| "source identity mismatch")?;
        let selection = desk_protocol::recall::RecallSelection::new(
            "mac-quote-once".into(),
            vec![reference],
            vec![],
        )
        .map_err(|_| "invalid quote selection")?;
        client
            .send_session_message_with_recall(
                &session_id,
                "One turn only",
                &[],
                WhenBusy::Queue,
                None,
                Some(&selection),
            )
            .await
            .map_err(|_| "one-shot quote failed")?;
        if !matches!(
            client.recall_memories(None, &[]).await,
            Err(desk_protocol::DeskError::HttpStatus { status: 503, .. })
        ) {
            return Err("approval gate must stay closed");
        }
        Ok::<_, &'static str>(())
    })?;
    let independent_page1 = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery {
                q: "G21-E2E-MATCH".to_string(),
                project_id: None,
                session_id: None,
                include_archived: None,
                limit: Some(50),
                cursor: None,
            }),
        )
        .map_err(|e| format!("independent page 1 search: {e}"))?;
    let independent_page2 = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery {
                q: "G21-E2E-MATCH".to_string(),
                project_id: None,
                session_id: None,
                include_archived: None,
                limit: Some(50),
                cursor: independent_page1.next_cursor.clone(),
            }),
        )
        .map_err(|e| format!("independent page 2 search: {e}"))?;
    let independent_hits: Vec<ServerTranscriptSearchHit> = independent_page1
        .hits
        .iter()
        .chain(independent_page2.hits.iter())
        .cloned()
        .collect();
    if independent_page1.hits.len() != 50
        || independent_page2.hits.len() < 5
        || independent_page2.next_cursor.is_some()
    {
        return Err(format!(
            "unexpected independent pagination: p1={} p2={} next={:?}",
            independent_page1.hits.len(),
            independent_page2.hits.len(),
            independent_page2.next_cursor
        ));
    }
    let session_snap = rt
        .block_on(client.get_session_snapshot(&session_id, None))
        .map_err(|e| format!("get_session_snapshot: {e}"))?;
    let snapshot_item_keys: HashSet<(String, String)> = session_snap
        .items
        .iter()
        .filter_map(|it| {
            it.item
                .id()
                .map(|item_id| (it.thread_id.clone(), item_id.to_string()))
        })
        .collect();
    for hit in &independent_hits {
        if hit.session_id != session_id
            || !snapshot_item_keys.contains(&(hit.thread_id.clone(), hit.item_id.clone()))
        {
            return Err(format!(
                "independent search hit {:?} missing from original session snapshot",
                (
                    hit.session_id.as_str(),
                    hit.thread_id.as_str(),
                    hit.item_id.as_str()
                )
            ));
        }
    }

    let issued: Arc<Mutex<Vec<(u64, ServerTranscriptSearchQuery, bool)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let issued_cb = Arc::clone(&issued);
    let jumped: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let jumped_cb = Arc::clone(&jumped);
    let click_probe: GlobalSearchClickProbe = Rc::new(RefCell::new(HashMap::new()));
    let click_probe_init = Rc::clone(&click_probe);
    let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
    let modal_holder: Rc<RefCell<Option<Entity<GlobalSearchModal>>>> = Rc::new(RefCell::new(None));
    let modal_holder_init = Rc::clone(&modal_holder);
    let session_id_init = session_id.clone();
    let e2e_win: AnyWindowHandle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: true,
                ..Default::default()
            },
            move |_, cx| {
                let entity = cx.new(|cx| {
                    let mut m = GlobalSearchModal::new(
                        cx,
                        GlobalSearchCallbacks {
                            on_search: Arc::new(move |gen_id, query, append| {
                                issued_cb
                                    .lock()
                                    .expect("lock issued")
                                    .push((gen_id, query, append));
                            }),
                            on_jump: Arc::new(move |sid, tid, aid| {
                                jumped_cb.lock().expect("lock jumped").push((sid, tid, aid));
                            }),
                            on_close: Arc::new(|| {}),
                        },
                    );
                    m.click_probe = Some(click_probe_init);
                    m.set_snapshot_context(
                        Vec::new(),
                        HashMap::from([(
                            session_id_init.clone(),
                            SearchSessionMeta {
                                id: session_id_init.clone(),
                                title: "G21 Search Session".to_string(),
                                project_id: None,
                                provider: "claude".to_string(),
                                role: "agent".to_string(),
                                status: "running".to_string(),
                                archived: false,
                                pinned: false,
                                unread: false,
                            },
                        )]),
                        cx,
                    );
                    m
                });
                *modal_holder_init.borrow_mut() = Some(entity.clone());
                entity
            },
        )
        .map_err(|e| format!("open e2e modal window: {e}"))?
        .into();

    let modal = modal_holder
        .borrow()
        .clone()
        .ok_or_else(|| "modal entity missing".to_string())?;

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.open_and_focus(window, cx);
            m.replace_text_in_range(None, "NO-SUCH-QUERY-G21-ZERO", window, cx);
        });
        window.draw(cx).clear();
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
    });
    let (gen_zero, q_zero, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "zero-hit on_search was not triggered".to_string())?;
    let zero_resp = rt
        .block_on(client.search_transcripts_server(&q_zero))
        .map_err(|e| format!("zero-hit server search: {e}"))?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_zero, false, Ok(zero_resp), cx);
        });
        window.draw(cx).clear();
    });
    {
        let m = modal.read(cx);
        if m.visible_hit_count() != 0
            || m.error_message().is_some()
            || m.executed_query_for_test() != "NO-SUCH-QUERY-G21-ZERO"
        {
            return Err(format!(
                "expected clean 0-hit result distinct from error: hits={} err={:?} q={}",
                m.visible_hit_count(),
                m.error_message(),
                m.executed_query_for_test()
            ));
        }
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.replace_text_in_range(Some(0..22), "G21-E2E-MATCH", window, cx);
        });
        window.draw(cx).clear();
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
    });

    let (gen1, q1, append1) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "page 1 on_search was not triggered".to_string())?;
    if append1
        || q1.cursor.is_some()
        || q1.q != "G21-E2E-MATCH"
        || q1.include_archived != Some(false)
    {
        return Err(format!("unexpected page 1 query: append={append1}, {q1:?}"));
    }

    let page1 = rt
        .block_on(client.search_transcripts_server(&q1))
        .map_err(|e| format!("page 1 server search: {e}"))?;
    if page1.hits.len() != 50 || page1.next_cursor.is_none() {
        return Err(format!(
            "expected 50 hits with next_cursor on page 1, got len={}, cursor={:?}",
            page1.hits.len(),
            page1.next_cursor
        ));
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen1, false, Ok(page1.clone()), cx);
        });
        window.draw(cx).clear();
        let handler = click_probe
            .borrow()
            .get("global-search-load-more")
            .cloned()
            .ok_or_else(|| "load-more handler missing after page 1".to_string());
        if let Ok(click) = handler {
            click(window, cx);
        }
    });

    let (gen2, q2, append2) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "page 2 on_search was not triggered by clicking load-more".to_string())?;
    if !append2 || q2.cursor != page1.next_cursor {
        return Err(format!(
            "unexpected page 2 query: append={append2}, cursor={:?}, expected={:?}",
            q2.cursor, page1.next_cursor
        ));
    }

    let page2 = rt
        .block_on(client.search_transcripts_server(&q2))
        .map_err(|e| format!("page 2 server search: {e}"))?;
    if page2.hits.len() < 5 || page2.next_cursor.is_some() {
        return Err(format!(
            "expected >= 5 hits with None cursor on page 2, got len={}, cursor={:?}",
            page2.hits.len(),
            page2.next_cursor
        ));
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen2, true, Ok(page2.clone()), cx);
        });
        window.draw(cx).clear();
        for _ in 0..52 {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::default(),
                    key: "down".to_string(),
                    key_char: None,
                },
                cx,
            );
            window.draw(cx).clear();
        }
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
    });
    if click_probe.borrow().contains_key("global-search-load-more") {
        return Err(
            "expected load-more button to disappear once pagination is exhausted".to_string(),
        );
    }
    if modal.read(cx).selected_index() != 52 || modal.read(cx).scroll_offset_y() >= 0.0 {
        return Err(format!(
            "expected keyboard navigation to row 52 with scrolled viewport, got idx={} offset_y={}",
            modal.read(cx).selected_index(),
            modal.read(cx).scroll_offset_y()
        ));
    }

    let mut all_ids = HashSet::new();
    for hit in page1.hits.iter().chain(page2.hits.iter()) {
        all_ids.insert(hit.item_id.clone());
    }
    let expected_total = page1.hits.len() + page2.hits.len();
    if all_ids.len() != expected_total || expected_total < 55 {
        return Err(format!(
            "expected >= 55 unique hits across pages, got unique={} total={}",
            all_ids.len(),
            expected_total
        ));
    }
    let expected_52 = independent_hits
        .get(52)
        .ok_or_else(|| "missing 52nd independent hit".to_string())?;
    let modal_hit_52 = modal
        .read(cx)
        .hit_at(52)
        .ok_or_else(|| "missing 52nd modal hit".to_string())?;
    if modal_hit_52.item_id != expected_52.item_id
        || modal_hit_52.thread_id != expected_52.thread_id
        || modal_hit_52.session_id != expected_52.session_id
    {
        return Err(format!(
            "52nd hit mismatch vs independent server query: modal={modal_hit_52:?} expected={expected_52:?}"
        ));
    }
    let jumps = jumped.lock().expect("lock jumped").clone();
    if jumps.len() != 1
        || jumps[0]
            != (
                expected_52.session_id.clone(),
                expected_52.thread_id.clone(),
                expected_52.anchor_item_id.clone(),
            )
    {
        return Err(format!(
            "expected Enter at row 52 to jump to 52nd independent hit, got {jumps:?}"
        ));
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.set_provider_filter(Some("codex".to_string()), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).visible_hit_count() != 0 || modal.read(cx).error_message().is_some() {
        return Err("expected codex filter to show 0 hits without error".to_string());
    }
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.set_provider_filter(None, cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).visible_hit_count() != expected_total {
        return Err(format!(
            "expected clearing provider filter to restore {expected_total} hits, got {}",
            modal.read(cx).visible_hit_count()
        ));
    }

    http_patch_json(
        &base_url,
        token,
        &format!("/api/sessions/{session_id}"),
        &serde_json::json!({ "title": "G21 Search Session Renamed" }),
    )?;
    rt.block_on(client.archive_session(&session_id, false))
        .map_err(|e| format!("archive_session: {e}"))?;
    let before_archive_reqs = issued.lock().expect("lock issued").len();
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.set_snapshot_context(
                Vec::new(),
                HashMap::from([(
                    session_id.clone(),
                    SearchSessionMeta {
                        id: session_id.clone(),
                        title: "G21 Search Session Renamed".to_string(),
                        project_id: None,
                        provider: "claude".to_string(),
                        role: "agent".to_string(),
                        status: "idle".to_string(),
                        archived: true,
                        pinned: false,
                        unread: false,
                    },
                )]),
                cx,
            );
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).hit_session_title(&session_id) != Some("G21 Search Session Renamed")
        || issued.lock().expect("lock issued").len() <= before_archive_reqs
    {
        return Err(
            "expected snapshot archive/rename update to refresh title and invalidate stale search"
                .to_string(),
        );
    }
    let _ = super::composer_real_server_journey::http_post_json(
        &base_url,
        token,
        &format!("/api/sessions/{session_id}/unarchive"),
        &serde_json::json!({}),
    );

    std::fs::write(
        root.join("data/settings.json"),
        serde_json::json!({"sessions":{"conversationQuote":true,"approvedRecall":true}})
            .to_string(),
    )
    .map_err(|_| "could not opt into approved recall")?;
    let memory_id = rt
        .block_on(async {
            let result = client
                .search_owner_transcripts(&ServerTranscriptSearchQuery::new("G21-E2E-MATCH"))
                .await?;
            let hit = result
                .hits
                .iter()
                .find(|h| h.message.session_id == session_id)
                .ok_or_else(|| desk_protocol::DeskError::Protocol("source missing".into()))?;
            let source = client
                .owner_source(&session_id, &hit.message.item_id)
                .await?;
            let approved = client.approve_recall_memory(&source.quote_ref()?).await?;
            if approved.duplicate || approved.memory.project_id.as_deref() != Some(last_id.as_str())
            {
                return Err(desk_protocol::DeskError::Protocol(
                    "expected a new project memory".into(),
                ));
            }
            Ok::<_, desk_protocol::DeskError>(approved.memory.memory_id)
        })
        .map_err(|e| format!("approve owner message: {e}"))?;
    let pair_issued = super::composer_real_server_journey::http_post_json(
        &base_url,
        token,
        "/api/network/mobile-pair",
        &serde_json::json!({ "allowLoopback": true, "scope": "mobile:standard" }),
    );
    let pair_code = pair_issued["code"]
        .as_str()
        .ok_or_else(|| format!("missing pair code: {pair_issued}"))?;
    let pair_host = pair_issued["host"]
        .as_str()
        .ok_or_else(|| format!("missing pair host: {pair_issued}"))?;
    let pair_env = pair_issued["environmentId"]
        .as_str()
        .ok_or_else(|| format!("missing pair environmentId: {pair_issued}"))?;
    let exchanged = super::composer_real_server_journey::http_post_json(
        &base_url,
        "",
        "/api/auth/pair/exchange",
        &serde_json::json!({
            "code": pair_code,
            "deviceName": "gpui-g21-rd987",
            "platform": "macos",
            "env": pair_env,
            "host": pair_host,
        }),
    );
    let paired_device_id = exchanged["sessionId"]
        .as_str()
        .ok_or_else(|| format!("missing paired sessionId: {exchanged}"))?
        .to_string();
    let paired_token = exchanged["sessionToken"]
        .as_str()
        .ok_or_else(|| format!("missing paired sessionToken: {exchanged}"))?
        .to_string();
    let paired_client = DeskClient::new(
        DeskConfig::new(&base_url, &paired_token).map_err(|e| format!("paired config: {e}"))?,
    )
    .map_err(|e| format!("paired client: {e}"))?;
    http_delete_json(
        &base_url,
        token,
        &format!("/api/network/devices/{paired_device_id}"),
    )?;

    let (gen_revoked, q_revoked, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen for real revoked device check".to_string())?;
    let revoked_err = match rt.block_on(paired_client.search_transcripts_server(&q_revoked)) {
        Ok(resp) => {
            return Err(format!(
                "expected revoked paired device to fail with 401, got {} hits",
                resp.hits.len()
            ));
        }
        Err(err) => err.to_string(),
    };
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_revoked, false, Err(revoked_err), cx);
            m.on_transport_disconnected(cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).error_kind() != Some(SearchErrorKind::AuthRevoked)
        || modal.read(cx).visible_hit_count() != 0
    {
        return Err(format!(
            "expected real revoked device 401 to stay AuthRevoked across disconnect, got {:?}",
            modal.read(cx).error_kind()
        ));
    }

    drop(child_guard);
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.reset_connection(cx);
            m.open_and_focus(window, cx);
            m.replace_text_in_range(None, "G21-E2E-MATCH", window, cx);
        });
        window.draw(cx).clear();
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
    });
    let (gen_offline, q_offline, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen for offline check".to_string())?;
    let offline_err = match rt.block_on(client.search_transcripts_server(&q_offline)) {
        Ok(_) => return Err("expected search to fail after server shutdown".to_string()),
        Err(err) => err.to_string(),
    };
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_offline, false, Err(offline_err), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).error_kind() != Some(SearchErrorKind::Offline) {
        return Err(format!(
            "expected real server shutdown to classify as Offline, got {:?}",
            modal.read(cx).error_kind()
        ));
    }

    let (_, restarted_guard) = spawn_guarded_server(
        &server_bin,
        &root,
        &token_file,
        &migrations_dir,
        bound_port,
        "0.1.0-g21-e2e-restart",
    )?;
    let plan = |excluded: &[String]| {
        rt.block_on(client.recall_memories(Some(&last_id), excluded))
            .map_err(|e| format!("recall after restart: {e}"))?
            .next_session
            .ok_or("missing next session plan".to_string())
    };
    let restored = plan(&[])?;
    if restored.memory_ids != [memory_id.clone()] || restored.total_bytes == 0 {
        return Err("approved memory missing after restart".into());
    }
    let excluded = plan(std::slice::from_ref(&memory_id))?;
    let after_exclusion = plan(&[])?;
    if !excluded.memory_ids.is_empty()
        || excluded.total_bytes != 0
        || after_exclusion.memory_ids != restored.memory_ids
        || after_exclusion.total_bytes != restored.total_bytes
    {
        return Err("one-shot exclusion changed persistent memory".into());
    }
    let post = super::composer_real_server_journey::http_post_json;
    let issued_phone = post(
        &base_url,
        token,
        "/api/network/mobile-pair",
        &serde_json::json!({"allowLoopback":true,"scope":"mobile:standard","projectIds":[last_id]}),
    );
    let phone = post(
        &base_url,
        "",
        "/api/auth/pair/exchange",
        &serde_json::json!({"code":issued_phone["code"].as_str().ok_or("pairing unavailable")?,"deviceName":"CR4 synthetic phone"}),
    );
    if phone["scope"] != "mobile:standard" {
        return Err("unexpected paired scope".into());
    }
    let scoped = phone["sessionToken"]
        .as_str()
        .filter(|v| !v.is_empty() && *v != token)
        .ok_or("missing second device")?;
    let remote = DeskClient::new(DeskConfig::new(&base_url, scoped).map_err(|_| "phone config")?)
        .map_err(|_| "phone client")?;
    let first = rt
        .block_on(remote.revoke_recall_memory(&memory_id))
        .map_err(|e| format!("paired revoke: {e}"))?;
    if first.already_revoked {
        return Err("paired device did not perform the revocation".into());
    }
    let revoked = plan(&[])?;
    if !revoked.memory_ids.is_empty() || revoked.total_bytes != 0 {
        return Err("revocation left memory in the next session".into());
    }
    drop(restarted_guard);
    let (_, second_restart_guard) = spawn_guarded_server(
        &server_bin,
        &root,
        &token_file,
        &migrations_dir,
        bound_port,
        "0.1.0-g21-e2e-second-restart",
    )?;
    let persisted = rt
        .block_on(client.recall_memory(&memory_id))
        .map_err(|e| format!("revoked memory after second restart: {e}"))?;
    let next = plan(&[])?;
    if persisted.status != MemoryStatus::Revoked
        || !next.memory_ids.is_empty()
        || next.total_bytes != 0
    {
        return Err("revocation did not survive the second restart".into());
    }
    println!(
        "CR4 approved=1 restarted=2 excluded_bytes=0 restored_bytes={} remote_revoked=1 next_bytes=0",
        restored.total_bytes
    );
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.on_transport_reconnected(true, cx);
        });
        window.draw(cx).clear();
    });
    let (gen_recovered, q_recovered, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen after server restart reconnect".to_string())?;
    let recovered_page = rt
        .block_on(client.search_transcripts_server(&q_recovered))
        .map_err(|e| format!("recovered server search: {e}"))?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_recovered, false, Ok(recovered_page), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).error_kind().is_some() || modal.read(cx).visible_hit_count() != 50 {
        return Err(format!(
            "expected recovery after same-port restart, got hits={} err={:?}",
            modal.read(cx).visible_hit_count(),
            modal.read(cx).error_kind()
        ));
    }

    let archived_sid = expected_52.session_id.clone();
    rt.block_on(client.archive_session(&archived_sid, false))
        .map_err(|e| format!("archive session for C02 E2E: {e}"))?;
    let default_server_resp = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery::new("G21-E2E-MATCH")),
        )
        .map_err(|e| format!("default omitted includeArchived check: {e}"))?;
    if default_server_resp.hits.is_empty() {
        return Err(
            "expected server default (omitted includeArchived) to preserve includeArchived=true"
                .to_string(),
        );
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.set_snapshot_context(
                Vec::new(),
                HashMap::from([(
                    archived_sid.clone(),
                    SearchSessionMeta {
                        id: archived_sid.clone(),
                        title: "G21 Search Session".to_string(),
                        project_id: None,
                        provider: "claude".to_string(),
                        role: "agent".to_string(),
                        status: "archived".to_string(),
                        archived: true,
                        pinned: false,
                        unread: false,
                    },
                )]),
                cx,
            );
        });
        window.draw(cx).clear();
    });
    let (gen_active_after_archive, q_active_after_archive, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen after archiving session".to_string())?;
    if q_active_after_archive.include_archived != Some(false) {
        return Err(format!(
            "expected active search after archive to send includeArchived=false, got {q_active_after_archive:?}"
        ));
    }
    let active_after_archive = rt
        .block_on(client.search_transcripts_server(&q_active_after_archive))
        .map_err(|e| format!("active search after archive: {e}"))?;
    if !active_after_archive.hits.is_empty() {
        return Err(format!(
            "expected 0 active hits after archiving session, got {}",
            active_after_archive.hits.len()
        ));
    }
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(
                gen_active_after_archive,
                false,
                Ok(active_after_archive),
                cx,
            );
        });
        window.draw(cx).clear();
        if let Some(toggle) = click_probe
            .borrow()
            .get("global-search-include-archived")
            .cloned()
        {
            toggle(window, cx);
        }
        window.draw(cx).clear();
    });
    if !modal.read(cx).include_archived() {
        return Err(
            "expected include-archived toggle pill click to enable include_archived".to_string(),
        );
    }
    let (gen_with_archived, q_with_archived, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen after enabling include_archived".to_string())?;
    if q_with_archived.include_archived != Some(true) {
        return Err(format!(
            "expected include_archived toggle ON to send includeArchived=true, got {q_with_archived:?}"
        ));
    }
    let archived_page = rt
        .block_on(client.search_transcripts_server(&q_with_archived))
        .map_err(|e| format!("search with includeArchived=true: {e}"))?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_with_archived, false, Ok(archived_page), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).visible_hit_count() != 50 {
        return Err(format!(
            "expected 50 hits when include_archived=true, got {}",
            modal.read(cx).visible_hit_count()
        ));
    }
    let _ = e2e_win.update(cx, |_, window, cx| {
        if let Some(toggle) = click_probe
            .borrow()
            .get("global-search-include-archived")
            .cloned()
        {
            toggle(window, cx);
        }
        window.draw(cx).clear();
    });
    let (gen_active_again, q_active_again, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen after disabling include_archived".to_string())?;
    if modal.read(cx).include_archived() || q_active_again.include_archived != Some(false) {
        return Err(format!(
            "expected include_archived toggle OFF to send includeArchived=false, got flag={} q={q_active_again:?}",
            modal.read(cx).include_archived()
        ));
    }
    let active_again = rt
        .block_on(client.search_transcripts_server(&q_active_again))
        .map_err(|e| format!("search after disabling include_archived: {e}"))?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_active_again, false, Ok(active_again), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).visible_hit_count() != 0 {
        return Err(format!(
            "expected 0 hits after toggling include_archived OFF, got {}",
            modal.read(cx).visible_hit_count()
        ));
    }

    let _ = e2e_win.update(cx, |_, window, _| {
        window.remove_window();
    });
    println!(
        "search_reports_layout: real-server + GPUI pagination/scroll/auth/restart E2E passed ({} + {} = {})",
        page1.hits.len(),
        page2.hits.len(),
        expected_total
    );
    Ok(RecallStage {
        client,
        session_id,
        base_url,
        token,
        settings_file: root.join("data/settings.json"),
        _server: second_restart_guard,
        _dir: dir_guard,
        rt,
    })
}

struct RecallStage {
    client: DeskClient,
    session_id: String,
    base_url: String,
    token: &'static str,
    settings_file: PathBuf,
    _server: ChildGuard,
    _dir: TempDirGuard,
    rt: Arc<tokio::runtime::Runtime>,
}

impl RecallStage {
    fn set_quote_access(&self, enabled: bool) -> Result<(), String> {
        std::fs::write(
            &self.settings_file,
            serde_json::json!({"sessions":{"conversationQuote":enabled,"approvedRecall":true}})
                .to_string(),
        )
        .map_err(|e| format!("write isolated recall settings: {e}"))
    }
}

struct RecallUi {
    window: AnyWindowHandle,
    modal: Entity<GlobalSearchModal>,
    pane: Entity<ThreadPane>,
}

fn open_hidden_recall(cx: &mut App, stage: &RecallStage) -> Result<RecallUi, String> {
    super::composer_real_server_journey::http_post_json(
        &stage.base_url,
        stage.token,
        &format!("/api/sessions/{}/unarchive", stage.session_id),
        &serde_json::json!({}),
    );
    let capabilities = stage
        .rt
        .block_on(stage.client.get_snapshot())
        .map_err(|e| format!("recall capabilities: {e}"))?
        .capabilities;
    let (ui_tx, _) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&stage.rt), ui_tx));
    *backend.shared_client_slot().lock().expect("client slot") = Some(stage.client.clone());
    let generation = backend.connection_generation();
    let pane = cx.new(|cx| {
        let mut pane = ThreadPane::new(
            cx,
            Arc::new(|_| panic!("recall selection sent a message")),
            Arc::new(|| {}),
            Arc::new(|| {}),
        );
        pane.set_send_connection(generation, Arc::from(stage.base_url.as_str()));
        pane.begin_session_load(&stage.session_id);
        pane
    });
    let modal = cx.new(|cx| {
        GlobalSearchModal::new(
            cx,
            GlobalSearchCallbacks {
                on_search: Arc::new(|_, _, _| {}),
                on_jump: Arc::new(|_, _, _| {}),
                on_close: Arc::new(|| {}),
            },
        )
    });
    let root = modal.clone();
    let window: AnyWindowHandle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(1280.0), px(800.0)),
                ))),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, _| root,
        )
        .map_err(|e| format!("open hidden recall window: {e}"))?
        .into();
    window
        .update(cx, |_, window, cx| {
            modal.update(cx, |m, cx| {
                m.open_recall_context(backend, pane.clone(), None, capabilities.as_ref(), cx);
                m.open_and_focus(window, cx);
                m.replace_text_in_range(None, RECALL_QUERY, window, cx);
            });
        })
        .map_err(|e| format!("prepare hidden recall: {e}"))?;
    Ok(RecallUi {
        window,
        modal,
        pane,
    })
}

const RECALL_QUERY: &str = "G21-E2E-MATCH";
const RECALL_UNAVAILABLE_NOTICE: &str = "서버에서 이 기능을 사용할 수 없어요.";

fn press_recall_key(window: &mut Window, cx: &mut App, key: &str, alt: bool) {
    window.draw(cx).clear();
    window.dispatch_keystroke(
        Keystroke {
            modifiers: Modifiers {
                alt,
                ..Default::default()
            },
            key: key.to_owned(),
            key_char: None,
        },
        cx,
    );
    window.draw(cx).clear();
}

async fn wait_for_recall(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    description: &str,
    mut step: impl FnMut(&mut Window, &mut App) -> bool,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        if window
            .update(cx, |_, window, cx| step(window, cx))
            .map_err(|e| format!("{description}: {e}"))?
        {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(10) {
            return Err(format!("timed out waiting for {description}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

async fn open_owner_hits(cx: &mut AsyncApp, ui: &RecallUi) -> Result<(), String> {
    ui.window
        .update(cx, |_, window, cx| {
            press_recall_key(window, cx, "enter", true);
        })
        .map_err(|e| format!("open owner search: {e}"))?;
    wait_for_recall(cx, ui.window, "owner hits", |window, cx| {
        press_recall_key(window, cx, "down", false);
        let index = ui.modal.read(cx).selected_index();
        if index > 1 {
            press_recall_key(window, cx, "up", false);
        }
        ui.modal.read(cx).selected_index() == 1
    })
    .await
}

async fn quote_selected_source(
    cx: &mut AsyncApp,
    ui: &RecallUi,
    expected: &QuoteRef,
) -> Result<(), String> {
    ui.window
        .update(cx, |_, window, cx| {
            press_recall_key(window, cx, "enter", false);
        })
        .map_err(|e| format!("open owner source: {e}"))?;
    wait_for_recall(cx, ui.window, "one-time quote", |window, cx| {
        press_recall_key(window, cx, "enter", true);
        ui.pane.read(cx).recall_selection().is_some()
    })
    .await?;
    let matches = ui
        .window
        .update(cx, |_, _, cx| {
            ui.pane
                .read(cx)
                .recall_selection()
                .is_some_and(|s| s.quotes() == std::slice::from_ref(expected))
        })
        .map_err(|e| format!("read one-time quote: {e}"))?;
    if !matches {
        return Err("hidden recall UI quoted a different original".into());
    }
    Ok(())
}

async fn verify_hidden_recall(
    cx: &mut AsyncApp,
    stage: &RecallStage,
    ui: &RecallUi,
) -> Result<(), String> {
    let source = stage
        .rt
        .block_on(async {
            let results = stage
                .client
                .search_owner_transcripts(&ServerTranscriptSearchQuery {
                    include_archived: Some(false),
                    ..ServerTranscriptSearchQuery::new(RECALL_QUERY)
                })
                .await?;
            let hit = results
                .hits
                .get(1)
                .ok_or_else(|| DeskError::Protocol("second owner hit missing".into()))?;
            stage
                .client
                .owner_source(&hit.message.session_id, &hit.message.item_id)
                .await
        })
        .map_err(|e| format!("expected original: {e}"))?;
    let expected = source
        .quote_ref()
        .map_err(|e| format!("expected quote: {e}"))?;

    open_owner_hits(cx, ui).await?;
    quote_selected_source(cx, ui, &expected).await?;
    ui.window
        .update(cx, |_, _, cx| {
            ui.pane
                .update(cx, |pane, cx| pane.remove_revoked_recall(None, cx));
        })
        .map_err(|e| format!("clear one-time quote: {e}"))?;

    open_owner_hits(cx, ui).await?;
    stage.set_quote_access(false)?;
    let stale_notice = ui
        .window
        .update(cx, |_, window, cx| {
            let stale = ui.modal.read(cx).settled_recall_notice().is_some();
            press_recall_key(window, cx, "enter", false);
            stale
        })
        .map_err(|e| format!("request refused source: {e}"))?;
    if stale_notice {
        return Err("recall notice was already shown before the refused request".into());
    }
    match stage.rt.block_on(
        stage
            .client
            .owner_source(&source.message.session_id, &source.message.item_id),
    ) {
        Err(DeskError::HttpStatus {
            status: 503,
            message,
        }) if !message.contains(&source.text) => {}
        Err(_) => return Err("unexpected refusal for the original".into()),
        Ok(_) => return Err("refused original was still returned".into()),
    }
    let mut notice = None;
    wait_for_recall(cx, ui.window, "refused original", |window, cx| {
        window.draw(cx).clear();
        notice = ui.modal.read(cx).settled_recall_notice();
        notice.is_some()
    })
    .await?;
    if notice != Some(RECALL_UNAVAILABLE_NOTICE) {
        return Err(format!(
            "unexpected notice for the refused original: {notice:?}"
        ));
    }
    stage.set_quote_access(true)?;
    for _ in 0..10 {
        let retained = ui
            .window
            .update(cx, |_, window, cx| {
                press_recall_key(window, cx, "down", false);
                press_recall_key(window, cx, "enter", true);
                ui.modal.read(cx).selected_index() != 0
                    || ui.pane.read(cx).recall_selection().is_some()
            })
            .map_err(|e| format!("probe refused original: {e}"))?;
        if retained {
            return Err("refusal left an original in the hidden recall UI".into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }

    ui.window
        .update(cx, |_, window, cx| {
            ui.modal.update(cx, |m, cx| {
                m.replace_text_in_range(Some(0..RECALL_QUERY.len()), RECALL_QUERY, window, cx);
            });
        })
        .map_err(|e| format!("reset refused recall: {e}"))?;
    open_owner_hits(cx, ui).await?;
    quote_selected_source(cx, ui, &expected).await?;
    ui.window
        .update(cx, |_, window, _| window.remove_window())
        .map_err(|e| format!("close hidden recall: {e}"))?;
    println!("CR4 hidden_ui_quote=1 refused_originals=0 recovered_quote=1");
    Ok(())
}

pub fn run() {
    Application::new().run(|cx: &mut App| {
        let prepared = verify_global_search_real_server_e2e(cx)
            .and_then(|stage| open_hidden_recall(cx, &stage).map(|ui| (stage, ui)));
        let (stage, ui) = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                eprintln!("FAIL: {err}");
                std::process::exit(1);
            }
        };
        cx.spawn(async move |cx| {
            let result = verify_hidden_recall(cx, &stage, &ui).await;
            drop(stage);
            if let Err(err) = result {
                eprintln!("FAIL: {err}");
                std::process::exit(1);
            }
            std::process::exit(0);
        })
        .detach();
    });
}
