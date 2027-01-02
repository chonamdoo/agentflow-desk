use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    ArtifactHtmlPreviewResponse, DeskClient, DeskConfig, InlineReportRole, Item,
    ParsedInlineReportEntry, ReportFallbackReason, StartSessionOutcome, StartSessionRequest,
    extract_inline_report_entries, is_attributed_html_turn_artifact,
    message_has_decision_inline_block,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions,
    canvas, div, point, px, size,
};
use serde_json::Value;

use crate::inline_report_view::render_inline_report_group;
use crate::session_html_view::{
    ExpandedOverlayKeyAction, HtmlResultCardActions, HtmlResultCardIds, SessionHtmlPreviewState,
    cycle_expanded_button_index, expanded_overlay_key_action, render_html_result_card,
    render_html_result_expanded_overlay,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::thread_pane::{
    ComposerPaste, ThreadCopySelection, ThreadFindInChat, ThreadItemView, ThreadPane,
    ThreadRoleKind,
};

struct RealServer {
    child: Child,
    root: PathBuf,
    data_dir: PathBuf,
    url: String,
    token: String,
}

impl Drop for RealServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write_fake_provider(path: &Path, emit_html_result: bool) {
    let html_step = if emit_html_result {
        "printf '%s\\n' '<h1>실제 서버 결과</h1><p>안전 본문</p><table><thead><tr><th>항목</th><th>값</th></tr></thead><tbody><tr><td>건수</td><td>42</td></tr></tbody></table><script>window.__blocked=1</script><img src=\"https://blocked.example/remote.png\">' > result.html\n"
    } else {
        ""
    };
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi\n\
         if [ \"$1\" = \"auth\" ]; then echo '{{\"loggedIn\":true}}'; exit 0; fi\n\
         cat >/dev/null 2>&1 || true\n\
         {html_step}\
         echo '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"REPORT_BASE_READY\",\"session_id\":\"inline-rep-1\"}}'\n"
    );
    std::fs::write(path, script).expect("write fake provider");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake provider");
}

fn start_server() -> RealServer {
    start_server_with_turn_results(false)
}

fn start_server_with_turn_results(enable_turn_results: bool) -> RealServer {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("af-gpui-inline-rep-{}-{nanos}", std::process::id()));
    let (home, lock_dir, data_dir, bin_dir) = (
        root.join("home"),
        root.join("lock"),
        root.join("data"),
        root.join("fake-bin"),
    );
    for dir in [&home, &lock_dir, &data_dir, &bin_dir] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let provider = bin_dir.join("claude");
    write_fake_provider(&provider, enable_turn_results);
    let token = format!("gpui-inline-rep-token-{nanos}");
    let mut cmd = Command::new(crate::test_server_bin::af_desk_server_bin());
    cmd.env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &bin_dir)
        .env("AFDESK_TEST_PROVIDER_BIN", &provider)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", &token)
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if !enable_turn_results {
        cmd.env("AFDESK_B_OFF", "1");
    }
    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let mut reader = BufReader::new(child.stdout.take().expect("server stdout"));
    let mut url = None;
    let mut line = String::new();
    for _ in 0..40 {
        line.clear();
        if reader.read_line(&mut line).expect("read ready line") == 0 {
            break;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line.trim())
            && value["ready"] == true
            && let Some(found) = value["url"].as_str()
        {
            url = Some(found.to_string());
            break;
        }
    }
    RealServer {
        child,
        root,
        data_dir,
        url: url.expect("af-desk-server ready JSON"),
        token,
    }
}

fn find_sqlite_db(data_dir: &Path) -> PathBuf {
    let entries = std::fs::read_dir(data_dir).expect("read data_dir");
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if matches!(ext, "db" | "sqlite" | "sqlite3") {
            candidates.push(path);
        }
    }
    candidates
        .iter()
        .find(|p| {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            name.contains("desk") || name.contains("codeden")
        })
        .cloned()
        .or_else(|| candidates.into_iter().next())
        .expect("sqlite db in data_dir")
}

fn sql_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "''"))
}

fn load_fixture(file_name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../design/fixtures/inline-reports/v1")
        .join(file_name);
    let raw = std::fs::read_to_string(&path).expect("read fixture");
    serde_json::from_str(&raw).expect("parse fixture")
}

