use std::cell::RefCell;
use std::fs;
use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use af_leader_mcp::config::LeaderBridgeConfig;
use af_leader_mcp::guards::build_pr_merge_args;
use af_leader_mcp::tools::LeaderBridgeState;
use af_leader_mcp::transport::{MAX_STDIO_LINE_BYTES, dispatch_request, serve_stdio};
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_tag(prefix: &str) -> String {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{}-{n}", std::process::id())
}

struct TempCleanup {
    paths: Vec<PathBuf>,
}

impl TempCleanup {
    fn new() -> Self {
        Self { paths: Vec::new() }
    }
    fn track(&mut self, path: PathBuf) {
        self.paths.push(path);
    }
}

impl Drop for TempCleanup {
    fn drop(&mut self) {
        for p in self.paths.iter().rev() {
            let _ = fs::remove_dir_all(p);
            let _ = fs::remove_file(p);
        }
    }
}

fn write_exec_script(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    let mut perms = fs::metadata(path).expect("script meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod script");
}

fn init_temp_git_repo(repo_dir: &Path) {
    fs::create_dir_all(repo_dir).expect("mkdir repo");
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo_dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.name", "Test Bot"]);
    run(&["config", "user.email", "test-bot@example.invalid"]);
    fs::write(repo_dir.join("README.md"), "hello\n").expect("write readme");
    run(&["add", "README.md"]);
    run(&["commit", "-m", "init"]);
}

struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
}

impl McpClient {
    fn spawn(herdr_bin: &Path, gh_bin: &Path, extra_env: &[(&str, &str)]) -> Self {
        let bin = env!("CARGO_BIN_EXE_af-leader-mcp");
        let mut cmd = Command::new(bin);
        cmd.env("AF_LEADER_HERDR_BIN", herdr_bin)
            .env("AF_LEADER_GH_BIN", gh_bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("spawn af-leader-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        }
    }

    fn send_notification(&mut self, method: &str, params: Value) {
        let req = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        writeln!(self.stdin, "{}", serde_json::to_string(&req).unwrap()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(self.stdin, "{}", serde_json::to_string(&req).unwrap()).unwrap();
        self.stdin.flush().unwrap();

        let mut resp_line = String::new();
        let n = self.stdout.read_line(&mut resp_line).expect("read resp");
        assert!(n > 0, "unexpected EOF waiting for {method}");
        let parsed: Value = serde_json::from_str(&resp_line).expect("parse json-rpc resp");
        assert_eq!(parsed.get("id").and_then(Value::as_i64), Some(id));
        parsed
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> (bool, Value) {
        let resp = self.rpc(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        let result = resp.get("result").expect("tools/call result");
        let is_error = result.get("isError").and_then(Value::as_bool).unwrap();
        let structured = result
            .get("structuredContent")
            .cloned()
            .unwrap_or(Value::Null);
        (is_error, structured)
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fake_herdr_script(
    log_path: &Path,
    cwd_file: &Path,
    fg_file: &Path,
    fail_pane_file: &Path,
    bad_pane_split_file: &Path,
    secret_ghp: &str,
    secret_sk: &str,
) -> String {
    format!(
        r#"#!/bin/sh
set -eu
printf 'HERDR_ENV:%s|%s|%s|%s|%s\n' "${{GH_TOKEN:-UNSET}}" "${{GITHUB_TOKEN:-UNSET}}" "${{AF_TEST_SECRET:-UNSET}}" "${{GIT_DIR:-UNSET}}" "${{GIT_WORK_TREE:-UNSET}}" >> "{log}"
printf 'HERDR_CALL:%s\n' "$*" >> "{log}"
case "${{1:-}}" in
  pane)
    case "${{2:-}}" in
      split)
        if [ -f "{bad_split}" ]; then
          printf '{{"id":"cli:pane:split","result":{{"pane":{{"pane_id":"--bad-flag","cwd":"/tmp"}}}}}}\n'
          exit 0
        fi
        cwd=""
        shift 2
        while [ "$#" -gt 0 ]; do
          case "$1" in
            --cwd) cwd="$2"; shift 2 ;;
            --direction|--pane|--ratio|--env|--right-click) shift 2 ;;
            *) shift ;;
          esac
        done
        printf '%s' "$cwd" > "{cwd_file}"
        printf '{{"id":"cli:pane:split","result":{{"pane":{{"pane_id":"w99:p1","cwd":"%s"}}}}}}\n' "$cwd"
        ;;
      get)
        if [ -f "{fail_pane}" ]; then
          printf '{{"error":{{"code":"pane_gone"}}}}\n' >&2
          exit 1
        fi
        pane_id="${{3:-}}"
        if [ "$pane_id" = "w99:p1" ] && [ -f "{cwd_file}" ]; then
          cwd="$(cat "{cwd_file}")"
          if [ -f "{fg_file}" ]; then
            fg="$(cat "{fg_file}")"
            printf '{{"id":"cli:pane:get","result":{{"pane":{{"pane_id":"w99:p1","cwd":"%s","foreground_cwd":"%s"}}}}}}\n' "$cwd" "$fg"
          else
            printf '{{"id":"cli:pane:get","result":{{"pane":{{"pane_id":"w99:p1","cwd":"%s"}}}}}}\n' "$cwd"
          fi
        else
          printf '{{"error":{{"code":"not_found"}}}}\n' >&2
          exit 1
        fi
        ;;
      *) exit 1 ;;
    esac
    ;;
  agent)
    case "${{2:-}}" in
      start)
        printf '{{"id":"cli:agent:start","result":{{"ok":true}}}}\n'
        ;;
      get)
        target="${{3:-}}"
        if [ "$target" = "bad-json" ]; then
          printf 'not-valid-json\n'
          exit 0
        fi
        if [ "$target" = "worker-a" ] || [ "$target" = "w99:p1" ]; then
          if [ -f "{cwd_file}" ]; then
            cwd="$(cat "{cwd_file}")"
            printf '{{"id":"cli:agent:get","result":{{"agent":{{"name":"worker-a","pane_id":"w99:p1","cwd":"%s","agent_status":"idle"}}}}}}\n' "$cwd"
            exit 0
          fi
        fi
        printf '{{"error":{{"code":"not_found"}}}}\n' >&2
        exit 1
        ;;
      prompt)
        printf 'prompt accepted\n'
        ;;
      read)
        printf 'worker output line 1\n'
        printf 'token=%s\n' "{secret_ghp}"
        printf 'api_key=%s\n' "{secret_sk}"
        ;;
      *) exit 1 ;;
    esac
    ;;
  *) exit 1 ;;
