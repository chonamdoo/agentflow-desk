use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use af_leader_mcp::guards::build_pr_merge_args;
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
        let req = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&req).expect("serialize");
        writeln!(self.stdin, "{line}").expect("write notification");
        self.stdin.flush().expect("flush");
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&req).expect("serialize");
        writeln!(self.stdin, "{line}").expect("write req");
        self.stdin.flush().expect("flush");

        let mut resp_line = String::new();
        let n = self.stdout.read_line(&mut resp_line).expect("read resp");
        assert!(n > 0, "unexpected EOF waiting for response to {method}");
        let parsed: Value = serde_json::from_str(&resp_line).expect("parse json-rpc resp");
        assert_eq!(parsed.get("id").and_then(Value::as_i64), Some(id));
        parsed
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> (bool, Value) {
        let resp = self.rpc(
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments,
            }),
        );
        let result = resp.get("result").expect("tools/call result");
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .expect("isError bool");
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

fn fake_herdr_script() -> &'static str {
    r#"#!/bin/sh
set -eu
printf 'HERDR_CALL:%s\n' "$*" >> "$FAKE_HERDR_LOG"
case "${1:-}" in
  pane)
    case "${2:-}" in
      split)
        cwd=""
        shift 2
        while [ "$#" -gt 0 ]; do
          case "$1" in
            --cwd) cwd="$2"; shift 2 ;;
            --direction|--pane|--ratio|--env|--right-click) shift 2 ;;
            *) shift ;;
          esac
        done
        printf '%s' "$cwd" > "$FAKE_HERDR_CWD_FILE"
        printf '{"id":"cli:pane:split","result":{"pane":{"pane_id":"w99:p1","cwd":"%s"}}}\n' "$cwd"
        ;;
      get)
        pane_id="${3:-}"
        if [ "$pane_id" = "w99:p1" ] && [ -f "$FAKE_HERDR_CWD_FILE" ]; then
          cwd="$(cat "$FAKE_HERDR_CWD_FILE")"
          printf '{"id":"cli:pane:get","result":{"pane":{"pane_id":"w99:p1","cwd":"%s"}}}\n' "$cwd"
        else
          printf '{"error":{"code":"not_found"}}\n' >&2
          exit 1
        fi
        ;;
      *)
        exit 1
        ;;
    esac
    ;;
  agent)
    case "${2:-}" in
      start)
        printf '{"id":"cli:agent:start","result":{"ok":true}}\n'
        ;;
      get)
        target="${3:-}"
        if [ "$target" = "w99:p1" ] || [ "$target" = "worker1" ]; then
          cwd="$(cat "$FAKE_HERDR_CWD_FILE")"
          printf '{"id":"cli:agent:get","result":{"agent":{"pane_id":"w99:p1","cwd":"%s","foreground_cwd":"%s","agent":"claude","agent_status":"idle"}}}\n' "$cwd" "$cwd"
        elif [ "$target" = "w88:p2" ]; then
          printf '{"id":"cli:agent:get","result":{"agent":{"pane_id":"w88:p2","cwd":"%s","foreground_cwd":"%s","agent":"claude","agent_status":"idle"}}}\n' "$FAKE_PREEXISTING_WT" "$FAKE_PREEXISTING_WT"
        elif [ "$target" = "w00:main" ]; then
          printf '{"id":"cli:agent:get","result":{"agent":{"pane_id":"w00:main","cwd":"%s","foreground_cwd":"%s","agent":"claude","agent_status":"idle"}}}\n' "$FAKE_MAIN_REPO" "$FAKE_MAIN_REPO"
        else
          printf '{"error":{"code":"agent_not_found"}}\n' >&2
          exit 1
        fi
        ;;
      prompt)
        printf '{"id":"cli:agent:prompt","result":{"submitted":true}}\n'
        ;;
      read)
        printf 'Worker log line 1\nTOKEN_LEAK=ghp_1234567890abcdef1234567890abcdef1234\nAuthorization: Bearer sk-live-secret-99887766\n'
        ;;
      *)
        exit 1
        ;;
    esac
    ;;
  *)
    exit 1
    ;;
