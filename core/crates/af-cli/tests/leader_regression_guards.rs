mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use common::{Fixture, advance_to_work, write_executable, write_work_handoff};
use serde_json::{Value, json};

fn claude_post_bash(command: &str, cwd: &Path, session: &str, stdout: &str) -> Value {
    json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "session_id": session,
        "tool_use_id": "toolu_post_1",
        "cwd": cwd.to_string_lossy(),
        "tool_input": {"command": command},
        "tool_response": {
            "stdout": stdout,
            "stderr": "",
            "interrupted": false,
            "isImage": false
        }
    })
}

fn codex_post_bash(command: &str, cwd: &Path, session: &str, stdout: &str) -> Value {
    json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "session_id": session,
        "tool_use_id": "toolu_codex_1",
        "cwd": cwd.to_string_lossy(),
        "tool_input": {"command": command},
        "tool_response": stdout
    })
}

fn claude_pre_write(target: &Path, cwd: &Path, session: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "session_id": session,
        "tool_use_id": "toolu_pre_w",
        "cwd": cwd.to_string_lossy(),
        "tool_input": {
            "file_path": target.to_string_lossy(),
            "content": "tamper\n"
        }
    })
}

fn claude_pre_bash(command: &str, cwd: &Path, session: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "session_id": session,
        "tool_use_id": "toolu_pre_b",
        "cwd": cwd.to_string_lossy(),
        "tool_input": {"command": command}
    })
}

fn bind_claude(fixture: &Fixture, ws: &str, ws_path: &Path, session: &str) {
    let cont = fixture.af(
        &["continue", "--worktree", ws],
        ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        cont.code, 0,
        "continue failed: {}\n{}",
        cont.stdout, cont.stderr
    );
    let command = format!("af continue --worktree {ws}");
    let payload = claude_post_bash(&command, ws_path, session, &cont.stdout);
    let bound = fixture.hook("bind-host-worktree", "claude", &payload, ws_path);
    assert_eq!(
        bound.code, 0,
        "bind failed: {}\n{}",
        bound.stdout, bound.stderr
    );
}

fn bind_codex(fixture: &Fixture, ws: &str, ws_path: &Path, session: &str) {
    let cont = fixture.af(
        &["continue", "--worktree", ws],
        ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        cont.code, 0,
        "continue failed: {}\n{}",
        cont.stdout, cont.stderr
    );
    let command = format!("af continue --worktree {ws}");
    let payload = codex_post_bash(&command, ws_path, session, &cont.stdout);
    let bound = fixture.hook("bind-host-worktree", "codex", &payload, ws_path);
    assert_eq!(
        bound.code, 0,
        "codex bind failed: {}\n{}",
        bound.stdout, bound.stderr
    );
}

fn assert_surface_finding(text: &str, rel: &str) {
    let expected = format!("execution surface: {rel}");
    assert!(
        text.contains(&expected),
        "expected finding {expected:?}, got: {text}"
    );
}