esac
"#,
        log = log_path.display(),
        cwd_file = cwd_file.display(),
        fg_file = fg_file.display(),
        fail_pane = fail_pane_file.display(),
        bad_split = bad_pane_split_file.display(),
        secret_ghp = secret_ghp,
        secret_sk = secret_sk,
    )
}

fn fake_gh_script(
    log_path: &Path,
    state_file: &Path,
    sha_file: &Path,
    body_file: &Path,
    secret_ghp: &str,
    secret_bearer: &str,
) -> String {
    format!(
        r#"#!/bin/sh
set -eu
printf 'GH_ENV:%s|%s|%s|%s\n' "${{GH_TOKEN:-UNSET}}" "${{GITHUB_TOKEN:-UNSET}}" "${{AF_TEST_SECRET:-UNSET}}" "${{GH_PROMPT_DISABLED:-UNSET}}" >> "{log}"
printf 'GH_CALL:%s\n' "$*" >> "{log}"
if [ "${{1:-}}" = "pr" ] && [ "${{2:-}}" = "view" ]; then
  state="$(cat "{state_file}")"
  sha="$(cat "{sha_file}")"
  if [ -f "{body_file}" ]; then
    body="$(cat "{body_file}")"
  else
    body="PR body secret {secret_ghp}"
  fi
  printf '{{"number":42,"url":"https://example.invalid/org/repo/pull/42","title":"Test PR","state":"%s","headRefOid":"%s","headRefName":"feat/bridge","baseRefName":"main","mergeable":"MERGEABLE","isDraft":false,"author":{{"login":"bot"}},"body":"%s","additions":3,"deletions":1,"changedFiles":1}}\n' "$state" "$sha" "$body"
elif [ "${{1:-}}" = "pr" ] && [ "${{2:-}}" = "diff" ]; then
  printf 'diff --git a/README.md b/README.md\n+Authorization: %s\n' "{secret_bearer}"
elif [ "${{1:-}}" = "pr" ] && [ "${{2:-}}" = "merge" ]; then
  printf 'Merged PR #42\n'
else
  exit 1
fi
"#,
        log = log_path.display(),
        state_file = state_file.display(),
        sha_file = sha_file.display(),
        body_file = body_file.display(),
        secret_ghp = secret_ghp,
        secret_bearer = secret_bearer,
    )
}