esac
"#
}

fn fake_gh_script() -> &'static str {
    r#"#!/bin/sh
set -eu
stdin_data="$(cat)"
printf 'GH_CALL:%s|GH_PROMPT=%s|GIT_PROMPT=%s|STDIN_LEN=%d\n' \
  "$*" "${GH_PROMPT_DISABLED:-unset}" "${GIT_TERMINAL_PROMPT:-unset}" "${#stdin_data}" >> "$FAKE_GH_LOG"
case "${1:-}:${2:-}" in
  pr:view)
    printf '{"number":42,"url":"https://github.com/example/repo/pull/42","title":"Bridge test","state":"%s","headRefOid":"%s","headRefName":"feat/bridge","baseRefName":"main","mergeable":"MERGEABLE","isDraft":false,"author":{"login":"worker"},"body":"Body token ghp_abcdef1234567890abcdef1234567890abcd","additions":10,"deletions":2,"changedFiles":1}\n' \
      "${FAKE_GH_PR_STATE:-OPEN}" "${FAKE_GH_HEAD_OID}"
    ;;
  pr:diff)
    printf 'diff --git a/a.txt b/a.txt\n+secret=sk-proj-test-leak-1234567890abcdef\n+gh_env=%s\n+ok_line\n' "${GH_TOKEN:-none}"
    if [ "${FAKE_GH_LONG_DIFF:-0}" = "1" ]; then
      i=0
      while [ "$i" -lt 200 ]; do
        printf '+padding_line_%04d_0123456789abcdef\n' "$i"
        i=$((i + 1))
      done
    fi
    ;;
  pr:merge)
    printf 'Merged PR %s\n' "${3:-}"
    ;;
  *)
    printf 'Unsupported gh call\n' >&2
    exit 1
    ;;
esac
"#
}

