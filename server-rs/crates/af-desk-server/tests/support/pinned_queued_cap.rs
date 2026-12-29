use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::*;

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
const WAIT: Duration = Duration::from_secs(90);
const PERMISSIONS: [(&str, &str, &str); 2] = [
    ("third", "claude", "--dangerously-skip-permissions"),
    (
        "fourth",
        "codex",
        "--dangerously-bypass-approvals-and-sandbox",
    ),
];

struct Repo {
    h: SandboxHarness,
    af: PathBuf,
    state_root: PathBuf,
    path: PathBuf,
}

impl Repo {
    fn af(&self, args: &[&str]) -> String {
        let output = command_std_without_git_env(&self.af)
            .env_clear()
            .env("HOME", &self.h.home_dir)
            .env("TMPDIR", &self.h.root)
            .env("PATH", "/usr/bin:/bin")
            .env("AGENT_FLOW_STATE_ROOT", &self.state_root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&self.path)
            .stdin(Stdio::null())
            .args(args)
            .output()
            .expect("run pinned af");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{args:?}: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        stdout
    }

    fn board(&self) -> Value {
        serde_json::from_str(&self.af(&["status", "--board"])).expect("board")
    }

    fn card(&self, card: &str) -> Value {
        let key = format!("card:{card}");
        self.board()["cards"]
            .as_array()
            .expect("cards")
            .iter()
            .find(|found| found["key"] == key.as_str())
            .cloned()
            .unwrap_or_else(|| panic!("no card {key}"))
    }

    fn recorded(&self, card: &str) -> Vec<Value> {
        let ledger = self.path.join(".git/agent-flow/control.jsonl");
        fs::read_to_string(ledger)
            .expect("control ledger")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("ledger line"))
            .filter(|event| event["type"] == "start.requested")
            .map(|event| event["payload"].clone())
            .filter(|payload| payload["origin"] == format!("card:{card}").as_str())
            .collect()
    }

    async fn screen_start(&self, card: &str, provider: &str) {
        let (status, started) = self
            .h
            .request(
                Method::POST,
                "/api/af/start",
                Some(json!({
                    "project": self.path.display().to_string(),
                    "requestId": format!(
                        "01960000-0000-7000-8000-{:012x}",
                        NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)
                    ),
                    "card": card,
                    "provider": provider,
                    "composition": "bugfix",
                    "task": format!("work on {card}")
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{started}");
        assert!(!self.recorded(card).is_empty(), "{started}");
    }
}

#[tokio::test]
async fn desk_records_a_queued_start_again_when_the_cap_was_lowered() {
    let h = SandboxHarness::start("pinned-queued-cap").await;
    let (af, _, _) = verified_af(&h.root);
    run(&h, "git", &["init", "-q", "-b", "main"], 0);
    run(
        &h,
        "git",
        &[
            "-c",
            "user.name=cap",
            "-c",
            "user.email=cap@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
        0,
    );
    let state_root = h.home_dir.join(".local/state/agent-flow");
    fs::create_dir_all(&state_root).expect("create isolated state root");
    let (launcher, fake_log) = isolated_af_launcher(&h, &af, &state_root);
    fs::write(
        h.data_dir.join("tools.lock.json"),
        json!({"schema": 1, "af": {"path": launcher, "stateRoot": state_root}}).to_string(),
    )
    .unwrap();
    let path = h.repo_dir.canonicalize().unwrap();
    let repo = Repo {
        h,
        af,
        state_root,
        path,
    };
    repo.af(&["install"]);
    let (status, added) = repo
        .h
        .request(
            Method::POST,
            "/api/af/project-add",
            Some(json!({ "path": repo.path })),
        )
        .await;
    assert_eq!(
        (status, &added["code"]),
        (StatusCode::OK, &json!(0)),
        "{added}"
    );
    let (status, project) = repo
        .h
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({"id": "pinned-cap", "name": "Cap", "path": repo.path, "defaultBranch": "main"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let id = project["project"]["id"].as_str().expect("project id");
    let (status, patched) = repo
        .h
        .request(
            Method::PATCH,
            &format!("/api/projects/{id}"),
            Some(json!({ "autonomy": "full" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched}");

    repo.screen_start("first", "claude").await;
    repo.screen_start("second", "claude").await;
    repo.screen_start("lost", "claude").await;
    for (card, provider, _) in PERMISSIONS {
        repo.screen_start(card, provider).await;
    }
    let first_ids = PERMISSIONS.map(|(card, _, permission)| {
        let recorded = repo.recorded(card);
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        assert_eq!(recorded[0]["exec_args"], json!([permission]), "{card}");
        assert_eq!(repo.card(card)["run"], Value::Null, "{card} is queued");
        recorded[0]["request_id"].clone()
    });

    let lost = repo.recorded("lost")[0]["request_id"]
        .as_str()
        .expect("request id")
        .to_owned();
    repo.af(&["abort", "--request", &lost]);
    assert_eq!(repo.card("lost")["card_state"], "CANCELLED");
    assert_eq!(repo.card("lost")["request_id"], lost.as_str());
    let requests = repo.board()["requests"].clone();
    assert!(
        requests
            .as_array()
            .expect("requests")
            .iter()
            .any(
                |request| request["request_id"] == lost.as_str() && request["state"] == "cancelled"
            ),
        "{requests}"
    );

    let (status, patched) = repo
        .h
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({"autonomy": {"ownerCap": "supervised", "unattendedCap": "full"}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    for card in ["first", "second"] {
        let run = repo.card(card)["run"].as_str().expect("run").to_owned();
        repo.af(&["abort", "--run", &run]);
    }

    let deadline = Instant::now() + WAIT;
    while PERMISSIONS
        .iter()
        .any(|(card, _, _)| repo.card(card)["run"].is_null())
    {
        assert!(
            Instant::now() < deadline,
            "the queued starts did not run: {}",
            repo.board()
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    for ((card, _, _), first_id) in PERMISSIONS.iter().zip(first_ids) {
        let recorded = repo.recorded(card);
        let started = recorded.last().expect("recorded");
        assert!(
            started
                .get("exec_args")
                .is_none_or(|args| *args == json!([])),
            "{card}: {started}"
        );
        assert_ne!(started["request_id"], first_id, "{card}");
        assert_eq!(
            repo.card(card)["request_id"],
            started["request_id"],
            "{card}"
        );
    }
    assert_eq!(
        repo.recorded("lost").len(),
        1,
        "a cancelled start stays cancelled"
    );
    assert_eq!(repo.card("lost")["card_state"], "CANCELLED");
    repo.screen_start("lost", "claude").await;
    assert_eq!(repo.recorded("lost").len(), 2);
    assert_ne!(repo.card("lost")["card_state"], "CANCELLED");
    let fake_calls: Vec<String> = fs::read_to_string(&fake_log)
        .expect("read fake provider log")
        .lines()
        .map(str::to_owned)
        .collect();
    assert!(
        fake_calls.iter().all(|line| line.ends_with(" --version")),
        "unexpected non-version provider call: {fake_calls:?}"
    );
    println!("fake provider blocker invocations={}", fake_calls.len());
}
