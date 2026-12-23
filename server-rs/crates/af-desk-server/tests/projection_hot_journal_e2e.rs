use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use af_desk_db::ProjectionWriter;
use af_desk_db::rusqlite::{Connection, OpenFlags};
use af_desk_db::test_support::migrations_dir;
use af_desk_server::lock::DeskServerLock;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "common/af_board.rs"]
mod af_board;
use af_board::install_fake_af;

const TEST_TOKEN: &str = "hot-journal-token-0123456789abcdef";
const SYNTHETIC_PUBLISH_TOKEN: &str = "ghp_synthetic_hot_journal_0123456789";
const COMMITTED: &str = "proj-committed";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "af-hot-journal-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        for dir in ["data", "lock", "home", "cred", "repo", "state", "bin"] {
            fs::create_dir_all(root.join(dir)).expect("mkdir fixture");
        }
        let fixture = Self(fs::canonicalize(&root).expect("canonical fixture root"));
        write_private(&fixture.path("token"), &format!("{TEST_TOKEN}\n"));
        write_private(&fixture.path("cred/git"), SYNTHETIC_PUBLISH_TOKEN);
        fixture
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    fn db(&self) -> PathBuf {
        self.path("data/projection.db")
    }

    fn journal(&self) -> PathBuf {
        journal_of(&self.db())
    }

    fn command(&self, lock_dir: &str, credential: bool, extra: &[&str]) -> Command {
        let mut command = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        command
            .env_clear()
            .env("HOME", self.path("home"))
            .env("TMPDIR", std::env::temp_dir())
            .env("PATH", "/usr/bin:/bin")
            .env("AFDESK_NO_PATH_REFRESH", "1")
            .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
            .args(["--host", "127.0.0.1", "--port", "0"]);
        if credential {
            command.env("CODEDEN_GIT_CREDENTIAL_FILE", self.path("cred/git"));
        }
        let paths: [(&str, OsString); 3] = [
            ("--token-file", self.path("token").into()),
            ("--lock-home", self.path(lock_dir).into()),
            ("--data-dir", self.path("data").into()),
        ];
        for (flag, value) in paths {
            command.arg(flag).arg(value);
        }
        command.args(extra);
        command
    }

    fn start(&self, lock_dir: &str, credential: bool, extra: &[&str]) -> Result<Server, String> {
        let stderr = self.path(&format!("server-{}.stderr", uuid::Uuid::new_v4()));
        let mut child = self
            .command(lock_dir, credential, extra)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(File::create(&stderr).expect("stderr log")))
            .spawn()
            .expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("stdout pipe");
        let (line_tx, line_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let _ = line_tx.send(line);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        let mut server = Server {
            child,
            port: 0,
            stderr,
        };
        let line = line_rx
            .recv_timeout(Duration::from_secs(90))
            .expect("server printed neither a ready line nor EOF");
        if line.is_empty() {
            let _ = server.child.wait();
            return Err(server.stderr_text());
        }
        let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
        server.port = ready["port"].as_u64().expect("ready port") as u16;
        Ok(server)
    }

    fn seed_committed(&self) {
        let report = ProjectionWriter::for_data_dir(&self.path("data"))
            .apply_snapshot_value(&self.board(0))
            .expect("seed committed projection");
        assert!(report.is_complete(), "{report:?}");
    }

    fn board(&self, extra_runs: usize) -> Value {
        let mut projects = vec![project(COMMITTED, &self.path("repo"), 1, 0)];
        if extra_runs > 0 {
            projects.push(project("proj-huge", &self.path("repo"), extra_runs, 2048));
        }
        json!({
            "schema": "af-board/1",
            "state_root": self.path("state").display().to_string(),
            "global": { "hold": null, "roles": [] },
            "self": { "version": "0.1.0" },
            "projects": projects
        })
    }
}

fn project(id: &str, repo: &Path, runs: usize, padding: usize) -> Value {
    let runs: Vec<Value> = (0..runs)
        .map(|index| {
            json!({
                "run": format!("run-{index}"),
                "origin": format!("card:{index}"),
                "desired": "live",
                "card_state": "WORKING",
                "worktree": repo.display().to_string(),
                "note": "x".repeat(padding)
            })
        })
        .collect();
    json!({
        "id": id,
        "path": repo.display().to_string(),
        "kit": { "version": "1.0.0" },
        "board": {
            "schema": "af-board/1",
            "runs": runs,
            "requests": [],
            "cards": [],
            "prs": [],
            "roles": [],
            "scope": null,
            "control": { "hold": null },
            "project": { "id": id },
            "capacity": { "max_live_runs": 2, "counted": 1 }
        }
    })
}

struct Server {
    child: Child,
    port: u16,
    stderr: PathBuf,
}