#[test]
fn stdio_mcp_e2e_all_7_verbs_and_negative_security_proofs() {
    let mut cleanup = TempCleanup::new();

    let harness_dir = PathBuf::from("/tmp").join(unique_tag("af-leader-harness"));
    fs::create_dir_all(&harness_dir).expect("create harness dir");
    cleanup.track(harness_dir.clone());

    let main_repo = PathBuf::from("/tmp").join(unique_tag("af-leader-main"));
    init_temp_git_repo(&main_repo);
    cleanup.track(main_repo.clone());
    let main_repo_canon = fs::canonicalize(&main_repo).expect("canon main");
    let main_sub = main_repo_canon.join("subdir");
    fs::create_dir_all(&main_sub).expect("create main subdir");

    let wt_path = PathBuf::from("/tmp").join(unique_tag("af-leader-wt1"));
    cleanup.track(wt_path.clone());

    let preexisting_wt = PathBuf::from("/tmp").join(unique_tag("af-leader-wt2"));
    cleanup.track(preexisting_wt.clone());
    let pre_out = Command::new("git")
        .arg("-C")
        .arg(&main_repo_canon)
        .args([
            "worktree",
            "add",
            "-b",
            "preexisting-wt",
            &preexisting_wt.to_string_lossy(),
            "HEAD",
        ])
        .output()
        .expect("create preexisting wt");
    assert!(pre_out.status.success());

    let non_git_tmp = PathBuf::from("/tmp").join(unique_tag("af-leader-nongit"));
    fs::create_dir_all(&non_git_tmp).expect("create non git");
    cleanup.track(non_git_tmp.clone());

    let sym_wt = PathBuf::from("/tmp").join(unique_tag("af-leader-symwt"));
    symlink(&preexisting_wt, &sym_wt).expect("symlink wt");
    cleanup.track(sym_wt.clone());

    let handover_sub = unique_tag("t0-handover");
    let handover_root_sub = PathBuf::from("/tmp/af-handover").join(&handover_sub);
    cleanup.track(handover_root_sub.clone());

    let outside_target = harness_dir.join("outside-secret.txt");
    fs::write(&outside_target, "ORIGINAL").expect("write outside");

    let herdr_bin = harness_dir.join("fake-herdr.sh");
    let gh_bin = harness_dir.join("fake-gh.sh");
    write_exec_script(&herdr_bin, fake_herdr_script());
    write_exec_script(&gh_bin, fake_gh_script());

    let herdr_log = harness_dir.join("herdr.log");
    let herdr_cwd_file = harness_dir.join("herdr.cwd");
    let gh_log = harness_dir.join("gh.log");
    let head_sha = "0123456789abcdef0123456789abcdef01234567";

    let mut client = McpClient::spawn(
        &herdr_bin,
        &gh_bin,
        &[
            ("FAKE_HERDR_LOG", &herdr_log.to_string_lossy()),
            ("FAKE_HERDR_CWD_FILE", &herdr_cwd_file.to_string_lossy()),
            ("FAKE_MAIN_REPO", &main_repo_canon.to_string_lossy()),
            (
                "FAKE_PREEXISTING_WT",
                &fs::canonicalize(&preexisting_wt)
                    .expect("canon pre")
                    .to_string_lossy(),
            ),
            ("FAKE_GH_LOG", &gh_log.to_string_lossy()),
            ("FAKE_GH_PR_STATE", "OPEN"),
            ("FAKE_GH_HEAD_OID", head_sha),
            ("GH_TOKEN", "ghp_host_credential_never_forward_12345678"),
            ("FAKE_GH_LONG_DIFF", "1"),
        ],
    );

    let init_resp = client.rpc(
        "initialize",
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "t0", "version": "1.0" }
        }),
    );
    assert_eq!(
        init_resp
            .pointer("/result/serverInfo/name")
            .and_then(Value::as_str),
        Some("af-leader-mcp")
    );
    client.send_notification("notifications/initialized", json!({}));

    let list_resp = client.rpc("tools/list", json!({}));
    let tools = list_resp
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .expect("tools array");
    assert_eq!(tools.len(), 7);
    for tool in tools {
        let ann = tool.get("annotations").expect("tool annotations");
        assert!(ann.get("readOnlyHint").is_some());
        assert!(ann.get("destructiveHint").is_some());
        assert!(ann.get("idempotentHint").is_some());
        assert!(ann.get("openWorldHint").is_some());
    }

    let (err, wt_res) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo_canon,
            "worktree_path": wt_path,
            "branch": "feat/t0-worker",
            "base_ref": "HEAD",
        }),
    );
    assert!(!err, "bridge_worktree_create failed: {wt_res}");
    let created_wt = wt_res
        .get("worktree_path")
        .and_then(Value::as_str)
        .expect("worktree_path")
        .to_string();
    assert!(Path::new(&created_wt).join(".git").is_file());

    let (err, bad_trav) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo_canon,
            "worktree_path": "/tmp/af-x/../escape",
            "branch": "bad-trav",
        }),
    );
    assert!(err);
    assert_eq!(
        bad_trav.pointer("/error/code").and_then(Value::as_str),
        Some("path_traversal_rejected")
    );

    let (err, bad_outside) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo_canon,
            "worktree_path": format!("/tmp/{}", unique_tag("not-af-prefix")),
            "branch": "bad-outside",
        }),
    );
    assert!(err);
    assert_eq!(
        bad_outside.pointer("/error/code").and_then(Value::as_str),
        Some("outside_tmp_af_boundary")
    );

    let (err, bad_var_tmp) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo_canon,
            "worktree_path": format!("/var/tmp/{}", unique_tag("af-bad-vartmp")),
            "branch": "bad-vartmp",
        }),
    );
    assert!(err);
    assert_eq!(
        bad_var_tmp.pointer("/error/code").and_then(Value::as_str),
        Some("outside_tmp_af_boundary")
    );

    let (err, bad_overlap) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo_canon,
            "worktree_path": main_repo_canon.join("nested-wt"),
            "branch": "bad-overlap",
        }),
    );
    assert!(err);
    assert_eq!(
        bad_overlap.pointer("/error/code").and_then(Value::as_str),
        Some("worktree_overlaps_main_checkout")
    );

    let (err, bad_sym_wt) = client.call_tool(
        "bridge_worktree_create",
        json!({
            "repo_path": main_repo_canon,
            "worktree_path": sym_wt.join("child"),
            "branch": "bad-sym",
        }),
    );
    assert!(err);
    assert_eq!(
        bad_sym_wt.pointer("/error/code").and_then(Value::as_str),
        Some("symlink_rejected")
    );

    let (err, start_main_err) = client.call_tool(
        "bridge_worker_start",
        json!({
            "name": "badworker",
            "kind": "claude",
            "cwd": main_repo_canon,
        }),
    );
    assert!(err);
    assert_eq!(
        start_main_err
            .pointer("/error/code")
            .and_then(Value::as_str),
        Some("cwd_not_linked_worktree")
    );

    let (err, start_sub_err) = client.call_tool(
        "bridge_worker_start",
        json!({
            "name": "badworker2",
            "kind": "claude",
            "cwd": main_sub,
        }),
    );
    assert!(err);
    assert_eq!(
        start_sub_err.pointer("/error/code").and_then(Value::as_str),
        Some("cwd_not_linked_worktree")
    );

    let (err, start_nongit_err) = client.call_tool(
        "bridge_worker_start",
        json!({
            "name": "badworker3",
            "kind": "claude",
            "cwd": non_git_tmp,
        }),
    );
    assert!(err);
    assert_eq!(
        start_nongit_err
            .pointer("/error/code")
            .and_then(Value::as_str),
        Some("git_rev_parse_failed")
    );

    let (err, start_sym_err) = client.call_tool(
        "bridge_worker_start",
        json!({
            "name": "badworker4",
            "kind": "claude",
            "cwd": sym_wt,
        }),
    );
    assert!(err);
    assert_eq!(
        start_sym_err.pointer("/error/code").and_then(Value::as_str),
        Some("symlink_rejected")
    );

    let (err, start_res) = client.call_tool(
        "bridge_worker_start",
        json!({
            "name": "worker1",
            "kind": "claude",
            "cwd": created_wt,
            "prompt": "Implement slice task",
        }),
    );
    assert!(!err, "bridge_worker_start failed: {start_res}");
    assert_eq!(
        start_res.get("pane_id").and_then(Value::as_str),
        Some("w99:p1")
    );
    assert_eq!(
        start_res.get("prompt_sent").and_then(Value::as_bool),
        Some(true)
    );

    let (err, prompt_res) = client.call_tool(
        "bridge_worker_prompt",
        json!({
            "target": "worker1",
            "prompt": "Follow up status",
        }),
    );
    assert!(!err, "bridge_worker_prompt failed: {prompt_res}");
    assert_eq!(
        prompt_res.get("submitted").and_then(Value::as_bool),
        Some(true)
    );

    let (err, pre_prompt_res) = client.call_tool(
        "bridge_worker_prompt",
        json!({
            "target": "w88:p2",
            "prompt": "Ping preexisting worker",
        }),
    );
    assert!(!err, "preexisting worker prompt failed: {pre_prompt_res}");

    let (err, bad_pane_prompt) = client.call_tool(
        "bridge_worker_prompt",
        json!({
            "target": "w00:main",
            "prompt": "Should fail",
        }),
    );
    assert!(err);
    assert_eq!(
        bad_pane_prompt
            .pointer("/error/code")
            .and_then(Value::as_str),
        Some("cwd_not_linked_worktree")
    );

    let (err, unknown_pane_read) = client.call_tool(
        "bridge_worker_read",
        json!({
            "target": "w00:unknown",
        }),
    );
    assert!(err);
    assert_eq!(
        unknown_pane_read
            .pointer("/error/code")
            .and_then(Value::as_str),
        Some("unauthorized_worker_pane")
    );

    let (err, read_res) = client.call_tool(
        "bridge_worker_read",
        json!({
            "target": "w99:p1",
            "lines": 50,
            "source": "recent-unwrapped",
        }),
    );
    assert!(!err, "bridge_worker_read failed: {read_res}");
    let worker_out = read_res
        .get("output")
        .and_then(Value::as_str)
        .expect("worker output");
    assert!(!worker_out.contains("ghp_1234567890"));
    assert!(!worker_out.contains("sk-live-secret"));
    assert!(worker_out.contains("[REDACTED"));

    let handover_rel = format!("{handover_sub}/status.md");
    let (err, hw_res) = client.call_tool(
        "bridge_handover_write",
        json!({
            "path": handover_rel,
            "content": "Status: OK\nLeak: ghp_1234567890abcdef1234567890abcdef1234\n",
        }),
    );
    assert!(!err, "bridge_handover_write failed: {hw_res}");
    assert_eq!(hw_res.get("redacted").and_then(Value::as_bool), Some(true));
    let written_file = handover_root_sub.join("status.md");
    let disk_content = fs::read_to_string(&written_file).expect("read written handover");
    assert!(!disk_content.contains("ghp_1234567890"));
    assert!(disk_content.contains("[REDACTED"));

    let sym_handover_file = handover_root_sub.join("sym-escape.md");
    symlink(&outside_target, &sym_handover_file).expect("symlink handover");
    let (err, hw_sym_err) = client.call_tool(
        "bridge_handover_write",
        json!({
            "path": format!("{handover_sub}/sym-escape.md"),
            "content": "OVERWRITE",
        }),
    );
    assert!(err);
    assert_eq!(
        hw_sym_err.pointer("/error/code").and_then(Value::as_str),
        Some("symlink_rejected")
    );
    assert_eq!(
        fs::read_to_string(&outside_target).expect("outside intact"),
        "ORIGINAL"
    );

    let sym_handover_dir = handover_root_sub.join("sym-dir");
    symlink(&harness_dir, &sym_handover_dir).expect("symlink handover dir");
    let (err, hw_symdir_err) = client.call_tool(
        "bridge_handover_write",
        json!({
            "path": format!("{handover_sub}/sym-dir/escape.md"),
            "content": "OVERWRITE_DIR",
        }),
    );
    assert!(err);
    assert_eq!(
        hw_symdir_err.pointer("/error/code").and_then(Value::as_str),
        Some("symlink_rejected")
    );
    assert!(!harness_dir.join("escape.md").exists());

    let (err, hw_trav_err) = client.call_tool(
        "bridge_handover_write",
        json!({
            "path": "../outside.md",
            "content": "NOPE",
        }),
    );
    assert!(err);
    assert_eq!(
        hw_trav_err.pointer("/error/code").and_then(Value::as_str),
        Some("path_traversal_rejected")
    );

    let (err, hw_abs_err) = client.call_tool(
        "bridge_handover_write",
        json!({
            "path": "/tmp/not-handover.md",
            "content": "NOPE",
        }),
    );
    assert!(err);
    assert_eq!(
        hw_abs_err.pointer("/error/code").and_then(Value::as_str),
        Some("outside_handover_root")
    );

    let (err, pr_view_res) = client.call_tool(
        "bridge_pr_read",
        json!({
            "pr": 42,
            "repo": "example/repo",
            "mode": "view",
        }),
    );
    assert!(!err, "bridge_pr_read view failed: {pr_view_res}");
    let view_text = serde_json::to_string(&pr_view_res).expect("view json");
    assert!(!view_text.contains("ghp_abcdef"));
    assert!(view_text.contains("[REDACTED"));

    let (err, pr_diff_res) = client.call_tool(
        "bridge_pr_read",
        json!({
            "pr": "42",
            "repo": "example/repo",
            "mode": "diff",
            "max_bytes": 1024,
        }),
    );
    assert!(!err, "bridge_pr_read diff failed: {pr_diff_res}");
    let diff_text = pr_diff_res
        .get("diff")
        .and_then(Value::as_str)
        .expect("diff str");
    assert!(!diff_text.contains("sk-proj-test-leak"));
    assert!(!diff_text.contains("ghp_host_credential"));
    assert!(diff_text.contains("[REDACTED"));
    assert!(diff_text.contains("ok_line"));
    assert_eq!(
        pr_diff_res.get("truncated").and_then(Value::as_bool),
        Some(true)
    );
    assert!(diff_text.len() <= 1024 + 128);

    let (err, bad_sha_len) = client.call_tool(
        "bridge_pr_merge",
        json!({
            "pr": 42,
            "repo": "example/repo",
            "approved_head_sha": "deadbeef",
        }),
    );
    assert!(err);
    assert_eq!(
        bad_sha_len.pointer("/error/code").and_then(Value::as_str),
        Some("invalid_head_sha")
    );

    let (err, mismatch_res) = client.call_tool(
        "bridge_pr_merge",
        json!({
            "pr": 42,
            "repo": "example/repo",
            "approved_head_sha": "ffffffffffffffffffffffffffffffffffffffff",
        }),
    );
    assert!(err);
    assert_eq!(
        mismatch_res.pointer("/error/code").and_then(Value::as_str),
        Some("head_sha_mismatch")
    );
    let gh_log_before_merge = fs::read_to_string(&gh_log).expect("read gh log");
    assert!(!gh_log_before_merge.contains("pr merge"));

    let (err, merge_res) = client.call_tool(
        "bridge_pr_merge",
        json!({
            "pr": 42,
            "repo": "example/repo",
            "approved_head_sha": head_sha,
            "approval_ref": "neon-r1",
        }),
    );
    assert!(!err, "bridge_pr_merge failed: {merge_res}");
    assert_eq!(merge_res.get("merged").and_then(Value::as_bool), Some(true));

    let gh_log_after = fs::read_to_string(&gh_log).expect("read gh log after");
    assert!(gh_log_after.contains("GH_PROMPT=1|GIT_PROMPT=0|STDIN_LEN=0"));
    assert!(gh_log_after.contains(&format!(
        "GH_CALL:pr merge 42 --repo example/repo --merge --match-head-commit {head_sha}"
    )));
    assert!(!gh_log_after.contains("--admin"));
    assert!(!gh_log_after.contains("--delete-branch"));

    let herdr_log_text = fs::read_to_string(&herdr_log).expect("read herdr log");
    assert!(herdr_log_text.contains("HERDR_CALL:pane split"));
    assert!(herdr_log_text.contains("HERDR_CALL:agent start worker1 --kind claude --pane w99:p1"));
    assert!(herdr_log_text.contains("HERDR_CALL:agent prompt w99:p1"));
    assert!(herdr_log_text.contains("HERDR_CALL:agent read w99:p1"));
}

