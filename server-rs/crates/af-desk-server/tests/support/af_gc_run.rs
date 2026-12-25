use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::rusqlite::{Connection, params};
use af_desk_db::{DeskDb, UsageInitiatorKind};
use af_desk_server::git_env::git_std_command;
use futures_util::StreamExt;
use hyper::{Method, StatusCode};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::{ChildGuard, http_req, spawn_test_server_with_env, unique_temp_dir, write_fake_gh};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const RUN: &str = "019a1b2c-3d4e-7f80-9123-456789abcdef";
const REMOTE: &str = "https://github.com/acme/demo.git";
const HELP_WITH_RUN: &str =
    "usage: af status --board | af gc [--apply] | af gc --run <uuidv7> | af doctor";
const HELP_WITHOUT_RUN: &str = "usage: af status --board | af gc [--apply] | af doctor";

type Terminal =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_std_command()
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Rig {
    root: PathBuf,
    project: PathBuf,
    port: u16,
    data_dir: PathBuf,
    _guard: ChildGuard,
}

impl Rig {
    fn start(label: &str, help: &str) -> Self {
        let root = unique_temp_dir(label);
        let project = root.join("repo");
        fs::create_dir_all(&project).expect("project");
        git(&project, &["init", "-q", "-b", "main"]);
        git(&project, &["commit", "-q", "--allow-empty", "-m", "start"]);
        fs::create_dir_all(project.join(".git/agent-flow/kit")).expect("kit folder");
        let home = root.display();
        let fake_af = write_fake_gh(
            &root,
            "fake-af",
            &format!(
                r#"#!/bin/sh
d='{home}'
case "$1" in
  state-root) printf '{{"resolved":"%s/state-root"}}\n' "$d"; exit 0 ;;
  --version) echo 'af 2.0.0'; exit 0 ;;
  --help) cat "$d/help"; exit 0 ;;
  capabilities|review|start) exit 2 ;;
esac
echo "$*" >> "$d/af-calls"
case "$1" in
  status) cat "$d/board"; exit "$(cat "$d/board-code")" ;;
  gc) cat "$d/gc-out"; exit "$(cat "$d/gc-code")" ;;