fn seed_report_messages(db_path: &Path, session_id: &str) {
    let query = format!(
        "SELECT thread_id || '|' || turn_id || '|' || COALESCE(MAX(position), 0) FROM items WHERE session_id = {};",
        sql_quote(session_id)
    );
    let output = Command::new("sqlite3")
        .arg(db_path)
        .arg(&query)
        .output()
        .expect("sqlite3 query");
    assert!(output.status.success(), "sqlite3 query failed");
    let meta = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let mut parts = meta.split('|');
    let thread_id = parts.next().filter(|s| !s.is_empty()).expect("thread_id");
    let turn_id = parts.next().filter(|s| !s.is_empty()).expect("turn_id");
    let max_pos: i64 = parts.next().unwrap_or("0").parse().unwrap_or(0);

    let f01 = load_fixture("01-complete-report.json")["wire"].clone();
    let f02 = load_fixture("02-zero-values.json")["wire"].clone();
    let f03 = load_fixture("03-progress-boundaries.json")["wire"].clone();
    let f04 = load_fixture("04-table-limits.json")["wire"].clone();
    let f07 = load_fixture("07-replay.json")["persistedMessage"].clone();
    let f08_items = load_fixture("08-legacy-mixed-history.json")["items"]
        .as_array()
        .expect("f08 items")
        .clone();
    let f09_items: Vec<Value> = load_fixture("09-unknown-version.json")["cases"]
        .as_array()
        .expect("f09 cases")
        .iter()
        .map(|case| case["wire"].clone())
        .collect();

    let mut all_items = vec![f01, f02, f03, f04, f07];
    all_items.extend(f08_items);
    all_items.extend(f09_items);

    let now = "2026-12-26T10:30:00.000Z";
    let mut sql = String::from("BEGIN;\n");
    for (idx, item) in all_items.iter().enumerate() {
        let id = item["id"].as_str().expect("item id");
        let kind = item["kind"].as_str().unwrap_or("assistant_message");
        let status = item["status"].as_str().unwrap_or("completed");
        let data = serde_json::to_string(item).expect("serialize item");
        let pos = max_pos + 1 + idx as i64;
        sql.push_str(&format!(
            "INSERT OR REPLACE INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {});\n",
            sql_quote(session_id),
            sql_quote(id),
            sql_quote(thread_id),
            sql_quote(turn_id),
            pos,
            sql_quote(kind),
            sql_quote(status),
            sql_quote(&data),
            sql_quote(now),
            sql_quote(now),
        ));
    }
    sql.push_str("COMMIT;\n");

    let insert = Command::new("sqlite3")
        .arg(db_path)
        .arg(&sql)
        .output()
        .expect("sqlite3 insert");
    assert!(
        insert.status.success(),
        "sqlite3 insert failed: {}",
        String::from_utf8_lossy(&insert.stderr)
    );
}

