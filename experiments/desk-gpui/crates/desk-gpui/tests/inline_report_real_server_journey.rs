use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, InlineReportRole, Item, ParsedInlineReportEntry, ReportFallbackReason,
    StartSessionOutcome, StartSessionRequest, extract_inline_report_entries,
    message_has_decision_inline_block,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};
use serde_json::Value;

use crate::inline_report_view::render_inline_report_group;
use crate::theme::{ThemeMode, ThemePalette};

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

fn write_fake_provider(path: &Path) {
    std::fs::write(
        path,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi\n\
         if [ \"$1\" = \"auth\" ]; then echo '{\"loggedIn\":true}'; exit 0; fi\n\
         cat >/dev/null 2>&1 || true\n\
         echo '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"REPORT_BASE_READY\",\"session_id\":\"inline-rep-1\"}'\n",
    )
    .expect("write fake provider");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake provider");
}

fn start_server() -> RealServer {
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
    write_fake_provider(&provider);
    let token = format!("gpui-inline-rep-token-{nanos}");
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_B_OFF", "1")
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
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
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
    server: Arc<Mutex<Option<RealServer>>>,
}

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let done = Rc::clone(&self.done);
        let groups = Arc::clone(&self.groups);
        let server = Arc::clone(&self.server);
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
                }));
                if let Ok(mut slot) = server.lock() {
                    drop(slot.take());
                }
                match res {
                    Ok(()) => {
                        println!(
                            "inline_report_real_server_journey: PASS (groups={}, Dark+Light x 360/900px)",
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

    let groups = Arc::new(report_groups);
    let server_slot: Arc<Mutex<Option<RealServer>>> = Arc::new(Mutex::new(Some(server)));
    let groups_for_app = Arc::clone(&groups);
    let server_for_app = Arc::clone(&server_slot);
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::new(
            point(px(-20000.0), px(-20000.0)),
            size(px(1200.0), px(900.0)),
        );
        let groups_inner = Arc::clone(&groups_for_app);
        let server_inner = Arc::clone(&server_for_app);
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
                    server: server_inner,
                })
            },
        )
        .expect("open window");
    });
}