#[test]
fn non_open_pr_is_rejected_and_merge_args_never_contain_admin_or_delete_branch() {
    let mut cleanup = TempCleanup::new();
    let harness_dir = PathBuf::from("/tmp").join(unique_tag("af-leader-closedpr"));
    fs::create_dir_all(&harness_dir).expect("mkdir");
    cleanup.track(harness_dir.clone());

    let herdr_bin = harness_dir.join("fake-herdr.sh");
    let gh_bin = harness_dir.join("fake-gh.sh");
    write_exec_script(&herdr_bin, fake_herdr_script());
    write_exec_script(&gh_bin, fake_gh_script());
    let gh_log = harness_dir.join("gh.log");
    let head_sha = "abcdef0123456789abcdef0123456789abcdef01";

    let mut client = McpClient::spawn(
        &herdr_bin,
        &gh_bin,
        &[
            ("FAKE_GH_LOG", &gh_log.to_string_lossy()),
            ("FAKE_GH_PR_STATE", "MERGED"),
            ("FAKE_GH_HEAD_OID", head_sha),
        ],
    );

    let (err, closed_res) = client.call_tool(
        "bridge_pr_merge",
        json!({
            "pr": 7,
            "repo": "example/repo",
            "approved_head_sha": head_sha,
        }),
    );
    assert!(err);
    assert_eq!(
        closed_res.pointer("/error/code").and_then(Value::as_str),
        Some("pr_not_open")
    );
    let log_text = fs::read_to_string(&gh_log).expect("gh log");
    assert!(!log_text.contains("pr merge"));

    let args = build_pr_merge_args("42", Some("example/repo"), head_sha).expect("build args");
    assert!(args.contains(&"--merge".to_string()));
    assert!(args.contains(&"--match-head-commit".to_string()));
    assert!(args.contains(&head_sha.to_string()));
    assert!(!args.contains(&"--admin".to_string()));
    assert!(!args.contains(&"--delete-branch".to_string()));
}
