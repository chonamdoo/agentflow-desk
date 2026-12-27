use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{CreateQaRequestBody, DeskClient, DeskConfig, DeskError, HostMode, QaPlatform};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Entity, Pixels, WindowBounds,
    WindowOptions, point, px, size,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::features::qa::state::QaNodeStatus;
use crate::icons::DeskAssets;
use crate::{DeskApp, build_app_keybindings};

const TOKEN: &str = "g22-g74-gpui-journey-token-0123456789abcdef";
const WIN_W: f32 = 1280.0;
const WIN_H: f32 = 1200.0;

fn sample_png_bytes() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([0x24, 0x80, 0xeb, 0xff]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode 1x1 png");
    out
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

async fn http_send(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    content_type: Option<&str>,
    body: &[u8],
) -> (u16, Vec<u8>) {
    let mut header = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(tok) = bearer {
        header.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    if let Some(ct) = content_type {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    header.push_str("\r\n");

    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    stream
        .write_all(header.as_bytes())
        .await
        .expect("write head");
    if !body.is_empty() {
        stream.write_all(body).await.expect("write body");
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http header separator");
    let head_str = String::from_utf8_lossy(&raw[..split]);
    let status: u16 = head_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .expect("http status");
    (status, raw[split + 4..].to_vec())
}

async fn http_json(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    payload: &Value,
) -> (u16, Value) {
    let bytes = serde_json::to_vec(payload).expect("encode json");
    let (status, raw) =
        http_send(port, method, path, bearer, Some("application/json"), &bytes).await;
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn trigger_rendered_click(
    win: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    bounds: Bounds<Pixels>,
    label: &str,
    cx: &mut App,
) {
    assert!(
        f32::from(bounds.size.width) > 0.0
            && f32::from(bounds.size.height) > 0.0
            && f32::from(bounds.origin.x) >= 0.0
            && f32::from(bounds.origin.y) >= 0.0
            && f32::from(bounds.right()) <= WIN_W
            && f32::from(bounds.bottom()) <= WIN_H,
        "invalid bounds for {label}: {bounds:?}"
    );
    let fired = win
        .update(cx, |_, window, cx| {
            DeskApp::trigger_rendered_qa_click(app_entity, label, bounds, window, cx)
        })
        .expect("invoke rendered click callback");
    assert!(
        fired,
        "rendered click handler missing or out of sync with bounds for {label}"
    );
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-g22-g74-gpui-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let fake_home = root.join("home");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));

    run_git(&repo_dir, &["init", "-b", "main"]);
    run_git(&repo_dir, &["config", "user.name", "GPUI QA"]);
    run_git(&repo_dir, &["config", "user.email", "gpui-qa@example.com"]);
    fs::write(repo_dir.join("main.rs"), "fn main() {}\n").expect("write main.rs");
    run_git(&repo_dir, &["add", "."]);
    run_git(&repo_dir, &["commit", "-m", "real head commit"]);
    let head_sha = run_git(&repo_dir, &["rev-parse", "HEAD"]);
    assert!(desk_protocol::qa::is_valid_qa_commit_sha(&head_sha));

    let server_bin = crate::test_server_bin::af_desk_server_bin();
    let migrations_dir = crate::test_server_bin::migrations_dir();
    let mut child = Command::new(&server_bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_home.to_str().expect("lock utf8"),
            "--data-dir",
            data_dir.to_str().expect("data utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations utf8"),
        ])
        .env("AFDESK_TOKEN", TOKEN)
        .env("AFDESK_HOME", &root)
        .env("AF_DESK_HOME", &root)
        .env("HOME", &fake_home)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("capture stdout");
    let server_guard = Arc::new(Mutex::new(Some(ChildGuard(Some(child)))));
    let panic_server_guard = Arc::clone(&server_guard);
    let panic_tmp_guard = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut guard) = panic_server_guard.lock() {
            drop(guard.take());
        }
        if let Ok(mut guard) = panic_tmp_guard.lock() {
            drop(guard.take());
        }
        default_hook(info);
        std::process::exit(1);
    }));

    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready");
    assert!(n > 0, "server exited early");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let base_url = ready["url"].as_str().expect("ready url").to_string();
    let port = ready["port"].as_u64().expect("ready port") as u16;

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let (client, pid) = runtime.block_on(async {
        let health = DeskClient::probe_health(&base_url).await.expect("health");
        assert!(health.ok);
        let client = DeskClient::new(DeskConfig::new(&base_url, TOKEN).expect("DeskConfig"))
            .expect("DeskClient");

        let (st, proj_resp) = http_json(
            port,
            "POST",
            "/api/projects",
            Some(TOKEN),
            &json!({ "name": "GpuiQaProj", "path": repo_dir.display().to_string() }),
        )
        .await;
        assert_eq!(st, 201, "create project: {proj_resp}");
        let pid = proj_resp["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();

        let zero_err = client
            .create_qa_request(&CreateQaRequestBody {
                request_id: "req-zero".to_string(),
                project_id: pid.clone(),
                af_run: "run-zero".to_string(),
                commit_sha: Some("0000000".to_string()),
                suite_id: "af-mobile-smoke".to_string(),
                required_platforms: vec![QaPlatform::Android],
            })
            .await
            .expect_err("client must reject 0000000");
        assert!(matches!(zero_err, DeskError::InvalidConfig(_)));

        (client, pid)
    });

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    backend.connect_client(client.clone());
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(WIN_W), px(WIN_H)));
            let backend_win = Arc::clone(&backend);
            let bench_win = Arc::clone(&bench);
            let args_win = args.clone();
            let ui_rx_win = ui_rx.clone();
            let app_entity_slot = Arc::new(Mutex::new(None));
            let app_slot_init = Arc::clone(&app_entity_slot);

            let win = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |window, cx| {
                        let entity = cx.new(|cx| {
                            DeskApp::new(
                                window,
                                cx,
                                &args_win,
                                backend_win,
                                bench_win,
                                ui_rx_win,
                                None,
                                ConnectionMode::Local {
                                    is_standalone: true,
                                    identity: None,
                                },
                                Some(HostMode::Normal),
                                None,
                            )
                        });
                        *app_slot_init.lock().expect("app_slot") = Some(entity.clone());
                        entity
                    },
                )
                .expect("open hidden DeskApp window");

            let app_entity = app_entity_slot
                .lock()
                .expect("app_slot")
                .take()
                .expect("DeskApp entity");
            let server_guard_exit = Arc::clone(&server_guard);
            let tmp_guard_exit = Arc::clone(&tmp_guard);
            let ui_tx_flow = ui_tx.clone();
            let backend_flow = Arc::clone(&backend);
            let runtime_flow = Arc::clone(&runtime);
            let client_flow = client.clone();

            cx.spawn(async move |cx| {
                let any_win: AnyWindowHandle = win.into();

                let hydrate_deadline = Instant::now();
                loop {
                    let has_proj = app_entity
                        .read_with(cx, |app, _| app.has_project(&pid))
                        .expect("read projects");
                    if has_proj {
                        break;
                    }
                    assert!(
                        hydrate_deadline.elapsed() < Duration::from_secs(10),
                        "DeskApp did not hydrate {pid} within 10s"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }

                let initial_obs = app_entity
                    .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                    .expect("read initial qa_pane_observation");
                assert_eq!(initial_obs.node_status, QaNodeStatus::Unknown);
                assert!(!initial_obs.has_qa_verifier_bot);

                let _ = ui_tx_flow.try_send(BackendMsg::SelectProject(pid.clone()));
                let _ = ui_tx_flow.try_send(BackendMsg::OpenTaskQa("run-gpui-real".to_string()));
                let node_deadline = Instant::now();
                loop {
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read qa node status after real-server load");
                    if obs.node_status == QaNodeStatus::Offline {
                        break;
                    }
                    assert!(
                        node_deadline.elapsed() < Duration::from_secs(10),
                        "DeskApp QaPane did not transition from Unknown to Offline after real-server list_qa_nodes"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }
                let _ = ui_tx_flow.try_send(BackendMsg::QaNodesLoaded(Err(
                    "simulated node query failure".to_string(),
                )));
                let err_deadline = Instant::now();
                loop {
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read qa node status after node error");
                    if obs.node_status == QaNodeStatus::Unknown {
                        break;
                    }
                    assert!(
                        err_deadline.elapsed() < Duration::from_secs(5),
                        "DeskApp QaPane did not reset node status to Unknown on QaNodesLoaded(Err)"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }
                backend_flow.create_qa_request(
                    pid.clone(),
                    "run-gpui-real".to_string(),
                    vec![QaPlatform::Android],
                );

                let create_deadline = Instant::now();
                let req_id = loop {
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read qa_pane_observation");
                    if let Some(err) = obs.error_message.as_deref() {
                        panic!("unexpected QA pane error during create_qa_request: {err}");
                    }
                    if let (Some(rid), Some(sha)) =
                        (obs.selected_request_id, obs.selected_commit_sha)
                        && sha == head_sha
                    {
                        assert_ne!(sha, "0000000");
                        assert_eq!(obs.selected_request_node_online, Some(false));
                        break rid;
                    }
                    assert!(
                        create_deadline.elapsed() < Duration::from_secs(10),
                        "DeskApp QaPane did not show newly created QA request with real git HEAD {head_sha}"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                };

                let _ = ui_tx_flow.try_send(BackendMsg::QaNodesLoaded(Err(
                    "simulated node query failure with existing offline request".to_string(),
                )));
                let req_err_deadline = Instant::now();
                loop {
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read qa node status after node error with existing request");
                    if obs.node_status == QaNodeStatus::Unknown
                        && obs.effective_node_status == QaNodeStatus::Unknown
                        && obs.selected_request_node_online == Some(false)
                    {
                        break;
                    }
                    assert!(
                        req_err_deadline.elapsed() < Duration::from_secs(5),
                        "DeskApp QaPane let request node_online=false override Unknown node status"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }

                let (upload_tx, upload_rx) = async_channel::bounded::<()>(1);
                let client_upload = client_flow.clone();
                let pid_upload = pid.clone();
                let req_id_upload = req_id.clone();
                runtime_flow.spawn(async move {
                    let req = client_upload
                        .get_qa_request(&req_id_upload)
                        .await
                        .expect("get_qa_request");
                    client_upload
                        .approve_qa_request(&req_id_upload, &req.payload_sha256)
                        .await
                        .expect("approve_qa_request");

                    let (st, pair_resp) = http_json(
                        port,
                        "POST",
                        "/api/network/mobile-pair",
                        Some(TOKEN),
                        &json!({
                            "scope": "qa:node",
                            "nodeId": "node-gpui-1",
                            "projectIds": [pid_upload],
                            "platforms": ["android"],
                            "allowLoopback": true
                        }),
                    )
                    .await;
                    assert_eq!(st, 200, "pair: {pair_resp}");
                    let code = pair_resp["code"].as_str().expect("pair code");
                    let (st, exchange_resp) = http_json(
                        port,
                        "POST",
                        "/api/auth/pair/exchange",
                        None,
                        &json!({ "code": code, "deviceName": "GpuiNode", "scope": "qa:node" }),
                    )
                    .await;
                    assert_eq!(st, 200, "exchange: {exchange_resp}");
                    let node_token = exchange_resp["sessionToken"]
                        .as_str()
                        .expect("node token")
                        .to_string();

                    let (st, claim_resp) = http_json(
                        port,
                        "POST",
                        "/api/qa-node/claim",
                        Some(&node_token),
                        &json!({ "platforms": ["android"] }),
                    )
                    .await;
                    assert_eq!(st, 200, "claim: {claim_resp}");

                    let summary_bytes = br#"{"status":"PASS","device":"Pixel 8"}"#.to_vec();
                    let path_summary =
                        format!("/api/qa-node/jobs/{req_id_upload}/android/1/artifacts/summary.json");
                    let (st, _) = http_send(
                        port,
                        "PUT",
                        &path_summary,
                        Some(&node_token),
                        Some("application/json"),
                        &summary_bytes,
                    )
                    .await;
                    assert_eq!(st, 200);

                    let png_bytes = sample_png_bytes();
                    let path_png =
                        format!("/api/qa-node/jobs/{req_id_upload}/android/1/artifacts/screen.png");
                    let (st, _) = http_send(
                        port,
                        "PUT",
                        &path_png,
                        Some(&node_token),
                        Some("image/png"),
                        &png_bytes,
                    )
                    .await;
                    assert_eq!(st, 200);

                    let _ = upload_tx.send(()).await;
                });
                upload_rx.recv().await.expect("artifact upload");

                backend_flow.refresh_qa_requests(Some(pid.clone()), Some("run-gpui-real".to_string()));

                let summary_row_id = format!("qa-artifact-{req_id}-android-1-summary.json");
                let png_row_id = format!("qa-artifact-{req_id}-android-1-screen.png");

                let paint_deadline = Instant::now();
                let (summary_bounds, png_bounds) = loop {
                    any_win
                        .update(cx, |_, window, cx| {
                            window.draw(cx).clear();
                        })
                        .expect("draw qa pane with artifacts");
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read bounds");
                    if let (Some(sb), Some(pb)) = (
                        obs.rendered_bounds.get(&summary_row_id).copied(),
                        obs.rendered_bounds.get(&png_row_id).copied(),
                    ) {
                        break (sb, pb);
                    }
                    assert!(
                        paint_deadline.elapsed() < Duration::from_secs(10),
                        "artifact rows {summary_row_id} / {png_row_id} did not render within 10s"
                    );
                    cx.background_executor().timer(Duration::from_millis(25)).await;
                };

                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &app_entity,
                        summary_bounds,
                        &summary_row_id,
                        cx,
                    );
                })
                .expect("click summary artifact row");

                let text_deadline = Instant::now();
                loop {
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read text preview");
                    if let Some(summary) = obs.artifact_preview_summary.as_deref() {
                        assert!(
                            !summary.starts_with("error:"),
                            "clicking summary artifact returned error: {summary}"
                        );
                        if summary.starts_with("text:") {
                            assert!(summary.contains("PASS"), "missing PASS in {summary}");
                            assert!(summary.contains("Pixel 8"), "missing Pixel 8 in {summary}");
                            break;
                        }
                    }
                    assert!(
                        text_deadline.elapsed() < Duration::from_secs(10),
                        "summary.json preview did not load within 10s"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }

                cx.update(|cx| {
                    trigger_rendered_click(any_win, &app_entity, png_bounds, &png_row_id, cx);
                })
                .expect("click png artifact row");

                let img_deadline = Instant::now();
                loop {
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read image preview");
                    if let Some(summary) = obs.artifact_preview_summary.as_deref() {
                        assert!(
                            !summary.starts_with("error:"),
                            "clicking png artifact returned error: {summary}"
                        );
                        if summary.starts_with("image:") {
                            assert!(summary.contains("1x1"), "expected 1x1 png preview, got {summary}");
                            break;
                        }
                    }
                    assert!(
                        img_deadline.elapsed() < Duration::from_secs(10),
                        "screen.png preview did not load within 10s"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }

                let close_deadline = Instant::now();
                let close_bounds = loop {
                    any_win
                        .update(cx, |_, window, cx| {
                            window.draw(cx).clear();
                        })
                        .expect("draw preview card");
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read close bounds");
                    if let Some(cb) = obs.rendered_bounds.get("qa-artifact-preview-close").copied() {
                        break cb;
                    }
                    assert!(
                        close_deadline.elapsed() < Duration::from_secs(5),
                        "qa-artifact-preview-close bounds not captured"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                };

                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &app_entity,
                        close_bounds,
                        "qa-artifact-preview-close",
                        cx,
                    );
                })
                .expect("click close preview button");

                let closed_deadline = Instant::now();
                loop {
                    let obs = app_entity
                        .read_with(cx, |app, cx| app.qa_pane_observation(cx))
                        .expect("read cleared preview");
                    if obs.artifact_preview_summary.is_none() {
                        break;
                    }
                    assert!(
                        closed_deadline.elapsed() < Duration::from_secs(5),
                        "artifact preview did not clear after clicking close"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                backend_flow.shutdown();
                if let Ok(mut guard) = server_guard_exit.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = tmp_guard_exit.lock() {
                    drop(guard.take());
                }
                println!(
                    "qa_commit_sha_and_artifact_journey: PASSED project={pid} req_id={req_id} commit_sha={head_sha} summary_preview=text png_preview=1x1 close_cleared=true"
                );
                std::process::exit(0);
            })
            .detach();
        });
}