#[test]
fn stdio_mcp_end_to_end_all_seven_verbs_and_negative_guards() {
    let mut cleanup = TempCleanup::new();
    let tag = unique_tag("bridge-e2e");
    let harness_dir = PathBuf::from("/tmp").join(format!("{tag}-harness"));
    let main_repo = PathBuf::from("/tmp").join(format!("{tag}-main"));
    let non_linked_in_tmp_af = PathBuf::from("/tmp").join(format!("af-{tag}-nonlinked"));
    let wt_target = PathBuf::from("/tmp").join(format!("af-{tag}-wt"));
    let plain_tmp_af = PathBuf::from("/tmp").join(format!("af-{tag}-plain"));
    let outside_secret_target = PathBuf::from("/tmp").join(format!("{tag}-outside-secret.txt"));
    let handover_sub = format!("{tag}-handover");
    let handover_root_dir = PathBuf::from("/tmp/af-handover").join(&handover_sub);

    cleanup.track(harness_dir.clone());
    cleanup.track(main_repo.clone());
    cleanup.track(non_linked_in_tmp_af.clone());
    cleanup.track(wt_target.clone());
    cleanup.track(plain_tmp_af.clone());
    cleanup.track(outside_secret_target.clone());
    cleanup.track(handover_root_dir.clone());

    fs::create_dir_all(&harness_dir).unwrap();
    fs::create_dir_all(&plain_tmp_af).unwrap();
    init_temp_git_repo(&main_repo);
    init_temp_git_repo(&non_linked_in_tmp_af);
    fs::write(&outside_secret_target, "OUTSIDE_INTACT").unwrap();

    let secret_ghp = concat!("ghp_", "TestToken9876543210abcdef123456");
    let secret_sk = concat!("sk-", "proj-TestSecretKey9876543210abcdef");
    let secret_bearer = concat!("Bearer ", "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig123");

    let herdr_log = harness_dir.join("herdr.log");
    let herdr_cwd = harness_dir.join("herdr-cwd.txt");
    let herdr_fg = harness_dir.join("herdr-fg.txt");
    let herdr_fail_pane = harness_dir.join("herdr-fail-pane");
    let herdr_bad_split = harness_dir.join("herdr-bad-split");
    let gh_log = harness_dir.join("gh.log");
    let gh_state = harness_dir.join("pr-state.txt");
    let gh_sha = harness_dir.join("pr-sha.txt");
    let gh_body = harness_dir.join("pr-body.txt");

    let sha_good = "1111111111222222222233333333334444444444";
    let sha_wrong = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    fs::write(&gh_state, "OPEN").unwrap();
    fs::write(&gh_sha, sha_good).unwrap();

    let fake_herdr = harness_dir.join("fake-herdr.sh");
    let fake_gh = harness_dir.join("fake-gh.sh");
    write_exec_script(
        &fake_herdr,
        &fake_herdr_script(
            &herdr_log,
            &herdr_cwd,
            &herdr_fg,
            &herdr_fail_pane,
            &herdr_bad_split,
            secret_ghp,
            secret_sk,
        ),
    );
    write_exec_script(
        &fake_gh,
        &fake_gh_script(
            &gh_log,
            &gh_state,
            &gh_sha,
            &gh_body,
            secret_ghp,
            secret_bearer,
        ),
    );

    let host_gh_token = concat!("ghp_", "HostAmbientTokenShouldNotLeak12345");
    let mut client = McpClient::spawn(
        &fake_herdr,
        &fake_gh,
        &[
            ("GH_TOKEN", host_gh_token),
            ("GITHUB_TOKEN", host_gh_token),
            ("AF_TEST_SECRET", "top-secret-host-env"),
        ],
    );

    let init = client.rpc(
        "initialize",
        json!({ "protocolVersion": "2025-11-25", "clientInfo": { "name": "test", "version": "1.0" } }),
    );
    assert_eq!(
        init.pointer("/result/serverInfo/name").unwrap(),
        "af-leader-mcp"
    );
    client.send_notification("notifications/initialized", json!({}));

    let tools = client.rpc("tools/list", json!({}));
    let list = tools.pointer("/result/tools").unwrap().as_array().unwrap();
    assert_eq!(list.len(), 7);
    for t in list {
        assert!(t.get("annotations").is_some());
    }

    let (is_err, wt_res) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo.to_string_lossy(),
            "worktree_path": wt_target.to_string_lossy(),
            "branch": format!("feat/{tag}"),
        }),
    );
    assert!(!is_err, "worktree_create failed: {wt_res}");
    let created_wt = wt_res
        .get("worktree_path")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();

    let mut spoof_env = McpClient::spawn(
        &fake_herdr,
        &fake_gh,
        &[
            ("GIT_DIR", &format!("{created_wt}/.git")),
            ("GIT_WORK_TREE", &created_wt),
            ("GIT_COMMON_DIR", &format!("{}/.git", main_repo.display())),
            ("GH_TOKEN", host_gh_token),
        ],
    );
    let (is_err, spoof_start) = spoof_env.call_tool(
        "bridge_worker_start",
        json!({
            "name": "spoof",
            "kind": "claude",
            "cwd": non_linked_in_tmp_af.to_string_lossy(),
        }),
    );
    assert!(is_err);
    assert_eq!(
        spoof_start.pointer("/error/code").unwrap(),
        "cwd_not_linked_worktree"
    );
    drop(spoof_env);

    let (is_err, start_res) = client.call_tool(
        "bridge_worker_start",
        json!({
            "name": "worker-a",
            "kind": "claude",
            "cwd": &created_wt,
            "prompt": "- Fix --wait",
        }),
    );
    assert!(!is_err, "worker_start failed: {start_res}");
    assert_eq!(start_res.get("pane_id").unwrap(), "w99:p1");
    assert_eq!(start_res.get("prompt_sent").unwrap(), true);

    let (is_err, prompt_res) = client.call_tool(
        "bridge_worker_prompt",
        json!({
            "target": "worker-a",
            "prompt": "--timeout 0",
            "wait": true,
            "timeout_ms": 5000,
        }),
    );
    assert!(!is_err, "worker_prompt failed: {prompt_res}");

    let herdr_calls = fs::read_to_string(&herdr_log).unwrap();
    assert!(herdr_calls.contains("HERDR_CALL:agent prompt -- w99:p1 - Fix --wait"));
    assert!(
        herdr_calls.contains("HERDR_CALL:agent prompt --wait --timeout 5000 -- w99:p1 --timeout 0")
    );
    assert!(herdr_calls.contains("HERDR_ENV:UNSET|UNSET|UNSET|UNSET|UNSET"));
    assert!(!herdr_calls.contains(host_gh_token));

    let (is_err, read_res) = client.call_tool(
        "bridge_worker_read",
        json!({ "target": "worker-a", "lines": 50, "source": "recent-unwrapped" }),
    );
    assert!(!is_err, "worker_read failed: {read_res}");
    let out_txt = read_res.get("output").unwrap().as_str().unwrap();
    assert!(!out_txt.contains(secret_ghp));
    assert!(!out_txt.contains(secret_sk));

    let clean_md =
        "## Notes\n```json\n{\"status\":\"ok\",\"count\":2}\n```\nTrailing prose after JSON.\n";
    let (is_err, clean_hw) = client.call_tool(
        "bridge_handover_write",
        json!({ "path": format!("{handover_sub}/clean.md"), "content": clean_md }),
    );
    assert!(!is_err, "clean handover failed: {clean_hw}");
    assert_eq!(clean_hw.get("redacted").unwrap(), false);
    assert_eq!(
        fs::read_to_string(handover_root_dir.join("clean.md")).unwrap(),
        clean_md
    );

    let (is_err, hw_res) = client.call_tool(
        "bridge_handover_write",
        json!({
            "path": format!("{handover_sub}/summary.md"),
            "content": format!("Result:\nsecret={secret_ghp}\nkey={secret_sk}\n"),
        }),
    );
    assert!(!is_err, "handover_write failed: {hw_res}");
    assert_eq!(hw_res.get("redacted").unwrap(), true);
    let written = fs::read_to_string(handover_root_dir.join("summary.md")).unwrap();
    assert!(!written.contains(secret_ghp));
    assert!(!written.contains(secret_sk));

    let (is_err, pr_view) = client.call_tool(
        "bridge_pr_read",
        json!({ "pr": 42, "repo": "org/repo", "mode": "view" }),
    );
    assert!(!is_err, "pr_read view failed: {pr_view}");
    let pr_s = serde_json::to_string(&pr_view).unwrap();
    assert!(!pr_s.contains(secret_ghp));
    assert!(!pr_s.contains(host_gh_token));

    let long_body = format!("{}_END_{}", "A".repeat(2500), secret_ghp);
    fs::write(&gh_body, &long_body).unwrap();
    let (is_err, pr_trunc) = client.call_tool(
        "bridge_pr_read",
        json!({ "pr": 42, "repo": "org/repo", "mode": "view", "max_bytes": 1024 }),
    );
    assert!(!is_err, "large pr_read failed: {pr_trunc}");
    assert_eq!(pr_trunc.get("truncated").unwrap(), true);
    let trunc_body = pr_trunc.pointer("/pr/body").unwrap().as_str().unwrap();
    assert!(trunc_body.len() <= 512);
    assert!(
        !serde_json::to_string(&pr_trunc)
            .unwrap()
            .contains(secret_ghp)
    );
    let _ = fs::remove_file(&gh_body);

    let (is_err, pr_diff) = client.call_tool(
        "bridge_pr_read",
        json!({ "pr": 42, "repo": "org/repo", "mode": "diff" }),
    );
    assert!(!is_err, "pr_read diff failed: {pr_diff}");
    assert!(
        !pr_diff
            .get("diff")
            .unwrap()
            .as_str()
            .unwrap()
            .contains(secret_bearer)
    );

    let (is_err, merge_ok) = client.call_tool(
        "bridge_pr_merge",
        json!({
            "pr": "feat/bridge",
            "repo": "org/repo",
            "approved_head_sha": sha_good,
            "approval_ref": "approved-test",
        }),
    );
    assert!(!is_err, "pr_merge failed: {merge_ok}");
    assert_eq!(merge_ok.get("merged").unwrap(), true);
    assert_eq!(merge_ok.get("pr").unwrap(), "42");

    let gh_calls = fs::read_to_string(&gh_log).unwrap();
    assert!(gh_calls.contains(&format!(
        "GH_CALL:pr merge 42 --repo org/repo --merge --match-head-commit {sha_good}"
    )));
    assert!(gh_calls.contains("GH_ENV:UNSET|UNSET|UNSET|1"));
    assert!(!gh_calls.contains("--admin"));
    assert!(!gh_calls.contains("--delete-branch"));

    for bad_arg in [
        "-C/tmp",
        "-C",
        "--cd=/tmp",
        "--add-dir",
        "--cwd=/",
        "--dir",
        "--worktree",
        "-w",
    ] {
        let (is_err, arg_res) = client.call_tool(
            "bridge_worker_start",
            json!({
                "name": "worker-bad",
                "kind": "claude",
                "cwd": &created_wt,
                "agent_args": [bad_arg],
            }),
        );
        assert!(is_err, "expected {bad_arg} rejected");
        assert_eq!(
            arg_res.pointer("/error/code").unwrap(),
            "forbidden_agent_arg"
        );
    }

    fs::write(&herdr_bad_split, "1").unwrap();
    let (is_err, bad_pid) = client.call_tool(
        "bridge_worker_start",
        json!({ "name": "worker-b", "kind": "claude", "cwd": &created_wt }),
    );
    assert!(is_err);
    assert_eq!(bad_pid.pointer("/error/code").unwrap(), "herdr_parse_error");
    let _ = fs::remove_file(&herdr_bad_split);

    fs::write(&herdr_fg, non_linked_in_tmp_af.to_string_lossy().as_bytes()).unwrap();
    let (is_err, fg_res) = client.call_tool(
        "bridge_worker_prompt",
        json!({ "target": "worker-a", "prompt": "hi" }),
    );
    assert!(is_err, "foreground_cwd non-linked repo must fail");
    assert_eq!(
        fg_res.pointer("/error/code").unwrap(),
        "cwd_not_linked_worktree"
    );
    fs::write(&herdr_fg, main_repo.to_string_lossy().as_bytes()).unwrap();
    let (is_err, fg_main) = client.call_tool(
        "bridge_worker_prompt",
        json!({ "target": "worker-a", "prompt": "hi" }),
    );
    assert!(is_err, "foreground_cwd == main_repo must fail");
    assert_eq!(
        fg_main.pointer("/error/code").unwrap(),
        "cwd_outside_tmp_af"
    );
    let _ = fs::remove_file(&herdr_fg);

    fs::write(&herdr_fail_pane, "1").unwrap();
    let (is_err, pg_res) = client.call_tool("bridge_worker_read", json!({ "target": "worker-a" }));
    assert!(is_err, "pane get fail must fail closed");
    assert_eq!(
        pg_res.pointer("/error/code").unwrap(),
        "unauthorized_worker_pane"
    );
    let _ = fs::remove_file(&herdr_fail_pane);

    let (is_err, bad_json_res) =
        client.call_tool("bridge_worker_read", json!({ "target": "bad-json" }));
    assert!(is_err);
    assert_eq!(
        bad_json_res.pointer("/error/code").unwrap(),
        "herdr_parse_error"
    );

    let (is_err, e1) = client.call_tool(
        "bridge_worker_start",
        json!({ "name": "w1", "kind": "claude", "cwd": main_repo.to_string_lossy() }),
    );
    assert!(is_err);
    assert_eq!(e1.pointer("/error/code").unwrap(), "cwd_outside_tmp_af");

    let (is_err, e1b) = client.call_tool(
        "bridge_worker_start",
        json!({ "name": "w1b", "kind": "claude", "cwd": non_linked_in_tmp_af.to_string_lossy() }),
    );
    assert!(is_err);
    assert_eq!(
        e1b.pointer("/error/code").unwrap(),
        "cwd_not_linked_worktree"
    );

    let sub_in_main = main_repo.join("sub");
    fs::create_dir_all(&sub_in_main).unwrap();
    let (is_err, e2) = client.call_tool(
        "bridge_worker_start",
        json!({ "name": "w2", "kind": "claude", "cwd": sub_in_main.to_string_lossy() }),
    );
    assert!(is_err);
    assert_eq!(e2.pointer("/error/code").unwrap(), "cwd_outside_tmp_af");

    let (is_err, e3) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo.to_string_lossy(),
            "worktree_path": format!("/tmp/af-{tag}-wt/../escape"),
            "branch": "b1",
        }),
    );
    assert!(is_err);
    assert_eq!(
        e3.pointer("/error/code").unwrap(),
        "path_traversal_rejected"
    );

    let sym_wt_parent = PathBuf::from("/tmp").join(format!("af-{tag}-symparent"));
    symlink(&main_repo, &sym_wt_parent).unwrap();
    cleanup.track(sym_wt_parent.clone());
    let (is_err, e4) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo.to_string_lossy(),
            "worktree_path": sym_wt_parent.join("child").to_string_lossy(),
            "branch": "b2",
        }),
    );
    assert!(is_err);
    assert_eq!(e4.pointer("/error/code").unwrap(), "symlink_rejected");

    let sym_ho = handover_root_dir.join("escape.md");
    symlink(&outside_secret_target, &sym_ho).unwrap();
    let (is_err, e5) = client.call_tool(
        "bridge_handover_write",
        json!({ "path": format!("{handover_sub}/escape.md"), "content": "OVERWRITE" }),
    );
    assert!(is_err);
    assert_eq!(e5.pointer("/error/code").unwrap(), "symlink_rejected");
    assert_eq!(
        fs::read_to_string(&outside_secret_target).unwrap(),
        "OUTSIDE_INTACT"
    );

    let hl_outside = PathBuf::from("/tmp").join(format!("{tag}-hardlink-src.txt"));
    fs::write(&hl_outside, "UNTOUCHED_HARDLINK_DATA").unwrap();
    cleanup.track(hl_outside.clone());
    let hl_target = handover_root_dir.join("hl.md");
    fs::hard_link(&hl_outside, &hl_target).unwrap();
    let (is_err, e_hl) = client.call_tool(
        "bridge_handover_write",
        json!({ "path": format!("{handover_sub}/hl.md"), "content": "WIPED" }),
    );
    assert!(is_err);
    assert_eq!(e_hl.pointer("/error/code").unwrap(), "hardlink_rejected");
    assert_eq!(
        fs::read_to_string(&hl_outside).unwrap(),
        "UNTOUCHED_HARDLINK_DATA"
    );

    let bad_dir = handover_root_dir.join("worldwritable");
    fs::create_dir_all(&bad_dir).unwrap();
    let mut p770 = fs::metadata(&bad_dir).unwrap().permissions();
    p770.set_mode(0o770);
    fs::set_permissions(&bad_dir, p770).unwrap();
    let (is_err, e_perm) = client.call_tool(
        "bridge_handover_write",
        json!({ "path": format!("{handover_sub}/worldwritable/a.md"), "content": "x" }),
    );
    assert!(is_err);
    assert_eq!(e_perm.pointer("/error/code").unwrap(), "permission_denied");

    let fifo = handover_root_dir.join("pipe.md");
    let mk = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(mk.success());
    let (is_err, e_fifo) = client.call_tool(
        "bridge_handover_write",
        json!({ "path": format!("{handover_sub}/pipe.md"), "content": "x" }),
    );
    assert!(is_err);
    assert_eq!(
        e_fifo.pointer("/error/code").unwrap(),
        "non_regular_file_rejected"
    );

    let (is_err, e6) = client.call_tool(
        "bridge_worker_prompt",
        json!({ "target": "w99:p999", "prompt": "hi" }),
    );
    assert!(is_err);
    assert_eq!(
        e6.pointer("/error/code").unwrap(),
        "unauthorized_worker_pane"
    );

    let (is_err, e7) = client.call_tool("bridge_worker_read", json!({ "target": "w99:p999" }));
    assert!(is_err);
    assert_eq!(
        e7.pointer("/error/code").unwrap(),
        "unauthorized_worker_pane"
    );

    let (is_err, e8) = client.call_tool(
        "bridge_worker_start",
        json!({ "name": "w3", "kind": "claude", "cwd": plain_tmp_af.to_string_lossy() }),
    );
    assert!(is_err);
    assert_eq!(e8.pointer("/error/code").unwrap(), "git_rev_parse_failed");

    let (is_err, e9) = client.call_tool(
        "bridge_worker_start",
        json!({ "name": "w4", "kind": "claude", "cwd": handover_root_dir.to_string_lossy() }),
    );
    assert!(is_err);
    assert_eq!(e9.pointer("/error/code").unwrap(), "cwd_outside_tmp_af");

    let (is_err, e10) = client.call_tool(
        "bridge_pr_merge",
        json!({ "pr": 42, "repo": "org/repo", "approved_head_sha": "not-a-sha" }),
    );
    assert!(is_err);
    assert_eq!(e10.pointer("/error/code").unwrap(), "invalid_head_sha");

    let (is_err, e11) = client.call_tool(
        "bridge_pr_merge",
        json!({ "pr": 42, "repo": "org/repo", "approved_head_sha": sha_wrong }),
    );
    assert!(is_err);
    assert_eq!(e11.pointer("/error/code").unwrap(), "head_sha_mismatch");

    fs::write(&gh_state, "MERGED").unwrap();
    let (is_err, e12) = client.call_tool(
        "bridge_pr_merge",
        json!({ "pr": 42, "repo": "org/repo", "approved_head_sha": sha_good }),
    );
    assert!(is_err);
    assert_eq!(e12.pointer("/error/code").unwrap(), "pr_not_open");

    let args = build_pr_merge_args("42", Some("org/repo"), sha_good).unwrap();
    assert!(
        !args
            .iter()
            .any(|a| a == "--admin" || a == "--delete-branch")
    );
}

