use std::cell::RefCell;
use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::BuildHasher;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{Action, App, AsyncApp};
use serde_json::{Value, json};

use crate::{CloseWindow, DeskApp, QuitApp};

const COMMAND_FILE: &str = "AFDESK_KEEP_WORK_COMMAND_FILE";
const ONLY_CASE: &str = "KEEP_WORK_CASE";
const CASES_AT_ONCE: usize = 3;
const APP_EXIT_LIMIT: Duration = Duration::from_secs(5);
const START_LIMIT: Duration = Duration::from_secs(40);
const TURN_LIMIT: Duration = Duration::from_secs(30);
const IDLE_SERVER_LIMIT: Duration = Duration::from_secs(25);
const STILL_THERE: Duration = Duration::from_secs(9);
const HOST_ID: &str = "0190a1b2-c3d4-7e5f-8a9b-0000000000aa";
const REMOTE_INSTANCE: &str = "inst-keep-work-remote";
const REMOTE_TOKEN: &str = "keep-work-remote-token-0123456789abcdef";

const CONVERSATIONS: [(&str, &str); 3] = [
    ("claude", "claude-sonnet-4-6"),
    ("codex", "gpt-5.4"),
    ("agy", "gemini-4-neon"),
];

static CASES: [(&str, fn()); 12] = [
    (
        "closing_the_last_window_keeps_running_conversations",
        closing_the_last_window_keeps_running_conversations,
    ),
    (
        "closing_the_last_window_keeps_bot_and_agent_flow_work",
        closing_the_last_window_keeps_bot_and_agent_flow_work,
    ),
    (
        "an_unknown_local_model_keeps_running_like_the_others",
        an_unknown_local_model_keeps_running_like_the_others,
    ),
    (
        "an_answer_in_an_older_bot_conversation_keeps_the_server",
        an_answer_in_an_older_bot_conversation_keeps_the_server,
    ),
    (
        "a_reopened_app_takes_over_the_server_left_behind",
        a_reopened_app_takes_over_the_server_left_behind,
    ),
    (
        "a_data_folder_behind_a_link_is_handled_the_same",
        a_data_folder_behind_a_link_is_handled_the_same,
    ),
    (
        "reconnecting_keeps_the_server_and_its_work",
        reconnecting_keeps_the_server_and_its_work,
    ),
    (
        "a_force_quit_app_leaves_work_for_the_next_app",
        a_force_quit_app_leaves_work_for_the_next_app,
    ),
    (
        "an_idle_server_stops_after_the_last_window_closes",
        an_idle_server_stops_after_the_last_window_closes,
    ),
    (
        "quitting_the_app_stops_conversations_without_running_them_twice",
        quitting_the_app_stops_conversations_without_running_them_twice,
    ),
    (
        "quitting_the_app_stops_bot_and_agent_flow_work",
        quitting_the_app_stops_bot_and_agent_flow_work,
    ),
    (
        "closing_or_quitting_leaves_a_remote_server_running",
        closing_or_quitting_leaves_a_remote_server_running,
    ),
];

static WORLD_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn run() {
    if std::env::var_os(COMMAND_FILE).is_some() {
        if let Err(err) = crate::run() {
            eprintln!("app failed: {err:#}");
            std::process::exit(1);
        }
        return;
    }
    let only = std::env::var(ONLY_CASE).ok();
    let selected: Vec<_> = CASES
        .iter()
        .filter(|(name, _)| only.as_deref().is_none_or(|wanted| wanted == *name))
        .collect();
    assert!(!selected.is_empty(), "no case named {only:?}");
    let mut failed = 0;
    for group in selected.chunks(CASES_AT_ONCE) {
        let outcomes: Vec<_> = thread::scope(|scope| {
            let running: Vec<_> = group
                .iter()
                .map(|(name, case)| {
                    (
                        *name,
                        scope.spawn(move || catch_unwind(AssertUnwindSafe(case)).is_ok()),
                    )
                })
                .collect();
            running
                .into_iter()
                .map(|(name, case)| (name, case.join().unwrap_or(false)))
                .collect()
        });
        for (name, passed) in outcomes {
            println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
            failed += usize::from(!passed);
        }
    }
    println!(
        "keep_work_on_close_real_server_journey: {} passed; {failed} failed",
        selected.len() - failed
    );
    if failed > 0 {
        std::process::exit(1);
    }
}

pub(crate) fn follow_commands(cx: &mut App) {
    let Some(path) = std::env::var_os(COMMAND_FILE).map(PathBuf::from) else {
        return;
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut announced = false;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            if !announced {
                announced = cx
                    .update(|cx| {
                        cx.hide();
                        !cx.windows().is_empty()
                    })
                    .unwrap_or(false);
                if announced {
                    fs::write(path.with_extension("ready"), "ready").expect("announce window");
                }
                continue;
            }
            let action: Box<dyn Action> = match fs::read_to_string(&path).as_deref() {
                Ok("close") => Box::new(CloseWindow),
                Ok("quit") => Box::new(QuitApp),
                Ok("reconnect") => {
                    fs::remove_file(&path).expect("take reconnect command");
                    let _ = cx.update(|cx| {
                        with_app(cx, |app| app.backend.retry_discovery(app.args.clone()));
                    });
                    while !cx
                        .update(|cx| with_app(cx, |app| app.backend.current_base_url().is_some()))
                        .unwrap_or(false)
                    {
                        cx.background_executor()
                            .timer(Duration::from_millis(50))
                            .await;
                    }
                    fs::write(path.with_extension("reconnected"), "ready")
                        .expect("announce reconnection");
                    continue;
                }
                _ => continue,
            };
            let _ = cx.update(|cx| {
                if let Some(window) = cx.windows().first().copied() {
                    let _ = window.update(cx, |_, window, cx| window.dispatch_action(action, cx));
                }
            });
            return;
        }
    })
    .detach();
}

fn with_app<R: Default>(cx: &mut App, read: impl FnOnce(&DeskApp) -> R) -> R {
    cx.windows()
        .first()
        .and_then(|window| window.downcast::<DeskApp>())
        .and_then(|window| window.update(cx, |app, _, _| read(app)).ok())
        .unwrap_or_default()
}

struct World {
    root: PathBuf,
    bin_dir: PathBuf,
    created_id: (u64, u64),
    apps_started: usize,
    app: Option<Child>,
    remote: Option<Child>,
    server_bin: RefCell<Option<PathBuf>>,
    owned_servers: RefCell<Vec<(u32, String, PathBuf, u32)>>,
    owned_workers: RefCell<Vec<(u32, String, PathBuf, u32)>>,
}

struct Server {
    pid: u32,
    port: u16,
    token: String,
}

