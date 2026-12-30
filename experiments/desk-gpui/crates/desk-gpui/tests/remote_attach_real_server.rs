use std::cell::RefCell;
use std::fs;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use desk_protocol::{DeskClient, HostMode};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AvailableSpace, Bounds, Context, Entity,
    IntoElement, ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions,
    canvas, div, point, px, size,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::backend::{BackendController, ConnectionMode};
use crate::banners::render_remote_attach_card;
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::remote_attach::{
    RemoteAttachFailureStage, RemoteAttachProgress, RemoteAttachStepState, StartupBootstrapOutcome,
    resolve_startup_with_autostart,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::render_modal_scrim;
use crate::{DeskApp, build_app_keybindings};

const TOKEN: &str = "g64-g65-remote-attach-e2e-token-0123456789abcdef";
const INSTANCE_ID: &str = "inst-real-remote-e2e";
const SERVER_VERSION: &str = "0.9.1";
const SCRIM_PAD: f32 = 24.0;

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

fn reserve_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("local_addr").port()
}

fn write_executable_script(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, content).expect("write script");
    let mut perms = fs::metadata(&path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).expect("chmod");
    path
}

async fn http_post_json(port: u16, path: &str, bearer: &str, payload: &Value) -> (u16, Value) {
    let bytes = serde_json::to_vec(payload).expect("encode json");
    let header = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect main port");
    stream
        .write_all(header.as_bytes())
        .await
        .expect("write head");
    stream.write_all(&bytes).await.expect("write body");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http separator");
    let head_str = String::from_utf8_lossy(&raw[..split]);
    let status: u16 = head_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .expect("http status");
    let body = serde_json::from_slice(&raw[split + 4..]).unwrap_or(Value::Null);
    (status, body)
}

fn dynamic_ssh_script(issue_json_file: &Path, attach_port: u16, pid_file: &Path) -> String {
    format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> "{issue_file}.argv"
is_forward=0
local_port=""
for arg in "$@"; do
  if [ "$arg" = "-N" ]; then
    is_forward=1
  fi
  case "$arg" in
    127.0.0.1:*:127.0.0.1:*)
      local_port=$(printf '%s' "$arg" | cut -d: -f2)
      ;;
  esac
done
if [ "$is_forward" = "0" ]; then
  if [ -f "{issue_file}.fail_issue" ]; then
    echo "ssh: remote session issue failed" >&2
    exit 255
  fi
  cat "{issue_file}"
  exit 0
fi
if [ -f "{issue_file}.fail_forward" ]; then
  echo "bind [127.0.0.1]:$local_port: Address already in use" >&2
  exit 255
fi
echo $$ > "{pid_file}"
exec python3 -c '
import socket, threading, sys
lp = int(sys.argv[1])
tp = int(sys.argv[2])
srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("127.0.0.1", lp))
srv.listen(16)
def pipe(src, dst):
    try:
        while True:
            data = src.recv(4096)
            if not data: break
            dst.sendall(data)
    except Exception:
        pass
    finally:
        try: dst.shutdown(socket.SHUT_WR)
        except Exception: pass
while True:
    c, _ = srv.accept()
    try:
        u = socket.create_connection(("127.0.0.1", tp))
    except OSError:
        c.close()
        continue
    threading.Thread(target=pipe, args=(c, u), daemon=True).start()
    threading.Thread(target=pipe, args=(u, c), daemon=True).start()
' "$local_port" "{attach_target}"
"#,
        issue_file = issue_json_file.display(),
        pid_file = pid_file.display(),
        attach_target = attach_port
    )
}