#[test]
fn transport_negative_cases_and_bounded_stdio_line() {
    let state = LeaderBridgeState::new(LeaderBridgeConfig::from_env());
    let oversized = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"pad\":\"{}\"}}\n",
        "x".repeat(MAX_STDIO_LINE_BYTES + 128)
    );
    let mut input = oversized.into_bytes();
    input.extend_from_slice(
        concat!(
            "{bad json\n",
            "[]\n",
            "{\"jsonrpc\":\"1.0\",\"id\":2,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":true,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"unknown/method\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"ping\",\"params\":[]}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"no_such_tool\",\"arguments\":{}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"bridge_worker_read\",\"arguments\":{\"target\":\"a\",\"bogus\":1}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{\"name\":\"bridge_worker_read\",\"arguments\":{\"target\":\"a\",\"lines\":\"not-int\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"tools/call\",\"params\":{\"name\":\"bridge_worker_prompt\",\"arguments\":{\"target\":\"a\",\"prompt\":\"x\",\"wait\":\"yes\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n"
        )
        .as_bytes(),
    );

    let mut out = Vec::new();
    serve_stdio(&state, Cursor::new(input), &mut out).expect("serve_stdio");
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect();

    assert_eq!(lines.len(), 12);
    assert_eq!(lines[0].pointer("/error/code").unwrap(), -32600);
    assert_eq!(lines[1].pointer("/error/code").unwrap(), -32700);
    assert_eq!(lines[2].pointer("/error/code").unwrap(), -32600);
    assert_eq!(lines[3].pointer("/error/code").unwrap(), -32600);
    assert_eq!(lines[4].pointer("/error/code").unwrap(), -32600);
    assert_eq!(lines[5].pointer("/error/code").unwrap(), -32601);
    assert_eq!(lines[6].pointer("/error/code").unwrap(), -32602);
    assert_eq!(lines[7].pointer("/error/code").unwrap(), -32602);
    assert_eq!(lines[8].pointer("/error/code").unwrap(), -32602);
    assert_eq!(lines[9].pointer("/error/code").unwrap(), -32602);
    assert_eq!(lines[10].pointer("/error/code").unwrap(), -32602);
    assert_eq!(lines[11].get("id").unwrap(), 9);
    assert!(lines[11].get("result").unwrap().is_object());
}