impl World {
    fn new(label: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).expect("canonical temp dir");
        let mut created = None;
        for _ in 0..32 {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let nonce = RandomState::new().hash_one((
                std::process::id(),
                WORLD_SEQ.fetch_add(1, Ordering::Relaxed),
                nanos,
            ));
            let candidate = base.join(format!(
                "af-keep-work-{label}-{}-{nanos:x}-{nonce:x}",
                std::process::id()
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    created = Some(candidate);
                    break;
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("create world dir {}: {err}", candidate.display()),
            }
        }
        let root = created.expect("unique world dir");
        let meta = fs::symlink_metadata(&root).expect("stat world dir");
        assert!(
            !meta.file_type().is_symlink() && meta.is_dir(),
            "world dir must be a real directory"
        );
        for dir in ["desk", "bin", "user", "work", "state", "apps"] {
            fs::create_dir(root.join(dir)).expect("create world subdir");
        }
        let bin_dir = fs::canonicalize(root.join("bin")).expect("canonical bin dir");
        let world = Self {
            root,
            bin_dir,
            created_id: (meta.dev(), meta.ino()),
            apps_started: 0,
            app: None,
            remote: None,
            server_bin: RefCell::new(None),
            owned_servers: RefCell::new(Vec::new()),
            owned_workers: RefCell::new(Vec::new()),
        };
        world.write_fake_providers();
        world
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn home(&self) -> PathBuf {
        let link_parent = self.path("link-parent");
        if link_parent.exists() {
            link_parent.join("desk")
        } else {
            self.path("desk")
        }
    }

    fn link_home(&self) {
        let real_parent = self.path("real-parent");
        fs::create_dir_all(&real_parent).expect("create real parent");
        fs::rename(self.path("desk"), real_parent.join("desk")).expect("move the data folder");
        std::os::unix::fs::symlink(&real_parent, self.path("link-parent"))
            .expect("link the parent folder");
    }

    fn release_work(&self) {
        fs::write(self.path("release"), "go").expect("release work");
    }

    fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.path("bin").join(name);
        fs::write(
            &path,
            body.replace("@ROOT@", &self.root.display().to_string()),
        )
        .expect("write script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod script");
        path
    }

    fn write_fake_providers(&self) {
        self.script("claude", FAKE_CLAUDE);
        self.script("codex", FAKE_CODEX);
        self.script("agy", FAKE_AGY);
        self.write_settings(json!({}));
    }

    fn write_settings(&self, extra_providers: Value) {
        let mut providers = serde_json::Map::new();
        for (provider, _) in CONVERSATIONS {
            providers.insert(
                provider.to_string(),
                json!({ "path": self.path("bin").join(provider) }),
            );
        }
        if let Value::Object(extra) = extra_providers {
            providers.extend(extra);
        }
        fs::write(
            self.home().join("settings.json"),
            json!({
                "setupCompleted": true,
                "setup": { "completed": true },
                "providers": providers,
            })
            .to_string(),
        )
        .expect("write settings");
    }

    fn allow_conversations(&self) {
        let allowed: Vec<_> = CONVERSATIONS
            .iter()
            .map(|(provider, model)| {
                json!({ "provider": provider, "model": model, "account": "default" })
            })
            .collect();
        self.write_settings(json!({ "allowlist": allowed }));
    }

    fn add_agent_flow_work(&self) {
        let work = self.path("work");
        let board = json!({
            "schema": "af-board/1",
            "projects": [{
                "id": "proj-1",
                "path": work,
                "board": {
                    "cards": [{
                        "key": "card:1",
                        "origin": "card:1",
                        "card_state": "IDLE",
                        "host": HOST_ID,
                        "run": "r1",
                        "provider": "claude",
                    }],
                    "runs": [{
                        "run": "r1",
                        "desired": "live",
                        "card_state": "IDLE",
                        "host": HOST_ID,
                        "provider": "claude",
                        "worktree": work,
                        "exec_args": ["--permission-mode", "auto"],
                    }],
                    "requests": [],
                },
            }],
        });
        fs::write(self.path("board.json"), board.to_string()).expect("write board");
        let af = self.script("af", &FAKE_AF.replace("@HOST_ID@", HOST_ID));
        fs::write(
            self.home().join("tools.lock.json"),
            json!({
                "schema": 1,
                "af": { "path": af },
                "providers": { "claude": { "path": self.path("bin").join("claude") } },
            })
            .to_string(),
        )
        .expect("write tools lock");
    }