impl Server {
    fn stderr_text(&self) -> String {
        fs::read_to_string(&self.stderr).unwrap_or_default()
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {TEST_TOKEN}"))
            .body(Full::new(Bytes::new()))
            .expect("build request");
        let response = sender.send_request(request).await.expect("send request");
        let status = response.status();
        let body = response
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        (
            status,
            serde_json::from_slice(&body).unwrap_or_else(|_| json!(body.len())),
        )
    }

    async fn assert_screens_show_only_the_committed_project(&self) {
        for path in ["/api/projects", "/api/snapshot", "/api/af/state"] {
            let (status, body) = self.get(path).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
        }
        let (_, state) = self.get("/api/af/state").await;
        let ids: Vec<&str> = state["projects"]
            .as_array()
            .expect("projects array")
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert_eq!(ids, [COMMITTED], "{state}");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
    }
}

fn write_private(path: &Path, content: &str) {
    fs::write(path, content).expect("write private file");
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("chmod private file");
}

fn journal_of(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_os_string();
    name.push("-journal");
    PathBuf::from(name)
}

fn read_only(db: &Path) -> Connection {
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open read-only")
}

fn assert_hot(db: &Path) {
    let error = read_only(db)
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect_err("a hot journal must block read-only readers");
    assert!(error.to_string().contains("readonly"), "{error}");
}

fn begin_spilled_write(db: &Path) -> Connection {
    let writer = Connection::open(db).expect("open writer");
    writer
        .execute_batch(
            "PRAGMA cache_size = 1;
             BEGIN IMMEDIATE;
             UPDATE projects SET path = '/half-written';",
        )
        .expect("begin write");
    for index in 0..400 {
        writer
            .execute(
                "INSERT INTO meta (k, v) VALUES (?1, ?2)",
                [format!("torn-{index}"), "x".repeat(2000)],
            )
            .expect("write torn row");
    }
    writer
}

fn leave_hot_journal(db: &Path) {
    let committed = fs::read(db).expect("committed bytes");
    let writer = begin_spilled_write(db);
    let torn_db = fs::read(db).expect("torn db bytes");
    let torn_journal = fs::read(journal_of(db)).expect("torn journal bytes");
    writer.execute_batch("ROLLBACK;").expect("rollback");
    drop(writer);
    assert_ne!(torn_db, committed, "pages must have reached the database");
    fs::write(db, torn_db).expect("restore torn db");
    fs::write(journal_of(db), torn_journal).expect("restore torn journal");
    assert_hot(db);
}

fn dump(db: &Path, tables: &[&str]) -> Vec<String> {
    let conn = read_only(db);
    let mut rows = Vec::new();
    for table in tables {
        let sql = match *table {
            "projects" => "SELECT id || '|' || path FROM projects ORDER BY id",
            "runs" => {
                "SELECT project || '|' || run || '|' || row_json FROM runs ORDER BY project, run"
            }
            "meta" => "SELECT k || '|' || v FROM meta ORDER BY k",
            other => panic!("unknown table {other}"),
        };
        let mut statement = conn.prepare(sql).expect("prepare dump");
        let values = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query dump");
        for value in values {
            rows.push(value.expect("dump row"));
        }
    }
    rows
}

fn backdate(path: &Path) {
    OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open for mtime")
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .expect("set mtime");
}

fn stamp(path: &Path) -> (Vec<u8>, SystemTime) {
    let modified = fs::metadata(path)
        .and_then(|meta| meta.modified())
        .expect("mtime");
    (fs::read(path).expect("file bytes"), modified)
}

#[tokio::test]
async fn hot_journal_is_rolled_back_before_screens_read() {
    let fixture = Fixture::new("screens");
    fixture.seed_committed();
    let committed = dump(&fixture.db(), &["projects", "runs", "meta"]);
    leave_hot_journal(&fixture.db());

    let server = fixture.start("lock", false, &[]).expect("server starts");

    server
        .assert_screens_show_only_the_committed_project()
        .await;
    assert!(!fixture.journal().exists());
    assert_eq!(
        dump(&fixture.db(), &["projects", "runs", "meta"]),
        committed
    );
}

#[tokio::test]
async fn publish_credential_server_starts_over_a_hot_journal() {
    let fixture = Fixture::new("credential");
    fixture.seed_committed();
    let committed = dump(&fixture.db(), &["projects", "runs", "meta"]);
    leave_hot_journal(&fixture.db());

    let server = fixture
        .start("lock", true, &[])
        .expect("publish credential server starts over a hot journal");

    server
        .assert_screens_show_only_the_committed_project()
        .await;
    assert_eq!(
        dump(&fixture.db(), &["projects", "runs", "meta"]),
        committed
    );
}

