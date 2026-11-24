use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use af_core::ledger::sha256_hex;
use serde_json::{Value, json};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

const CORE_KIT_17: [&str; 17] = [
    "app-shell-error-contract",
    "clean-architecture-core",
    "code-generation-discipline",
    "code-review",
    "codebase-design",
    "comment-authoring-discipline",
    "ddd-architecture",
    "diagnosing-bugs",
    "domain-modeling",
    "grilling",
    "ideation-partner",
    "qa",
    "resolving-merge-conflicts",
    "security-audit",
    "solid-architecture-review",
    "tdd",
    "to-prd",
];

const CODING_13: [&str; 13] = [
    "app-shell-error-contract",
    "clean-architecture-core",
    "code-generation-discipline",
    "code-review",
    "codebase-design",
    "comment-authoring-discipline",
    "ddd-architecture",
    "diagnosing-bugs",
    "qa",
    "resolving-merge-conflicts",
    "security-audit",
    "solid-architecture-review",
    "tdd",
];

struct Fixture {
    root: PathBuf,
    home: PathBuf,
    state: PathBuf,
    repo: PathBuf,
    common: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = loop {
            let index = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("af-core-kit-skills-{}-{index}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path.canonicalize().unwrap(),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        };
        let home = root.join("home");
        let state = root.join("state");
        let repo = root.join("repo");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&state).unwrap();
        fs::create_dir_all(&repo).unwrap();

        let f = Self {
            root,
            home,
            state,
            repo: repo.clone(),
            common: repo.join(".git"),
        };
        f.git(&["init", "-q", "-b", "main"]);
        f.git(&["config", "user.name", "Test"]);
        f.git(&["config", "user.email", "test@example.com"]);
        fs::write(f.repo.join("README.md"), "# fixture\n").unwrap();
        f.git(&["add", "-A"]);
        f.git(&["commit", "-q", "-m", "init"]);

        let install = f.af(&f.repo, &["install"]);
        expect_status(&install, 0);
        f
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&self.repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn commit_all(&self, msg: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", msg]);
    }

    fn af(&self, cwd: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_af"))
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("AGENT_FLOW_STATE_ROOT", &self.state)
            .current_dir(cwd)
            .output()
            .unwrap()
    }

    fn hook(&self, cwd: &Path, name: &str, payload: &Value) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_af"))
            .args(["hook", name, "--host", "claude"])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("AGENT_FLOW_STATE_ROOT", &self.state)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(serde_json::to_string(payload).unwrap().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn write_spec(&self) -> PathBuf {
        let path = self.root.join("spec.md");
        fs::write(
            &path,
            "# Spec\n\n- S1: Implement fixture behavior cleanly (verify: manual)\n",
        )
        .unwrap();
        path
    }

    fn records(&self, run: &str) -> Vec<Value> {
        let ledger = self
            .common
            .join("agent-flow")
            .join("runs")
            .join(run)
            .join("ledger.jsonl");
        let text = fs::read_to_string(ledger).unwrap();
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn bundle_dir(&self, run: &str) -> PathBuf {
        self.common
            .join("agent-flow")
            .join("runs")
            .join(run)
            .join("bundle")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn expect_status(out: &Output, code: i32) {
    assert_eq!(
        out.status.code(),
        Some(code),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn first_json(out: &Output) -> Value {
    let line = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .to_owned();
    serde_json::from_str(&line).unwrap_or_else(|e| {
        panic!(
            "invalid json ({e}): stdout={:?} stderr={:?}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn post_read_event(ws: &Path, path: &Path, session: &str) -> Value {
    let text = fs::read_to_string(path).unwrap();
    let lines = text.matches('\n').count() + 1;
    json!({
        "session_id": session,
        "cwd": ws.display().to_string(),
        "tool_name": "Read",
        "hook_event_name": "PostToolUse",
        "tool_use_id": "toolu_read",
        "tool_input": { "file_path": path.display().to_string() },
        "tool_response": {
            "type": "text",
            "file": {
                "filePath": path.display().to_string(),
                "content": text,
                "startLine": 1,
                "numLines": lines,
                "totalLines": lines
            }
        }
    })
}

#[test]
fn all_17_embedded_core_kit_skills_pass_skill_check_and_install_index() {
    let f = Fixture::new();

    // `af install` index must include agent-flow + all 17 Core-Kit skills with 0 conflicts,
    // and must NOT treat `assets/skills/UPSTREAM.md` as a skill directory.
    let index: Value =
        serde_json::from_slice(&fs::read(f.repo.join(".agent-flow/skills/index.json")).unwrap())
            .unwrap();
    assert_eq!(index["conflicts"], json!([]));
    let names: Vec<&str> = index["skills"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert!(names.contains(&"agent-flow"), "{names:?}");
    assert!(!names.contains(&"UPSTREAM.md"), "{names:?}");
    for skill in CORE_KIT_17 {
        assert!(names.contains(&skill), "missing kit skill {skill}");
    }

    // Verify `ideation-partner` is inline (<= 4096 B) with no skip_when, and all 13 coding
    // skills carry skip_when.mode = [doc, general].
    let ideation_body = af_install::asset_bytes("skills/ideation-partner/SKILL.md").unwrap();
    assert!(
        ideation_body.len() <= 4096,
        "ideation-partner must fit inline"
    );
    let ideation_manifest = af_decl::yaml::load(
        af_install::asset_bytes("skills/ideation-partner/manifest.yaml").unwrap(),
        "ideation-partner/manifest.yaml",
        0,
    )
    .unwrap()
    .to_json();
    assert!(ideation_manifest["skip_when"].is_null());
    for skill in CODING_13 {
        let m = af_decl::yaml::load(
            af_install::asset_bytes(&format!("skills/{skill}/manifest.yaml")).unwrap(),
            "manifest.yaml",
            0,
        )
        .unwrap()
        .to_json();
        assert_eq!(
            m["skip_when"]["mode"],
            json!(["doc", "general"]),
            "{skill} skip_when.mode mismatch"
        );
    }

    // Declare and attach all 17 embedded Core-Kit skills across nodes in team.yaml.
    let mut team = String::from("schema: 1\nskills:\n");
    for skill in CORE_KIT_17 {
        team.push_str(&format!("  - {{ name: {skill}, source: kit }}\n"));
    }
    team.push_str(
        "attach:\n  core-stage1@1:\n    plan: [ideation-partner, grilling, domain-modeling, to-prd, codebase-design, ddd-architecture]\n    work: [code-generation-discipline, tdd, comment-authoring-discipline, clean-architecture-core, app-shell-error-contract, diagnosing-bugs, resolving-merge-conflicts]\n    review: [code-review, solid-architecture-review, security-audit, qa]\n",
    );
    fs::write(f.repo.join(".agent-flow/team.yaml"), team).unwrap();

    let check = f.af(&f.repo, &["skill", "check"]);
    expect_status(&check, 0);
    let report = first_json(&check);
    assert_eq!(report["ok"], json!(true), "{report}");
    assert_eq!(report["errors"], json!([]), "{report}");
}

#[test]
fn embedded_kit_skills_materialize_companions_and_record_skill_read() {
    let f = Fixture::new();
    fs::write(
        f.repo.join(".agent-flow/team.yaml"),
        "schema: 1\nskills:\n  - { name: security-audit, source: kit }\n  - { name: app-shell-error-contract, source: kit }\nattach:\n  core-stage1@1:\n    plan: [security-audit, app-shell-error-contract]\n",
    )
    .unwrap();
    f.commit_all("attach kit skills");

    let spec = f.write_spec();
    let start = f.af(
        &f.repo,
        &[
            "start",
            "--composition",
            "core-stage1",
            "--spec",
            spec.to_str().unwrap(),
        ],
    );
    expect_status(&start, 0);
    let started = first_json(&start);
    let run = started["run"].as_str().unwrap().to_owned();
    let ws = PathBuf::from(started["ws"]["path"].as_str().unwrap());

    let records = f.records(&run);
    let pinned = records
        .iter()
        .find(|r| r["type"] == "bundle.pinned")
        .expect("bundle.pinned")["payload"]
        .clone();
    assert_eq!(pinned["skills_form"]["plan"], json!("index"));

    let sa_files: Vec<&str> = pinned["skills"]["security-audit"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["path"].as_str())
        .collect();
    assert!(
        sa_files.contains(&"references/ATTACK-CLASSES.md"),
        "{sa_files:?}"
    );
    assert!(
        sa_files.contains(&"references/FULL-AUDIT-SETUP.md"),
        "{sa_files:?}"
    );
    assert!(
        sa_files.contains(&"references/report-schema.json"),
        "{sa_files:?}"
    );
    assert!(
        sa_files.contains(&"scripts/validate-findings.cjs"),
        "{sa_files:?}"
    );
    assert!(
        sa_files.contains(&"scripts/validate-coverage-ledger.cjs"),
        "{sa_files:?}"
    );

    let app_files: Vec<&str> = pinned["skills"]["app-shell-error-contract"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["path"].as_str())
        .collect();
    for rel in [
        "references/android.md",
        "references/ios.md",
        "references/react.md",
        "references/react-native.md",
    ] {
        assert!(app_files.contains(&rel), "missing {rel} in {app_files:?}");
    }

    let bundle_skills = f.bundle_dir(&run).join("skills");
    let sa_skill_md = bundle_skills.join("security-audit/SKILL.md");
    let sa_attack = bundle_skills.join("security-audit/references/ATTACK-CLASSES.md");
    let app_android = bundle_skills.join("app-shell-error-contract/references/android.md");
    assert!(!bundle_skills.join("security-audit/manifest.yaml").exists());
    assert_eq!(
        fs::read(&sa_attack).unwrap(),
        af_install::asset_bytes("skills/security-audit/references/ATTACK-CLASSES.md").unwrap()
    );
    assert_eq!(
        fs::read(&app_android).unwrap(),
        af_install::asset_bytes("skills/app-shell-error-contract/references/android.md").unwrap()
    );

    // Bind owner session on `plan` and record host Read events on materialized kit companions.
    let cont = f.af(&ws, &["continue", "--run", &run]);
    expect_status(&cont, 0);
    let bind_payload = json!({
        "session_id": "sess-owner",
        "cwd": ws.display().to_string(),
        "tool_name": "Bash",
        "hook_event_name": "PostToolUse",
        "tool_use_id": "toolu_bind",
        "tool_input": { "command": format!("af continue --run {run}") },
        "tool_response": {
            "stdout": String::from_utf8_lossy(&cont.stdout),
            "stderr": "",
            "interrupted": false
        }
    });
    expect_status(&f.hook(&ws, "bind-host-worktree", &bind_payload), 0);

    for path in [&sa_skill_md, &sa_attack, &app_android] {
        let ev = post_read_event(&ws, path, "sess-owner");
        expect_status(&f.hook(&ws, "spool-command-run", &ev), 0);
    }
    expect_status(&f.af(&ws, &["continue", "--run", &run]), 0);

    let reads: Vec<Value> = f
        .records(&run)
        .into_iter()
        .filter(|r| r["type"] == "skill.read")
        .map(|r| r["payload"].clone())
        .collect();
    assert_eq!(reads.len(), 3, "{reads:?}");
    assert_eq!(reads[0]["skill"], "security-audit");
    assert_eq!(reads[0]["file"], "SKILL.md");
    assert_eq!(reads[0]["coverage"], "full");
    assert_eq!(reads[1]["skill"], "security-audit");
    assert_eq!(reads[1]["file"], "references/ATTACK-CLASSES.md");
    assert_eq!(reads[1]["coverage"], "full");
    assert_eq!(
        reads[1]["sha256"],
        sha256_hex(
            af_install::asset_bytes("skills/security-audit/references/ATTACK-CLASSES.md").unwrap()
        )
    );
    assert_eq!(reads[2]["skill"], "app-shell-error-contract");
    assert_eq!(reads[2]["file"], "references/android.md");
    assert_eq!(reads[2]["coverage"], "full");
}

#[test]
fn import_from_host_promotes_manifestless_skill_and_pins_companions() {
    let f = Fixture::new();

    // 1. Local promotion from ~/.agents/skills/<name> (manifest-less chrisbanes/skills fixture).
    let host_agents = f.home.join(".agents/skills/compose-state-and-effects");
    fs::create_dir_all(host_agents.join("references")).unwrap();
    let big_body = format!(
        "---\nname: compose-state-and-effects\ndescription: Use for Compose state ownership.\n---\n\n# Compose State\n\n{}",
        "State hoisting rule line for testing index mode.\n".repeat(100)
    );
    let state_ref = "# State Ownership\n\nHoist state to the lowest common ancestor.\n";
    let effects_ref = "# Effects\n\nKey LaunchedEffect on immutable inputs.\n";
    fs::write(host_agents.join("SKILL.md"), &big_body).unwrap();
    fs::write(host_agents.join("references/state.md"), state_ref).unwrap();
    fs::write(host_agents.join("references/effects.md"), effects_ref).unwrap();

    let dry = f.af(
        &f.repo,
        &[
            "skill",
            "import",
            "--from-host",
            "compose-state-and-effects",
            "--dry-run",
        ],
    );
    expect_status(&dry, 0);
    let dry_json = first_json(&dry);
    assert_eq!(dry_json["dry_run"], json!(true));
    assert_eq!(dry_json["tier"], json!("local"));
    assert_eq!(dry_json["files"], json!(3));
    assert!(
        !f.repo
            .join(".agent-flow/local-skills/compose-state-and-effects")
            .exists()
    );

    let imported = f.af(
        &f.repo,
        &[
            "skill",
            "import",
            "--from-host",
            "compose-state-and-effects",
        ],
    );
    expect_status(&imported, 0);
    let imp_json = first_json(&imported);
    assert_eq!(imp_json["ok"], json!(true));
    assert_eq!(imp_json["tier"], json!("local"));
    assert_eq!(
        imp_json["from"],
        json!("~/.agents/skills/compose-state-and-effects")
    );
    assert_eq!(
        imp_json["to"],
        json!(".agent-flow/local-skills/compose-state-and-effects")
    );
    assert_eq!(imp_json["unchanged"], json!(false));

    // Host root is never registered in place.
    assert!(!f.repo.join(".agent-flow/skills.local.yaml").exists());
    assert_eq!(
        fs::read_to_string(
            f.repo
                .join(".agent-flow/local-skills/compose-state-and-effects/references/state.md")
        )
        .unwrap(),
        state_ref
    );

    // Re-importing identical tree is idempotent.
    let again = f.af(
        &f.repo,
        &[
            "skill",
            "import",
            "--from-host",
            "compose-state-and-effects",
        ],
    );
    expect_status(&again, 0);
    assert_eq!(first_json(&again)["unchanged"], json!(true));

    // 2. User-tier promotion from ~/.claude/skills/<name> with --user.
    let host_claude = f.home.join(".claude/skills/compose-performance");
    fs::create_dir_all(host_claude.join("references")).unwrap();
    let perf_body = "---\nname: compose-performance\ndescription: Use for Compose performance.\n---\n\n# Compose Performance\n\nCheck stability reports.\n";
    let stab_ref = "# Stability\n\nPrefer immutable models.\n";
    fs::write(host_claude.join("SKILL.md"), perf_body).unwrap();
    fs::write(host_claude.join("references/stability.md"), stab_ref).unwrap();

    let imp_user = f.af(
        &f.repo,
        &[
            "skill",
            "import",
            "--from-host",
            "compose-performance",
            "--user",
        ],
    );
    expect_status(&imp_user, 0);
    let user_json = first_json(&imp_user);
    assert_eq!(user_json["tier"], json!("user"));
    assert_eq!(
        user_json["from"],
        json!("~/.claude/skills/compose-performance")
    );
    assert_eq!(
        fs::read_to_string(
            f.state
                .join("skills/compose-performance/references/stability.md")
        )
        .unwrap(),
        stab_ref
    );

    // Attach both imported manifest-less skills (no `skills:` path registration needed; placement registers!).
    fs::write(
        f.repo.join(".agent-flow/skills.local.yaml"),
        "schema: 1\nattach:\n  core-stage1@1:\n    plan: [compose-state-and-effects, compose-performance]\n",
    )
    .unwrap();
    let spec = f.write_spec();
    let start = f.af(
        &f.repo,
        &[
            "start",
            "--composition",
            "core-stage1",
            "--spec",
            spec.to_str().unwrap(),
        ],
    );
    expect_status(&start, 0);
    let run = first_json(&start)["run"].as_str().unwrap().to_owned();
    let bundle_skills = f.bundle_dir(&run).join("skills");
    assert_eq!(
        fs::read_to_string(bundle_skills.join("compose-state-and-effects/references/state.md"))
            .unwrap(),
        state_ref
    );
    assert_eq!(
        fs::read_to_string(bundle_skills.join("compose-state-and-effects/references/effects.md"))
            .unwrap(),
        effects_ref
    );
    assert_eq!(
        fs::read_to_string(bundle_skills.join("compose-performance/references/stability.md"))
            .unwrap(),
        stab_ref
    );
}

#[test]
fn import_from_host_refuses_symlinks_disallowed_files_and_conflicts() {
    let f = Fixture::new();

    // Missing host skill -> rc 2.
    expect_status(
        &f.af(
            &f.repo,
            &["skill", "import", "--from-host", "no-such-skill"],
        ),
        2,
    );

    // Symlink inside host skill -> refused by safe_tree, nothing copied.
    let sym_dir = f.home.join(".agents/skills/bad-symlink");
    fs::create_dir_all(sym_dir.join("references")).unwrap();
    fs::write(
        sym_dir.join("SKILL.md"),
        "---\nname: bad-symlink\ndescription: x\n---\n# Bad\n",
    )
    .unwrap();
    symlink(sym_dir.join("SKILL.md"), sym_dir.join("references/link.md")).unwrap();
    expect_status(
        &f.af(&f.repo, &["skill", "import", "--from-host", "bad-symlink"]),
        2,
    );
    assert!(!f.repo.join(".agent-flow/local-skills/bad-symlink").exists());

    // Disallowed root file outside safe_tree -> refused, nothing copied.
    let extra_dir = f.home.join(".claude/skills/bad-root-file");
    fs::create_dir_all(&extra_dir).unwrap();
    fs::write(
        extra_dir.join("SKILL.md"),
        "---\nname: bad-root-file\ndescription: x\n---\n# Bad\n",
    )
    .unwrap();
    fs::write(extra_dir.join("README.md"), "not in safe_tree\n").unwrap();
    expect_status(
        &f.af(
            &f.repo,
            &["skill", "import", "--from-host", "bad-root-file"],
        ),
        2,
    );
    assert!(
        !f.repo
            .join(".agent-flow/local-skills/bad-root-file")
            .exists()
    );

    // Conflicting copies in both ~/.agents/skills and ~/.claude/skills -> refused.
    for (root, body) in [
        (
            ".agents/skills/dual-skill",
            "---\nname: dual-skill\ndescription: a\n---\n# A\n",
        ),
        (
            ".claude/skills/dual-skill",
            "---\nname: dual-skill\ndescription: b\n---\n# B\n",
        ),
    ] {
        let d = f.home.join(root);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("SKILL.md"), body).unwrap();
    }
    expect_status(
        &f.af(&f.repo, &["skill", "import", "--from-host", "dual-skill"]),
        2,
    );
    assert!(!f.repo.join(".agent-flow/local-skills/dual-skill").exists());

    // Existing destination with different files -> refused without overwriting.
    let good = f.home.join(".agents/skills/existing-skill");
    fs::create_dir_all(&good).unwrap();
    fs::write(
        good.join("SKILL.md"),
        "---\nname: existing-skill\ndescription: new\n---\n# New\n",
    )
    .unwrap();
    let dest = f.repo.join(".agent-flow/local-skills/existing-skill");
    fs::create_dir_all(&dest).unwrap();
    fs::write(
        dest.join("SKILL.md"),
        "---\nname: existing-skill\ndescription: mine\n---\n# Mine\n",
    )
    .unwrap();
    expect_status(
        &f.af(
            &f.repo,
            &["skill", "import", "--from-host", "existing-skill"],
        ),
        2,
    );
    assert_eq!(
        fs::read_to_string(dest.join("SKILL.md")).unwrap(),
        "---\nname: existing-skill\ndescription: mine\n---\n# Mine\n"
    );

    let empty_host = f.home.join(".agents/skills/empty-dest-skill");
    fs::create_dir_all(empty_host.join("references")).unwrap();
    fs::write(
        empty_host.join("SKILL.md"),
        "---\nname: empty-dest-skill\ndescription: ok\n---\n# Empty Dest\n",
    )
    .unwrap();
    fs::write(empty_host.join("references/note.md"), "note\n").unwrap();
    fs::create_dir_all(f.repo.join(".agent-flow/local-skills/empty-dest-skill")).unwrap();
    expect_status(
        &f.af(
            &f.repo,
            &["skill", "import", "--from-host", "empty-dest-skill"],
        ),
        0,
    );
    assert_eq!(
        fs::read_to_string(
            f.repo
                .join(".agent-flow/local-skills/empty-dest-skill/references/note.md")
        )
        .unwrap(),
        "note\n"
    );

    let local_entries: Vec<String> = fs::read_dir(f.repo.join(".agent-flow/local-skills"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        local_entries
            .iter()
            .all(|n| !af_install::fsutil::is_staging_name(n)),
        "leftover staging dirs: {local_entries:?}"
    );
}