struct RemoteCardLayoutAudit {
    cases: Vec<(&'static str, RemoteAttachProgress)>,
    failures: Arc<Mutex<Option<Vec<String>>>>,
}

impl Render for RemoteCardLayoutAudit {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let cases = self.cases.clone();
        let failures_slot = Arc::clone(&self.failures);
        canvas(
            move |_bounds, window, cx| {
                let mut failures = Vec::new();
                for &(win_w, win_h) in &[(900.0_f32, 640.0_f32), (1280.0_f32, 800.0_f32)] {
                    for mode in [ThemeMode::Light, ThemeMode::Dark] {
                        let palette = ThemePalette::for_mode(mode);
                        for (case_name, progress) in &cases {
                            let (card_bounds, child_bounds) = measure_remote_card_layout(
                                window, cx, win_w, win_h, palette, progress,
                            );
                            let label = format!("{case_name}-{mode:?}");
                            if let Err(err) =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    assert_remote_card_bounds(
                                        &label,
                                        win_w,
                                        win_h,
                                        card_bounds,
                                        &child_bounds,
                                    );
                                }))
                            {
                                let msg = if let Some(s) = err.downcast_ref::<String>() {
                                    s.clone()
                                } else if let Some(s) = err.downcast_ref::<&str>() {
                                    (*s).to_string()
                                } else {
                                    format!("{label}@{win_w}x{win_h}: bounds panic")
                                };
                                failures.push(msg);
                            }
                        }
                    }
                }
                *failures_slot.lock().expect("failures lock") = Some(failures);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn measure_remote_card_layout(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    palette: &'static ThemePalette,
    progress: &RemoteAttachProgress,
) -> (Bounds<Pixels>, Vec<Bounds<Pixels>>) {
    let card_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let kids_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let card_cap = Rc::clone(&card_slot);
    let kids_cap = Rc::clone(&kids_slot);
    let card = render_remote_attach_card(progress, palette, || {}).on_children_prepainted(
        move |children, _, _| {
            *kids_cap.borrow_mut() = children.to_vec();
        },
    );
    let scrim = render_modal_scrim(palette, card).on_children_prepainted(move |children, _, _| {
        if let Some(first) = children.first().copied() {
            *card_cap.borrow_mut() = Some(first);
        }
    });
    let mut root = div()
        .w(px(win_w))
        .h(px(win_h))
        .relative()
        .child(scrim)
        .into_any_element();
    let available = size(
        AvailableSpace::Definite(px(win_w)),
        AvailableSpace::Definite(px(win_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);
    (
        card_slot.borrow().expect("card bounds captured"),
        kids_slot.borrow().clone(),
    )
}

fn assert_remote_card_bounds(
    label: &str,
    win_w: f32,
    win_h: f32,
    card_bounds: Bounds<Pixels>,
    child_bounds: &[Bounds<Pixels>],
) {
    let min_x = SCRIM_PAD - 0.5;
    let max_x = win_w - SCRIM_PAD + 0.5;
    let min_y = SCRIM_PAD - 0.5;
    let max_y = win_h - SCRIM_PAD + 0.5;
    let card_left = f32::from(card_bounds.left());
    let card_right = f32::from(card_bounds.right());
    let card_top = f32::from(card_bounds.top());
    let card_bottom = f32::from(card_bounds.bottom());
    let card_h = f32::from(card_bounds.size.height);
    let card_w = f32::from(card_bounds.size.width);
    if !(card_left >= min_x
        && card_right <= max_x
        && card_top >= min_y
        && card_bottom <= max_y
        && card_h <= (win_h - SCRIM_PAD * 2.0) + 1.0)
    {
        let mut details = format!(
            "{label}@{win_w}x{win_h}: card=({card_left:.1},{card_top:.1},{card_w:.1}x{card_h:.1}) children={}",
            child_bounds.len()
        );
        for (i, ch) in child_bounds.iter().enumerate() {
            details.push_str(&format!(
                " [{i}:({:.1},{:.1},{:.1}x{:.1})]",
                f32::from(ch.left()),
                f32::from(ch.top()),
                f32::from(ch.size.width),
                f32::from(ch.size.height)
            ));
        }
        panic!("{details}");
    }
    assert!(
        child_bounds.len() >= 6,
        "{label}@{win_w}x{win_h}: expected header + 4 steps + security note + retry, got {}",
        child_bounds.len()
    );
    let mut prev_bottom = card_top;
    for (idx, child) in child_bounds.iter().enumerate() {
        let l = f32::from(child.left());
        let r = f32::from(child.right());
        let t = f32::from(child.top());
        let b = f32::from(child.bottom());
        let w = f32::from(child.size.width);
        let h = f32::from(child.size.height);
        assert!(
            l >= card_left - 0.5 && r <= card_right + 0.5,
            "{label}@{win_w}x{win_h} child[{idx}]: horizontal overflow l={l:.1} r={r:.1} card=[{card_left:.1}..{card_right:.1}]"
        );
        let mut details = format!(
            "{label}@{win_w}x{win_h} child[{idx}]: vertical overflow t={t:.1} b={b:.1} card=[{card_top:.1}..{card_bottom:.1}] children:"
        );
        for (i, ch) in child_bounds.iter().enumerate() {
            details.push_str(&format!(
                " [{i}:({:.1},{:.1},{:.1}x{:.1})]",
                f32::from(ch.left()),
                f32::from(ch.top()),
                f32::from(ch.size.width),
                f32::from(ch.size.height)
            ));
        }
        assert!(t >= card_top - 0.5 && b <= card_bottom + 0.5, "{details}");
        assert!(
            !(w < 28.0 && h > 44.0),
            "{label}@{win_w}x{win_h} child[{idx}]: vertical crush w={w:.1} h={h:.1}"
        );
        if idx > 0 {
            assert!(
                t >= prev_bottom - 0.5,
                "{label}@{win_w}x{win_h} child[{idx}]: vertical overlap top={t:.1} < prev_bottom={prev_bottom:.1}"
            );
        }
        prev_bottom = b;
    }
}

async fn wait_for_progress_predicate(
    app_entity: &Entity<DeskApp>,
    win: AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
    timeout: Duration,
    label: &str,
    mut predicate: impl FnMut(&DeskApp) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        let _ = win.update(cx, |_, window, cx| {
            window.draw(cx).clear();
        });
        let matched = app_entity
            .read_with(cx, |app, _| predicate(app))
            .expect("read app");
        if matched {
            return;
        }
        if Instant::now() >= deadline {
            let summary = app_entity
                .read_with(cx, |app, _| {
                    format!(
                        "progress={:?} mode={:?} connected={} host={:?} notice={:?}",
                        app.remote_attach_progress(),
                        app.connection_mode(),
                        app.is_connected_health(),
                        app.surface_state.host_mode,
                        app.action_notice
                    )
                })
                .unwrap_or_default();
            panic!("timed out waiting for {label}: {summary}");
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

async fn server_host_mode(url: &str, runtime: &tokio::runtime::Handle) -> Option<HostMode> {
    let url = url.to_string();
    runtime
        .spawn(async move { DeskClient::probe_health(&url).await })
        .await
        .expect("join health")
        .ok()
        .and_then(|health| health.host_mode)
}

async fn check_host_note(
    app_entity: &Entity<DeskApp>,
    win: AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
    url: &str,
    resume_paths: (&Path, &Path, &Path),
    allow_connecting: impl Fn(),
) {
    let (resume_ready, resume_held, resume_log) = resume_paths;
    let wait = Duration::from_secs(5);
    let runtime = app_entity
        .read_with(cx, |app, _| app.backend.runtime.handle().clone())
        .expect("runtime");
    let asked = || {
        fs::read_to_string(resume_log)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let held = |app: &DeskApp| {
        let host = &app.surface_state.host_mode;
        host.mode == HostMode::BootHold && host.can_resume && !host.resume_in_flight
    };
    wait_for_progress_predicate(app_entity, win, cx, wait, "host note", held).await;

    for folded in [true, false] {
        app_entity
            .update(cx, |app, cx| app.fold_host_note(folded, cx))
            .expect("fold");
        wait_for_progress_predicate(app_entity, win, cx, wait, "folded host note", |app| {
            held(app) && app.surface_state.host_mode.folded == folded
        })
        .await;
        assert_eq!(
            server_host_mode(url, &runtime).await,
            Some(HostMode::BootHold)
        );
    }
    assert_eq!(
        asked(),
        0,
        "folding the note must not ask the server to start"
    );

    app_entity
        .update(cx, |app, cx| {
            app.resume_host(cx);
            app.resume_host(cx);
            assert!(app.surface_state.host_mode.resume_in_flight);
        })
        .expect("ask to start again");
    wait_for_progress_predicate(app_entity, win, cx, wait, "refused start", |app| {
        held(app)
            && app
                .surface_state
                .host_mode
                .resume_error
                .as_ref()
                .is_some_and(|error| error.starts_with("다시 시작하는 명령이 실패했어요"))
    })
    .await;
    assert_eq!(asked(), 1, "pressing twice must ask once");
    assert_eq!(
        server_host_mode(url, &runtime).await,
        Some(HostMode::BootHold)
    );

    fs::write(resume_held, "").expect("keep the start waiting");
    app_entity
        .update(cx, |app, cx| {
            app.resume_host(cx);
            app.fold_host_note(true, cx);
        })
        .expect("ask and keep it waiting");
    let deadline = Instant::now() + wait;
    while asked() < 2 {
        assert!(Instant::now() < deadline, "the server was not asked again");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    allow_connecting();
    let before = app_entity
        .update(cx, |app, cx| {
            let connection = app.backend.connection_generation();
            app.trigger_remote_attach_retry(cx);
            connection
        })
        .expect("connect again before the answer");
    let untouched = |app: &DeskApp| {
        let host = &app.surface_state.host_mode;
        held(app) && host.resume_error.is_none() && !host.folded && !host.restarting
    };
    wait_for_progress_predicate(
        app_entity,
        win,
        cx,
        Duration::from_secs(10),
        "a note without the answer of the connection before it",
        |app| {
            app.backend.connection_generation() > before
                && app.is_connected_health()
                && app.remote_attach_progress().is_none()
                && untouched(app)
        },
    )
    .await;
    fs::remove_file(resume_held).expect("let the old start end");
    let settled = Instant::now() + Duration::from_millis(500);
    while Instant::now() < settled {
        app_entity
            .read_with(cx, |app, _| {
                assert!(
                    untouched(app),
                    "a late answer changed the new connection: {:?}",
                    app.surface_state.host_mode
                )
            })
            .expect("read the new connection");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }

    fs::write(resume_ready, "").expect("allow the start");
    app_entity
        .update(cx, |app, cx| app.resume_host(cx))
        .expect("ask to start again");
    wait_for_progress_predicate(app_entity, win, cx, wait, "accepted start", |app| {
        app.surface_state.host_mode.mode == HostMode::Normal
            && app
                .action_notice
                .as_ref()
                .is_some_and(|(text, failed)| !failed && text.starts_with("다시 시작을 요청했어요"))
    })
    .await;
    let deadline = Instant::now() + wait;
    while server_host_mode(url, &runtime).await.is_some() {
        assert!(
            Instant::now() < deadline,
            "an accepted start must stop the held server so that it can come back"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

async fn assert_saved_hosts_switch_by_ssh_port(
    app_entity: &Entity<DeskApp>,
    win: AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
    issue_file: &Path,
    allow_connecting: impl Fn(),
) {
    use crate::cloud_targets::{CloudHostsRegistry, RegistryLoadOutcome, load_registry_checked};
    use crate::host_onboarding_modal::{HostDraft, HostOnboardingEvent};
    const ADDRESS: &str = "afdesk@vm-real-e2e.tailnet.ts.net";
    const DRAFT: &str = "다른 컴퓨터로 가져갈 글";

    let registry_path = issue_file.with_file_name("cloud-hosts.json");
    let argv_log = issue_file.with_extension("json.argv");
    let attach_port = app_entity
        .update(cx, |app, _| {
            app.cloud_registry_path = Some(registry_path.clone());
            app.cloud_hosts_registry = CloudHostsRegistry::default();
            app.args.remote_attach_port.to_string()
        })
        .expect("isolate saved hosts");
    let save = |address: &str, label: &str, registry: &CloudHostsRegistry| {
        HostDraft::parse(address, label, "", &attach_port)
            .expect("host draft")
            .save(&registry_path, registry)
            .expect("save host")
    };
    let (registry, plain) = save(ADDRESS, "기본 포트", &CloudHostsRegistry::default());
    let (both, other) = save(&format!("{ADDRESS}:2222"), "다른 포트", &registry);
    assert_eq!((plain.ssh_port, other.ssh_port), (Some(22), Some(2222)));
    assert_eq!(both.hosts.len(), 2);
    let saved =
        |profile: &crate::cloud_targets::CloudHostProfile, switch| HostOnboardingEvent::Saved {
            registry: both.clone(),
            profile: Box::new(profile.clone()),
            switch,
        };
    let onboarding = app_entity
        .read_with(cx, |app, _| app.remote_access.onboarding.clone())
        .expect("onboarding modal");
    let in_use = |app: &DeskApp| app.active_host_profile().map(|host| host.id.clone());

    onboarding
        .update(cx, |_, cx| cx.emit(saved(&other, false)))
        .expect("save only");
    app_entity
        .read_with(cx, |app, _| {
            assert_eq!(in_use(app).as_deref(), Some(plain.id.as_str()));
        })
        .expect("saving another port must not move the marker");

    fs::write(&argv_log, "").expect("start a fresh ssh log");
    allow_connecting();
    let before = app_entity
        .update(cx, |app, cx| {
            app.open_host_picker(cx);
            app.thread_pane.update(cx, |pane, _| {
                pane.composer.clear();
                pane.composer.replace_text_in_range(None, DRAFT);
            });
            app.backend.connection_generation()
        })
        .expect("choose another computer from the side panel");
    onboarding
        .update(cx, |_, cx| cx.emit(saved(&other, true)))
        .expect("save and switch");
    wait_for_progress_predicate(
        app_entity,
        win,
        cx,
        Duration::from_secs(15),
        "the host on another ssh port",
        |app| {
            app.backend.connection_generation() > before
                && app.is_connected_health()
                && app.remote_attach_progress().is_none()
                && in_use(app).as_deref() == Some(other.id.as_str())
                && app
                    .action_notice
                    .as_ref()
                    .is_some_and(|(text, _)| text == crate::remote_access::DRAFT_CARRIED_NOTICE)
        },
    )
    .await;
    app_entity
        .read_with(cx, |app, cx| {
            assert_eq!(app.thread_pane.read(cx).composer.text(), DRAFT);
        })
        .expect("read carried draft");
    let RegistryLoadOutcome::Loaded(stored) = load_registry_checked(&registry_path) else {
        panic!("saved hosts are unreadable");
    };
    assert_eq!(stored.active_target.as_deref(), Some(other.id.as_str()));
    let argv = fs::read_to_string(&argv_log).expect("ssh arguments");
    assert!(
        !argv.trim().is_empty() && argv.lines().all(|line| line.contains("-p 2222")),
        "every ssh call must use the saved port: {argv}"
    );
    println!("SAVED_HOST_SWITCH port=2222 active={}", other.id);
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-g64-g65-remote-e2e-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let fake_home = root.join("home");
    let app_home = root.join("app-home");
    let host_mode_file = root.join("host-mode");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    fs::create_dir_all(&app_home).expect("mkdir app-home");
    fs::write(&host_mode_file, "boot-hold\n").expect("write host mode file");
    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));

    let resume_ready = root.join("resume-ready");
    let resume_held = root.join("resume-held");
    let resume_log = root.join("resume-log");
    let resume_cmd = format!(
        "echo asked >> '{}'; while test -f '{}'; do sleep 0.05; done; test -f '{}' || {{ echo 'not allowed yet' >&2; exit 1; }}; echo normal > '{}'",
        resume_log.display(),
        resume_held.display(),
        resume_ready.display(),
        host_mode_file.display()
    );

    let attach_port = reserve_free_port();
    let server_bin = crate::test_server_bin::af_desk_server_bin();
    let migrations_dir = crate::test_server_bin::migrations_dir();
    let server_root = root.clone();
    let spawn_server = move |host_mode: &str| {
        Command::new(&server_bin)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--attach-port",
                &attach_port.to_string(),
                "--headless-host",
                "--host-mode",
                host_mode,
                "--host-mode-file",
                host_mode_file.to_str().expect("host mode utf8"),
                "--resume-cmd",
                &resume_cmd,
                "--instance-id",
                INSTANCE_ID,
                "--version",
                SERVER_VERSION,
                "--lock-home",
                lock_home.to_str().expect("lock utf8"),
                "--data-dir",
                data_dir.to_str().expect("data utf8"),
                "--migrations-dir",
                migrations_dir.to_str().expect("migrations utf8"),
            ])
            .env("AFDESK_TOKEN", TOKEN)
            .env("AFDESK_HOME", &server_root)
            .env("AF_DESK_HOME", &server_root)
            .env("HOME", &fake_home)
            .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
            .env_remove("AGY_HOME")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server")
    };
    let mut child = spawn_server("boot-hold");

    let stdout = child.stdout.take().expect("capture stdout");
    let stderr = child.stderr.take().expect("capture stderr");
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
    if n == 0 {
        let mut err_buf = String::new();
        let _ = std::io::Read::read_to_string(&mut BufReader::new(stderr), &mut err_buf);
        panic!("server exited early: {err_buf}");
    }
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let main_port = ready["port"].as_u64().expect("ready port") as u16;
    let attach_url = format!("http://127.0.0.1:{attach_port}");

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    runtime.block_on(async {
        let mut healthy = false;
        for _ in 0..40 {
            if let Ok(h) = DeskClient::probe_health(&attach_url).await
                && h.ok
            {
                assert_eq!(h.instance_id.as_deref(), Some(INSTANCE_ID));
                assert_eq!(h.host_mode, Some(HostMode::BootHold));
                healthy = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            healthy,
            "real af-desk-server attach ingress never became healthy"
        );
    });

    let issue_file = root.join("ssh-issue.json");
    let pid_file = root.join("ssh-fwd.pid");
    let ssh_bin = write_executable_script(
        &root,
        "fake-ssh-dynamic.sh",
        &dynamic_ssh_script(&issue_file, attach_port, &pid_file),
    );

    fs::write(
        &issue_file,
        serde_json::to_string(&json!({
            "code": "WRONG_CODE_FOR_STEP4",
            "instanceId": INSTANCE_ID,
            "version": SERVER_VERSION,
        }))
        .expect("json"),
    )
    .expect("write initial issue json");

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let empty_dest_args =
        Args::try_parse_from(["desk-gpui", "--remote-ssh", ""]).expect("parse empty dest args");
    let autostart_calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = autostart_calls.clone();
    let startup_outcome = resolve_startup_with_autostart(
        &runtime,
        &empty_dest_args,
        Some(ui_tx.clone()),
        |_| {},
        move || -> anyhow::Result<crate::backend::ResolvedConnection> {
            calls_ref.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("unexpected local autostart");
        },
    )
    .expect("startup outcome");
    assert_eq!(autostart_calls.load(Ordering::SeqCst), 0);

    let initial_progress = match startup_outcome {
        StartupBootstrapOutcome::RemoteFailed(failure) => {
            assert_eq!(failure.stage, RemoteAttachFailureStage::Destination);
            failure.to_progress()
        }
        _ => panic!("expected Step 1 Destination RemoteFailed on empty --remote-ssh"),
    };
    assert!(matches!(
        initial_progress.step_destination,
        RemoteAttachStepState::Failed(_)
    ));
    assert_eq!(
        initial_progress.step_issue_code,
        RemoteAttachStepState::Pending
    );
    assert_eq!(
        initial_progress.step_forward,
        RemoteAttachStepState::Pending
    );
    assert_eq!(
        initial_progress.step_verify_exchange,
        RemoteAttachStepState::Pending
    );

    let active_args = Args::try_parse_from([
        "desk-gpui",
        "--home",
        app_home.to_str().expect("utf8 app home"),
        "--remote-ssh",
        "afdesk@vm-real-e2e.tailnet.ts.net",
        "--remote-attach-port",
        &attach_port.to_string(),
        "--ssh-bin",
        ssh_bin.to_str().expect("utf8 ssh bin"),
    ])
    .expect("parse active remote args");

    let backend = Arc::new(BackendController::new(runtime.clone(), ui_tx));
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    type AppSlot = Arc<Mutex<Option<(AnyWindowHandle, Entity<DeskApp>)>>>;
    let app_slot: AppSlot = Arc::new(Mutex::new(None));

    let backend_ui = backend.clone();
    let bench_ui = bench.clone();
    let args_ui = active_args.clone();
    let ui_rx_ui = ui_rx;
    let app_slot_ui = app_slot.clone();
    let initial_progress_ui = initial_progress;

    let runtime_test = runtime.clone();
    let issue_file_test = issue_file.clone();
    let server_guard_test = server_guard.clone();
    let tmp_guard_test = tmp_guard.clone();
    let app_slot_test = app_slot;
    let backend_test = backend.clone();
    let attach_url_test = attach_url.clone();

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
            let win = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    },
                    move |window, cx| {
                        let entity = cx.new(|cx| {
                            DeskApp::new(
                                window,
                                cx,
                                &args_ui,
                                backend_ui,
                                bench_ui,
                                ui_rx_ui,
                                None,
                                ConnectionMode::Remote {
                                    destination: "afdesk@vm-real-e2e.tailnet.ts.net".to_string(),
                                    instance_id: String::new(),
                                    local_port: 0,
                                },
                                None,
                                Some(initial_progress_ui),
                            )
                        });
                        *app_slot_ui.lock().expect("app slot") =
                            Some((window.window_handle(), entity.clone()));
                        entity
                    },
                )
                .expect("open window");

            let (win_handle, app_entity) = app_slot_test
                .lock()
                .expect("slot")
                .clone()
                .expect("window + app");
            let expected_win: AnyWindowHandle = win.into();
            assert!(expected_win == win_handle);

            cx.spawn(async move |cx| {
                let layout_cases = [
                    (
                        "step1-active",
                        RemoteAttachProgress::checking_destination("afdesk@vm-prod-01"),
                    ),
                    (
                        "step2-active",
                        RemoteAttachProgress::connecting("afdesk@vm-prod-01"),
                    ),
                    (
                        "step3-active",
                        RemoteAttachProgress::forwarding(
                            "afdesk@vm-prod-01",
                            Some(14327),
                            Some(4327),
                        ),
                    ),
                    (
                        "step4-active",
                        RemoteAttachProgress::verifying_exchange(
                            "afdesk@vm-prod-01",
                            14327,
                            Some(4327),
                        ),
                    ),
                    (
                        "connected",
                        RemoteAttachProgress::connected("afdesk@vm-prod-01", 14327, Some(4327)),
                    ),
                    (
                        "step1-failed-long",
                        RemoteAttachProgress::destination_failed(
                            "very-long-user@vm-very-long-destination-host-01.tailnet-abcde.ts.net",
                            Some(4327),
                            "1단계(목적지 확인) 실패: 원격 SSH 목적지 호스트명을 해석할 수 없습니다.",
                        ),
                    ),
                    (
                        "step2-failed",
                        RemoteAttachProgress::issue_code_failed(
                            "afdesk@vm-prod-01",
                            Some(4327),
                            "2단계(일회용 코드 발급) 실패 — 로컬 서버로 대체하지 않습니다",
                        ),
                    ),
                    (
                        "step3-failed",
                        RemoteAttachProgress::forward_failed(
                            "afdesk@vm-prod-01",
                            Some(14327),
                            "3단계(SSH 포워드 및 헬스 확인) 실패: bind Address already in use",
                        ),
                    ),
                    (
                        "step4-failed-long",
                        RemoteAttachProgress::verify_exchange_failed(
                            "very-long-user@vm-very-long-destination-host-01.tailnet-abcde.ts.net",
                            Some(14327),
                            Some(4327),
                            "4단계(서버 신원 확인) 실패: instance mismatch: expected inst-EXPECTED-111, got inst-ACTUAL-999-very-long-suffix",
                        ),
                    ),
                ];

                let audit_failures: Arc<Mutex<Option<Vec<String>>>> = Arc::new(Mutex::new(None));
                let audit_failures_view = Arc::clone(&audit_failures);
                let audit_win = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                point(px(0.0), px(0.0)),
                                size(px(900.0), px(640.0)),
                            ))),
                            show: false,
                            focus: false,
                            ..Default::default()
                        },
                        move |_, cx| {
                            cx.new(|_| RemoteCardLayoutAudit {
                                cases: layout_cases.to_vec(),
                                failures: audit_failures_view,
                            })
                        },
                    )
                    .expect("open layout audit window");
                let audit_deadline = Instant::now();
                let failures = loop {
                    if let Some(f) = audit_failures.lock().expect("audit failures").take() {
                        break f;
                    }
                    let _ = audit_win.update(cx, |_, window, cx| {
                        window.refresh();
                        cx.notify();
                    });
                    assert!(
                        audit_deadline.elapsed() < Duration::from_secs(5),
                        "layout audit canvas did not run"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                };
                let _ = audit_win.update(cx, |_, window, _| {
                    window.remove_window();
                });
                assert!(
                    failures.is_empty(),
                    "remote attach card layout audit failures:\n{}",
                    failures.join("\n")
                );

                let fail_issue_flag = issue_file_test.with_extension("json.fail_issue");
                let fail_fwd_flag = issue_file_test.with_extension("json.fail_forward");

                fs::write(&fail_issue_flag, b"1").expect("write fail_issue");
                cx.update(|cx| {
                    win_handle
                        .update(cx, |_, _, cx| {
                            app_entity.update(cx, |app, cx| {
                                app.set_theme_mode(ThemeMode::Light, cx);
                                app.trigger_remote_attach_retry(cx);
                            });
                        })
                        .expect("trigger step2 fail");
                })
                .expect("cx step2");
                wait_for_progress_predicate(
                    &app_entity,
                    win_handle,
                    cx,
                    Duration::from_secs(5),
                    "step2 issue failure",
                    |app| {
                        app.remote_attach_progress().is_some_and(|p| {
                            p.failed_stage() == Some(RemoteAttachFailureStage::IssueCode)
                        })
                    },
                )
                .await;
                let _ = fs::remove_file(&fail_issue_flag);

                fs::write(&fail_fwd_flag, b"1").expect("write fail_forward");
                cx.update(|cx| {
                    win_handle
                        .update(cx, |_, _, cx| {
                            app_entity.update(cx, |app, cx| {
                                app.set_theme_mode(ThemeMode::Dark, cx);
                                app.trigger_remote_attach_retry(cx);
                            });
                        })
                        .expect("trigger step3 fail");
                })
                .expect("cx step3");
                wait_for_progress_predicate(
                    &app_entity,
                    win_handle,
                    cx,
                    Duration::from_secs(5),
                    "step3 forward failure",
                    |app| {
                        app.remote_attach_progress().is_some_and(|p| {
                            p.failed_stage() == Some(RemoteAttachFailureStage::Forward)
                        })
                    },
                )
                .await;
                let _ = fs::remove_file(&fail_fwd_flag);

                cx.update(|cx| {
                    win_handle
                        .update(cx, |_, _, cx| {
                            app_entity.update(cx, |app, cx| {
                                app.trigger_remote_attach_retry(cx);
                            });
                        })
                        .expect("trigger step4 real-server exchange fail");
                })
                .expect("cx step4 fail");
                wait_for_progress_predicate(
                    &app_entity,
                    win_handle,
                    cx,
                    Duration::from_secs(8),
                    "step4 real-server wrong code failure",
                    |app| {
                        app.remote_attach_progress().is_some_and(|p| {
                            p.failed_stage() == Some(RemoteAttachFailureStage::VerifyExchange)
                                && p.local_port.is_some()
                        })
                    },
                )
                .await;

                let allow_connecting = || {
                    let (issue_status, issue_body) = runtime_test.block_on(http_post_json(
                        main_port,
                        "/api/auth/device/issue",
                        TOKEN,
                        &json!({ "deviceLabel": "gpui-real-e2e" }),
                    ));
                    assert_eq!(issue_status, 200, "device issue failed: {issue_body}");
                    fs::write(
                        &issue_file_test,
                        serde_json::to_string(&issue_body).expect("encode issued json"),
                    )
                    .expect("write valid issue json");
                };
                allow_connecting();

                cx.update(|cx| {
                    win_handle
                        .update(cx, |_, _, cx| {
                            app_entity.update(cx, |app, cx| {
                                app.trigger_remote_attach_retry(cx);
                            });
                        })
                        .expect("trigger real-server attach success");
                })
                .expect("cx success retry");
                wait_for_progress_predicate(
                    &app_entity,
                    win_handle,
                    cx,
                    Duration::from_secs(10),
                    "real-server remote attach connected",
                    |app| {
                        app.remote_attach_progress().is_none()
                            && matches!(
                                app.connection_mode(),
                                ConnectionMode::Remote { instance_id, .. }
                                    if instance_id == INSTANCE_ID
                            )
                            && app.is_connected_health()
                    },
                )
                .await;

                check_host_note(
                    &app_entity,
                    win_handle,
                    cx,
                    &attach_url_test,
                    (&resume_ready, &resume_held, &resume_log),
                    allow_connecting,
                )
                .await;
                let mut held = server_guard_test
                    .lock()
                    .expect("server guard")
                    .take()
                    .expect("held server");
                let stopped = held.0.as_mut().expect("held process").wait();
                assert!(stopped.expect("wait for the held server").success());
                let mut restarted = spawn_server("normal");
                let mut ready_line = String::new();
                BufReader::new(restarted.stdout.take().expect("restarted stdout"))
                    .read_line(&mut ready_line)
                    .expect("read restarted ready line");
                if ready_line.is_empty() {
                    let mut said = String::new();
                    let mut errors = restarted.stderr.take().expect("restarted stderr");
                    let _ = std::io::Read::read_to_string(&mut errors, &mut said);
                    panic!("the server did not start again: {said}");
                }
                *server_guard_test.lock().expect("server guard") =
                    Some(ChildGuard(Some(restarted)));
                let restarted_port = serde_json::from_str::<Value>(ready_line.trim())
                    .expect("restarted ready json")["port"]
                    .as_u64()
                    .expect("restarted port") as u16;
                app_entity
                    .read_with(cx, |app, _| {
                        assert_eq!(app.surface_state.host_mode.mode, HostMode::Normal);
                    })
                    .expect("read the app before it comes back");

                let (issue_status, issue_body) = runtime_test.block_on(http_post_json(
                    restarted_port,
                    "/api/auth/device/issue",
                    TOKEN,
                    &json!({ "deviceLabel": "gpui-real-e2e" }),
                ));
                assert_eq!(issue_status, 200, "device issue failed: {issue_body}");
                fs::write(&issue_file_test, issue_body.to_string()).expect("write new issue json");
                app_entity
                    .update(cx, |app, cx| app.trigger_remote_attach_retry(cx))
                    .expect("attach again");
                wait_for_progress_predicate(
                    &app_entity,
                    win_handle,
                    cx,
                    Duration::from_secs(10),
                    "the restarted server",
                    |app| {
                        app.is_connected_health()
                            && app.surface_state.host_mode.mode == HostMode::Normal
                            && !app.surface_state.host_mode.restarting
                            && app.action_notice.is_none()
                            && (app.center_mode == crate::CenterMode::Home
                                || (app.center_mode == crate::CenterMode::Setup
                                    && !app.setup_state.reconnecting))
                    },
                )
                .await;
                app_entity
                    .update(cx, |app, cx| {
                        if app.center_mode == crate::CenterMode::Setup {
                            app.navigate_onboarding(crate::setup_view::SetupAction::Skip, cx);
                        }
                    })
                    .expect("complete initial setup before switching hosts");
                wait_for_progress_predicate(
                    &app_entity,
                    win_handle,
                    cx,
                    Duration::from_secs(10),
                    "home after onboarding",
                    |app| {
                        app.center_mode == crate::CenterMode::Home
                            && app.setup_state.settings_setup_completed
                    },
                )
                .await;

                assert_saved_hosts_switch_by_ssh_port(
                    &app_entity,
                    win_handle,
                    cx,
                    &issue_file_test,
                    || {
                        let (status, body) = runtime_test.block_on(http_post_json(
                            restarted_port,
                            "/api/auth/device/issue",
                            TOKEN,
                            &json!({ "deviceLabel": "gpui-real-e2e" }),
                        ));
                        assert_eq!(status, 200, "device issue failed: {body}");
                        fs::write(&issue_file_test, body.to_string()).expect("write issue json");
                    },
                )
                .await;

                backend_test.shutdown_remote_tunnel();
                backend_test.shutdown();
                if let Ok(mut guard) = server_guard_test.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = tmp_guard_test.lock() {
                    drop(guard.take());
                }
                println!(
                    "remote_attach_real_server: PASSED attach_port={attach_port} layout_cases=36 step1..4=verified real_server_connected=true"
                );
                std::process::exit(0);
            })
            .detach();
        });
}
