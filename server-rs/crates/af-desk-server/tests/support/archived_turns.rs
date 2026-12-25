use super::*;

use af_desk_db::UsageInitiatorKind;
use af_desk_db::worktree_claims::{CreatedWorktree, worktree_fingerprint};
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{
    NewPmSwarmSlice, NewPmWorkTask, PmWorkPlanInput, SliceMode, SliceProvenance,
    WORK_SESSION_PURPOSE, WorkCompletion, plan_slice_request_id,
};
use af_desk_server::providers::read_only_supported;

const ACTIVE: [&str; 3] = ["running", "starting", "queued"];

struct SlowCli {
    bin: PathBuf,
    pid: PathBuf,
    child_pid: PathBuf,
}

impl SlowCli {
    fn install(srv: &RunningServer, root: &Path, label: &str) -> Self {
        let cli = Self {
            bin: root.join(format!("slow-{label}")),
            pid: root.join(format!("slow-{label}.pid")),
            child_pid: root.join(format!("slow-{label}-child.pid")),
        };
        build_universal_fake_cli(
            &cli.bin,
            &FakeCliSpec {
                mode: FakeCliMode::Slow,
                pid_file: Some(&cli.pid),
                grandchild_pid_file: Some(&cli.child_pid),
                ..FakeCliSpec::default()
            },
        );
        srv.set_test_provider_bin(Some(cli.bin.clone()));
        cli
    }

    async fn wait_started(&self) -> [String; 2] {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let pids = [&self.pid, &self.child_pid].map(|path| {
                fs::read_to_string(path)
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            });
            if pids.iter().all(|pid| !pid.is_empty()) {
                return pids;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{} never started",
                self.bin.display()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn install_ok_cli(srv: &RunningServer, root: &Path, label: &str) {
    let bin = root.join(format!("ok-{label}"));
    build_universal_fake_cli(&bin, &FakeCliSpec::default());
    srv.set_test_provider_bin(Some(bin));
}

fn is_alive(pid: &str) -> bool {
    Command::new("/bin/kill")
        .args(["-0", pid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

async fn wait_exited(pids: &[String], label: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while pids.iter().any(|pid| is_alive(pid)) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{label}: the CLI or its child outlived the archived turn"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn post(srv: &RunningServer, path: &str, body: Value) -> (StatusCode, Value) {
    http_req(srv.port(), Method::POST, path, Some(body)).await
}

async fn post_ok(srv: &RunningServer, path: &str, body: Value) -> Value {
    let (status, response) = post(srv, path, body).await;
    assert!(status.is_success(), "{path}: {status} {response}");
    response
}

async fn snapshot(srv: &RunningServer, sid: &str) -> Value {
    let (status, snap) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{snap}");
    snap
}

fn turn_statuses(snap: &Value) -> Vec<&str> {
    snap["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .filter_map(|turn| turn["status"].as_str())
        .collect()
}

async fn wait_settled(srv: &RunningServer, sid: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let snap = snapshot(srv, sid).await;
        let is_open = turn_statuses(&snap)
            .iter()
            .any(|status| ACTIVE.contains(status));
        if !is_open && srv.active_turn_count() == 0 {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{sid} never settled: {} {:?}",
            snap["session"]["status"],
            turn_statuses(&snap)
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn open_db(root: &Path) -> DeskDb {
    DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db")
}

fn stored_turn_statuses(db: &DeskDb, sid: &str) -> Vec<String> {
    db.with_conn(|conn| {
        let mut statement =
            conn.prepare("SELECT status FROM turns WHERE session_id = ?1 ORDER BY rowid")?;
        let rows = statement.query_map([sid], |row| row.get(0))?;
        Ok(rows.collect::<Result<Vec<String>, _>>()?)
    })
    .expect("turn statuses")
}

fn event_count(db: &DeskDb, sid: &str, event_type: &str) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = ?2",
            [sid, event_type],
            |row| row.get(0),
        )?)
    })
    .expect("event count")
}

fn session_count(db: &DeskDb) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM sessions WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?)
    })
    .expect("session count")
}