    fn isolated(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if [
                "AF_",
                "AFDESK_",
                "AGENT_FLOW",
                "AGENTFLOW",
                "AGY_",
                "CLAUDE",
                "CODEX",
                "DESK_",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix))
            {
                command.env_remove(&key);
            }
        }
        command
            .env("HOME", self.path("user"))
            .env("AFDESK_TEST", "1")
            .env("AFDESK_ISOLATED_BIN_DIR", self.path("bin"))
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
            .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
            .env("AGENT_FLOW_STATE_ROOT", self.path("state"))
            .stdin(Stdio::null());
        command
    }

    fn open_app(&mut self) {
        self.open_app_with(&[]);
    }

    fn open_app_with(&mut self, extra: &[String]) {
        assert!(self.app.is_none(), "the previous app is still tracked");
        self.apps_started += 1;
        let command_file = self.command_file();
        let log = fs::File::create(command_file.with_extension("log")).expect("app log");
        let server_link = self.path("server-link");
        if fs::symlink_metadata(&server_link).is_err() {
            std::os::unix::fs::symlink(crate::test_server_bin::af_desk_server_bin(), &server_link)
                .expect("link the server");
        }
        if let Ok(resolved) = fs::canonicalize(&server_link) {
            *self.server_bin.borrow_mut() = Some(resolved);
        }
        let mut command = self.isolated(&std::env::current_exe().expect("test executable"));
        command
            .args(["--home", &self.home().display().to_string(), "--port", "0"])
            .args(extra)
            .env(COMMAND_FILE, &command_file)
            .env("AFDESK_SERVER_BIN", &server_link)
            .stdout(log.try_clone().expect("clone app log"))
            .stderr(log);
        self.app = Some(command.spawn().expect("start app"));
        let ready = command_file.with_extension("ready");
        wait_until("the app window", START_LIMIT, || {
            let app = self.app.as_mut().expect("tracked app");
            if let Some(status) = app.try_wait().expect("inspect app") {
                panic!("the app ended early with {status}: {}", self.app_log());
            }
            ready.exists()
        });
        self.record_server_if_present();
    }

    fn record_server_if_present(&self) {
        let Ok(raw) = fs::read_to_string(self.home().join("server.json")) else {
            return;
        };
        let Ok(lock) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(pid) = lock["pid"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
            return;
        };
        self.record_owned_server(pid);
    }

    fn expected_server_bins(&self) -> Vec<PathBuf> {
        let mut bins = Vec::new();
        if let Some(bin) = self.server_bin.borrow().clone() {
            bins.push(bin);
        }
        if let Ok(bin) = fs::canonicalize(self.path("server-link"))
            && !bins.contains(&bin)
        {
            bins.push(bin);
        }
        if let Ok(bin) = fs::canonicalize(crate::test_server_bin::af_desk_server_bin())
            && !bins.contains(&bin)
        {
            bins.push(bin);
        }
        bins
    }

    fn expected_homes(&self) -> Vec<PathBuf> {
        let mut homes = Vec::new();
        for candidate in [
            self.home(),
            self.path("desk"),
            self.path("real-parent").join("desk"),
        ] {
            if !homes.contains(&candidate) {
                homes.push(candidate.clone());
            }
            if let Ok(canon) = fs::canonicalize(&candidate)
                && !homes.contains(&canon)
            {
                homes.push(canon);
            }
        }
        homes
    }

    fn record_owned_server(&self, pid: u32) {
        let expected_bins = self.expected_server_bins();
        let expected_homes = self.expected_homes();
        let self_pid = std::process::id();
        let parent_pid = own_parent_pid();
        let app_pid = self.app.as_ref().map(Child::id);
        if let Some((proc_info, exe)) = processes().into_iter().find_map(|p| {
            let owned_parent = app_pid.is_some_and(|app| p.ppid == app)
                || p.ppid == self_pid
                || (app_pid.is_none() && p.ppid == 1);
            if p.pid != pid
                || p.pid <= 1
                || p.pid == self_pid
                || !parent_pid.is_some_and(|parent| p.pid != parent)
                || p.zombie
                || !owned_parent
                || !has_exact_home_flag(&p.command, &expected_homes)
            {
                return None;
            }
            let exe = matches_exact_server_exe(&p, &expected_bins)?;
            Some((p, exe))
        }) {
            let mut list = self.owned_servers.borrow_mut();
            if !list.iter().any(|(existing, _, _, _)| *existing == pid) {
                list.push((pid, proc_info.start_time, exe, proc_info.ppid));
            }
        }
    }

    fn record_owned_worker(&self, pid: u32) {
        let server_pids: Vec<u32> = self
            .owned_servers
            .borrow()
            .iter()
            .map(|(p, _, _, _)| *p)
            .collect();
        let self_pid = std::process::id();
        let parent_pid = own_parent_pid();
        let app_pid = self.app.as_ref().map(Child::id);
        if let Some((proc_info, script)) = processes().into_iter().find_map(|p| {
            let owned_parent = p.ppid == self_pid
                || app_pid.is_some_and(|app| p.ppid == app)
                || server_pids.contains(&p.ppid);
            if p.pid != pid
                || p.pid <= 1
                || p.pid == self_pid
                || !parent_pid.is_some_and(|parent| p.pid != parent)
                || p.zombie
                || !owned_parent
            {
                return None;
            }
            let script = matches_exact_worker_exe(&p, &self.bin_dir)?;
            Some((p, script))
        }) {
            let mut list = self.owned_workers.borrow_mut();
            if !list.iter().any(|(existing, _, _, _)| *existing == pid) {
                list.push((pid, proc_info.start_time, script, proc_info.ppid));
            }
        }
    }

    fn command_file(&self) -> PathBuf {
        self.path("apps").join(self.apps_started.to_string())
    }

    fn app_log(&self) -> String {
        fs::read_to_string(self.command_file().with_extension("log")).unwrap_or_default()
    }

    fn end_app(&mut self, command: &str) -> ExitStatus {
        let mut app = self.app.take().expect("running app");
        let asked = Instant::now();
        fs::write(self.command_file(), command).expect("send app command");
        loop {
            if let Some(status) = app.try_wait().expect("inspect app") {
                return status;
            }
            if asked.elapsed() > APP_EXIT_LIMIT {
                let _ = app.kill();
                let _ = app.wait();
                panic!(
                    "the app was still open {APP_EXIT_LIMIT:?} after {command}: {}",
                    self.app_log()
                );
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn close_last_window(&mut self) {
        let status = self.end_app("close");
        assert!(status.success(), "closing ended with {status}");
    }

    fn quit_app(&mut self) {
        let status = self.end_app("quit");
        assert!(status.success(), "quitting ended with {status}");
    }

    fn watch_leftover_server(&self) -> Child {
        self.isolated(&std::env::current_exe().expect("test executable"))
            .arg("--watch-leftover-server")
            .arg(self.home())
            .env(COMMAND_FILE, self.path("watcher"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the watcher")
    }

    fn reconnect(&mut self) {
        let done = self.command_file().with_extension("reconnected");
        let _ = fs::remove_file(&done);
        fs::write(self.command_file(), "reconnect").expect("send app command");
        wait_until("the app to reconnect", START_LIMIT, || {
            let app = self.app.as_mut().expect("tracked app");
            if let Some(status) = app.try_wait().expect("inspect app") {
                panic!("the app ended early with {status}: {}", self.app_log());
            }
            done.exists()
        });
    }

    fn change_one_row(&self, statement: &str) {
        let answer = Command::new("sqlite3")
            .args(["-bail", "-cmd", ".timeout 5000"])
            .arg(self.home().join("agentflow.db"))
            .arg(format!("{statement}; SELECT changes();"))
            .stdin(Stdio::null())
            .output()
            .expect("run sqlite3");
        assert_eq!(
            String::from_utf8_lossy(&answer.stdout).trim(),
            "1",
            "{statement}: {}",
            String::from_utf8_lossy(&answer.stderr)
        );
    }

    fn force_quit_app(&mut self) {
        let mut app = self.app.take().expect("running app");
        app.kill().expect("force quit app");
        app.wait().expect("reap app");
    }

    fn server(&self) -> Server {
        let raw = fs::read_to_string(self.home().join("server.json")).expect("server.json");
        let lock: Value = serde_json::from_str(&raw).expect("server.json body");
        let pid = u32::try_from(lock["pid"].as_u64().expect("server pid")).expect("pid range");
        self.record_owned_server(pid);
        Server {
            pid,
            port: u16::try_from(lock["port"].as_u64().expect("server port")).expect("port range"),
            token: fs::read_to_string(self.home().join("install-token"))
                .expect("install token")
                .trim()
                .to_string(),
        }
    }

    fn assert_single_server(&self, pid: u32) {
        let expected_bins = self.expected_server_bins();
        let expected_homes = self.expected_homes();
        let servers: Vec<_> = processes()
            .into_iter()
            .filter(|process| matches_exact_server_exe(process, &expected_bins).is_some())
            .filter(|process| has_exact_home_flag(&process.command, &expected_homes))
            .map(|process| process.pid)
            .collect();
        assert_eq!(servers, [pid], "exactly one server serves this home");
    }

    fn worker_pids(&self, worker: &str) -> Vec<u32> {
        fs::read_to_string(self.path(&format!("{worker}.pids")))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.trim().parse().ok())
            .collect()
    }

    fn wait_for_worker(&self, worker: &str) -> u32 {
        wait_until(&format!("{worker} to start"), TURN_LIMIT, || {
            !self.worker_pids(worker).is_empty()
        });
        let pids = self.worker_pids(worker);
        for &pid in &pids {
            self.record_owned_worker(pid);
        }
        pids[0]
    }

    fn finished(&self, worker: &str) -> usize {
        fs::read_to_string(self.path(&format!("{worker}.done")))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn add_project(&self, server: &Server) -> String {
        let project = server.ok(
            "POST",
            "/api/projects",
            &json!({ "name": "work", "path": self.path("work") }),
        );
        project["project"]["id"]
            .as_str()
            .or_else(|| project["id"].as_str())
            .expect("project id")
            .to_string()
    }

    fn start_conversation(
        &self,
        server: &Server,
        project_id: &str,
        (provider, model): (&str, &str),
    ) -> String {
        let cwd = self.path("work").join(provider);
        fs::create_dir_all(&cwd).expect("create provider cwd");
        let session = server.ok(
            "POST",
            "/api/sessions",
            &json!({
                "projectId": project_id,
                "provider": provider,
                "model": model,
                "role": "worker",
                "title": provider,
                "cwd": cwd,
            }),
        );
        let session_id = session["sessionId"]
            .as_str()
            .or_else(|| session["session"]["id"].as_str())
            .expect("session id")
            .to_string();
        server.ok(
            "POST",
            &format!("/api/sessions/{session_id}/messages"),
            &json!({ "text": format!("work with {provider}") }),
        );
        session_id
    }

    fn start_bot_turn(&self, server: &Server) -> String {
        let created = server.ok(
            "POST",
            "/api/bots",
            &json!({
                "slug": "keeper",
                "displayName": "Keeper",
                "kind": "specialist",
                "role": "ops",
                "autonomyLevel": 2,
                "writeMode": "workspace_write",
                "agentHarness": "codex",
            }),
        );
        let bot_id = created["bot"]["botId"]
            .as_str()
            .expect("bot id")
            .to_string();
        server.ok(
            "POST",
            &format!("/api/bots/{bot_id}/messages"),
            &json!({ "content": "hello", "text": "hello" }),
        );
        bot_id
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.record_server_if_present();
        if thread::panicking() {
            eprintln!("app log of {}:\n{}", self.root.display(), self.app_log());
        }
        for child in [self.app.as_mut(), self.remote.as_mut()]
            .into_iter()
            .flatten()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        let tracked_workers: Vec<(u32, String, PathBuf, u32)> = self.owned_workers.borrow().clone();
        let tracked_servers: Vec<(u32, String, PathBuf, u32)> = self.owned_servers.borrow().clone();
        let server_pids: Vec<u32> = tracked_servers.iter().map(|(pid, _, _, _)| *pid).collect();
        let expected_homes = self.expected_homes();
        let self_pid = std::process::id();
        let parent_pid = own_parent_pid();
        for _ in 0..20 {
            let live = processes();
            let mut mine = Vec::new();
            for (pid, start_time, script, recorded_ppid) in &tracked_workers {
                if live.iter().any(|process| {
                    let owned_parent = process.ppid == *recorded_ppid
                        || process.ppid == self_pid
                        || server_pids.contains(&process.ppid)
                        || process.ppid == 1;
                    process.pid == *pid
                        && process.pid > 1
                        && process.pid != self_pid
                        && parent_pid.is_some_and(|parent| process.pid != parent)
                        && !process.zombie
                        && owned_parent
                        && process.start_time == *start_time
                        && matches_exact_worker_exe(process, &self.bin_dir).as_ref() == Some(script)
                }) {
                    mine.push(*pid);
                }
            }
            for (pid, start_time, exe, recorded_ppid) in &tracked_servers {
                if live.iter().any(|process| {
                    let owned_parent = process.ppid == *recorded_ppid
                        || process.ppid == self_pid
                        || process.ppid == 1;
                    process.pid == *pid
                        && process.pid > 1
                        && process.pid != self_pid
                        && parent_pid.is_some_and(|parent| process.pid != parent)
                        && !process.zombie
                        && owned_parent
                        && process.start_time == *start_time
                        && matches_exact_server_exe(process, std::slice::from_ref(exe)).is_some()
                        && has_exact_home_flag(&process.command, &expected_homes)
                }) {
                    mine.push(*pid);
                }
            }
            if mine.is_empty() {
                break;
            }
            for pid in mine {
                signal("-KILL", pid);
            }
            thread::sleep(Duration::from_millis(100));
        }
        if let Ok(meta) = fs::symlink_metadata(&self.root)
            && !meta.file_type().is_symlink()
            && meta.is_dir()
            && (meta.dev(), meta.ino()) == self.created_id
        {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

impl Server {
    fn request(&self, method: &str, path: &str, body: &Value) -> Result<(u16, Value), String> {
        http(self.port, &self.token, method, path, body)
    }

    fn ok(&self, method: &str, path: &str, body: &Value) -> Value {
        let (status, answer) = self.request(method, path, body).expect("server answers");
        assert!(
            (200..300).contains(&status),
            "{method} {path} answered {status}: {answer}"
        );
        answer
    }

    fn conversation_status(&self, session_id: &str) -> String {
        let snapshot = self.ok("GET", "/api/snapshot", &Value::Null);
        snapshot["sessions"]
            .as_array()
            .and_then(|sessions| {
                sessions
                    .iter()
                    .find(|session| session["id"].as_str() == Some(session_id))
            })
            .and_then(|session| session["status"].as_str())
            .unwrap_or("missing")
            .to_string()
    }

    fn turn_statuses(&self, session_id: &str) -> Vec<String> {
        self.ok("GET", &format!("/api/sessions/{session_id}"), &Value::Null)["turns"]
            .as_array()
            .map(|turns| {
                turns
                    .iter()
                    .filter_map(|turn| turn["status"].as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn last_bot_phase(&self, bot_id: &str) -> String {
        let page = self.ok(
            "GET",
            &format!("/api/bots/{bot_id}/messages?limit=5"),
            &Value::Null,
        );
        page["messages"]
            .as_array()
            .and_then(|messages| messages.last())
            .and_then(|message| message["phase"].as_str())
            .unwrap_or("missing")
            .to_string()
    }

    fn assert_stays(&self, reason: &str) {
        let since = Instant::now();
        while since.elapsed() < STILL_THERE {
            assert!(is_alive(self.pid), "the server ended although {reason}");
            thread::sleep(Duration::from_millis(250));
        }
    }

    fn assert_stops_by_itself(&self) {
        wait_until(
            "the idle server to stop by itself",
            IDLE_SERVER_LIMIT,
            || !is_alive(self.pid),
        );
    }
}

fn closing_the_last_window_keeps_running_conversations() {
    let mut world = World::new("close-talk");
    world.allow_conversations();
    world.open_app();
    let server = world.server();
    let project_id = world.add_project(&server);
    let sessions = CONVERSATIONS.map(|conversation| {
        (
            conversation.0,
            world.start_conversation(&server, &project_id, conversation),
        )
    });
    let workers = CONVERSATIONS.map(|(provider, _)| world.wait_for_worker(provider));

    world.close_last_window();

    server.assert_stays("conversations are running");
    for ((provider, session_id), worker) in sessions.iter().zip(workers) {
        assert!(is_alive(worker), "{provider} stopped with the window");
        assert_eq!(
            server.conversation_status(session_id),
            "running",
            "{provider}"
        );
    }
    world.release_work();
    for (provider, _) in &sessions {
        wait_until(&format!("{provider} to finish"), TURN_LIMIT, || {
            world.finished(provider) == 1
        });
        assert_eq!(world.worker_pids(provider).len(), 1, "{provider} ran twice");
    }
    server.assert_stops_by_itself();

    world.open_app();
    let reopened = world.server();
    for (provider, session_id) in &sessions {
        assert_eq!(
            reopened.turn_statuses(session_id),
            ["completed"],
            "{provider}"
        );
        assert_eq!(world.worker_pids(provider).len(), 1, "{provider} ran twice");
    }
    world.quit_app();
}

fn closing_the_last_window_keeps_bot_and_agent_flow_work() {
    let mut world = World::new("close-bot");
    world.add_agent_flow_work();
    world.open_app();
    let server = world.server();
    let bot_id = world.start_bot_turn(&server);
    let bot = world.wait_for_worker("codex");
    let agent_flow = world.wait_for_worker("af");
    world.wait_for_worker("af-watch");

    world.close_last_window();

    server.assert_stays("a bot and an AgentFlow run are working");
    assert!(is_alive(bot), "the bot stopped with the window");
    assert!(is_alive(agent_flow), "the run stopped with the window");
    assert_eq!(world.worker_pids("af").len(), 1, "the run started twice");
    world.release_work();
    wait_until("the bot answer", TURN_LIMIT, || {
        world.finished("codex") == 1 && world.finished("af") >= 1
    });
    server.assert_stops_by_itself();

    world.open_app();
    assert_eq!(world.server().last_bot_phase(&bot_id), "done");
    assert_eq!(world.worker_pids("codex").len(), 1, "the bot ran twice");
    world.quit_app();
}

fn an_unknown_local_model_keeps_running_like_the_others() {
    let mut world = World::new("close-local");
    world.release_work();
    world.open_app();
    let server = world.server();
    let project_id = world.add_project(&server);
    let session_id = world.start_conversation(&server, &project_id, CONVERSATIONS[1]);
    let bot_id = world.start_bot_turn(&server);
    wait_until("the first answers", TURN_LIMIT, || {
        server.turn_statuses(&session_id) == ["completed"]
            && server.conversation_status(&session_id) == "idle"
            && server.last_bot_phase(&bot_id) == "done"
    });
    world.change_one_row(&format!(
        "UPDATE sessions SET provider = 'some-local-model', status = 'running' \
         WHERE id = '{session_id}'"
    ));
    assert_eq!(server.conversation_status(&session_id), "running");

    world.close_last_window();

    server.assert_stays("an unknown local model answers a conversation");
    world.change_one_row(&format!(
        "INSERT INTO bot_chat_messages \
         (message_id, conversation_id, bot_id, seq, role, content, created_at, phase) \
         SELECT 'local-answer', conversation_id, bot_id, MAX(seq) + 1, 'assistant', 'local', \
         MAX(created_at) + 1, 'pass1' FROM bot_chat_messages \
         WHERE bot_id = '{bot_id}' GROUP BY conversation_id"
    ));
    world.change_one_row(&format!(
        "UPDATE sessions SET status = 'idle' WHERE id = '{session_id}'"
    ));
    assert_eq!(server.conversation_status(&session_id), "idle");
    assert_eq!(server.last_bot_phase(&bot_id), "pass1");
    server.assert_stays("a bot answer without a process of its own is in progress");
    world.change_one_row(
        "UPDATE bot_chat_messages SET phase = 'done' WHERE message_id = 'local-answer'",
    );
    server.assert_stops_by_itself();
}

fn an_answer_in_an_older_bot_conversation_keeps_the_server() {
    let mut world = World::new("older-chat");
    world.release_work();
    world.open_app();
    let server = world.server();
    let bot_id = world.start_bot_turn(&server);
    wait_until("the first answer", TURN_LIMIT, || {
        server.last_bot_phase(&bot_id) == "done"
    });
    world.change_one_row(&format!(
        "INSERT INTO bot_chat_messages \
         (message_id, conversation_id, bot_id, seq, role, content, created_at, phase) \
         SELECT 'older-answer', conversation_id, bot_id, MAX(seq) + 1, 'assistant', 'older', \
         MAX(created_at) + 1, 'pass1' FROM bot_chat_messages \
         WHERE bot_id = '{bot_id}' GROUP BY conversation_id"
    ));
    world.change_one_row(&format!(
        "INSERT INTO bot_conversations (conversation_id, bot_id, created_at, updated_at) \
         SELECT 'newer-conversation', bot_id, MAX(updated_at) + 1, MAX(updated_at) + 1 \
         FROM bot_conversations WHERE bot_id = '{bot_id}'"
    ));
    world.change_one_row(&format!(
        "INSERT INTO bot_chat_messages \
         (message_id, conversation_id, bot_id, seq, role, content, created_at, phase) \
         SELECT 'newer-answer', 'newer-conversation', '{bot_id}', 1, 'assistant', 'newer', \
         MAX(created_at) + 1, 'done' FROM bot_chat_messages"
    ));
    assert_eq!(server.last_bot_phase(&bot_id), "done");
    world.force_quit_app();

    let mut watcher = world.watch_leftover_server();

    server.assert_stays("a bot answers in an older conversation");
    assert_eq!(server.last_bot_phase(&bot_id), "done");
    world.change_one_row(
        "UPDATE bot_chat_messages SET phase = 'done' WHERE message_id = 'older-answer'",
    );
    server.assert_stops_by_itself();
    assert!(watcher.wait().expect("reap the watcher").success());
}

fn reconnecting_keeps_the_server_and_its_work() {
    let mut world = World::new("reconnect");
    world.allow_conversations();
    world.open_app();
    let server = world.server();
    let project_id = world.add_project(&server);
    let sessions = CONVERSATIONS.map(|conversation| {
        (
            conversation.0,
            world.start_conversation(&server, &project_id, conversation),
        )
    });
    let workers = CONVERSATIONS.map(|(provider, _)| world.wait_for_worker(provider));
    let assert_untouched = |world: &World, moment: &str| {
        assert!(is_alive(server.pid), "{moment}: the server ended");
        assert_eq!(world.server().pid, server.pid, "{moment}: another server");
        world.assert_single_server(server.pid);
        for ((provider, session_id), worker) in sessions.iter().zip(workers) {
            assert!(is_alive(worker), "{moment}: {provider} stopped");
            assert_eq!(
                server.conversation_status(session_id),
                "running",
                "{moment}: {provider}"
            );
        }
    };

    world.reconnect();
    assert_untouched(&world, "reconnecting to the server this app started");
    world.close_last_window();
    world.open_app();
    world.reconnect();
    world.reconnect();
    assert_untouched(&world, "reconnecting to the server taken over");

    world.release_work();
    for (provider, session_id) in &sessions {
        wait_until(&format!("{provider} to finish"), TURN_LIMIT, || {
            server.turn_statuses(session_id) == ["completed"]
        });
        assert_eq!(world.worker_pids(provider).len(), 1, "{provider} ran twice");
    }
    server.assert_stays("the reconnected app is using it");
    world.quit_app();
    assert!(!is_alive(server.pid), "the server outlived the app");
}

fn a_reopened_app_takes_over_the_server_left_behind() {
    let mut world = World::new("reopen");
    world.allow_conversations();
    world.open_app();
    let server = world.server();
    let project_id = world.add_project(&server);
    let provider = CONVERSATIONS[0].0;
    let session_id = world.start_conversation(&server, &project_id, CONVERSATIONS[0]);
    let worker = world.wait_for_worker(provider);
    world.close_last_window();
    assert!(is_alive(server.pid), "the server ended with the window");

    world.open_app();

    assert_eq!(world.server().pid, server.pid, "the same server is reused");
    world.assert_single_server(server.pid);
    assert!(is_alive(worker), "reopening stopped the conversation");
    world.release_work();
    wait_until("the conversation to finish", TURN_LIMIT, || {
        server.turn_statuses(&session_id) == ["completed"]
    });
    server.assert_stays("the reopened app is using it");
    assert_eq!(world.worker_pids(provider).len(), 1, "the turn ran twice");
    world.quit_app();
    assert!(
        !is_alive(server.pid),
        "the taken over server outlived the app"
    );
}

fn a_data_folder_behind_a_link_is_handled_the_same() {
    let mut world = World::new("linked-home");
    world.link_home();
    world.allow_conversations();
    world.open_app();
    let server = world.server();
    let project_id = world.add_project(&server);
    let provider = CONVERSATIONS[0].0;
    let session_id = world.start_conversation(&server, &project_id, CONVERSATIONS[0]);
    let worker = world.wait_for_worker(provider);
    world.close_last_window();
    server.assert_stays("a conversation is running");

    world.open_app();

    assert_eq!(world.server().pid, server.pid, "the same server is reused");
    world.assert_single_server(server.pid);
    assert!(is_alive(worker), "reopening stopped the conversation");
    world.release_work();
    wait_until("the conversation to finish", TURN_LIMIT, || {
        server.turn_statuses(&session_id) == ["completed"]
    });
    world.quit_app();
    assert!(
        !is_alive(server.pid),
        "the taken over server outlived the app"
    );

    world.open_app();
    let next = world.server();
    world.close_last_window();
    next.assert_stops_by_itself();
}

fn a_force_quit_app_leaves_work_for_the_next_app() {
    let mut world = World::new("force-quit");
    world.allow_conversations();
    world.open_app();
    let server = world.server();
    let project_id = world.add_project(&server);
    let provider = CONVERSATIONS[1].0;
    let session_id = world.start_conversation(&server, &project_id, CONVERSATIONS[1]);
    let worker = world.wait_for_worker(provider);

    world.force_quit_app();

    server.assert_stays("the app was force quit during a conversation");
    assert!(is_alive(worker), "force quitting stopped the conversation");
    world.open_app();
    assert_eq!(world.server().pid, server.pid, "the same server is reused");
    world.assert_single_server(server.pid);
    world.release_work();
    wait_until("the conversation to finish", TURN_LIMIT, || {
        server.turn_statuses(&session_id) == ["completed"]
    });
    assert_eq!(world.worker_pids(provider).len(), 1, "the turn ran twice");
    world.close_last_window();
    server.assert_stops_by_itself();
}

fn an_idle_server_stops_after_the_last_window_closes() {
    let mut world = World::new("close-idle");
    world.open_app();
    let server = world.server();

    world.close_last_window();

    server.assert_stops_by_itself();
    world.open_app();
    let next = world.server();
    assert_ne!(next.pid, server.pid);
    world.assert_single_server(next.pid);
    world.quit_app();
}

fn quitting_the_app_stops_conversations_without_running_them_twice() {
    let mut world = World::new("quit-talk");
    world.allow_conversations();
    world.open_app();
    let server = world.server();
    let project_id = world.add_project(&server);
    let sessions = CONVERSATIONS.map(|conversation| {
        (
            conversation.0,
            world.start_conversation(&server, &project_id, conversation),
        )
    });
    let workers = CONVERSATIONS.map(|(provider, _)| world.wait_for_worker(provider));

    world.quit_app();

    assert!(!is_alive(server.pid), "the server outlived the app");
    for ((provider, _), worker) in sessions.iter().zip(workers) {
        wait_until(&format!("{provider} to stop"), APP_EXIT_LIMIT, || {
            !is_alive(worker)
        });
    }
    world.open_app();
    let reopened = world.server();
    for (provider, session_id) in &sessions {
        assert_eq!(
            reopened.turn_statuses(session_id),
            ["interrupted"],
            "{provider}"
        );
        assert_eq!(world.worker_pids(provider).len(), 1, "{provider} ran twice");
    }
    world.quit_app();
}

fn quitting_the_app_stops_bot_and_agent_flow_work() {
    let mut world = World::new("quit-bot");
    world.add_agent_flow_work();
    world.open_app();
    let server = world.server();
    let bot_id = world.start_bot_turn(&server);
    let bot = world.wait_for_worker("codex");
    let agent_flow = world.wait_for_worker("af");

    world.quit_app();

    assert!(!is_alive(server.pid), "the server outlived the app");
    wait_until("the workers to stop", APP_EXIT_LIMIT, || {
        !is_alive(bot) && !is_alive(agent_flow)
    });
    world.open_app();
    assert_eq!(world.server().last_bot_phase(&bot_id), "failed");
    assert_eq!(world.worker_pids("codex").len(), 1, "the bot ran twice");
    wait_until("the AgentFlow run to be attached again", TURN_LIMIT, || {
        world.worker_pids("af").len() == 2
    });
    world.quit_app();
}

fn closing_or_quitting_leaves_a_remote_server_running() {
    let mut world = World::new("remote");
    let attach_port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("free port")
        .port();
    let remote_home = world.path("remote");
    fs::create_dir_all(&remote_home).expect("remote home");
    let host_mode = world.path("host-mode");
    fs::write(&host_mode, "normal\n").expect("host mode");
    let mut command = world.isolated(&crate::test_server_bin::af_desk_server_bin());
    command
        .args(["--host", "127.0.0.1", "--port", "0", "--attach-port"])
        .arg(attach_port.to_string())
        .args(["--headless-host", "--instance-id", REMOTE_INSTANCE])
        .args(["--host-mode", "normal", "--host-mode-file"])
        .arg(&host_mode)
        .arg("--data-dir")
        .arg(&remote_home)
        .arg("--lock-home")
        .arg(&remote_home)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .env("AFDESK_TOKEN", REMOTE_TOKEN)
        .env("AFDESK_HOME", &remote_home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let remote = command.spawn().expect("start remote server");
    let remote_pid = remote.id();
    world.remote = Some(remote);
    let mut main_port = 0;
    wait_until("the remote server", START_LIMIT, || {
        let Some(port) = fs::read_to_string(remote_home.join("server.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|lock| u16::try_from(lock["port"].as_u64()?).ok())
        else {
            return false;
        };
        main_port = port;
        let path = "/api/auth/device/issue";
        matches!(
            http(port, REMOTE_TOKEN, "POST", path, &json!({})),
            Ok((200, _))
        )
    });
    let ssh = world.script(
        "remote-shell",
        &FAKE_SSH
            .replace("@ATTACH_PORT@", &attach_port.to_string())
            .replace("@MAIN_PORT@", &main_port.to_string())
            .replace("@TOKEN@", REMOTE_TOKEN),
    );
    let remote_args = [
        "--remote-ssh",
        "worker@keep-work.tailnet.ts.net",
        "--remote-attach-port",
        &attach_port.to_string(),
        "--ssh-bin",
        &ssh.display().to_string(),
    ]
    .map(ToString::to_string);

    for ending in ["close", "quit"] {
        let _ = fs::remove_file(world.path("tunnel.pids"));
        world.open_app_with(&remote_args);
        let tunnel = world.wait_for_worker("tunnel");
        assert!(is_alive(tunnel), "{ending}: the tunnel is up");
        assert!(world.end_app(ending).success(), "{ending}");
        wait_until("the tunnel to end", APP_EXIT_LIMIT, || !is_alive(tunnel));
        assert!(is_alive(remote_pid), "{ending} stopped the remote server");
        assert!(
            !world.home().join("server.json").exists(),
            "{ending}: a remote app started a local server"
        );
    }
}

struct Process {
    pid: u32,
    ppid: u32,
    zombie: bool,
    start_time: String,
    command: String,
}

fn processes() -> Vec<Process> {
    let listing = Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,stat=,lstart=,command="])
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .output()
        .expect("list processes");
    String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let ppid = fields.next()?.parse().ok()?;
            let zombie = fields.next()?.starts_with('Z');
            let start_time = (0..5)
                .map(|_| fields.next())
                .collect::<Option<Vec<_>>>()?
                .join(" ");
            Some(Process {
                pid,
                ppid,
                zombie,
                start_time,
                command: fields.collect::<Vec<_>>().join(" "),
            })
        })
        .collect()
}

fn is_alive(pid: u32) -> bool {
    processes()
        .iter()
        .any(|process| process.pid == pid && !process.zombie)
}

fn canonical_existing(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    fs::canonicalize(path).ok()
}

fn process_comm(pid: u32) -> Option<String> {
    let out = Command::new("ps")
        .args(["-ww", "-p", &pid.to_string(), "-o", "comm="])
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let comm = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!comm.is_empty()).then_some(comm)
}

fn matches_exact_server_exe(proc_info: &Process, expected_bins: &[PathBuf]) -> Option<PathBuf> {
    let argv0 = proc_info.command.split_whitespace().next()?;
    let exe = canonical_existing(Path::new(argv0))?;
    if !expected_bins.iter().any(|expected| expected == &exe) {
        return None;
    }
    let comm = process_comm(proc_info.pid)?;
    let comm_path = Path::new(&comm);
    if comm_path.is_absolute() {
        let comm_canon = canonical_existing(comm_path)?;
        if !expected_bins.iter().any(|expected| expected == &comm_canon) {
            return None;
        }
    } else if exe.file_name().and_then(|name| name.to_str()) != Some(comm.as_str()) {
        return None;
    }
    Some(exe)
}

fn matches_exact_worker_exe(proc_info: &Process, bin_dir: &Path) -> Option<PathBuf> {
    let mut tokens = proc_info.command.split_whitespace();
    let argv0 = tokens.next()?;
    if let Some(exe) = canonical_existing(Path::new(argv0))
        && exe.parent() == Some(bin_dir)
        && fs::symlink_metadata(&exe).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
    {
        let comm = process_comm(proc_info.pid)?;
        let comm_path = Path::new(&comm);
        if comm_path.is_absolute() {
            if canonical_existing(comm_path)? != exe {
                return None;
            }
        } else if exe.file_name().and_then(|name| name.to_str()) != Some(comm.as_str()) {
            return None;
        }
        return Some(exe);
    }
    let argv1 = tokens.next()?;
    let script = canonical_existing(Path::new(argv1))?;
    if script.parent() == Some(bin_dir)
        && fs::symlink_metadata(&script).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
        && is_script_interpreter(&process_comm(proc_info.pid)?)
    {
        return Some(script);
    }
    None
}

fn is_script_interpreter(comm: &str) -> bool {
    let name = Path::new(comm)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(comm)
        .to_ascii_lowercase();
    matches!(name.as_str(), "sh" | "bash" | "dash" | "zsh") || name.starts_with("python")
}

fn has_exact_home_flag(command: &str, expected_homes: &[PathBuf]) -> bool {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    let matches_expected = |raw: &str| {
        let candidate = Path::new(raw);
        let canon = canonical_existing(candidate);
        expected_homes
            .iter()
            .any(|expected| expected == candidate || canon.as_ref() == Some(expected))
    };
    let flags = ["--home", "--data-dir", "--lock-home"];
    for (index, token) in tokens.iter().enumerate() {
        for flag in flags {
            if *token == flag {
                if let Some(value) = tokens.get(index + 1)
                    && matches_expected(value)
                {
                    return true;
                }
            } else if let Some(value) = token
                .strip_prefix(flag)
                .and_then(|rest| rest.strip_prefix('='))
                && matches_expected(value)
            {
                return true;
            }
        }
    }
    false
}

fn own_parent_pid() -> Option<u32> {
    let out = Command::new("ps")
        .args(["-o", "ppid=", "-p", &std::process::id().to_string()])
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

fn signal(name: &str, pid: u32) {
    let Some(parent_pid) = own_parent_pid() else {
        return;
    };
    if pid <= 1 || pid == std::process::id() || pid == parent_pid {
        return;
    }
    let _ = Command::new("/bin/kill")
        .args([name, &pid.to_string()])
        .stderr(Stdio::null())
        .status();
}

fn wait_until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let since = Instant::now();
    while !done() {
        assert!(since.elapsed() < limit, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(100));
    }
}

fn http(
    port: u16,
    token: &str,
    method: &str,
    path: &str,
    body: &Value,
) -> Result<(u16, Value), String> {
    let payload = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|err| err.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|err| err.to_string())?;
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )
    .map_err(|err| err.to_string())?;
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|err| err.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    let (head, answer) = text.split_once("\r\n\r\n").ok_or("no HTTP answer")?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .ok_or("no HTTP status")?;
    Ok((status, serde_json::from_str(answer).unwrap_or(Value::Null)))
}

const FAKE_CLAUDE: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo 'claude 2.1.0'; exit 0; fi
if [ "$1" = "auth" ]; then echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","accountId":"acct-kw-e2e-synthetic","orgId":"org-kw-e2e-synthetic"}'; exit 0; fi
echo $$ >> '@ROOT@/claude.pids'
while [ ! -f '@ROOT@/release' ]; do /bin/sleep 0.2; done
echo done >> '@ROOT@/claude.done'
echo '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-1","result":"kept"}'
"#;

const FAKE_CODEX: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo 'codex-cli 0.99.0'; exit 0; fi
if [ "$1" = "login" ]; then echo 'Logged in using ChatGPT'; exit 0; fi
if [ "$1" = "app-server" ]; then exit 0; fi
if [ ! -t 0 ]; then /bin/cat >/dev/null; fi
echo '{"type":"thread.started","thread_id":"cx-1"}'
echo $$ >> '@ROOT@/codex.pids'
while [ ! -f '@ROOT@/release' ]; do /bin/sleep 0.2; done
echo done >> '@ROOT@/codex.done'
echo '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"kept"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;

const FAKE_AGY: &str = r#"#!/bin/sh
case "${1:-}" in --version|-V|-v) echo 'agy 1.0.0-fake'; exit 0;; esac
[ "${1:-}" = "acp" ] || exit 0
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$1"; }
while IFS= read -r line; do
  case "$line" in *'"id":'*) id=${line#*'"id":'}; id=${id%%[!0-9]*};; *) id="";; esac
  case "$line" in
    *'"method":"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true},"mcpCapabilities":{"http":true},"sessionCapabilities":{"close":{}}}}';;
    *'"method":"session/new"'*|*'"method":"session/load"'*) reply '{"sessionId":"agy-1","modes":{"currentModeId":"code","availableModes":[{"id":"code","name":"Code"},{"id":"plan","name":"Plan"}]},"configOptions":[{"id":"model","type":"select","options":[{"value":"gemini-4-neon"}]},{"id":"mode","type":"select","options":[{"value":"code"},{"value":"plan"}]}]}';;
    *'"method":"session/set_model"'*) reply '{"models":{"currentModelId":"gemini-4-neon"}}';;
    *'"method":"session/set_config_option"'*) reply '{"configOptions":[]}';;
    *'"method":"session/set_mode"'*) reply '{"modes":{"currentModeId":"code"}}';;
    *'"method":"session/prompt"'*)
      echo $$ >> '@ROOT@/agy.pids'
      while [ ! -f '@ROOT@/release' ]; do /bin/sleep 0.2; done
      echo done >> '@ROOT@/agy.done'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agy-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"kept"}}}}\n'
      reply '{"stopReason":"end_turn"}';;
    *) [ -n "$id" ] && reply '{}';;
  esac