#[tokio::test]
async fn publish_credential_server_killed_mid_write_starts_again() {
    let fixture = Fixture::new("killed");
    let board_file = fixture.path("board.json");
    let trigger = fixture.path("watch-trigger");
    fs::write(&board_file, fixture.board(0).to_string()).expect("write board");
    let install = || {
        install_fake_af(
            &fixture.path("bin"),
            &fixture.path("data"),
            &fixture.path("state"),
            &board_file,
            Some(&trigger),
        )
    };
    install();

    let mut server = fixture.start("lock", true, &[]).expect("first start");
    let committed = dump(&fixture.db(), &["projects", "runs"]);
    let committed_len = fs::metadata(fixture.db()).expect("db meta").len();

    let staged = fixture.path("board.next");
    fs::write(&staged, fixture.board(4000).to_string()).expect("write huge board");
    fs::rename(&staged, &board_file).expect("publish huge board");
    fs::write(&trigger, "{\"watch_seq\":1}\n").expect("trigger refresh");
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let spilled =
            fs::metadata(fixture.db()).is_ok_and(|meta| meta.len() > committed_len + 512 * 1024);
        let journaled = fs::read(fixture.journal())
            .is_ok_and(|journal| journal.first().is_some_and(|byte| *byte != 0));
        if spilled && journaled {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "server never wrote the huge board: {}",
            server.stderr_text()
        );
        std::thread::sleep(Duration::from_micros(200));
    }
    server.kill();
    assert_hot(&fixture.db());
    let crashed_db = fs::read(fixture.db()).expect("crashed db");
    let crashed_journal = fs::read(fixture.journal()).expect("crashed journal");

    fs::remove_file(fixture.path("data/tools.lock.json")).expect("remove af");
    let mut offline = fixture
        .start("lock", true, &[])
        .expect("publish credential server starts again after being killed mid-write");
    offline
        .assert_screens_show_only_the_committed_project()
        .await;
    assert_eq!(dump(&fixture.db(), &["projects", "runs"]), committed);
    offline.kill();

    fs::write(fixture.db(), crashed_db).expect("restore crashed db");
    fs::write(fixture.journal(), crashed_journal).expect("restore crashed journal");
    assert_hot(&fixture.db());
    fs::write(&board_file, fixture.board(0).to_string()).expect("restore board");
    install();
    let online = fixture
        .start("lock", true, &[])
        .expect("publish credential server with af starts over the crash state");
    online
        .assert_screens_show_only_the_committed_project()
        .await;
}

#[test]
fn held_server_lock_keeps_the_hot_journal_untouched() {
    let fixture = Fixture::new("locked");
    fixture.seed_committed();
    leave_hot_journal(&fixture.db());
    backdate(&fixture.db());
    backdate(&fixture.journal());
    let before = (stamp(&fixture.db()), stamp(&fixture.journal()));
    let _owner = DeskServerLock::acquire(&fixture.path("lock")).expect("hold server lock");

    let error = fixture
        .start("lock", false, &[])
        .err()
        .expect("a second server must not start");

    assert!(error.contains("already held"), "{error}");
    assert_eq!((stamp(&fixture.db()), stamp(&fixture.journal())), before);
}

#[tokio::test]
async fn write_in_progress_under_another_lock_home_is_not_disturbed() {
    let fixture = Fixture::new("writer");
    fixture.seed_committed();
    let writer = begin_spilled_write(&fixture.db());
    let modified = || {
        (
            fs::metadata(fixture.db()).expect("db meta").modified().ok(),
            fs::metadata(fixture.journal())
                .expect("journal meta")
                .modified()
                .ok(),
        )
    };
    let before = modified();

    let server = fixture.start("lock", false, &[]).expect("server starts");

    assert_eq!(modified(), before);
    writer.execute_batch("COMMIT;").expect("writer commits");
    drop(writer);
    assert_eq!(
        dump(&fixture.db(), &["projects"]),
        ["proj-committed|/half-written"]
    );
    drop(server);
}

#[tokio::test]
async fn boot_without_a_journal_leaves_database_bytes_and_mtime_untouched() {
    let fixture = Fixture::new("clean");
    fixture.seed_committed();
    backdate(&fixture.db());
    let before = stamp(&fixture.db());

    let server = fixture.start("lock", true, &[]).expect("server starts");
    server
        .assert_screens_show_only_the_committed_project()
        .await;
    drop(server);

    assert_eq!(stamp(&fixture.db()), before);
    assert!(!fixture.journal().exists());
}