#[test]
fn bridge_repo_path_guards_and_worktree_create_handover_deny() {
    let mut cleanup = TempCleanup::new();
    let tag = unique_tag("a32-guards");
    let harness_dir = PathBuf::from("/tmp").join(format!("af-{tag}-harness"));
    let main_repo = PathBuf::from("/tmp").join(format!("af-{tag}-main"));
    let regular_file = PathBuf::from("/tmp").join(format!("af-{tag}-regular.txt"));
    let handover_sub = format!("{tag}-ho");
    let handover_sub_dir = PathBuf::from("/tmp/af-handover").join(&handover_sub);

    cleanup.track(harness_dir.clone());
    cleanup.track(main_repo.clone());
    cleanup.track(regular_file.clone());
    cleanup.track(handover_sub_dir.clone());

    fs::create_dir_all(&harness_dir).unwrap();
    init_temp_git_repo(&main_repo);
    fs::write(&regular_file, "not a directory\n").unwrap();

    let herdr_log = harness_dir.join("herdr.log");
    let herdr_cwd = harness_dir.join("herdr-cwd.txt");
    let herdr_fg = harness_dir.join("herdr-fg.txt");
    let herdr_fail_pane = harness_dir.join("herdr-fail-pane");
    let herdr_bad_split = harness_dir.join("herdr-bad-split");
    let gh_log = harness_dir.join("gh.log");
    let gh_state = harness_dir.join("pr-state.txt");
    let gh_sha = harness_dir.join("pr-sha.txt");
    let gh_body = harness_dir.join("pr-body.txt");

    let sha_good = "1111111111222222222233333333334444444444";
    fs::write(&gh_state, "OPEN").unwrap();
    fs::write(&gh_sha, sha_good).unwrap();

    let fake_herdr = harness_dir.join("fake-herdr.sh");
    let fake_gh = harness_dir.join("fake-gh.sh");
    write_exec_script(
        &fake_herdr,
        &fake_herdr_script(
            &herdr_log,
            &herdr_cwd,
            &herdr_fg,
            &herdr_fail_pane,
            &herdr_bad_split,
            "ghp_unused",
            "sk-unused",
        ),
    );
    write_exec_script(
        &fake_gh,
        &fake_gh_script(
            &gh_log,
            &gh_state,
            &gh_sha,
            &gh_body,
            "ghp_unused",
            "Bearer unused",
        ),
    );

    let mut client = McpClient::spawn(&fake_herdr, &fake_gh, &[]);
    let _ = client.rpc(
        "initialize",
        json!({ "protocolVersion": "2025-11-25", "clientInfo": { "name": "test", "version": "1.0" } }),
    );
    client.send_notification("notifications/initialized", json!({}));

    let blocked_wt = PathBuf::from("/tmp/af-handover").join(format!("{tag}-wt"));
    cleanup.track(blocked_wt.clone());
    let (is_err, wt_deny) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo.to_string_lossy(),
            "worktree_path": blocked_wt.to_string_lossy(),
            "branch": format!("feat/{tag}-blocked"),
        }),
    );
    assert!(is_err, "worktree inside /tmp/af-handover must be denied");
    assert_eq!(
        wt_deny.pointer("/error/code").unwrap(),
        "outside_tmp_af_boundary"
    );
    assert!(!blocked_wt.exists());

    let (is_err, ho_ok) = client.call_tool(
        "bridge_handover_write",
        json!({ "path": format!("{handover_sub}/note.md"), "content": "ok\n" }),
    );
    assert!(!is_err, "handover setup failed: {ho_ok}");
    let nested_wt = handover_sub_dir.join("wt");
    let (is_err, wt_nested_deny) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo.to_string_lossy(),
            "worktree_path": nested_wt.to_string_lossy(),
            "branch": format!("feat/{tag}-nested"),
        }),
    );
    assert!(is_err);
    assert_eq!(
        wt_nested_deny.pointer("/error/code").unwrap(),
        "outside_tmp_af_boundary"
    );
    assert!(!nested_wt.exists());

    let missing_repo = PathBuf::from("/tmp").join(format!("af-{tag}-missing"));
    let bad_repo_cases: Vec<(Value, &str)> = vec![
        (json!("relative/repo"), "invalid_path"),
        (json!("/tmp/../etc"), "path_traversal_rejected"),
        (json!(missing_repo.to_string_lossy()), "invalid_repo_path"),
        (json!(regular_file.to_string_lossy()), "invalid_repo_path"),
    ];

    for (bad_repo_path, expected_code) in &bad_repo_cases {
        let (is_err, read_err) = client.call_tool(
            "bridge_pr_read",
            json!({ "pr": 42, "repo_path": bad_repo_path, "mode": "view" }),
        );
        assert!(
            is_err,
            "bridge_pr_read must reject repo_path={bad_repo_path}"
        );
        assert_eq!(
            read_err.pointer("/error/code").unwrap(),
            expected_code,
            "bridge_pr_read mismatch for {bad_repo_path}: {read_err}"
        );

        let (is_err, merge_err) = client.call_tool(
            "bridge_pr_merge",
            json!({
                "pr": 42,
                "repo_path": bad_repo_path,
                "approved_head_sha": sha_good,
            }),
        );
        assert!(
            is_err,
            "bridge_pr_merge must reject repo_path={bad_repo_path}"
        );
        assert_eq!(
            merge_err.pointer("/error/code").unwrap(),
            expected_code,
            "bridge_pr_merge mismatch for {bad_repo_path}: {merge_err}"
        );
    }

    for tool_name in ["bridge_pr_read", "bridge_pr_merge"] {
        let args = if tool_name == "bridge_pr_read" {
            json!({ "pr": 42, "repo_path": 123 })
        } else {
            json!({ "pr": 42, "repo_path": 123, "approved_head_sha": sha_good })
        };
        let rpc_err = client.rpc(
            "tools/call",
            json!({ "name": tool_name, "arguments": args }),
        );
        assert_eq!(
            rpc_err.pointer("/error/code").unwrap(),
            -32602,
            "{tool_name} must return -32602 for non-string repo_path: {rpc_err}"
        );
    }

    let (is_err, read_ok) = client.call_tool(
        "bridge_pr_read",
        json!({ "pr": 42, "repo_path": main_repo.to_string_lossy(), "mode": "view" }),
    );
    assert!(!is_err, "valid repo_path pr_read failed: {read_ok}");
    assert_eq!(read_ok.pointer("/pr/number").unwrap(), 42);

    let (is_err, merge_ok) = client.call_tool(
        "bridge_pr_merge",
        json!({
            "pr": 42,
            "repo_path": main_repo.to_string_lossy(),
            "approved_head_sha": sha_good,
        }),
    );
    assert!(!is_err, "valid repo_path pr_merge failed: {merge_ok}");
    assert_eq!(merge_ok.get("merged").unwrap(), true);
}