done
"#;

const FAKE_AF: &str = r#"#!/bin/sh
case "$*" in
  "status --all --watch"*)
    echo $$ >> '@ROOT@/af-watch.pids'
    while kill -0 $PPID 2>/dev/null; do /bin/sleep 0.5; done
    exit 0;;
  *--watch*) exit 0;;
esac
case "$1 $2" in
  "state-root "*) echo '{"resolved":"@ROOT@/desk"}'; exit 0;;
  "host id") echo '@HOST_ID@'; exit 0;;
  "scope exec")
    while [ $# -gt 0 ]; do
      if [ "$1" = "--status-file" ]; then status_file="$2"; fi
      if [ "$1" = "--" ]; then break; fi
      shift
    done
    echo '{"scope":"admitted"}' > "$status_file"
    echo $$ >> '@ROOT@/af.pids'
    while [ ! -f '@ROOT@/release' ]; do /bin/sleep 0.2; done
    echo done >> '@ROOT@/af.done'
    exit 0;;
esac
if [ "$1" = status ]; then /bin/cat '@ROOT@/board.json'; fi
exit 0
"#;

const FAKE_SSH: &str = r#"#!/usr/bin/env python3
import os, socket, sys, threading, urllib.request

forward = next((a for a in sys.argv if a.startswith("127.0.0.1:") and a.count(":") == 3), None)
if "-N" not in sys.argv or forward is None:
    request = urllib.request.Request(
        "http://127.0.0.1:@MAIN_PORT@/api/auth/device/issue",
        data=b"{}",
        headers={
            "Authorization": "Bearer @TOKEN@",
            "Content-Type": "application/json",
            "Origin": "http://127.0.0.1:@MAIN_PORT@",
        },
    )
    sys.stdout.write(urllib.request.urlopen(request, timeout=10).read().decode())
    sys.exit(0)

listener = socket.socket()
listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
listener.bind(("127.0.0.1", int(forward.split(":")[1])))
listener.listen(16)
with open("@ROOT@/tunnel.pids", "a") as pids:
    pids.write(f"{os.getpid()}\n")

def pipe(source, target):
    try:
        while data := source.recv(4096):
            target.sendall(data)
        target.shutdown(socket.SHUT_WR)
    except OSError:
        pass

while True:
    near, _ = listener.accept()
    far = socket.create_connection(("127.0.0.1", @ATTACH_PORT@))
    threading.Thread(target=pipe, args=(near, far), daemon=True).start()
    threading.Thread(target=pipe, args=(far, near), daemon=True).start()
"#;