#[test]
fn boot_without_a_journal_leaves_leftover_wal_and_database_untouched() {
    let fixture = Fixture::new("no-journal");
    fixture.seed_committed();
    let wal = fixture.path("data/projection.db-wal");
    let legacy = Connection::open(fixture.db()).expect("open legacy writer");
    legacy
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA wal_autocheckpoint = 0;
             INSERT INTO meta (k, v) VALUES ('wal-only', 'frame');",
        )
        .expect("write wal frame");
    let db_bytes = fs::read(fixture.db()).expect("db bytes");
    let wal_bytes = fs::read(&wal).expect("wal bytes");
    drop(legacy);
    fs::write(fixture.db(), db_bytes).expect("restore db");
    fs::write(&wal, wal_bytes).expect("restore wal");
    backdate(&fixture.db());
    let before = (stamp(&fixture.db()), fs::read(&wal).expect("wal bytes"));

    let server = fixture.start("lock", false, &[]).expect("server starts");
    drop(server);

    assert_eq!(
        (stamp(&fixture.db()), fs::read(&wal).expect("wal bytes")),
        before
    );
    assert!(!fixture.journal().exists());
}

#[test]
fn missing_database_is_not_created() {
    let fixture = Fixture::new("missing");
    fs::write(fixture.journal(), b"stray journal").expect("stray journal");

    let server = fixture.start("lock", false, &[]).expect("server starts");
    drop(server);

    assert!(!fixture.db().exists());
    assert_eq!(
        fs::read(fixture.journal()).expect("journal"),
        b"stray journal"
    );
}

#[test]
fn symlinked_database_and_its_target_are_left_alone() {
    let fixture = Fixture::new("symlink");
    fixture.seed_committed();
    fs::create_dir_all(fixture.path("elsewhere")).expect("mkdir target");
    let target = fixture.path("elsewhere/real.db");
    fs::rename(fixture.db(), &target).expect("move database");
    leave_hot_journal(&target);
    symlink(&target, fixture.db()).expect("symlink database");
    fs::copy(journal_of(&target), fixture.journal()).expect("journal next to the link");
    let paths = [target.clone(), journal_of(&target), fixture.journal()];
    paths.iter().for_each(|path| backdate(path));
    let before: Vec<_> = paths.iter().map(|path| stamp(path)).collect();

    let server = fixture.start("lock", false, &[]).expect("server starts");
    drop(server);

    let after: Vec<_> = paths.iter().map(|path| stamp(path)).collect();
    assert_eq!(after, before);
    assert!(
        fs::symlink_metadata(fixture.db())
            .expect("link meta")
            .is_symlink()
    );
}

#[test]
fn file_that_is_not_sqlite_is_left_alone() {
    let fixture = Fixture::new("corrupt");
    fixture.seed_committed();
    leave_hot_journal(&fixture.db());
    fs::write(fixture.db(), vec![b'?'; 8192]).expect("corrupt db");
    backdate(&fixture.db());
    backdate(&fixture.journal());
    let before = (stamp(&fixture.db()), stamp(&fixture.journal()));

    let server = fixture.start("lock", false, &[]).expect("server starts");
    drop(server);

    assert_eq!((stamp(&fixture.db()), stamp(&fixture.journal())), before);
}

#[test]
fn read_only_database_is_left_alone_and_reported() {
    let fixture = Fixture::new("read-only");
    fixture.seed_committed();
    leave_hot_journal(&fixture.db());
    backdate(&fixture.db());
    backdate(&fixture.journal());
    fs::set_permissions(fixture.db(), fs::Permissions::from_mode(0o400)).expect("chmod db");
    let before = (stamp(&fixture.db()), stamp(&fixture.journal()));

    let server = fixture.start("lock", false, &[]).expect("server starts");
    let stderr = server.stderr_text();
    drop(server);

    assert_eq!((stamp(&fixture.db()), stamp(&fixture.journal())), before);
    assert!(
        stderr.contains("Projection database recovery warning"),
        "{stderr}"
    );
}

#[test]
fn boot_hold_and_comparison_runs_leave_the_hot_journal_untouched() {
    for label in ["boot-hold", "comparison"] {
        let fixture = Fixture::new(label);
        fixture.seed_committed();
        leave_hot_journal(&fixture.db());
        backdate(&fixture.db());
        backdate(&fixture.journal());
        let before = (stamp(&fixture.db()), stamp(&fixture.journal()));
        let mode_file = fixture.path("mode");
        fs::write(&mode_file, "boot-hold\n").expect("write host mode");
        let mode_file = mode_file.display().to_string();
        let boot_hold = ["--headless-host", "--host-mode-file", mode_file.as_str()];
        let comparison = ["--legacy-upstream", "http://127.0.0.1:9"];
        let extra: &[&str] = if label == "boot-hold" {
            &boot_hold
        } else {
            &comparison
        };

        let server = fixture.start("lock", false, extra).expect("server starts");
        drop(server);

        assert_eq!(
            (stamp(&fixture.db()), stamp(&fixture.journal())),
            before,
            "{label}"
        );
    }
}