#[derive(Default)]
struct FlushSpyLog {
    pending: Vec<u8>,
    flushed: Vec<u8>,
    flush_snapshots: Vec<String>,
}

struct FlushSpyWriter {
    log: Rc<RefCell<FlushSpyLog>>,
}

impl Write for FlushSpyWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.log.borrow_mut().pending.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut log = self.log.borrow_mut();
        if !log.pending.is_empty() {
            let chunk = std::mem::take(&mut log.pending);
            log.flushed.extend_from_slice(&chunk);
            log.flush_snapshots
                .push(String::from_utf8(chunk).expect("utf8 flushed line"));
        }
        Ok(())
    }
}

struct StepAssertReader<'a> {
    chunks: &'a [&'a [u8]],
    expected_flushes_before_step: &'a [usize],
    step: usize,
    log: Rc<RefCell<FlushSpyLog>>,
}

impl Read for StepAssertReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.step >= self.chunks.len() {
            let log = self.log.borrow();
            assert!(
                log.pending.is_empty(),
                "unflushed bytes remaining before EOF"
            );
            assert_eq!(
                log.flush_snapshots.len(),
                *self.expected_flushes_before_step.last().unwrap(),
                "unexpected final flush count"
            );
            return Ok(0);
        }
        {
            let log = self.log.borrow();
            assert!(
                log.pending.is_empty(),
                "unflushed bytes before reading step {}",
                self.step
            );
            assert_eq!(
                log.flush_snapshots.len(),
                self.expected_flushes_before_step[self.step],
                "prior response must be flushed before reading step {}",
                self.step
            );
        }
        let chunk = self.chunks[self.step];
        self.step += 1;
        let n = chunk.len().min(buf.len());
        buf[..n].copy_from_slice(&chunk[..n]);
        Ok(n)
    }
}