esac
echo '{{}}'
"#
            ),
        );
        let fake_gh = write_fake_gh(
            &root,
            "fake-gh",
            &format!(
                r#"#!/bin/sh
d='{home}'
echo "$*" >> "$d/gh-calls"
[ -e "$d/gh-fail" ] && exit 1
if [ "$1 $2" = "pr view" ]; then
  exec cat "$d/pr-view"
fi
if [ "$1" = api ]; then
  cat "$d/branch-heads" 2>/dev/null || echo '[]'
  exit 0
fi
[ "$1 $2" = "pr list" ] || exit 1
head=""
while [ $# -gt 0 ]; do
  [ "$1" = "--head" ] && head="$2"
  shift
done
if [ -e "$d/open-pr" ] && [ "$(cat "$d/open-pr")" = "$head" ]; then
  echo '[{{"number":9}}]'
else
  echo '[]'
fi
"#
            ),
        );
        fs::create_dir_all(root.join("state-root")).expect("state root");
        fs::write(root.join("help"), help).expect("help");
        let (port, data_dir, guard) = spawn_test_server_with_env(
            &root,
            &fake_gh,
            TOKEN,
            &[("AF_BIN", fake_af.to_str().expect("utf8"))],
        );
        let rig = Self {
            root,
            project,
            port,
            data_dir,
            _guard: guard,
        };
        rig.kit(&["afdesk/11"]);
        rig.remote(Some(REMOTE));
        rig.board("done", json!([]));
        rig.core_answers(0, &format!(r#"{{"run":"{RUN}","removed":1}}"#));
        rig
    }

    fn put(&self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).expect(name);
    }

    fn drop_file(&self, name: &str) {
        let _ = fs::remove_file(self.root.join(name));
    }

    fn kit(&self, capabilities: &[&str]) {
        fs::write(
            self.project.join(".git/agent-flow/kit/kit.json"),
            json!({ "capabilities": capabilities }).to_string(),
        )
        .expect("kit");
    }

    fn remote(&self, url: Option<&str>) {
        let remote = url.map_or_else(String::new, |url| {
            format!("[remote \"origin\"]\n\turl = {url}\n")
        });
        fs::write(
            self.project.join(".git/config"),
            format!("[core]\n\tbare = false\n{remote}"),
        )
        .expect("git config");
    }

    fn board(&self, desired: &str, prs: Value) {
        let own = self.folder(&format!("int-{RUN}"));
        self.board_rows(json!([run_row(RUN, desired, Some(&own))]), prs);
    }

    fn board_rows(&self, runs: Value, prs: Value) {
        self.put("board-code", "0");
        self.put(
            "board",
            &json!({
                "schema": "af-board/1",
                "runs": runs,
                "requests": [],
                "prs": prs
            })
            .to_string(),
        );
    }

    fn folder(&self, name: &str) -> String {
        let path = self.root.join("worktrees").join(name);
        let text = path.to_str().expect("utf8").to_string();
        if !path.exists() {
            git(&self.project, &["worktree", "add", "-q", "-b", name, &text]);
        }
        text
    }

    async fn terminal_in(&self, folder: &str) -> Terminal {
        let cwd: String = url::form_urlencoded::byte_serialize(folder.as_bytes()).collect();
        let mut request = format!(
            "ws://127.0.0.1:{}/ws/pty?cols=80&rows=24&command=cat&cwd={cwd}",
            self.port
        )
        .into_client_request()
        .expect("terminal request");
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {TOKEN}").parse().expect("header"),
        );
        let (mut socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("connect terminal");
        loop {
            let message = tokio::time::timeout(Duration::from_secs(30), socket.next())
                .await
                .expect("terminal answer")
                .expect("terminal stream")
                .expect("terminal frame");
            if message
                .to_text()
                .is_ok_and(|text| text.starts_with('\u{0000}') && text.contains("\"opened\""))
            {
                return socket;
            }
        }
    }

    fn pull_request_state(&self, state: &str) {
        self.put(
            "pr-view",
            &json!({
                "number": 9,
                "url": "https://github.com/acme/demo/pull/9",
                "state": state,
                "headRefOid": "1".repeat(40)
            })
            .to_string(),
        );
    }

    fn core_answers(&self, code: i32, stdout: &str) {
        self.put("gc-code", &code.to_string());
        self.put("gc-out", stdout);
    }

    fn lines(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.root.join(name))
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    fn removals(&self) -> Vec<String> {
        self.lines("af-calls")
            .into_iter()
            .filter(|line| line.starts_with("gc"))
            .collect()
    }

    fn raw_db(&self) -> Connection {
        Connection::open(self.data_dir.join("agentflow.db")).expect("open db")
    }

    fn pull_request_lookups(&self) -> usize {
        self.lines("gh-calls")
            .iter()
            .filter(|line| line.contains("--head"))
            .count()
    }

    fn session_in_run_workspace(&self) -> String {
        self.session_in(&format!("int-{RUN}"))
    }

    fn session_in(&self, folder: &str) -> String {
        self.folder(folder);
        let holder = self.root.join("holder");
        let cwd = self.root.join("worktrees").join(folder).join("app");
        fs::create_dir_all(&holder).expect("holder");
        fs::create_dir_all(&cwd).expect("run workspace");
        let db = DeskDb::open(&self.data_dir.join("agentflow.db"), None).expect("open db");
        let (project, _) = db
            .create_project(&json!({ "name": "Holder", "path": holder.to_str().expect("utf8") }))
            .expect("project");
        let (session, _) = db
            .create_session(
                &json!({ "projectId": project.id, "title": "In the run folder", "provider": "claude" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("session");
        self.raw_db()
            .execute(
                "UPDATE sessions SET provider = 'unlisted-provider', cwd = ?1 WHERE id = ?2",
                params![cwd.to_str().expect("utf8"), session.id],
            )
            .expect("move session into the run folder");
        session.id
    }

    async fn wait_until_the_core_is_probed(&self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let (_, snapshot) =
                http_req(self.port, TOKEN, Method::GET, "/api/snapshot", None).await;
            if snapshot["capabilities"]["items"]["af.gc_run"]["state"] == "available" {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "af.gc_run never became available"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn remove(&self, run: &str) -> (StatusCode, Value) {
        http_req(
            self.port,
            TOKEN,
            Method::POST,
            "/api/af/gc",
            Some(json!({ "project": self.project.to_str().expect("utf8"), "run": run })),
        )
        .await
    }

    async fn refused(&self, case: &str, status: StatusCode, code: &str) {
        let (got, body) = self.remove(RUN).await;
        assert_eq!(got, status, "{case}: {body}");
        assert_eq!(body["error"]["code"], code, "{case}: {body}");
        assert!(
            self.removals().is_empty(),
            "{case}: nothing may be removed, {:?}",
            self.removals()
        );
    }
}

fn run_row(run: &str, desired: &str, worktree: Option<&str>) -> Value {
    json!({
        "run": run,
        "desired": desired,
        "waiting": { "kind": "none" },
        "card_state": "DONE",
        "worktree": worktree
    })
}

fn pull_request(merged: bool) -> Value {
    json!([{
        "run": RUN,
        "sha": "abc123",
        "url": "https://github.com/acme/demo/pull/9",
        "number": 9,
        "merged": merged
    }])
}

fn assert_unavailable(body: &Value) {
    assert_eq!(body["error"]["capability"], "af.gc_run", "{body}");
    assert_eq!(body["error"]["reason"], "missing_dependency", "{body}");
}

#[tokio::test]
async fn gc_run_is_refused_without_a_core_that_can_remove_one_run() {
    let old = Rig::start("gc-old-core", HELP_WITHOUT_RUN);
    let (status, body) = old.remove(RUN).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_unavailable(&body);
    assert!(old.removals().is_empty(), "{:?}", old.removals());
    assert_eq!(old.pull_request_lookups(), 0);

    let current = Rig::start("gc-old-kit", HELP_WITH_RUN);
    current.wait_until_the_core_is_probed().await;
    current.kit(&["afdesk/10"]);
    let (status, body) = current.remove(RUN).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_unavailable(&body);
    let (status, body) = current.remove("int-../../elsewhere").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(current.removals().is_empty(), "{:?}", current.removals());
    assert_eq!(current.pull_request_lookups(), 0);
}

#[tokio::test]
async fn gc_run_keeps_the_worktree_when_it_is_in_use_or_unknown() {
    let rig = Rig::start("gc-keeps", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let conflict = StatusCode::CONFLICT;

    for desired in ["live", "paused", "held", "unknown"] {
        rig.board(desired, json!([]));
        rig.refused(desired, conflict, "run_not_ended").await;
    }
    rig.board("finished-somehow", json!([]));
    rig.refused("unreadable state", conflict, "cleanup_unverified")
        .await;
    rig.board("done", json!([]));
    rig.put("board-code", "1");
    rig.refused("board command failed", conflict, "cleanup_unverified")
        .await;
    rig.put("board-code", "0");
    rig.put(
        "board",
        r#"{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}"#,
    );
    rig.refused(
        "run not on the board",
        StatusCode::NOT_FOUND,
        "run_not_found",
    )
    .await;
    rig.board("done", json!([]));

    let session = rig.session_in_run_workspace();
    rig.refused("idle session", conflict, "worktree_active_session")
        .await;
    let db = rig.raw_db();
    db.execute(
        "INSERT INTO turns (session_id, id, thread_id, status, started_at) \
         VALUES (?1, 'turn-1', 'main', 'running', '2026-12-01T00:00:00Z')",
        params![session],
    )
    .expect("start a turn");
    db.execute(
        "UPDATE sessions SET archived_at = '2026-12-02T00:00:00Z' WHERE id = ?1",
        params![session],
    )
    .expect("archive the session");
    rig.refused(
        "archived session with a running turn",
        conflict,
        "worktree_active_session",
    )
    .await;
    db.execute_batch("ALTER TABLE turns RENAME TO turns_hidden")
        .expect("hide turns");
    rig.refused("session lookup failed", conflict, "cleanup_unverified")
        .await;
    db.execute_batch(
        "ALTER TABLE turns_hidden RENAME TO turns; UPDATE turns SET status = 'completed'",
    )
    .expect("restore turns");

    for branch in [format!("af/{RUN}"), format!("int-{RUN}")] {
        rig.put("open-pr", &branch);
        rig.refused(&branch, conflict, "pull_request_open").await;
    }
    rig.drop_file("open-pr");
    rig.put("gh-fail", "1");
    rig.refused("gh failed", conflict, "cleanup_unverified")
        .await;
    rig.drop_file("gh-fail");
    rig.remote(Some("https://git.example.com/acme/demo.git"));
    rig.refused("remote that gh cannot read", conflict, "cleanup_unverified")
        .await;
    rig.remote(None);
    rig.board("done", pull_request(false));
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, conflict, "{body}");
    assert_eq!(body["error"]["code"], "cleanup_unverified", "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("열린 PR이 있는지")),
        "{body}"
    );
    assert!(rig.removals().is_empty(), "{:?}", rig.removals());
    rig.board("done", pull_request(true));
    rig.pull_request_state("MERGED");
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(rig.removals(), vec![format!("gc --run {RUN}")]);
}

#[tokio::test]
async fn gc_run_keeps_a_folder_that_a_session_or_another_run_uses_under_any_name() {
    let rig = Rig::start("gc-reused", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let conflict = StatusCode::CONFLICT;
    let other = "019a1b2c-3d4e-7f80-9123-0123456789ab";
    let shared = rig.folder("feat-login");
    let elsewhere = rig.folder("feat-other");
    let default = rig.folder(&format!("int-{RUN}"));

    rig.board_rows(json!([run_row(RUN, "done", None)]), json!([]));
    rig.refused(
        "the board has no folder for the run",
        conflict,
        "cleanup_unverified",
    )
    .await;

    rig.board_rows(json!([run_row(RUN, "done", Some(&shared))]), json!([]));
    let session = rig.session_in("feat-login");
    rig.refused(
        "session in a reused folder",
        conflict,
        "worktree_active_session",
    )
    .await;
    let alias = rig.root.join("alias");
    std::os::unix::fs::symlink(&shared, &alias).expect("alias");
    rig.raw_db()
        .execute(
            "UPDATE sessions SET cwd = ?1 WHERE id = ?2",
            params![alias.join("gone").to_str().expect("utf8"), session],
        )
        .expect("point the session through the alias");
    rig.refused(
        "session in a missing folder behind a link",
        conflict,
        "worktree_active_session",
    )
    .await;
    rig.raw_db()
        .execute(
            "UPDATE sessions SET archived_at = '2026-12-02T00:00:00Z' WHERE id = ?1",
            params![session],
        )
        .expect("archive the session");

    let cases = [
        ("a live run in the same folder", "live", &shared),
        (
            "a run in the same folder whose state is not confirmed",
            "unknown",
            &shared,
        ),
        ("a run that reused the default folder", "live", &default),
    ];
    for (case, desired, theirs) in cases {
        rig.board_rows(
            json!([
                run_row(RUN, "done", Some(&shared)),
                run_row(other, desired, Some(theirs))
            ]),
            json!([]),
        );
        rig.refused(case, conflict, "worktree_active_session").await;
    }

    let mut theirs = pull_request(false);
    theirs[0]["run"] = json!(other);
    rig.board_rows(
        json!([
            run_row(RUN, "done", Some(&shared)),
            run_row(other, "done", Some(&shared))
        ]),
        theirs,
    );
    rig.pull_request_state("OPEN");
    rig.refused(
        "open PR of a finished run in the same folder",
        conflict,
        "pull_request_open",
    )
    .await;

    let allowed = [
        ("a finished run in the same folder", "done", &shared),
        ("an aborted run in the same folder", "aborted", &shared),
        ("a live run elsewhere", "live", &elsewhere),
    ];
    for (case, desired, theirs) in allowed {
        rig.board_rows(
            json!([
                run_row(RUN, "done", Some(&shared)),
                run_row(other, desired, Some(theirs))
            ]),
            json!([]),
        );
        let (status, body) = rig.remove(RUN).await;
        assert_eq!(status, StatusCode::OK, "{case}: {body}");
    }
    assert_eq!(rig.removals(), vec![format!("gc --run {RUN}"); 3]);
}

#[tokio::test]
async fn gc_run_reads_the_shared_git_folder_of_a_linked_worktree_project() {
    let rig = Rig::start("gc-linked", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let common = rig.root.join("main.git");
    fs::rename(rig.project.join(".git"), &common).expect("move the git folder");
    let admin = common.join("worktrees/repo");
    fs::create_dir_all(&admin).expect("admin folder");
    fs::write(admin.join("commondir"), "../..\n").expect("commondir");
    fs::write(admin.join("HEAD"), "ref: refs/heads/main\n").expect("admin head");
    fs::write(
        PathBuf::from(rig.folder(&format!("int-{RUN}"))).join(".git"),
        format!(
            "gitdir: {}\n",
            common
                .join("worktrees")
                .join(format!("int-{RUN}"))
                .display()
        ),
    )
    .expect("point the run folder at the moved git folder");
    fs::write(
        rig.project.join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .expect("git file");
    rig.put("open-pr", &format!("int-{RUN}"));
    rig.refused("open PR", StatusCode::CONFLICT, "pull_request_open")
        .await;
    rig.drop_file("open-pr");
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(rig.removals(), vec![format!("gc --run {RUN}")]);
}

#[tokio::test]
async fn gc_run_asks_the_core_again_when_clicked_after_it_was_upgraded() {
    let rig = Rig::start("gc-upgraded", HELP_WITHOUT_RUN);
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_unavailable(&body);
    rig.put("help", HELP_WITH_RUN);
    let core = rig.root.join("fake-af");
    let mut script = fs::read_to_string(&core).expect("fake af");
    script.push_str("\n\n");
    fs::write(&core, script).expect("upgrade the fake af");
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(rig.removals(), vec![format!("gc --run {RUN}")]);
}

#[tokio::test]
async fn gc_run_is_unavailable_and_removes_nothing_when_the_core_cannot_be_probed() {
    let flood = "x".repeat(2_000_000);
    let rig = Rig::start("gc-unreadable-core", &flood);
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "capability_unavailable", "{body}");
    assert_unavailable(&body);
    assert!(rig.removals().is_empty(), "{:?}", rig.removals());
}

#[tokio::test]
async fn gc_run_asks_github_about_the_recorded_pull_request_of_any_branch() {
    let rig = Rig::start("gc-recorded-pr", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    rig.board("done", pull_request(false));
    rig.pull_request_state("OPEN");
    rig.refused(
        "open recorded PR",
        StatusCode::CONFLICT,
        "pull_request_open",
    )
    .await;
    rig.pull_request_state("CLOSED");
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "cleanup_unverified", "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("병합 없이 닫힌 PR #9")),
        "{body}"
    );
    assert!(rig.removals().is_empty(), "{:?}", rig.removals());
    rig.put("branch-heads", r#"[{"name":"kept"}]"#);
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(rig.removals(), vec![format!("gc --run {RUN}")]);
    let asked = format!(
        "api repos/acme/demo/commits/{}/branches-where-head",
        "1".repeat(40)
    );
    assert!(
        rig.lines("gh-calls").contains(&asked),
        "{:?}",
        rig.lines("gh-calls")
    );
}

#[tokio::test]
async fn gc_run_calls_the_core_once_for_an_ended_run_and_passes_its_answer_on() {
    let rig = Rig::start("gc-removes", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let session = rig.session_in_run_workspace();
    rig.raw_db()
        .execute(
            "UPDATE sessions SET archived_at = '2026-12-02T00:00:00Z' WHERE id = ?1",
            params![session],
        )
        .expect("archive the session");

    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 0, "{body}");
    assert_eq!(rig.removals(), vec![format!("gc --run {RUN}")]);
    assert_eq!(rig.pull_request_lookups(), 2, "{:?}", rig.lines("gh-calls"));

    rig.core_answers(1, r#"{"refused":"uncommitted_changes"}"#);
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 1, "{body}");
    assert!(
        body["stdout"]
            .as_str()
            .is_some_and(|stdout| stdout.contains("uncommitted_changes")),
        "{body}"
    );
    assert_eq!(rig.removals().len(), 2);
}

#[tokio::test]
async fn gc_run_keeps_a_folder_with_an_open_terminal() {
    let rig = Rig::start("gc-terminal", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let _terminal = rig.terminal_in(&rig.folder(&format!("int-{RUN}"))).await;
    rig.refused(
        "open terminal",
        StatusCode::CONFLICT,
        "worktree_open_terminal",
    )
    .await;
}

#[tokio::test]
async fn gc_run_keeps_a_folder_whose_checked_out_branch_has_an_open_pull_request() {
    let rig = Rig::start("gc-head", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let folder = PathBuf::from(rig.folder(&format!("int-{RUN}")));
    git(&folder, &["switch", "-q", "-c", "feat/handoff"]);
    rig.put("open-pr", "feat/handoff");
    rig.refused(
        "open PR of the checked out branch",
        StatusCode::CONFLICT,
        "pull_request_open",
    )
    .await;
    let extra = rig.project.join(".git/extra");
    fs::write(&extra, format!("[Remote \"other\"]\n\tURL = {REMOTE}\n")).expect("extra");
    rig.remote(None);
    let config = rig.project.join(".git/config");
    let mut included = fs::read_to_string(&config).expect("config");
    included.push_str("[include]\n\tpath = extra\n");
    fs::write(&config, included).expect("include the remote");
    rig.refused(
        "open PR on a remote from an included file",
        StatusCode::CONFLICT,
        "pull_request_open",
    )
    .await;
    rig.drop_file("open-pr");
    git(&folder, &["switch", "-q", "--detach"]);
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "detached: {body}");
    fs::remove_dir_all(&folder).expect("remove the folder");
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "missing folder: {body}");
}

#[tokio::test]
async fn gc_run_keeps_a_folder_whose_branch_cannot_be_asked_about() {
    let rig = Rig::start("gc-unreadable-head", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let folder = PathBuf::from(rig.folder(&format!("int-{RUN}")));
    git(&folder, &["update-ref", "refs/heads/-x", "HEAD"]);
    git(&folder, &["symbolic-ref", "HEAD", "refs/heads/-x"]);
    rig.refused(
        "branch that gh would read as an option",
        StatusCode::CONFLICT,
        "cleanup_unverified",
    )
    .await;
    assert!(
        !rig.lines("gh-calls")
            .iter()
            .any(|line| line.contains("--head -x")),
        "{:?}",
        rig.lines("gh-calls")
    );
    fs::write(folder.join(".git"), "gitdir: /nonexistent\n").expect("break the git file");
    rig.refused(
        "folder that git cannot read",
        StatusCode::CONFLICT,
        "cleanup_unverified",
    )
    .await;

    let own_branch = format!("int-{RUN}");
    let other = "019a1b2c-3d4e-7f80-9123-0123456789ab";
    let admin = rig.project.join(".git/worktrees").join(&own_branch);
    let head = git(&rig.project, &["rev-parse", &own_branch]);
    let marker_file = rig
        .project
        .join(".git/agent-flow/runs")
        .join(RUN)
        .join("gc-run.json");
    let marker = |run: &str, path: &Path| {
        json!({
            "run": run,
            "path": path.to_str().expect("utf8"),
            "head": head,
            "identity": {
                "entry": format!("int-{run}"),
                "dev": 1u64,
                "ino": 2u64,
                "btime_ns": 3u64
            }
        })
        .to_string()
    };
    fs::create_dir_all(marker_file.parent().expect("marker parent")).expect("marker dir");
    fs::write(&marker_file, marker(RUN, &folder)).expect("write marker");
    rig.refused(
        "broken git file even with matching marker",
        StatusCode::CONFLICT,
        "cleanup_unverified",
    )
    .await;
    fs::remove_file(folder.join(".git")).expect("remove broken git file");
    fs::remove_file(&marker_file).expect("remove marker");
    rig.refused(
        "missing git file without marker",
        StatusCode::CONFLICT,
        "cleanup_unverified",
    )
    .await;
    fs::write(&marker_file, marker(other, &folder)).expect("write other run marker");
    rig.refused(
        "missing git file with another run marker",
        StatusCode::CONFLICT,
        "cleanup_unverified",
    )
    .await;
    fs::write(&marker_file, marker(RUN, &rig.project)).expect("write wrong path marker");
    rig.refused(
        "missing git file with another path marker",
        StatusCode::CONFLICT,
        "cleanup_unverified",
    )
    .await;
    fs::write(&marker_file, marker(RUN, &folder)).expect("write matching marker");
    git(&rig.project, &["branch", "feat/handoff", &head]);
    fs::write(admin.join("HEAD"), "ref: refs/heads/feat/handoff\n")
        .expect("point admin HEAD to feature branch");
    rig.put("open-pr", "feat/handoff");
    rig.refused(
        "missing git file with marker and open PR",
        StatusCode::CONFLICT,
        "pull_request_open",
    )
    .await;
    rig.drop_file("open-pr");
    fs::write(
        admin.join("HEAD"),
        format!("ref: refs/heads/{own_branch}\n"),
    )
    .expect("restore admin HEAD");
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "interrupted folder: {body}");
    assert_eq!(rig.removals(), vec![format!("gc --run {RUN}")]);
}

#[tokio::test]
async fn gc_run_keeps_a_folder_for_the_open_pull_request_of_a_run_that_shares_it() {
    let rig = Rig::start("gc-shared-pr", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let other = "019a1b2c-3d4e-7f80-9123-0123456789ab";
    let shared = rig.folder("feat-login");
    rig.board_rows(
        json!([
            run_row(RUN, "done", Some(&shared)),
            run_row(other, "done", Some(&shared))
        ]),
        json!([]),
    );
    for branch in [format!("af/{other}"), format!("int-{other}")] {
        rig.put("open-pr", &branch);
        rig.refused(&branch, StatusCode::CONFLICT, "pull_request_open")
            .await;
    }
}

#[tokio::test]
async fn gc_run_keeps_a_folder_with_commits_that_only_its_head_history_holds() {
    let rig = Rig::start("gc-history", HELP_WITH_RUN);
    rig.wait_until_the_core_is_probed().await;
    let folder = PathBuf::from(rig.folder(&format!("int-{RUN}")));
    git(&folder, &["switch", "-q", "--detach"]);
    git(&folder, &["commit", "-q", "--allow-empty", "-m", "aside"]);
    let aside = git(&folder, &["rev-parse", "HEAD"]);
    git(&folder, &["switch", "-q", &format!("int-{RUN}")]);
    rig.refused(
        "commit only in the HEAD history",
        StatusCode::CONFLICT,
        "cleanup_unverified",
    )
    .await;
    git(&folder, &["branch", "kept", &aside]);
    let (status, body) = rig.remove(RUN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