struct ProbeRoot {
    done: Rc<RefCell<bool>>,
    groups: Arc<Vec<Vec<ParsedInlineReportEntry>>>,
    html_preview: Arc<ArtifactHtmlPreviewResponse>,
    html_artifact: Arc<desk_protocol::SessionArtifactRecord>,
    html_sid: Arc<String>,
    server: Arc<Mutex<Option<RealServer>>>,
    html_server: Arc<Mutex<Option<RealServer>>>,
}

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let done = Rc::clone(&self.done);
        let groups = Arc::clone(&self.groups);
        let html_preview = Arc::clone(&self.html_preview);
        let html_artifact = Arc::clone(&self.html_artifact);
        let html_sid = Arc::clone(&self.html_sid);
        let server = Arc::clone(&self.server);
        let html_server = Arc::clone(&self.html_server);
        canvas(
            move |_bounds, win, cx| {
                if *done.borrow() {
                    return;
                }
                *done.borrow_mut() = true;
                let res = catch_unwind(AssertUnwindSafe(|| {
                    for entries in groups.iter() {
                        for mode in [ThemeMode::Dark, ThemeMode::Light] {
                            for width in [360.0_f32, 900.0_f32] {
                                measure_render(win, cx, width, entries, mode);
                            }
                        }
                    }
                    if let Some(first_report) = groups.first() {
                        for mode in [ThemeMode::Dark, ThemeMode::Light] {
                            for width in [360.0_f32, 900.0_f32] {
                                for show_raw in [false, true] {
                                    for expanded in [false, true] {
                                        measure_html_coexistence_render(
                                            win,
                                            cx,
                                            width,
                                            first_report,
                                            &html_preview,
                                            mode,
                                            (show_raw, expanded),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    verify_real_thread_pane_html_paths(
                        win,
                        cx,
                        &html_sid,
                        &html_artifact,
                        &html_preview,
                    );
                }));
                if let Ok(mut slot) = server.lock() {
                    drop(slot.take());
                }
                if let Ok(mut slot) = html_server.lock() {
                    drop(slot.take());
                }
                match res {
                    Ok(()) => {
                        println!(
                            "inline_report_real_server_journey: PASS (groups={}, html_coexist=true, key_repeat=blocked, fresh_enter=sent, cmd_k=blocked, cmd_c=blocked, cmd_f=blocked, cmd_v=blocked, Dark+Light x 360/900px)",
                            groups.len()
                        );
                        std::process::exit(0);
                    }
                    Err(payload) => {
                        let msg = payload
                            .downcast_ref::<&str>()
                            .map(|s| (*s).to_string())
                            .or_else(|| payload.downcast_ref::<String>().cloned())
                            .unwrap_or_else(|| "panic during inline report render".to_string());
                        eprintln!("inline_report_real_server_journey: FAIL ({msg})");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn measure_render(
    win: &mut Window,
    cx: &mut App,
    width: f32,
    entries: &[ParsedInlineReportEntry],
    mode: ThemeMode,
) {
    let palette = ThemePalette::for_mode(mode);
    let captured = Rc::new(RefCell::new(None::<Bounds<Pixels>>));
    let capture_clone = Rc::clone(&captured);
    let child_bounds = Rc::new(RefCell::new(Vec::<Bounds<Pixels>>::new()));
    let child_clone = Rc::clone(&child_bounds);
    let mut root: AnyElement = div()
        .w(px(width))
        .on_children_prepainted(move |kids, _, _| {
            *capture_clone.borrow_mut() = kids.first().copied();
        })
        .child(
            render_inline_report_group(0, entries, palette, true, None).on_children_prepainted(
                move |kids, _, _| {
                    *child_clone.borrow_mut() = kids;
                },
            ),
        )
        .into_any_element();
    let avail = size(
        AvailableSpace::Definite(px(width)),
        AvailableSpace::MinContent,
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), avail, win, cx);
    let bounds = captured.borrow().expect("report bounds");
    let bw = f32::from(bounds.size.width);
    let bh = f32::from(bounds.size.height);
    assert!(bw > 0.0 && bh > 0.0, "empty report bounds at {width}px");
    assert!(
        bw <= width + 0.5,
        "report overflows {width}px viewport: {bw}px"
    );
    for (idx, child) in child_bounds.borrow().iter().enumerate() {
        let cw = f32::from(child.size.width);
        let ch = f32::from(child.size.height);
        assert!(
            !(cw < 28.0 && ch > 44.0),
            "vertical crush on child[{idx}] at {width}px: {cw:.1}x{ch:.1}"
        );
    }
}

fn measure_html_coexistence_render(
    win: &mut Window,
    cx: &mut App,
    width: f32,
    entries: &[ParsedInlineReportEntry],
    preview: &ArtifactHtmlPreviewResponse,
    mode: ThemeMode,
    view: (bool, bool),
) {
    let (show_raw, expanded) = view;
    let palette = ThemePalette::for_mode(mode);
    let captured = Rc::new(RefCell::new(None::<Bounds<Pixels>>));
    let capture_clone = Rc::clone(&captured);
    let html_card = render_html_result_card(
        HtmlResultCardIds::SessionArtifact(0),
        &preview.title,
        &preview.raw_source,
        Some(&preview.html_preview),
        show_raw,
        expanded,
        palette,
        HtmlResultCardActions {
            button_focuses: None,
            on_show_preview: Box::new(|_, _| {}),
            on_show_raw: Box::new(|_, _| {}),
            on_toggle_expand: Box::new(|_, _| {}),
        },
    );
    let body: AnyElement = if expanded {
        render_html_result_expanded_overlay(
            HtmlResultCardIds::SessionArtifact(0),
            html_card,
            palette,
            None,
            Box::new(|_, _| {}),
        )
        .into_any_element()
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(render_inline_report_group(0, entries, palette, true, None))
            .child(html_card)
            .into_any_element()
    };
    let mut root: AnyElement = div()
        .w(px(width))
        .on_children_prepainted(move |kids, _, _| {
            *capture_clone.borrow_mut() = kids.first().copied();
        })
        .child(body)
        .into_any_element();
    let avail = if expanded {
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::Definite(px(900.0)),
        )
    } else {
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::MinContent,
        )
    };
    root.prepaint_as_root(point(px(0.0), px(0.0)), avail, win, cx);
    let bounds = captured.borrow().expect("coexisting html bounds");
    let bw = f32::from(bounds.size.width);
    let bh = f32::from(bounds.size.height);
    assert!(bw > 0.0 && bh > 0.0, "empty html card bounds at {width}px");
    assert!(
        bw <= width + 0.5,
        "html card overflows {width}px viewport: {bw}px"
    );
}

fn init_git_repo(dir: &Path) {
    std::fs::create_dir_all(dir).expect("mkdir repo");
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.email", "test@example.com"][..],
        &["config", "user.name", "Test User"][..],
    ] {
        let st = Command::new("git")
            .current_dir(dir)
            .args(args)
            .status()
            .expect("git init");
        assert!(st.success(), "git {:?} failed", args);
    }
    std::fs::write(dir.join("README.md"), "# html result journey\n").expect("write README");
    let st = Command::new("git")
        .current_dir(dir)
        .args(["add", "."])
        .status()
        .expect("git add");
    assert!(st.success());
    let st = Command::new("git")
        .current_dir(dir)
        .args(["commit", "-m", "init"])
        .status()
        .expect("git commit");
    assert!(st.success());
}

fn create_project_http(url: &str, token: &str, id: &str, name: &str, path: &Path) -> String {
    let host_port = url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let body = serde_json::json!({
        "id": id,
        "name": name,
        "path": path,
    })
    .to_string();
    let req = format!(
        "POST /api/projects HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(host_port).expect("connect project api");
    stream.write_all(req.as_bytes()).expect("write request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read response");
    let (head, resp_body) = raw.split_once("\r\n\r\n").expect("http split");
    assert!(
        head.contains("201"),
        "create project failed: {head} {resp_body}"
    );
    let parsed: Value = serde_json::from_str(resp_body).expect("project json");
    parsed["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string()
}

struct KeyProbeView {
    pane: gpui::Entity<ThreadPane>,
    focus_search_leaks: Arc<std::sync::atomic::AtomicUsize>,
}

impl Render for KeyProbeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let leaks = Arc::clone(&self.focus_search_leaks);
        div()
            .size_full()
            .on_action(cx.listener(move |_, _: &crate::FocusSearch, _, _| {
                leaks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }))
            .child(self.pane.clone())
    }
}

fn verify_real_thread_pane_key_dispatch(
    cx: &mut App,
    sid: &str,
    artifact: &desk_protocol::SessionArtifactRecord,
    preview: &ArtifactHtmlPreviewResponse,
) {
    let send_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let send_count_cb = Arc::clone(&send_count);
    let focus_search_leaks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let captured_reqs = Arc::new(Mutex::new(Vec::new()));
    let reqs_cb = Arc::clone(&captured_reqs);

    let item_id = artifact.item_id.clone().expect("item_id");
    let thread_id = artifact.thread_id.clone().expect("thread_id");
    let items = vec![
        ThreadItemView {
            id: item_id.clone(),
            badge: String::new(),
            role_kind: ThreadRoleKind::Assistant,
            body: "REPORT_BASE_READY".to_owned(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        },
        ThreadItemView {
            id: "item-tail-1".to_owned(),
            badge: String::new(),
            role_kind: ThreadRoleKind::Assistant,
            body: "tail 1".to_owned(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        },
    ];

    let pane_slot: Arc<Mutex<Option<gpui::Entity<ThreadPane>>>> = Arc::new(Mutex::new(None));
    let pane_slot_open = Arc::clone(&pane_slot);
    let leaks_open = Arc::clone(&focus_search_leaks);
    let bounds = Bounds::new(
        point(px(-20000.0), px(-20000.0)),
        size(px(1200.0), px(900.0)),
    );
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_win, cx| {
                let pane = cx.new(|cx| {
                    let mut p = ThreadPane::new(
                        cx,
                        Arc::new(move |_| {
                            send_count_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }),
                        Arc::new(|| {}),
                        Arc::new(|| {}),
                    );
                    p.on_load_session_html_preview = Some(Arc::new(move |reqs| {
                        reqs_cb.lock().expect("reqs lock").extend(reqs);
                    }));
                    p
                });
                *pane_slot_open.lock().expect("pane slot") = Some(pane.clone());
                cx.new(|_| KeyProbeView {
                    pane,
                    focus_search_leaks: leaks_open,
                })
            },
        )
        .expect("open key probe window");

    let pane = pane_slot
        .lock()
        .expect("pane slot")
        .take()
        .expect("pane created");

    let captured_epoch = pane.update(cx, |p, _| {
        p.begin_session_load(sid);
        p.set_send_connection(1, Arc::from("host-a"));
        let epoch = p.session_html.epoch();
        p.set_item_thread_ids(HashMap::from([(item_id.clone(), thread_id.clone())]));
        p.set_items(sid.to_owned(), items.clone());
        p.composer.replace_text_in_range(None, "preserved draft");
        p.composer.select_all();
        epoch
    });
    pane.update(cx, |p, _| {
        p.apply_session_html_artifacts(
            "host-a",
            sid,
            captured_epoch,
            1,
            Ok(vec![artifact.clone()]),
        );
    });
    let req = captured_reqs
        .lock()
        .expect("reqs")
        .first()
        .cloned()
        .expect("html preview request");
    pane.update(cx, |p, _| {
        assert!(p.apply_session_html_preview_result(&req, Ok(preview.clone())));
        assert!(p.session_html.set_expanded(&preview.artifact_id, true));
    });

    cx.write_to_clipboard(gpui::ClipboardItem::new_string("CLIP_SENTINEL".to_owned()));
    cx.update_window(handle.into(), |_, win, cx| {
        pane.read(cx).session_html_expanded_button_focuses[0].focus(win);
        win.draw(cx).clear();
        win.dispatch_keystroke(gpui::Keystroke::parse("tab").expect("tab"), cx);
        assert!(
            pane.read(cx).session_html_expanded_button_focuses[1].is_focused(win),
            "tab must move focus from preview to raw button"
        );
        win.dispatch_keystroke(gpui::Keystroke::parse("tab").expect("tab"), cx);
        assert!(
            pane.read(cx).session_html_expanded_button_focuses[2].is_focused(win),
            "tab must move focus from raw to close button"
        );
        win.draw(cx).clear();

        win.dispatch_keystroke(gpui::Keystroke::parse("cmd-k").expect("cmd-k"), cx);
        win.dispatch_action(Box::new(crate::FocusSearch), cx);
        assert_eq!(
            focus_search_leaks.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "Cmd+K FocusSearch leaked past expanded HTML overlay"
        );
        win.dispatch_keystroke(gpui::Keystroke::parse("cmd-c").expect("cmd-c"), cx);
        win.dispatch_action(Box::new(ThreadCopySelection), cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("CLIP_SENTINEL"),
            "Cmd+C ThreadCopySelection overwrote clipboard while expanded"
        );
        win.dispatch_keystroke(gpui::Keystroke::parse("cmd-f").expect("cmd-f"), cx);
        win.dispatch_action(Box::new(ThreadFindInChat), cx);
        assert!(
            !pane.read(cx).search_open,
            "Cmd+F opened chat search while expanded"
        );
        win.dispatch_keystroke(gpui::Keystroke::parse("cmd-v").expect("cmd-v"), cx);
        win.dispatch_action(Box::new(ComposerPaste), cx);
        assert_eq!(
            pane.read(cx).composer.text(),
            "preserved draft",
            "Cmd+V modified hidden composer draft while expanded"
        );

        win.dispatch_keystroke(gpui::Keystroke::parse("enter").expect("enter"), cx);
        assert!(
            !pane.read(cx).session_html.has_expanded(),
            "enter on close button must close expanded overlay"
        );
        assert_eq!(
            send_count.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "closing overlay with enter must not send draft"
        );
        assert_eq!(pane.read(cx).composer.text(), "preserved draft");

        win.draw(cx).clear();
        let enter_ks = gpui::Keystroke::parse("enter").expect("enter");
        pane.update(cx, |p, cx| {
            for _ in 0..2 {
                p.dispatch_key_down_for_test(
                    &gpui::KeyDownEvent {
                        keystroke: enter_ks.clone(),
                        is_held: true,
                    },
                    win,
                    cx,
                );
            }
        });
        assert_eq!(
            send_count.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "held enter repeat after closing overlay must not send draft"
        );
        assert_eq!(pane.read(cx).composer.text(), "preserved draft");

        pane.update(cx, |p, _| {
            p.dispatch_key_up_for_test(&gpui::KeyUpEvent {
                keystroke: enter_ks.clone(),
            });
        });
        win.dispatch_keystroke(enter_ks, cx);
        assert_eq!(
            send_count.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "fresh enter after releasing close key must send normally"
        );
    })
    .expect("update key probe window");
    let _ = handle.update(cx, |_, win, _| win.remove_window());
}

fn verify_real_thread_pane_html_paths(
    win: &mut Window,
    cx: &mut App,
    sid: &str,
    artifact: &desk_protocol::SessionArtifactRecord,
    preview: &ArtifactHtmlPreviewResponse,
) {
    let send_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let send_count_cb = Arc::clone(&send_count);
    let captured_reqs = Arc::new(Mutex::new(Vec::new()));
    let reqs_cb = Arc::clone(&captured_reqs);

    let pane = cx.new(|cx| {
        let mut p = ThreadPane::new(
            cx,
            Arc::new(move |_| {
                send_count_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }),
            Arc::new(|| {}),
            Arc::new(|| {}),
        );
        p.on_load_session_html_preview = Some(Arc::new(move |reqs| {
            reqs_cb.lock().expect("reqs lock").extend(reqs);
        }));
        p
    });

    let item_id = artifact.item_id.clone().expect("item_id");
    let thread_id = artifact.thread_id.clone().expect("thread_id");
    let items = vec![
        ThreadItemView {
            id: item_id.clone(),
            badge: String::new(),
            role_kind: ThreadRoleKind::Assistant,
            body: "REPORT_BASE_READY".to_owned(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        },
        ThreadItemView {
            id: "item-tail-1".to_owned(),
            badge: String::new(),
            role_kind: ThreadRoleKind::Assistant,
            body: "tail 1".to_owned(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        },
        ThreadItemView {
            id: "item-tail-2".to_owned(),
            badge: String::new(),
            role_kind: ThreadRoleKind::Assistant,
            body: "tail 2".to_owned(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        },
    ];

    let captured_epoch = pane.update(cx, |p, _| {
        p.begin_session_load(sid);
        let epoch = p.session_html.epoch();
        p.set_item_thread_ids(HashMap::from([(item_id.clone(), thread_id.clone())]));
        p.set_items(sid.to_owned(), items.clone());
        p.transcript_probe().0.scroll_to(gpui::ListOffset {
            item_ix: items.len(),
            offset_in_item: px(0.0),
        });
        p.composer.replace_text_in_range(None, "preserved draft");
        epoch
    });

    pane.update(cx, |p, _| {
        p.apply_session_html_artifacts(
            "host-a",
            sid,
            captured_epoch,
            1,
            Ok(vec![artifact.clone()]),
        );
    });
    let req = captured_reqs
        .lock()
        .expect("reqs")
        .first()
        .cloned()
        .expect("html preview request dispatched");
    let scroll_after_list = pane.read(cx).transcript_probe().0.logical_scroll_top();
    assert!(
        scroll_after_list.item_ix >= items.len(),
        "list scroll jumped to HTML row on artifact list arrival: {:?}",
        scroll_after_list
    );

    pane.update(cx, |p, _| {
        assert!(p.apply_session_html_preview_result(&req, Ok(preview.clone())));
    });
    let scroll_after_preview = pane.read(cx).transcript_probe().0.logical_scroll_top();
    assert!(
        scroll_after_preview.item_ix >= items.len(),
        "list scroll jumped to HTML row on preview arrival: {:?}",
        scroll_after_preview
    );

    pane.update(cx, |p, _| {
        assert!(p.session_html.set_expanded(&preview.artifact_id, true));
        p.session_html_expanded_button_focuses[0].focus(win);
        assert_eq!(p.composer.text(), "preserved draft");
    });
    let first_focus = pane.read(cx).session_html_expanded_button_focuses[0].is_focused(win);
    assert!(first_focus, "expanded preview button should take focus");

    assert_eq!(cycle_expanded_button_index(Some(0), false), 1);
    assert_eq!(cycle_expanded_button_index(Some(1), false), 2);
    assert_eq!(cycle_expanded_button_index(Some(2), false), 0);
    assert_eq!(cycle_expanded_button_index(Some(0), true), 2);
    assert_eq!(
        send_count.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "hidden composer must never send while expanded"
    );

    pane.update(cx, |p, _| {
        p.wipe_session_html();
        assert!(p.session_html.card(&preview.artifact_id).is_none());
        let reconnect_epoch = p.session_html.epoch();
        p.apply_session_html_artifacts(
            "host-a",
            sid,
            reconnect_epoch,
            2,
            Ok(vec![artifact.clone()]),
        );
        assert!(p.session_html.card(&preview.artifact_id).is_some());
        assert!(p.wipe_session_html_if_connection_scope_changed(Some("host-b")));
        assert!(p.session_html.card(&preview.artifact_id).is_none());
    });
}

fn run_html_result_coexistence_check(
    rt: &tokio::runtime::Runtime,
) -> (
    RealServer,
    String,
    desk_protocol::SessionArtifactRecord,
    ArtifactHtmlPreviewResponse,
) {
    let server = start_server_with_turn_results(true);
    let repo_dir = server.root.join("repo-html");
    init_git_repo(&repo_dir);
    let project_id = create_project_http(
        &server.url,
        &server.token,
        "proj-html-journey",
        "HtmlJourney",
        &repo_dir,
    );

    let (sid, html_artifact, preview) = rt.block_on(async {
        let config = DeskConfig::new(&server.url, &server.token).expect("config");
        let client = DeskClient::new(config).expect("client");
        let req = StartSessionRequest {
            project_id: Some(project_id),
            provider: Some("claude".to_string()),
            model: None,
            effort: None,
            service_tier: None,
            account_id: None,
            autonomy: None,
            purpose: None,
            title: Some("HTML Result Coexistence".to_string()),
            text: Some("generate html result".to_string()),
            attachments: Vec::new(),
            create_worktree: None,
            work_key: None,
            issue: None,
            pinned_skills: Vec::new(),
        };
        let started = client
            .start_session(&req)
            .await
            .expect("start html session");
        let sid = match started {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => panic!("unexpected start_session outcome: {other:?}"),
        };
        let deadline = Instant::now() + Duration::from_secs(25);
        let html_artifact = loop {
            let list = client
                .list_session_artifacts(&sid)
                .await
                .unwrap_or_default();
            if let Some(found) = list
                .into_iter()
                .find(|a| is_attributed_html_turn_artifact(a, &sid, None))
            {
                break found;
            }
            assert!(
                Instant::now() < deadline,
                "server never registered attributed HTML turn result"
            );
            tokio::time::sleep(Duration::from_millis(150)).await;
        };
        let item_id = html_artifact.item_id.clone().expect("item_id");
        let preview = client
            .get_artifact_html_preview(&html_artifact.id, &sid, &item_id)
            .await
            .expect("get_artifact_html_preview");
        assert_eq!(preview.html_preview.schema, "afdesk.html-preview/1");
        assert!(
            preview.html_preview.supported,
            "html preview unsupported: reason={:?}, stripped={}, raw_len={}, raw={:?}",
            preview.html_preview.unsupported_reason,
            preview.html_preview.stripped_count,
            preview.raw_source.len(),
            preview.raw_source
        );
        assert!(
            preview.html_preview.nodes.iter().any(|node| matches!(
                node,
                desk_protocol::bot_pages::HtmlPreviewNode::Heading { level: 1, text }
                    if text == "실제 서버 결과"
            )),
            "missing heading node: {:?}",
            preview.html_preview.nodes
        );
        assert!(
            preview.html_preview.nodes.iter().any(|node| matches!(
                node,
                desk_protocol::bot_pages::HtmlPreviewNode::Paragraph { text }
                    if text == "안전 본문"
            )),
            "missing paragraph node: {:?}",
            preview.html_preview.nodes
        );
        assert!(
            preview.html_preview.nodes.iter().any(|node| matches!(
                node,
                desk_protocol::bot_pages::HtmlPreviewNode::Table { headers, rows, .. }
                    if headers == &["항목", "값"] && rows == &[vec!["건수".to_owned(), "42".to_owned()]]
            )),
            "missing table node: {:?}",
            preview.html_preview.nodes
        );
        assert!(
            preview.html_preview.stripped_count >= 2,
            "expected script and remote img stripped, got {}",
            preview.html_preview.stripped_count
        );
        assert!(preview.raw_source.contains("<script>window.__blocked=1</script>"));
        assert!(preview.raw_source.contains("https://blocked.example/remote.png"));
        (sid, html_artifact, preview)
    });

    let item_id = html_artifact.item_id.clone().expect("item_id");
    let thread_id = html_artifact.thread_id.clone().expect("thread_id");
    let items = vec![ThreadItemView {
        id: item_id.clone(),
        badge: String::new(),
        role_kind: ThreadRoleKind::Assistant,
        body: "REPORT_BASE_READY".to_owned(),
        meta: None,
        error_summary: None,
        file_evidence: None,
        genui_blocks: None,
    }];
    let thread_ids = HashMap::from([(item_id.clone(), thread_id)]);

    let mut state = SessionHtmlPreviewState::default();
    let _ = state.wipe();
    let initial_epoch = state.epoch();
    assert!(!state.wipe_if_session_changed(Some(&sid)).0);
    assert!(!state.wipe_if_connection_scope_changed(Some("host-a")).0);
    assert_eq!(state.epoch(), initial_epoch);

    let (reqs_b, _) = state.apply_artifact_list(
        "host-a",
        &sid,
        initial_epoch,
        2,
        Ok(vec![html_artifact.clone()]),
        &items,
        &thread_ids,
    );
    assert_eq!(reqs_b.len(), 1);
    let (stale_reqs, _) = state.apply_artifact_list(
        "host-a",
        &sid,
        initial_epoch,
        1,
        Ok(Vec::new()),
        &items,
        &thread_ids,
    );
    assert!(stale_reqs.is_empty());
    let (stale_err_reqs, _) = state.apply_artifact_list(
        "host-a",
        &sid,
        initial_epoch,
        1,
        Err(Some(500)),
        &items,
        &thread_ids,
    );
    assert!(stale_err_reqs.is_empty());

    assert!(
        !state
            .apply_preview_result(&reqs_b[0], Ok(preview.clone()))
            .is_empty()
    );
    assert!(state.set_show_raw(&preview.artifact_id, true));
    assert!(state.set_expanded(&preview.artifact_id, true));
    assert_eq!(
        expanded_overlay_key_action("enter", false, false, false),
        ExpandedOverlayKeyAction::ActivateFocused
    );
    assert_eq!(
        expanded_overlay_key_action("tab", false, false, false),
        ExpandedOverlayKeyAction::CycleFocus { reverse: false }
    );
    assert_eq!(
        expanded_overlay_key_action("backspace", false, false, false),
        ExpandedOverlayKeyAction::Block
    );
    assert_eq!(
        expanded_overlay_key_action("f", false, true, false),
        ExpandedOverlayKeyAction::Block
    );
    assert_eq!(
        expanded_overlay_key_action("v", false, true, false),
        ExpandedOverlayKeyAction::Block
    );
    assert_eq!(
        expanded_overlay_key_action("escape", false, false, false),
        ExpandedOverlayKeyAction::Close
    );
    assert!(state.dismiss_expanded_on_escape());
    assert!(state.card(&preview.artifact_id).unwrap().show_raw);

    assert!(state.set_expanded(&preview.artifact_id, true));
    assert!(
        !state
            .apply_preview_result(&reqs_b[0], Err(Some(401)))
            .is_empty()
    );
    assert!(state.card(&preview.artifact_id).is_none());
    assert!(
        state
            .apply_preview_result(&reqs_b[0], Ok(preview.clone()))
            .is_empty()
    );

    let e2 = state.epoch();
    let (reqs_s2, _) =
        state.apply_artifact_list("host-a", &sid, e2, 1, Ok(vec![]), &items, &thread_ids);
    assert!(reqs_s2.is_empty());
    (server, sid, html_artifact, preview)
}

pub fn run() {
    let server = start_server();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    let session_id = rt.block_on(async {
        let config = DeskConfig::new(&server.url, &server.token).expect("config");
        let client = DeskClient::new(config).expect("client");
        let req = StartSessionRequest {
            project_id: None,
            provider: Some("claude".to_string()),
            model: None,
            effort: None,
            service_tier: None,
            account_id: None,
            autonomy: None,
            purpose: None,
            title: Some("D17 Inline Report Journey".to_string()),
            text: Some("보고서 기반 세션 생성".to_string()),
            attachments: Vec::new(),
            create_worktree: None,
            work_key: None,
            issue: None,
            pinned_skills: Vec::new(),
        };
        let started = client.start_session(&req).await.expect("start_session");
        let sid = match started {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => panic!("unexpected start_session outcome: {other:?}"),
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snap = client
                .get_session_snapshot(&sid, None)
                .await
                .expect("snapshot");
            if snap
                .items
                .iter()
                .any(|rec| matches!(rec.item, Item::AssistantMessage(_)))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "session never produced base item"
            );
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        sid
    });

    let db_path = find_sqlite_db(&server.data_dir);
    seed_report_messages(&db_path, &session_id);

    let snapshot = rt.block_on(async {
        let config = DeskConfig::new(&server.url, &server.token).expect("config");
        let client = DeskClient::new(config).expect("client");
        client
            .get_session_snapshot(&session_id, None)
            .await
            .expect("re-fetch snapshot with seeded reports")
    });

    let mut report_groups = Vec::new();
    let mut saw_complete_4 = false;
    let mut saw_legacy_decision = false;
    let mut saw_v2_fallback = false;
    let mut saw_unknown_role_fallback = false;

    for rec in &snapshot.items {
        let Item::AssistantMessage(msg) = &rec.item else {
            continue;
        };
        if msg.id == "item-hist-001" {
            assert!(message_has_decision_inline_block(&msg.genui_blocks));
            assert!(extract_inline_report_entries(&msg.genui_blocks).is_empty());
            saw_legacy_decision = true;
            continue;
        }
        let entries = extract_inline_report_entries(&msg.genui_blocks);
        if msg.id == "item-rep-001" {
            assert_eq!(entries.len(), 4);
            let roles: Vec<InlineReportRole> = entries
                .iter()
                .map(|entry| match entry {
                    ParsedInlineReportEntry::Report(block) => block.data.role(),
                    ParsedInlineReportEntry::FallbackTable(fb) => panic!("{fb:?}"),
                })
                .collect();
            assert_eq!(
                roles,
                vec![
                    InlineReportRole::Kpi,
                    InlineReportRole::Comparison,
                    InlineReportRole::Progress,
                    InlineReportRole::Table,
                ]
            );
            saw_complete_4 = true;
        } else if msg.id == "item-rep-009a" {
            assert!(matches!(
                entries.first(),
                Some(ParsedInlineReportEntry::FallbackTable(fb))
                    if fb.reason == ReportFallbackReason::UnknownPresentation
            ));
            saw_v2_fallback = true;
        } else if msg.id == "item-rep-009b" {
            assert!(matches!(
                entries.first(),
                Some(ParsedInlineReportEntry::FallbackTable(fb))
                    if fb.reason == ReportFallbackReason::UnknownRole
            ));
            saw_unknown_role_fallback = true;
        }
        if !entries.is_empty() {
            report_groups.push(entries);
        }
    }

    assert!(saw_complete_4, "missing persisted item-rep-001");
    assert!(saw_legacy_decision, "missing legacy decision item-hist-001");
    assert!(saw_v2_fallback, "missing report.v2 fallback item-rep-009a");
    assert!(
        saw_unknown_role_fallback,
        "missing unknown role fallback item-rep-009b"
    );

    let (html_server, html_sid, html_artifact, html_preview) =
        run_html_result_coexistence_check(&rt);
    let groups = Arc::new(report_groups);
    let html_preview_arc = Arc::new(html_preview);
    let html_artifact_arc = Arc::new(html_artifact);
    let html_sid_arc = Arc::new(html_sid);
    let server_slot: Arc<Mutex<Option<RealServer>>> = Arc::new(Mutex::new(Some(server)));
    let html_server_slot: Arc<Mutex<Option<RealServer>>> = Arc::new(Mutex::new(Some(html_server)));
    let groups_for_app = Arc::clone(&groups);
    let html_for_app = Arc::clone(&html_preview_arc);
    let html_art_for_app = Arc::clone(&html_artifact_arc);
    let html_sid_for_app = Arc::clone(&html_sid_arc);
    let server_for_app = Arc::clone(&server_slot);
    let html_server_for_app = Arc::clone(&html_server_slot);
    Application::new().run(move |cx: &mut App| {
        cx.bind_keys(crate::build_app_keybindings());
        verify_real_thread_pane_key_dispatch(
            cx,
            &html_sid_for_app,
            &html_art_for_app,
            &html_for_app,
        );
        let bounds = Bounds::new(
            point(px(-20000.0), px(-20000.0)),
            size(px(1200.0), px(900.0)),
        );
        let groups_inner = Arc::clone(&groups_for_app);
        let html_inner = Arc::clone(&html_for_app);
        let html_art_inner = Arc::clone(&html_art_for_app);
        let html_sid_inner = Arc::clone(&html_sid_for_app);
        let server_inner = Arc::clone(&server_for_app);
        let html_server_inner = Arc::clone(&html_server_for_app);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_win, cx| {
                cx.new(|_cx| ProbeRoot {
                    done: Rc::new(RefCell::new(false)),
                    groups: groups_inner,
                    html_preview: html_inner,
                    html_artifact: html_art_inner,
                    html_sid: html_sid_inner,
                    server: server_inner,
                    html_server: html_server_inner,
                })
            },
        )
        .expect("open window");
    });
}