#[test]
fn serve_stdio_flushes_each_response_line_before_reading_next_request() {
    let state = LeaderBridgeState::new(LeaderBridgeConfig::from_env());
    let log = Rc::new(RefCell::new(FlushSpyLog::default()));
    let chunks: &[&[u8]] = &[
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-11-25\"}}\r\n",
        b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\",\"params\":{}}\n",
        b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\",\"params\":{}}\n",
        b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\",\"params\":{}}\n",
        b"{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"unknown/op\",\"params\":{}}\n",
        b"{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"no_such_tool\",\"arguments\":{}}}\n",
    ];
    let expected_flushes_before_step = &[0, 1, 1, 2, 3, 4, 5];
    let reader = StepAssertReader {
        chunks,
        expected_flushes_before_step,
        step: 0,
        log: Rc::clone(&log),
    };
    let writer = FlushSpyWriter {
        log: Rc::clone(&log),
    };

    serve_stdio(&state, reader, writer).expect("serve_stdio");

    let recorded = log.borrow();
    assert_eq!(recorded.flush_snapshots.len(), 5);
    for (idx, snap) in recorded.flush_snapshots.iter().enumerate() {
        assert!(snap.ends_with('\n'), "flush {idx} must end with newline");
        assert_eq!(
            snap.matches('\n').count(),
            1,
            "flush {idx} must emit exactly one response line"
        );
    }
}