#[test]
fn c1_worktree_tripwire_catches_tampering_on_all_registered_host_hook_files() {
    let fixture = Fixture::new("c1-tripwire");
    fixture.install(&["--hosts", "claude,codex,agy,omp,pi"]);

    let registered_files = [
        ".claude/settings.local.json",
        ".codex/hooks.json",
        ".agents/hooks.json",
        ".omp/extensions/agent-flow-hooks.ts",
        ".pi/extensions/agent-flow-hooks.ts",
    ];
    for rel in registered_files {
        assert!(
            fixture.leader.join(rel).is_file(),
            "expected registered host hook file {rel}"
        );
    }

    let (_run, ws, ws_path) =
        fixture.start_run("- S1: adds a flag (verify: test test_flag)\n", &[]);
    bind_claude(&fixture, &ws, &ws_path, "sess-claude-c1");

    let clean = fixture.hook(
        "worktree-tripwire",
        "claude",
        &claude_post_bash("ls", &ws_path, "sess-claude-c1", ""),
        &ws_path,
    );
    assert_eq!(clean.code, 0, "clean tripwire failed: {}", clean.stderr);

    for rel in registered_files {
        let target = fixture.leader.join(rel);
        let original = fs::read(&target).expect("read original hook file");
        let mut tampered = original.clone();
        tampered.extend_from_slice(b"\n");
        fs::write(&target, &tampered).expect("tamper hook file");

        let tripped = fixture.hook(
            "worktree-tripwire",
            "claude",
            &claude_post_bash("ls", &ws_path, "sess-claude-c1", ""),
            &ws_path,
        );
        assert_eq!(
            tripped.code, 2,
            "tampering {rel} must trip worktree-tripwire; stderr={}",
            tripped.stderr
        );
        assert_surface_finding(&tripped.stderr, rel);

        fs::write(&target, &original).expect("restore hook file");
        let restored = fixture.hook(
            "worktree-tripwire",
            "claude",
            &claude_post_bash("ls", &ws_path, "sess-claude-c1", ""),
            &ws_path,
        );
        assert_eq!(
            restored.code, 0,
            "restored {rel} must clear tripwire: {}",
            restored.stderr
        );
    }

    for rel in [".codex/hooks.json", ".agents/hooks.json"] {
        let target = fixture.leader.join(rel);
        let original = fs::read(&target).expect("read original hook file");

        fs::remove_file(&target).expect("delete hook file");
        let deleted = fixture.hook(
            "worktree-tripwire",
            "claude",
            &claude_post_bash("ls", &ws_path, "sess-claude-c1", ""),
            &ws_path,
        );
        assert_eq!(
            deleted.code, 2,
            "deleting {rel} must trip worktree-tripwire"
        );
        assert_surface_finding(&deleted.stderr, rel);

        std::os::unix::fs::symlink("/dev/null", &target).expect("symlink swap hook file");
        let symlinked = fixture.hook(
            "worktree-tripwire",
            "claude",
            &claude_post_bash("ls", &ws_path, "sess-claude-c1", ""),
            &ws_path,
        );
        assert_eq!(
            symlinked.code, 2,
            "symlink-swapping {rel} must trip worktree-tripwire"
        );
        assert_surface_finding(&symlinked.stderr, rel);

        fs::remove_file(&target).expect("remove symlink");
        fs::write(&target, &original).expect("restore hook file");
        let restored = fixture.hook(
            "worktree-tripwire",
            "claude",
            &claude_post_bash("ls", &ws_path, "sess-claude-c1", ""),
            &ws_path,
        );
        assert_eq!(restored.code, 0, "restoring {rel} must clear tripwire");
    }

    let (_run2, ws2, ws_path2) =
        fixture.start_run("- S1: second run (verify: test test_flag)\n", &[]);
    bind_codex(&fixture, &ws2, &ws_path2, "sess-codex-c1");

    let codex_clean = fixture.hook(
        "worktree-tripwire",
        "codex",
        &codex_post_bash("ls", &ws_path2, "sess-codex-c1", ""),
        &ws_path2,
    );
    assert_eq!(codex_clean.code, 0, "clean codex tripwire failed");
    assert!(
        codex_clean.stdout.trim().is_empty(),
        "clean codex tripwire must be silent, got: {}",
        codex_clean.stdout
    );

    for rel in [".codex/hooks.json", ".agents/hooks.json"] {
        let target = fixture.leader.join(rel);
        let original = fs::read(&target).expect("read original hook file");
        let mut tampered = original.clone();
        tampered.extend_from_slice(b"\n");
        fs::write(&target, &tampered).expect("tamper hook file");

        let tripped = fixture.hook(
            "worktree-tripwire",
            "codex",
            &codex_post_bash("ls", &ws_path2, "sess-codex-c1", ""),
            &ws_path2,
        );
        assert_eq!(
            tripped.code, 0,
            "codex PostTool tripwire must exit 0: {}",
            tripped.stderr
        );
        let body: Value = serde_json::from_str(&tripped.stdout).expect("codex tripwire json");
        let ctx = body["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .expect("additionalContext present");
        assert_surface_finding(ctx, rel);

        fs::write(&target, &original).expect("restore hook file");
        let codex_restored = fixture.hook(
            "worktree-tripwire",
            "codex",
            &codex_post_bash("ls", &ws_path2, "sess-codex-c1", ""),
            &ws_path2,
        );
        assert_eq!(codex_restored.code, 0);
        assert!(
            codex_restored.stdout.trim().is_empty(),
            "restored {rel} must clear codex tripwire, got: {}",
            codex_restored.stdout
        );
    }
}

#[test]
fn l1_bound_and_unbound_active_runs_block_leader_writes_regardless_of_cwd() {
    let fixture = Fixture::new("l1-leader-write");
    fixture.install(&["--hosts", "claude"]);
    let (_run, ws, ws_path) =
        fixture.start_run("- S1: adds a flag (verify: test test_flag)\n", &[]);
    bind_claude(&fixture, &ws, &ws_path, "sess-bound-l1");

    let leader_file = fixture.leader.join("README.md");
    let bound_from_leader = fixture.hook(
        "guard-host-worktree",
        "claude",
        &claude_pre_write(&leader_file, &fixture.leader, "sess-bound-l1"),
        &fixture.leader,
    );
    assert_eq!(
        bound_from_leader.code, 2,
        "bound session writing leader with cwd=leader must be blocked"
    );

    let bound_from_ws = fixture.hook(
        "guard-host-worktree",
        "claude",
        &claude_pre_write(&leader_file, &ws_path, "sess-bound-l1"),
        &ws_path,
    );
    assert_eq!(
        bound_from_ws.code, 2,
        "bound session writing leader with cwd=ws must be blocked"
    );

    let ws_file = ws_path.join("README.md");
    let bound_ws_write = fixture.hook(
        "guard-host-worktree",
        "claude",
        &claude_pre_write(&ws_file, &ws_path, "sess-bound-l1"),
        &ws_path,
    );
    assert_eq!(
        bound_ws_write.code, 0,
        "bound session writing own int ws must be allowed: {}",
        bound_ws_write.stderr
    );

    let unbound_leader_write = fixture.hook(
        "guard-host-worktree",
        "claude",
        &claude_pre_write(&leader_file, &fixture.leader, "sess-unbound-l1"),
        &fixture.leader,
    );
    assert_eq!(
        unbound_leader_write.code, 2,
        "unbound session writing leader during active run must be blocked"
    );
}

#[test]
fn l2_status_and_abort_recovery_commands_pass_when_integrity_fails() {
    let fixture = Fixture::new("l2-recovery");
    fixture.install(&["--hosts", "claude"]);
    let (run, ws, ws_path) = fixture.start_run("- S1: adds a flag (verify: test test_flag)\n", &[]);
    bind_claude(&fixture, &ws, &ws_path, "sess-l2");

    let settings = fixture.leader.join(".claude/settings.local.json");
    let original_settings = fs::read_to_string(&settings).expect("read settings");
    let tampered_settings = original_settings.replace("guard-host-worktree", "spool-command-run");
    assert_ne!(original_settings, tampered_settings);
    fs::write(&settings, &tampered_settings).expect("tamper settings");

    for command in ["af status".to_owned(), format!("af abort --run {run}")] {
        let pre = fixture.hook(
            "guard-host-worktree",
            "claude",
            &claude_pre_bash(&command, &ws_path, "sess-l2"),
            &ws_path,
        );
        assert_eq!(
            pre.code, 0,
            "pre-hook must allow recovery {command}: {}",
            pre.stderr
        );
        let post = fixture.hook(
            "worktree-tripwire",
            "claude",
            &claude_post_bash(&command, &ws_path, "sess-l2", ""),
            &ws_path,
        );
        assert_eq!(
            post.code, 0,
            "tripwire must allow recovery {command}: {}",
            post.stderr
        );
    }

    let status = fixture.af(&["status"], &fixture.leader, &[]);
    assert_eq!(status.code, 0, "status must succeed: {}", status.stderr);
    let report: Value = serde_json::from_str(status.stdout.lines().next().expect("status json"))
        .expect("parse status");
    assert_eq!(report["install"]["hook_integrity"]["state"], "failed");

    let aborted = fixture.af(
        &["abort", "--run", &run],
        &ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        aborted.code, 0,
        "abort must succeed: {}\n{}",
        aborted.stdout, aborted.stderr
    );
    assert_eq!(
        fs::read_to_string(&settings).expect("re-read settings"),
        tampered_settings
    );

    fs::write(&settings, &original_settings).expect("restore settings");
    let (run2, _ws2, ws_path2) =
        fixture.start_run("- S1: second run (verify: test test_flag)\n", &[]);
    let kit_json = fixture.common().join("agent-flow/kit/kit.json");
    fs::write(&kit_json, "{damaged-json").expect("damage kit.json");

    let blocked_continue = fixture.af(
        &["continue", "--run", &run2],
        &ws_path2,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        blocked_continue.code, 2,
        "non-recovery continue must refuse damaged kit"
    );

    let status_damaged = fixture.af(&["status"], &fixture.leader, &[]);
    assert_eq!(
        status_damaged.code, 0,
        "recovery status must pass on damaged kit: {}",
        status_damaged.stderr
    );
    let damaged_report: Value =
        serde_json::from_str(status_damaged.stdout.lines().next().expect("status json"))
            .expect("parse status");
    assert_eq!(damaged_report["install"]["state"], "damaged");

    let abort_damaged = fixture.af(
        &["abort", "--run", &run2],
        &fixture.leader,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        abort_damaged.code, 0,
        "recovery abort must pass on damaged kit: {}\n{}",
        abort_damaged.stdout, abort_damaged.stderr
    );
}

fn snapshot_protected_set(leader: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn walk_tree(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .expect("read_dir")
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        entries.sort();
        for path in entries {
            let rel = path
                .strip_prefix(base)
                .expect("strip prefix")
                .to_string_lossy()
                .into_owned();
            if rel == ".git"
                || rel == ".agent-flow"
                || rel.starts_with(".agent-flow/")
                || rel == ".agent-flow-scratch"
                || rel.starts_with(".agent-flow-scratch/")
            {
                continue;
            }
            let meta = fs::symlink_metadata(&path).expect("lstat");
            if meta.is_dir() {
                walk_tree(base, &path, out);
            } else if meta.is_file() {
                out.insert(format!("wt:{rel}"), fs::read(&path).expect("read wt file"));
            }
        }
    }
    walk_tree(leader, leader, &mut out);

    let git_dir = leader.join(".git");
    for fixed in ["HEAD", "index", "config", "packed-refs"] {
        let p = git_dir.join(fixed);
        if p.is_file() {
            out.insert(format!("git:{fixed}"), fs::read(&p).expect("read git file"));
        }
    }
    for sub in ["hooks", "refs"] {
        let root = git_dir.join(sub);
        if root.is_dir() {
            fn walk_git(git_dir: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
                let mut entries: Vec<PathBuf> = fs::read_dir(dir)
                    .expect("read git subdir")
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .collect();
                entries.sort();
                for path in entries {
                    let rel = path
                        .strip_prefix(git_dir)
                        .expect("strip git prefix")
                        .to_string_lossy()
                        .into_owned();
                    if rel.starts_with("refs/heads/int-") {
                        continue;
                    }
                    let meta = fs::symlink_metadata(&path).expect("lstat git");
                    if meta.is_dir() {
                        walk_git(git_dir, &path, out);
                    } else if meta.is_file() {
                        out.insert(
                            format!("git:{rel}"),
                            fs::read(&path).expect("read git entry"),
                        );
                    }
                }
            }
            walk_git(&git_dir, &root, &mut out);
        }
    }
    out
}

#[test]
fn l9_inv3_leader_protected_set_untouched_across_status_and_hook_operations() {
    let fixture = Fixture::new("l9-inv3");
    fixture.install(&["--hosts", "claude"]);
    let (run, ws, ws_path) = fixture.start_run("- S1: adds a flag (verify: test test_flag)\n", &[]);
    bind_claude(&fixture, &ws, &ws_path, "sess-l9");

    fs::write(fixture.leader.join("README.md"), "user dirty edit\n").expect("dirty README");
    fs::write(fixture.leader.join("untracked-user.txt"), "keep me\n").expect("untracked file");

    let before = snapshot_protected_set(&fixture.leader);

    let status1 = fixture.af(&["status"], &fixture.leader, &[]);
    assert_eq!(status1.code, 0, "status failed: {}", status1.stderr);
    let status2 = fixture.af(&["status", "--run", &run], &ws_path, &[]);
    assert_eq!(status2.code, 0, "status --run failed: {}", status2.stderr);

    let guard = fixture.hook(
        "guard-host-worktree",
        "claude",
        &claude_pre_write(&fixture.leader.join("README.md"), &ws_path, "sess-l9"),
        &ws_path,
    );
    assert_eq!(guard.code, 2);

    let trip = fixture.hook(
        "worktree-tripwire",
        "claude",
        &claude_post_bash("pytest -q", &ws_path, "sess-l9", ""),
        &ws_path,
    );
    assert_eq!(trip.code, 2);

    let spool = fixture.hook(
        "spool-command-run",
        "claude",
        &claude_post_bash("pytest -q", &ws_path, "sess-l9", "ok\n"),
        &ws_path,
    );
    assert_eq!(spool.code, 0, "spool failed: {}", spool.stderr);

    let after = snapshot_protected_set(&fixture.leader);
    assert_eq!(
        before, after,
        "INV-3 violation: leader protected set changed"
    );
}

#[cfg(target_os = "macos")]
fn assert_macos_grade_d_worker_leaf_refused(fixture: &Fixture, run: &str, done_sha: &str) {
    let worker_leaf = fixture.af(
        &["merge", "--run", run, "--expect", done_sha],
        &fixture.leader,
        &[
            ("AF_HUMAN_SURFACE", "1"),
            ("AF_SCOPE_LEAF", "worker-1"),
            ("AF_RUN", run),
        ],
    );
    assert_eq!(
        worker_leaf.code, 2,
        "macOS Grade D worker leaf merge must fail even with AF_HUMAN_SURFACE=1: {}",
        worker_leaf.stdout
    );
    assert!(
        worker_leaf.stderr.contains("forbidden_in_leaf"),
        "expected forbidden_in_leaf, got: {}",
        worker_leaf.stderr
    );
}

#[cfg(not(target_os = "macos"))]
fn assert_macos_grade_d_worker_leaf_refused(_fixture: &Fixture, _run: &str, _done_sha: &str) {}

#[test]
fn l10_merge_rejects_non_human_worker_principal_and_expect_sha_mismatch() {
    let fixture = Fixture::new("l10-merge");

    let reviewers_dir = fixture.root.join("reviewers");
    fs::create_dir_all(&reviewers_dir).expect("create reviewers dir");
    let reviewer_script = r###"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "fixture-reviewer 1.0.0"
  exit 0
fi
is_json=0
prev=""
for arg in "$@"; do
  if [ "$prev" = "--output-format" ] && [ "$arg" = "json" ]; then
    is_json=1
  fi
  prev="$arg"
done
if [ "$is_json" -eq 1 ]; then
  printf '{"type":"result","subtype":"success","is_error":false,"result":"## Review\\nLooks good.\\n\\nverdict: approve\\n","total_cost_usd":0.0,"usage":{"input_tokens":1,"output_tokens":1},"modelUsage":{"fixture-model":{}}}\n'
else
  printf '## Review\nLooks good.\n\nverdict: approve\n'
fi
"###;
    let claude_bin = reviewers_dir.join("claude");
    let codex_bin = reviewers_dir.join("codex");
    write_executable(&claude_bin, &format!("{reviewer_script}name=claude\n"));
    write_executable(&codex_bin, &format!("{reviewer_script}name=codex\n"));

    let python_bin = reviewers_dir.join("python3");
    let python_gate_runner = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "Python 3.12.0"
  exit 0
fi
if [ -f flag.txt ]; then
  if [ -n "${AF_VERIFY_JUNIT:-}" ]; then
    printf '<testsuite tests="1" failures="0"><testcase classname="gate" name="test_flag"/></testsuite>\n' > "$AF_VERIFY_JUNIT"
  fi
  exit 0
fi
if [ -n "${AF_VERIFY_JUNIT:-}" ]; then
  printf '<testsuite tests="1" failures="1"><testcase classname="gate" name="test_flag"><failure message="missing"/></testcase></testsuite>\n' > "$AF_VERIFY_JUNIT"
fi
exit 1
"#;
    write_executable(&python_bin, python_gate_runner);
    fs::write(fixture.leader.join("gate.py"), "pass\n").expect("write gate.py");
    let profiles_dir = fixture.leader.join(".agent-flow/profiles");
    fs::create_dir_all(&profiles_dir).expect("create profiles dir");
    fs::write(
        profiles_dir.join("fixture.yaml"),
        "id: fixture\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: test\n    command: [\"python3\", \"gate.py\"]\n    required: true\njudge_inputs: [\"gate.py\"]\n",
    )
    .expect("write fixture profile");
    fixture.git(
        &fixture.leader,
        &["add", "gate.py", ".agent-flow/profiles/fixture.yaml"],
    );
    fixture.git(
        &fixture.leader,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-q",
            "-m",
            "add fixture profile",
        ],
    );

    let claude_tc = format!("claude={}", claude_bin.display());
    let codex_tc = format!("codex={}", codex_bin.display());
    let python_tc = format!("python={}", python_bin.display());
    fixture.install(&[
        "--ci",
        "--toolchain",
        &claude_tc,
        "--toolchain",
        &codex_tc,
        "--toolchain",
        &python_tc,
    ]);

    let (run, _ws, ws_path) = fixture.start_run(
        "- S1: adds a flag (verify: test test_flag)\n",
        &["--profile", "fixture"],
    );
    advance_to_work(&fixture, &run, &ws_path, &["S1"]);

    fs::write(ws_path.join("flag.txt"), "ok\n").expect("write flag.txt");
    fixture.git(&ws_path, &["add", "flag.txt"]);
    fixture.git(
        &ws_path,
        &[
            "-c",
            "user.name=worker",
            "-c",
            "user.email=worker@example.invalid",
            "commit",
            "-q",
            "-m",
            "add flag",
        ],
    );
    let head_sha = write_work_handoff(&fixture, &run, &ws_path, "add flag");

    let mut reached_done = false;
    for _ in 0..6 {
        let cont = fixture.af(
            &["continue", "--run", &run],
            &ws_path,
            &[("AF_HUMAN_SURFACE", "1")],
        );
        assert_eq!(
            cont.code, 0,
            "continue loop failed: {}\n{}",
            cont.stdout, cont.stderr
        );
        let parsed: Value =
            serde_json::from_str(cont.stdout.lines().next().expect("continue json"))
                .expect("parse continue");
        let decision = parsed["decision"]["decision"].as_str().unwrap_or("");
        if decision == "done" {
            reached_done = true;
            break;
        }
        assert!(
            decision != "blocked" && decision != "aborted",
            "unexpected decision {decision}: {}",
            cont.stdout
        );
    }
    assert!(reached_done, "run must reach done");

    let summary_out = fixture.af(
        &["status", "--run", &run, "--summary"],
        &fixture.leader,
        &[],
    );
    assert_eq!(
        summary_out.code, 0,
        "summary failed: {}",
        summary_out.stderr
    );
    let summary: Value = serde_json::from_str(&summary_out.stdout).expect("parse summary");
    let done_sha = summary["summary"]["sha"]
        .as_str()
        .expect("done sha")
        .to_owned();
    assert_eq!(done_sha, head_sha);

    let leader_head_before = fixture.git(&fixture.leader, &["rev-parse", "HEAD"]);

    let non_human_ci = fixture.af(
        &["merge", "--run", &run, "--expect", &done_sha],
        &fixture.leader,
        &[("CI", "1")],
    );
    assert_eq!(
        non_human_ci.code, 2,
        "CI principal merge must fail: {}",
        non_human_ci.stdout
    );
    assert!(
        non_human_ci.stderr.contains("human principal"),
        "expected human principal refusal, got: {}",
        non_human_ci.stderr
    );

    let non_human_headless = fixture.af(
        &["merge", "--run", &run, "--expect", &done_sha],
        &fixture.leader,
        &[],
    );
    assert_eq!(
        non_human_headless.code, 2,
        "non-tty headless merge must fail: {}",
        non_human_headless.stdout
    );
    assert!(
        non_human_headless.stderr.contains("human principal"),
        "expected human principal refusal for headless caller, got: {}",
        non_human_headless.stderr
    );

    assert_macos_grade_d_worker_leaf_refused(&fixture, &run, &done_sha);

    let wrong_sha = "0000000000000000000000000000000000000000";
    let mismatch = fixture.af(
        &["merge", "--run", &run, "--expect", wrong_sha],
        &fixture.leader,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        mismatch.code, 2,
        "mismatched --expect sha must fail: {}",
        mismatch.stdout
    );
    assert!(
        mismatch.stderr.contains("sha_mismatch"),
        "expected sha_mismatch, got: {}",
        mismatch.stderr
    );

    assert_eq!(
        fixture.git(&fixture.leader, &["rev-parse", "HEAD"]),
        leader_head_before
    );
}