async fn assert_sending_is_refused(srv: &RunningServer, sid: &str, code: &str, label: &str) {
    let before = turn_statuses(&snapshot(srv, sid).await).len();
    let (q_status, before_queue) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/queue"),
        None,
    )
    .await;
    assert_eq!(q_status, StatusCode::OK, "{label}: {before_queue}");
    let queued_ids: Vec<String> = before_queue["messages"]
        .as_array()
        .expect("queued messages")
        .iter()
        .filter_map(|message| message["id"].as_str().map(str::to_string))
        .collect();
    for action in ["messages", "steer", "queue", "compact"] {
        let (status, refused) = post(
            srv,
            &format!("/api/sessions/{sid}/{action}"),
            json!({ "text": "too late" }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{label} {action}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{label} {action}");
    }
    let (status, refused) = post(
        srv,
        &format!("/api/sessions/{sid}/side-chat"),
        json!({ "question": "too late" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{label} side-chat: {refused}");
    assert_eq!(
        refused["error"]["code"], "session_archived",
        "{label} side-chat"
    );
    for mid in &queued_ids {
        let (status, refused) = post(
            srv,
            &format!("/api/sessions/{sid}/queue/{mid}/send-now"),
            json!({}),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "{label} send-now {mid}: {refused}"
        );
        assert_eq!(refused["error"]["code"], code, "{label} send-now {mid}");
    }
    let after = snapshot(srv, sid).await;
    assert!(after["session"]["archivedAt"].is_string(), "{label}");
    assert_eq!(turn_statuses(&after).len(), before, "{label}");
    let (q_status, after_queue) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/queue"),
        None,
    )
    .await;
    assert_eq!(q_status, StatusCode::OK, "{label}: {after_queue}");
    assert_eq!(after_queue["messages"], before_queue["messages"], "{label}");
}

async fn create_project(srv: &RunningServer, root: &Path, id: &str) -> String {
    let path = root.join(format!("repo-{id}"));
    fs::create_dir_all(&path).expect("project dir");
    let project = post_ok(
        srv,
        "/api/projects",
        json!({ "id": id, "name": id, "path": path.display().to_string() }),
    )
    .await;
    project["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string()
}

fn role_paths(project_id: &str) -> [(&'static str, String); 2] {
    [
        (
            "orchestrator",
            "/api/orchestration/orchestrator/start-fresh".to_string(),
        ),
        (
            "pm",
            format!("/api/orchestration/projects/{project_id}/pm/start-fresh"),
        ),
    ]
}

async fn start_fresh(srv: &RunningServer, path: &str, provider: &str) -> (String, Value) {
    let fresh = post_ok(srv, path, json!({ "provider": provider })).await;
    assert_eq!(fresh["session"]["provider"], provider, "{fresh}");
    let sid = fresh["session"]["id"]
        .as_str()
        .expect("role session id")
        .to_string();
    (sid, fresh)
}

async fn answer_slowly(srv: &RunningServer, root: &Path, sid: &str, label: &str) -> [String; 2] {
    let cli = SlowCli::install(srv, root, label);
    post_ok(
        srv,
        &format!("/api/sessions/{sid}/messages"),
        json!({ "text": "slow task" }),
    )
    .await;
    cli.wait_started().await
}

fn role_providers(root: &Path) -> Vec<SupportedProvider> {
    let supported: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| read_only_supported(Some(&root.join("data")), *provider))
        .collect();
    assert!(!supported.is_empty());
    supported
}

#[tokio::test]
async fn archiving_while_answering_ends_the_turn_for_every_provider() {
    let root = unique_temp_dir("archive-turn");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let srv = spawn_test_server(&root, None).await;
    let db = open_db(&root);

    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let slow = SlowCli::install(&srv, &root, id);
        let created = post_ok(
            &srv,
            "/api/sessions",
            json!({
                "provider": id,
                "text": "slow task",
                "cwd": repo_dir.display().to_string()
            }),
        )
        .await;
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        let pids = slow.wait_started().await;
        assert!(pids.iter().all(|pid| is_alive(pid)), "{id}");
        post_ok(
            &srv,
            &format!("/api/sessions/{sid}/messages"),
            json!({ "text": "waits its turn" }),
        )
        .await;
        assert_eq!(
            turn_statuses(&snapshot(&srv, &sid).await),
            ["running", "queued"],
            "{id}"
        );

        let archived = post_ok(&srv, &format!("/api/sessions/{sid}/archive"), json!({})).await;
        assert!(archived["session"]["archivedAt"].is_string(), "{archived}");
        let snap = snapshot(&srv, &sid).await;
        assert_eq!(turn_statuses(&snap), ["interrupted", "queued"], "{id}");
        assert!(snap["turns"][0]["completedAt"].is_string(), "{id}");
        assert_eq!(event_count(&db, &sid, "agent.turn.cancelled"), 1, "{id}");
        wait_exited(&pids, id).await;
        assert_eq!(srv.active_turn_count(), 0, "{id}");
        assert_eq!(
            db.list_queued_messages(&sid).expect("queue").len(),
            1,
            "{id}"
        );
        assert_sending_is_refused(&srv, &sid, "session_archived", id).await;

        install_ok_cli(&srv, &root, id);
        post_ok(&srv, &format!("/api/sessions/{sid}/unarchive"), json!({})).await;
        post_ok(
            &srv,
            &format!("/api/sessions/{sid}/messages"),
            json!({ "text": "carry on" }),
        )
        .await;
        let settled = wait_settled(&srv, &sid).await;
        assert_eq!(settled["session"]["status"], "idle", "{id}");
        assert_eq!(
            turn_statuses(&settled),
            ["interrupted", "completed", "completed"],
            "{id}"
        );
        assert_eq!(event_count(&db, &sid, "agent.turn.cancelled"), 1, "{id}");
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn starting_fresh_while_answering_ends_the_archived_role_turn() {
    let root = unique_temp_dir("fresh-turn");
    let srv = spawn_test_server(&root, None).await;
    let project_id = create_project(&srv, &root, "fresh").await;

    for provider in role_providers(&root) {
        for (role, path) in role_paths(&project_id) {
            let id = provider.id();
            let label = format!("{role}-{id}");
            let (old_sid, _) = start_fresh(&srv, &path, id).await;
            let pids = answer_slowly(&srv, &root, &old_sid, &label).await;

            let (new_sid, fresh) = start_fresh(&srv, &path, id).await;
            assert_ne!(new_sid, old_sid, "{label}");
            assert_eq!(fresh["archivedSessionId"], old_sid, "{label}");
            assert_eq!(
                turn_statuses(&snapshot(&srv, &old_sid).await),
                ["interrupted"],
                "{label}"
            );
            wait_exited(&pids, &label).await;
            assert_eq!(srv.active_turn_count(), 0, "{label}");
            assert_sending_is_refused(&srv, &old_sid, "role_session_archived", &label).await;

            install_ok_cli(&srv, &root, &label);
            post_ok(
                &srv,
                &format!("/api/sessions/{old_sid}/unarchive"),
                json!({}),
            )
            .await;
            post_ok(
                &srv,
                &format!("/api/sessions/{old_sid}/messages"),
                json!({ "text": "carry on" }),
            )
            .await;
            let settled = wait_settled(&srv, &old_sid).await;
            assert_eq!(settled["session"]["status"], "idle", "{label}");
            assert_eq!(
                turn_statuses(&settled),
                ["interrupted", "completed"],
                "{label}"
            );
        }
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn starting_fresh_ends_the_turn_of_every_open_role_session() {
    let root = unique_temp_dir("fresh-many");
    let srv = spawn_test_server(&root, None).await;
    let project_id = create_project(&srv, &root, "many").await;

    for provider in role_providers(&root) {
        for (role, path) in role_paths(&project_id) {
            let id = provider.id();
            let label = format!("{role}-{id}");
            let (first, _) = start_fresh(&srv, &path, id).await;
            let (second, _) = start_fresh(&srv, &path, id).await;
            post_ok(&srv, &format!("/api/sessions/{first}/unarchive"), json!({})).await;
            let first_pids = answer_slowly(&srv, &root, &first, &format!("{label}-1")).await;
            let second_pids = answer_slowly(&srv, &root, &second, &format!("{label}-2")).await;
            assert_eq!(srv.active_turn_count(), 2, "{label}");

            start_fresh(&srv, &path, id).await;
            for sid in [&first, &second] {
                let snap = snapshot(&srv, sid).await;
                assert!(snap["session"]["archivedAt"].is_string(), "{label}");
                assert_eq!(turn_statuses(&snap), ["interrupted"], "{label}");
            }
            wait_exited(&first_pids, &label).await;
            wait_exited(&second_pids, &label).await;
            assert_eq!(srv.active_turn_count(), 0, "{label}");
        }
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn refused_start_fresh_keeps_the_running_answer() {
    let root = unique_temp_dir("fresh-refused");
    let srv = spawn_test_server(&root, None).await;
    let project_id = create_project(&srv, &root, "refused").await;

    for provider in role_providers(&root) {
        for (role, path) in role_paths(&project_id) {
            let id = provider.id();
            let label = format!("{role}-{id}");
            let (sid, _) = start_fresh(&srv, &path, id).await;
            let pids = answer_slowly(&srv, &root, &sid, &label).await;
            let toggle = format!("/api/providers/{id}");
            let (status, disabled) = http_req(
                srv.port(),
                Method::PATCH,
                &toggle,
                Some(json!({ "enabled": false })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{disabled}");

            let (status, refused) = post(&srv, &path, json!({ "provider": id })).await;
            assert_eq!(status, StatusCode::CONFLICT, "{label}: {refused}");
            assert_eq!(refused["error"]["code"], "provider_disabled", "{label}");
            let snap = snapshot(&srv, &sid).await;
            assert!(snap["session"]["archivedAt"].is_null(), "{label}");
            assert_eq!(turn_statuses(&snap), ["running"], "{label}");
            assert_eq!(srv.active_turn_count(), 1, "{label}");
            assert!(pids.iter().all(|pid| is_alive(pid)), "{label}");

            let (status, enabled) = http_req(
                srv.port(),
                Method::PATCH,
                &toggle,
                Some(json!({ "enabled": true })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{enabled}");
            start_fresh(&srv, &path, id).await;
            wait_exited(&pids, &label).await;
            assert_eq!(
                turn_statuses(&snapshot(&srv, &sid).await),
                ["interrupted"],
                "{label}"
            );
        }
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn starting_fresh_archives_only_while_it_holds_the_session() {
    let root = unique_temp_dir("fresh-lock");
    let srv = spawn_test_server(&root, None).await;
    let project_id = create_project(&srv, &root, "lock").await;
    let id = role_providers(&root)[0].id();
    let body = json!({ "provider": id });

    for (role, path) in role_paths(&project_id) {
        for is_client_gone in [false, true] {
            let label = format!("{role}-{is_client_gone}");
            let (sid, _) = start_fresh(&srv, &path, id).await;
            let pids = answer_slowly(&srv, &root, &sid, &label).await;
            let held = srv.hold_test_session_lock(&sid).await;
            let mut request = Box::pin(post(&srv, &path, body.clone()));
            assert!(
                tokio::time::timeout(Duration::from_millis(500), &mut request)
                    .await
                    .is_err(),
                "{label}: archived without holding the session"
            );
            let snap = snapshot(&srv, &sid).await;
            assert!(snap["session"]["archivedAt"].is_null(), "{label}");
            assert_eq!(turn_statuses(&snap), ["running"], "{label}");
            assert!(pids.iter().all(|pid| is_alive(pid)), "{label}");

            if is_client_gone {
                drop(request);
                tokio::time::sleep(Duration::from_millis(100)).await;
                drop(held);
            } else {
                drop(held);
                let (status, fresh) = request.await;
                assert_eq!(status, StatusCode::OK, "{label}: {fresh}");
                assert_eq!(fresh["archivedSessionId"], sid, "{label}");
            }
            wait_exited(&pids, &label).await;
            let settled = wait_settled(&srv, &sid).await;
            assert!(settled["session"]["archivedAt"].is_string(), "{label}");
            assert_eq!(turn_statuses(&settled), ["interrupted"], "{label}");
        }
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn starting_fresh_waits_for_a_role_session_opened_after_it_took_the_others() {
    let root = unique_temp_dir("fresh-late");
    let srv = spawn_test_server(&root, None).await;
    let project_id = create_project(&srv, &root, "late").await;

    for provider in role_providers(&root) {
        for (role, path) in role_paths(&project_id) {
            let id = provider.id();
            let label = format!("{role}-{id}");
            let (late, _) = start_fresh(&srv, &path, id).await;
            let (first, _) = start_fresh(&srv, &path, id).await;
            let first_pids = answer_slowly(&srv, &root, &first, &format!("{label}-1")).await;
            let held_first = srv.hold_test_session_lock(&first).await;
            let mut request = Box::pin(post(&srv, &path, json!({ "provider": id })));
            assert!(
                tokio::time::timeout(Duration::from_millis(500), &mut request)
                    .await
                    .is_err(),
                "{label}: archived without holding the first session"
            );

            post_ok(&srv, &format!("/api/sessions/{late}/unarchive"), json!({})).await;
            let late_pids = answer_slowly(&srv, &root, &late, &format!("{label}-2")).await;
            let held_late = srv.hold_test_session_lock(&late).await;
            drop(held_first);
            assert!(
                tokio::time::timeout(Duration::from_millis(500), &mut request)
                    .await
                    .is_err(),
                "{label}: archived without holding the late session"
            );
            for (sid, pids) in [(&first, &first_pids), (&late, &late_pids)] {
                let snap = snapshot(&srv, sid).await;
                assert!(snap["session"]["archivedAt"].is_null(), "{label}");
                assert_eq!(turn_statuses(&snap), ["running"], "{label}");
                assert!(pids.iter().all(|pid| is_alive(pid)), "{label}");
            }

            drop(held_late);
            let (status, fresh) = request.await;
            assert_eq!(status, StatusCode::OK, "{label}: {fresh}");
            for (sid, pids) in [(&first, &first_pids), (&late, &late_pids)] {
                let snap = snapshot(&srv, sid).await;
                assert!(snap["session"]["archivedAt"].is_string(), "{label}");
                assert_eq!(turn_statuses(&snap), ["interrupted"], "{label}");
                wait_exited(pids, &label).await;
            }
            assert_eq!(srv.active_turn_count(), 0, "{label}");
        }
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

fn seed_running_turn(db: &DeskDb, input: &Value, provider: &str) -> String {
    let (session, _) = db
        .create_session(input, UsageInitiatorKind::Unknown)
        .expect("seed session");
    db.append_session_turn_message(
        &session.id,
        "messages",
        &json!({ "text": "still answering" }),
        TurnOrigin::Host,
    )
    .expect("seed turn");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET provider = ?2 WHERE id = ?1",
            [session.id.as_str(), provider],
        )?;
        Ok(())
    })
    .expect("seed provider");
    assert_eq!(stored_turn_statuses(db, &session.id), ["running"]);
    session.id
}

#[tokio::test]
async fn archived_turns_end_whatever_provider_the_session_names() {
    let root = unique_temp_dir("archive-any-provider");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let srv = spawn_test_server(&root, None).await;
    let project_id = create_project(&srv, &root, "any").await;
    let db = open_db(&root);
    let known = role_providers(&root)[0].id();
    let cwd = repo_dir.display().to_string();

    for provider in SupportedProvider::ALL
        .into_iter()
        .map(|provider| provider.id())
        .chain(["acme-local"])
    {
        let sid = seed_running_turn(
            &db,
            &json!({ "provider": known, "cwd": cwd, "role": "agent" }),
            provider,
        );
        post_ok(&srv, &format!("/api/sessions/{sid}/archive"), json!({})).await;
        assert_eq!(
            stored_turn_statuses(&db, &sid),
            ["interrupted"],
            "{provider}"
        );

        for (role, path) in role_paths(&project_id) {
            let mut input = json!({ "provider": known, "cwd": cwd, "role": role });
            if role == "pm" {
                input["projectId"] = json!(project_id);
            }
            let sid = seed_running_turn(&db, &input, provider);
            start_fresh(&srv, &path, known).await;
            assert_eq!(
                stored_turn_statuses(&db, &sid),
                ["interrupted"],
                "{role} {provider}"
            );
        }
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

fn git(dir: &Path, args: &[&str]) {
    let status = af_desk_server::git_env::git_std_command()
        .args(args)
        .current_dir(dir)
        .status()
        .expect("run git");
    assert!(status.success(), "git {args:?}");
}

#[tokio::test]
async fn archiving_while_answering_keeps_the_desk_worktree() {
    let root = unique_temp_dir("archive-worktree");
    let srv = spawn_test_server(&root, None).await;
    let repo_dir = root.join("repo-worktree");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    git(&repo_dir, &["init", "-q", "-b", "main"]);
    git(&repo_dir, &["config", "user.name", "Test"]);
    git(&repo_dir, &["config", "user.email", "test@example.com"]);
    git(&repo_dir, &["commit", "--allow-empty", "-q", "-m", "init"]);
    let project_id = create_project(&srv, &root, "worktree").await;
    let db = open_db(&root);

    for provider in SupportedProvider::ALL {
        for (is_answering, status, reason) in [
            (true, "kept_changes", json!("active_session")),
            (false, "removed", Value::Null),
        ] {
            let id = provider.id();
            let label = format!("{id}-{is_answering}");
            let worktree = root.join(format!("wt-{label}"));
            git(
                &repo_dir,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &label,
                    worktree.to_str().expect("worktree path"),
                ],
            );
            let worktree = fs::canonicalize(&worktree).expect("canonical worktree");
            let path = worktree.display().to_string();
            let sid = af_desk_db::write::new_uuid();
            let metadata = fs::symlink_metadata(&worktree).expect("worktree metadata");
            db.create_derived_session_with_worktree(
                &json!({
                    "id": sid,
                    "projectId": project_id,
                    "provider": id,
                    "role": "agent",
                    "cwd": path,
                    "worktreePath": path
                }),
                None,
                None,
                UsageInitiatorKind::Unknown,
                &CreatedWorktree {
                    session_id: sid.clone(),
                    project_id: project_id.clone(),
                    path: path.clone(),
                    fingerprint: worktree_fingerprint(&worktree, &metadata)
                        .expect("worktree fingerprint"),
                },
            )
            .expect("desk worktree session");
            let running = if is_answering {
                Some(answer_slowly(&srv, &root, &sid, &label).await)
            } else {
                None
            };

            let archived = post_ok(&srv, &format!("/api/sessions/{sid}/archive"), json!({})).await;
            assert_eq!(
                archived["worktree"]["status"], status,
                "{label}: {archived}"
            );
            assert_eq!(
                archived["worktree"]["reason"], reason,
                "{label}: {archived}"
            );
            assert_eq!(worktree.exists(), is_answering, "{label}");
            if let Some(pids) = running {
                wait_exited(&pids, &label).await;
            }
        }
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn archiving_an_answering_automation_does_not_report_success() {
    let root = unique_temp_dir("archive-automation");
    let srv = spawn_test_server(&root, None).await;
    let project_id = create_project(&srv, &root, "automation").await;
    let db = open_db(&root);

    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let slow = SlowCli::install(&srv, &root, id);
        let automation = post_ok(
            &srv,
            "/api/automations",
            json!({
                "name": format!("Archived {id}"),
                "enabled": true,
                "workKey": format!("automation:archived-{id}"),
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "Do work", "provider": id },
                "target": { "projectId": project_id }
            }),
        )
        .await;
        let automation_id = automation["id"].as_str().expect("automation id");
        let started = post_ok(
            &srv,
            &format!("/api/automations/{automation_id}/run"),
            json!({ "projectId": project_id }),
        )
        .await;
        let run_id = started["run"]["id"].as_str().expect("run id");
        let sid = started["sessionId"].as_str().expect("run session");
        let pids = slow.wait_started().await;

        post_ok(&srv, &format!("/api/sessions/{sid}/archive"), json!({})).await;
        assert_eq!(stored_turn_statuses(&db, sid), ["interrupted"], "{id}");
        wait_exited(&pids, id).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let status = loop {
            let run = db.get_automation_run(run_id).expect("automation run");
            if !matches!(run.status.as_str(), "queued" | "running") {
                break run.status;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{id}: the archived automation run never ended"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(status, "cancelled", "{id}");
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn archived_work_session_and_queued_messages_refuse_sending() {
    let root = unique_temp_dir("archive-work-refuse");
    let srv = spawn_test_server(&root, None).await;
    let project_id = create_project(&srv, &root, "work-refuse").await;
    let db = open_db(&root);
    let provider = role_providers(&root)[0].id();
    let pm_path = format!("/api/orchestration/projects/{project_id}/pm/start-fresh");
    let (pm_sid, _) = start_fresh(&srv, &pm_path, provider).await;

    let plan_id = "plan-archived";
    let plan_sha = "sha-archived";
    let slice_id = "slice-archived-work";
    let task = |slice_id: &str, title: &str, index| NewPmWorkTask {
        slice: NewPmSwarmSlice {
            slice_id: slice_id.to_string(),
            project_id: project_id.clone(),
            mode: SliceMode::Plan,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: "[]".to_string(),
            plan_id: Some(plan_id.to_string()),
            plan_sha: Some(plan_sha.to_string()),
            authorized_estop_epoch: 0,
            request_id: plan_slice_request_id(plan_id, "work", index),
            pinned_provider: provider.to_string(),
            pinned_model: "model-x".to_string(),
            pinned_effort: None,
        },
        completion: WorkCompletion::HumanApproval,
        kind: Some("design".to_string()),
        title: Some(title.to_string()),
        depends_on: Vec::new(),
    };
    db.create_pm_work_plan(&PmWorkPlanInput {
        parent_session_id: &pm_sid,
        project_id: &project_id,
        plan_id,
        plan_sha,
        body_json: "{}",
        tasks: &[
            task(slice_id, "보관 작업", 0),
            task("slice-waiting-work", "대기 작업", 1),
        ],
    })
    .expect("create work plan");
    db.decide_pm_batch(&project_id, plan_id, plan_sha, true, |_, _| Ok(()))
        .expect("approve work plan");
    let work_sid = db
        .start_pm_work_session(slice_id, &[], "작업 시작")
        .expect("start work session")
        .session_id
        .expect("work session id");
    let work_row = db.get_session(&work_sid).expect("work session");
    assert_eq!(work_row.role, "worker");
    assert_eq!(work_row.purpose, WORK_SESSION_PURPOSE);

    for (sid, code, label) in [
        (&work_sid, "session_archived", "work"),
        (&pm_sid, "role_session_archived", "pm"),
    ] {
        db.enqueue_session_message(
            sid,
            &json!({ "text": "waiting before archive" }),
            Some("user"),
            None,
        )
        .expect("enqueue");
        post_ok(&srv, &format!("/api/sessions/{sid}/archive"), json!({})).await;
        assert_eq!(
            db.list_queued_messages(sid).expect("queue").len(),
            1,
            "{label}"
        );
        let sessions_before = session_count(&db);
        assert_sending_is_refused(&srv, sid, code, label).await;
        assert_eq!(session_count(&db), sessions_before, "{label}");
    }

    let cwd = root.join("repo-work-refuse").display().to_string();
    for prov in SupportedProvider::ALL {
        let id = prov.id();
        let (worker, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "worker",
                    "autonomy": "read_only",
                    "provider": id,
                    "cwd": cwd
                }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create read-only worker");
        let (queued, _) = db
            .enqueue_session_message(
                &worker.id,
                &json!({ "text": "waiting before archive" }),
                Some("user"),
                None,
            )
            .expect("enqueue worker");
        post_ok(
            &srv,
            &format!("/api/sessions/{}/archive", worker.id),
            json!({}),
        )
        .await;
        let sessions_before = session_count(&db);
        let (status, refused) = post(
            &srv,
            &format!("/api/sessions/{}/side-chat", worker.id),
            json!({ "question": "too late" }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{id} side-chat: {refused}");
        assert_eq!(
            refused["error"]["code"], "session_archived",
            "{id} side-chat"
        );
        let (status, refused) = post(
            &srv,
            &format!("/api/sessions/{}/queue/{}/send-now", worker.id, queued.id),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{id} send-now: {refused}");
        assert_eq!(
            refused["error"]["code"], "session_archived",
            "{id} send-now"
        );
        assert_eq!(session_count(&db), sessions_before, "{id}");
        assert_eq!(
            db.list_queued_messages(&worker.id).expect("queue").len(),
            1,
            "{id}"
        );
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}