#[test]
fn serve_stdio_wire_bytes_and_error_parity_with_dispatch_request() {
    let mut cleanup = TempCleanup::new();
    let tag = unique_tag("wire-parity");
    let handover_sub = format!("{tag}-handover");
    let handover_dir = PathBuf::from("/tmp/af-handover").join(&handover_sub);
    cleanup.track(handover_dir);

    let state = LeaderBridgeState::new(LeaderBridgeConfig::from_env());
    let handover_ok_call = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":27,\"method\":\"tools/call\",\"params\":{{\"name\":\"bridge_handover_write\",\"arguments\":{{\"path\":\"{handover_sub}/ok.md\",\"content\":\"hello\"}}}}}}"
    );
    let rpc_cases = [
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2024-11-05\"}}",
        "{\"jsonrpc\":\"2.0\",\"id\":\"init-2\",\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"extra\":123}}",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}",
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-11-25\"}}",
        "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"unsupported\"}}",
        "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"initialize\",\"params\":{\"protocolVersion\":123}}",
        "{\"params\":{\"protocolVersion\":\"2024-11-05\"},\"method\":\"initialize\",\"id\":7,\"jsonrpc\":\"2.0\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"ping\"}",
        "{\"params\":{},\"method\":\"ping\",\"id\":-9,\"jsonrpc\":\"2.0\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":9223372036854775807,\"method\":\"ping\",\"params\":{\"ignored\":[1,2,3]}}",
        "{\"jsonrpc\":\"2.0\",\"id\":18446744073709551615,\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":-9223372036854775808,\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":\"esc-\\\"q\\\"-\\\\-\\n\",\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":10,\"method\":\"tools/list\",\"params\":{}}",
        "{\"jsonrpc\":\"2.0\",\"id\":11,\"method\":\"tools/call\",\"params\":{\"name\":\"no_such_tool\",\"arguments\":{}}}",
        "{\"params\":{\"name\":\"bridge_worker_read\",\"arguments\":{\"target\":\"a\",\"bogus\":1}},\"method\":\"tools/call\",\"id\":12,\"jsonrpc\":\"2.0\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":13,\"method\":\"tools/call\",\"params\":{}}",
        "{\"jsonrpc\":\"2.0\",\"id\":14,\"method\":\"tools/call\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":28,\"method\":\"tools/call\",\"params\":{\"name\":\"bridge_worker_read\"}}",
        "{\"jsonrpc\":\"2.0\",\"id\":29,\"method\":\"tools/call\",\"params\":{\"name\":\"bridge_worker_read\",\"arguments\":null}}",
        "{\"jsonrpc\":\"2.0\",\"id\":30,\"method\":\"tools/call\",\"params\":{\"name\":\"bridge_worker_read\",\"arguments\":[]}}",
        "{\"jsonrpc\":\"2.0\",\"id\":31,\"method\":\"tools/call\",\"params\":{\"name\":\"bridge_worker_read\",\"arguments\":123}}",
        handover_ok_call.as_str(),
        "{\"jsonrpc\":\"2.0\",\"id\":32,\"method\":\"ping\",\"params\":{\"name\":\"no_such_tool\",\"arguments\":{}},\"method\":\"tools/call\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":33,\"method\":\"initialize\",\"params\":{\"name\":\"no_such_tool\",\"arguments\":{}},\"method\":\"tools/call\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":34,\"method\":\"unknown\",\"params\":{\"name\":\"no_such_tool\",\"arguments\":{}},\"method\":\"tools/call\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":35,\"method\":\"ping\",\"params\":{\"protocolVersion\":\"2024-11-05\"},\"method\":\"initialize\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":36,\"method\":\"tools/list\",\"params\":{\"protocolVersion\":\"2024-11-05\"},\"method\":\"initialize\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":15,\"method\":\"unknown/op\",\"params\":{}}",
        "{\"jsonrpc\":\"2.0\",\"id\":16,\"method\":\"bad\\\"method\\n\\\\x\"}",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\",\"params\":[]}",
        "{\"jsonrpc\":\"2.0\",\"method\":\"ping\"}",
        "[]",
        "123",
        "null",
        "\"str\"",
        "true",
        "{\"jsonrpc\":\"1.0\",\"id\":17,\"method\":\"ping\"}",
        "{\"jsonrpc\":\"1.0\",\"id\":true,\"method\":\"ping\"}",
        "{\"jsonrpc\":123,\"id\":18,\"method\":\"ping\"}",
        "{\"id\":19,\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":20}",
        "{\"jsonrpc\":\"2.0\",\"id\":21,\"method\":123}",
        "{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":true,\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":1.5,\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":[],\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":22,\"method\":\"ping\",\"params\":null}",
        "{\"jsonrpc\":\"2.0\",\"id\":23,\"method\":\"ping\",\"params\":[]}",
        "{\"jsonrpc\":\"2.0\",\"id\":24,\"method\":\"ping\",\"params\":\"str\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"id\":25,\"method\":\"ping\",\"method\":\"unknown/op\",\"jsonrpc\":\"2.0\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":26,\"method\":\"ping\",\"method\":123}",
    ];

    let mut stream = Vec::new();
    let mut expected_lines = Vec::new();
    for (idx, line) in rpc_cases.iter().enumerate() {
        stream.extend_from_slice(line.as_bytes());
        if idx % 2 == 0 {
            stream.extend_from_slice(b"\r\n\n");
        } else {
            stream.extend_from_slice(b"\n   \r\n");
        }
        let val: Value = serde_json::from_str(line).expect("valid test json");
        if let Some(resp) = dispatch_request(&state, &val) {
            expected_lines.push(serde_json::to_string(&resp).expect("serialize expected"));
        }
    }

    let mut actual_out = Vec::new();
    serve_stdio(&state, Cursor::new(stream), &mut actual_out).expect("serve_stdio parity");
    let actual_text = String::from_utf8(actual_out).expect("utf8 output");
    let actual_lines: Vec<&str> = actual_text.lines().collect();
    assert_eq!(actual_lines.len(), expected_lines.len());
    for (idx, (actual, expected)) in actual_lines.iter().zip(expected_lines.iter()).enumerate() {
        assert_eq!(actual, expected, "wire byte mismatch at response {idx}");
    }

    let max_pad = MAX_STDIO_LINE_BYTES
        - "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"pad\":\"\"}".len();
    let exact_ok = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"pad\":\"{}\"}}\r\n",
        "a".repeat(max_pad)
    );
    let mut exact_out = Vec::new();
    serve_stdio(&state, Cursor::new(exact_ok.as_bytes()), &mut exact_out).expect("exact limit");
    assert_eq!(
        String::from_utf8(exact_out).unwrap(),
        "{\"id\":1,\"jsonrpc\":\"2.0\",\"result\":{}}\n"
    );

    let too_big = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"pad\":\"{}\"}}\n",
        "a".repeat(max_pad + 1)
    );
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let deep_extra =
        format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"extra\":{deep}}}\n");
    let mut framing_in = too_big.into_bytes();
    framing_in.extend_from_slice(b"\xff\xfe\n");
    framing_in.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"} trailing\n");
    framing_in
        .extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"extra\":1e500}\n");
    framing_in.extend_from_slice(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"extra\":\"\\uD800\"}\n",
    );
    framing_in.extend_from_slice(deep_extra.as_bytes());
    framing_in.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":99,\"method\":\"ping\"}");

    let mut framing_out = Vec::new();
    serve_stdio(&state, Cursor::new(framing_in), &mut framing_out).expect("framing errors");
    let framing_text = String::from_utf8(framing_out).unwrap();
    let framing_lines: Vec<&str> = framing_text.lines().collect();
    assert_eq!(framing_lines.len(), 7);
    assert_eq!(
        framing_lines[0],
        "{\"error\":{\"code\":-32600,\"message\":\"Line too large\"},\"id\":null,\"jsonrpc\":\"2.0\"}"
    );
    assert_eq!(
        framing_lines[1],
        "{\"error\":{\"code\":-32700,\"message\":\"Invalid UTF-8\"},\"id\":null,\"jsonrpc\":\"2.0\"}"
    );
    assert!(framing_lines[2].contains("\"code\":-32700"));
    assert!(framing_lines[2].contains("\"Parse: "));
    assert!(framing_lines[3].contains("\"code\":-32700"));
    assert!(framing_lines[4].contains("\"code\":-32700"));
    assert!(framing_lines[5].contains("\"code\":-32700"));
    assert_eq!(
        framing_lines[6],
        "{\"id\":99,\"jsonrpc\":\"2.0\",\"result\":{}}"
    );
}
