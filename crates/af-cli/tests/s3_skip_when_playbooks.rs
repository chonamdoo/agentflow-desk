use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Map, Value, json};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = base.join(format!("af-s3-{prefix}-{}-{nanos}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn af_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_af"))
}

fn clean_path() -> String {
    std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned())
}

struct CmdOut {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_cmd(bin: &Path, args: &[&str], cwd: &Path, home: &Path) -> CmdOut {
    let state = home.join("af-state");
    let _ = fs::create_dir_all(&state);
    let out = Command::new(bin)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", clean_path())
        .env("HOME", home)
        .env("AGENT_FLOW_STATE_ROOT", &state)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap();
    CmdOut {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", clean_path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn stage_kit_when_probe_unsupported(leader: &Path, common: &Path, origin: &Path) {
    let kit_dir = common.join("agent-flow/kit");
    let bin_dir = kit_dir.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let installed = bin_dir.join("af");
    let origin_bytes = fs::read(origin).unwrap();
    fs::write(&installed, &origin_bytes).unwrap();
    fs::set_permissions(&installed, fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("af", bin_dir.join("afx")).unwrap();

    fs::create_dir_all(leader.join(".agent-flow/bin")).unwrap();
    for name in ["af", "afx", "agent-flow"] {
        std::os::unix::fs::symlink(&installed, leader.join(".agent-flow/bin").join(name)).unwrap();
    }

    let mut files = BTreeMap::new();
    let mut skill_names = Vec::new();
    let mut pins = Map::new();
    for path in af_install::asset_paths() {
        let bytes = af_install::asset_bytes(&path).unwrap();
        let digest = af_core::ledger::sha256_hex(bytes);
        if path == "pricing.json" || path.starts_with("schemas/") {
            pins.insert(path.clone(), Value::String(digest.clone()));
        }
        if let Some(rest) = path.strip_prefix("skills/")
            && let Some(first) = rest.split('/').next()
            && !skill_names.contains(&first.to_owned())
        {
            skill_names.push(first.to_owned());
        }
        let keep = path.starts_with("skills/")
            || path.starts_with("templates/")
            || path == "profiles/base.yaml";
        if keep {
            let rel = format!(".agent-flow/{path}");
            let dst = leader.join(&rel);
            fs::create_dir_all(dst.parent().unwrap()).unwrap();
            fs::write(&dst, bytes).unwrap();
            files.insert(rel, digest);
        }
    }

    let index = af_install::skills::build(leader, &skill_names);
    fs::write(
        leader.join(".agent-flow/skills/index.json"),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();

    fs::create_dir_all(leader.join(".claude")).unwrap();
    let claude_val = af_install::claude::merge(None, &installed, true).unwrap();
    fs::write(
        leader.join(".claude/settings.local.json"),
        serde_json::to_vec_pretty(&claude_val).unwrap(),
    )
    .unwrap();
    fs::create_dir_all(leader.join(".claude/skills")).unwrap();
    std::os::unix::fs::symlink(
        "../../.agent-flow/skills/agent-flow",
        leader.join(".claude/skills/agent-flow"),
    )
    .unwrap();

    let proj = af_install::claude::expected_projection(&installed, true);
    let claude_digest = af_install::claude::projection_digest(&proj);
    let mut regs = Map::new();
    regs.insert(
        "claude".into(),
        json!({"file": ".claude/settings.local.json", "digest": claude_digest}),
    );

    fs::create_dir_all(leader.join(".git/info")).unwrap();
    let exclude = af_install::exclude::rewrite(b"", &["/.claude/"]).unwrap();
    fs::write(leader.join(".git/info/exclude"), exclude).unwrap();
    fs::write(
        common.join("agent-flow/gitconfig"),
        af_install::install::GITCONFIG,
    )
    .unwrap();

    let receipt = af_install::records::Receipt {
        generation: 1,
        files,
        notified: BTreeMap::new(),
    };
    fs::write(
        kit_dir.join("kit-assets.json"),
        serde_json::to_vec(&receipt.to_value()).unwrap(),
    )
    .unwrap();

    let excluded = af_install::toolchain::Excluded { roots: Vec::new() };
    let path_str = clean_path();
    let tools = af_install::toolchain::probe(
        &af_install::toolchain::TOOLCHAIN,
        Some(&path_str),
        &BTreeMap::new(),
        &excluded,
    )
    .unwrap();
    let providers = af_install::toolchain::probe(
        &af_install::toolchain::PROVIDERS,
        Some(&path_str),
        &BTreeMap::new(),
        &excluded,
    )
    .unwrap();

    let origin_digest = af_core::ledger::sha256_hex(&origin_bytes);
    let record = json!({
        "schema": af_install::kitjson::SCHEMA,
        "generation": 1,
        "kit": {
            "name": "agent-flow",
            "version": env!("CARGO_PKG_VERSION"),
            "target": af_install::install::target_triple(),
            "artifact_digest": origin_digest,
            "capabilities": ["afdesk/1"],
            "build": af_install::install::build_provenance(),
        },
        "kit_origin": {
            "kind": af_install::kitjson::origin_kind(origin),
            "path": origin.to_string_lossy(),
            "version": env!("CARGO_PKG_VERSION"),
            "sha256": origin_digest,
        },
        "root": {"leader": leader.to_string_lossy(), "common_dir": common.to_string_lossy()},
        "installed_at": "2026-11-22T00:00:00Z",
        "updated_at": "2026-11-22T00:00:00Z",
        "profile": {"selected": Value::Null, "selected_by": "none", "installed": []},
        "hooks": {"enabled": true, "hosts": ["claude"]},
        "managed_hooks": af_install::claude::managed_hooks_record(true),
        "host_registrations": Value::Object(regs),
        "binary": {
            "path": installed.to_string_lossy(),
            "sha256": origin_digest,
            "size": origin_bytes.len(),
            "links": [
                leader.join(".agent-flow/bin/af").to_string_lossy(),
                leader.join(".agent-flow/bin/agent-flow").to_string_lossy()
            ],
        },
        "git_config_global_digest": af_core::ledger::sha256_hex(af_install::install::GITCONFIG.as_bytes()),
        "toolchain": tools,
        "providers": providers,
        "asset_pins": Value::Object(pins),
        "root_context": "opt-in",
    });
    let record_bytes = serde_json::to_vec(&record).unwrap();
    af_install::kitjson::KitRecord::parse(&record_bytes).unwrap();
    fs::write(kit_dir.join("kit.json"), record_bytes).unwrap();
}

fn read_ledger_records(common: &Path, run: &str) -> Vec<Value> {
    let raw =
        fs::read_to_string(common.join(format!("agent-flow/runs/{run}/ledger.jsonl"))).unwrap();
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect()
}

fn write_project_skill(leader: &Path, name: &str, body: &str, manifest: &str) {
    let dir = leader.join(".agent-flow/project-skills").join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), body).unwrap();
    fs::write(dir.join("manifest.yaml"), manifest).unwrap();
}

#[test]
fn preset_list_and_dry_run_cover_all_11_playbooks() {
    let tmp = TempDir::new("preset");
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();

    let listed = run_cmd(
        &af_bin(),
        &["skill", "preset", "list", "--json"],
        tmp.path(),
        &home,
    );
    assert_eq!(
        listed.code, 0,
        "list failed: {}{}",
        listed.stdout, listed.stderr
    );
    let body: Value = serde_json::from_str(&listed.stdout).unwrap();
    let names: Vec<&str> = body["presets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec![
            "android-agent",
            "backend-agent",
            "base-engineering",
            "doc-agent",
            "flutter-agent",
            "general-assistant",
            "generic-bootstrap",
            "ios-agent",
            "review-agent",
            "rn-agent",
            "web-agent",
        ]
    );

    for name in ["doc-agent", "general-assistant", "generic-bootstrap"] {
        let shown = run_cmd(
            &af_bin(),
            &["skill", "preset", name, "--dry-run"],
            tmp.path(),
            &home,
        );
        assert_eq!(
            shown.code, 0,
            "preset {name} failed: {}{}",
            shown.stdout, shown.stderr
        );
        assert!(
            shown.stdout.contains("schema: 1"),
            "{name}: {}",
            shown.stdout
        );
    }

    let missing = run_cmd(
        &af_bin(),
        &["skill", "preset", "does-not-exist", "--dry-run"],
        tmp.path(),
        &home,
    );
    assert_ne!(missing.code, 0);
}

#[test]
fn doc_stage1_and_compiler_arch_skip_skills_in_bundle_and_render_emitted_and_pin_experience() {
    let tmp = TempDir::new("skip-e2e");
    let root = tmp.path();
    let home = root.join("home");
    let leader = root.join("leader");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&leader).unwrap();
    git(&leader, &["init", "-q", "-b", "main"]);
    git(&leader, &["config", "user.name", "tester"]);
    git(&leader, &["config", "user.email", "tester@example.com"]);
    fs::write(leader.join("README.md"), "base\n").unwrap();

    write_project_skill(
        &leader,
        "clean-architecture-core",
        "# Clean Architecture\n",
        "name: clean-architecture-core\nskip_when:\n  mode: [doc, general]\n  architecture: [none, custom, compiler]\n",
    );
    write_project_skill(
        &leader,
        "ddd-architecture",
        "# DDD Architecture\n",
        "name: ddd-architecture\nskip_when:\n  mode: [doc, general]\n  architecture: [none, custom, compiler]\n",
    );
    write_project_skill(
        &leader,
        "app-shell-error-contract",
        "# App Shell Error Contract\n",
        "name: app-shell-error-contract\nskip_when:\n  mode: [doc, general]\n  architecture: [none, compiler, cli, library]\n",
    );
    write_project_skill(
        &leader,
        "ideation-partner",
        "# Ideation Partner\n",
        "name: ideation-partner\n",
    );

    let exp_dir = leader.join(".agent-flow/experience/rust-compiler");
    fs::create_dir_all(&exp_dir).unwrap();
    fs::write(exp_dir.join("INDEX.md"), "# Rust Compiler Experience\n").unwrap();
    fs::write(exp_dir.join("EXPERIENCE.md"), "Prefer Arena SoA layouts.\n").unwrap();

    fs::write(
        leader.join(".agent-flow/team.yaml"),
        r#"schema: 1
architecture: compiler
skills:
  - {name: clean-architecture-core, source: repo, path: .agent-flow/project-skills/clean-architecture-core}
  - {name: ddd-architecture, source: repo, path: .agent-flow/project-skills/ddd-architecture}
  - {name: app-shell-error-contract, source: repo, path: .agent-flow/project-skills/app-shell-error-contract}
  - {name: ideation-partner, source: repo, path: .agent-flow/project-skills/ideation-partner}
attach:
  doc-stage1@1:
    work: [clean-architecture-core, ddd-architecture, app-shell-error-contract, ideation-partner]
  core-stage1@1:
    work: [clean-architecture-core, ddd-architecture, app-shell-error-contract, ideation-partner]
"#,
    )
    .unwrap();

    git(&leader, &["add", "-A"]);
    git(
        &leader,
        &["commit", "-q", "-m", "init with skills and experience"],
    );

    let origin = af_bin();
    let common = leader.join(".git");
    let inst = run_cmd(&origin, &["install"], &leader, &home);
    if inst.code != 0 {
        assert!(
            cfg!(not(target_os = "linux")) && inst.stderr.contains("the probe exited"),
            "install failed: {}{}",
            inst.stdout,
            inst.stderr
        );
        stage_kit_when_probe_unsupported(&leader, &common, &origin);
    }
    let installed = common.join("agent-flow/kit/bin/af");

    let spec_path = root.join("doc-spec.md");
    fs::write(
        &spec_path,
        "- DOC-1: publish architecture RFC (verify: manual)\n",
    )
    .unwrap();
    let spec_arg = spec_path.to_str().unwrap();

    let st_doc = run_cmd(
        &installed,
        &["start", "--composition", "doc-stage1@1", "--spec", spec_arg],
        &leader,
        &home,
    );
    assert_eq!(
        st_doc.code, 0,
        "doc-stage1 start failed: {}{}",
        st_doc.stdout, st_doc.stderr
    );
    let doc_body: Value = serde_json::from_str(st_doc.stdout.lines().next().unwrap()).unwrap();
    let doc_run = doc_body["run"].as_str().unwrap().to_owned();
    let doc_ws = PathBuf::from(doc_body["ws"]["path"].as_str().unwrap());

    if doc_ws.join(".agent-flow/spec.md").is_file() {
        git(&doc_ws, &["add", "-f", "--", ".agent-flow/spec.md"]);
        git(
            &doc_ws,
            &[
                "-c",
                "user.name=w",
                "-c",
                "user.email=w@e",
                "commit",
                "-q",
                "-m",
                "spec",
            ],
        );
    }
    let cont_doc = run_cmd(&installed, &["continue", "--run", &doc_run], &leader, &home);
    assert_eq!(
        cont_doc.code, 0,
        "doc-stage1 continue 1 failed: {}{}",
        cont_doc.stdout, cont_doc.stderr
    );
    let cont_doc2 = run_cmd(&installed, &["continue", "--run", &doc_run], &leader, &home);
    assert_eq!(
        cont_doc2.code, 0,
        "doc-stage1 continue 2 failed: {}{}",
        cont_doc2.stdout, cont_doc2.stderr
    );

    let doc_recs = read_ledger_records(&common, &doc_run);
    let doc_bundle = doc_recs
        .iter()
        .find(|r| r["type"] == "bundle.pinned")
        .expect("bundle.pinned");
    assert_eq!(
        doc_bundle["payload"]["skills_skipped"]["work"],
        json!([
            {"name": "clean-architecture-core", "reason": "mode:doc"},
            {"name": "ddd-architecture", "reason": "mode:doc"},
            {"name": "app-shell-error-contract", "reason": "mode:doc"},
        ])
    );
    assert!(doc_bundle["payload"]["skills"]["ideation-partner"].is_object());
    assert!(doc_bundle["payload"]["skills"]["clean-architecture-core"].is_null());

    let doc_exp_index = common.join(format!(
        "agent-flow/runs/{doc_run}/bundle/experience/rust-compiler/INDEX.md"
    ));
    let doc_exp_body = common.join(format!(
        "agent-flow/runs/{doc_run}/bundle/experience/rust-compiler/EXPERIENCE.md"
    ));
    assert!(doc_exp_index.is_file());
    assert!(doc_exp_body.is_file());

    let doc_render = doc_recs
        .iter()
        .find(|r| r["type"] == "render.emitted")
        .unwrap_or_else(|| panic!("missing render.emitted in ledger: {doc_recs:?}"));
    assert_eq!(
        doc_render["payload"]["skipped_skills"],
        json!([
            {"name": "clean-architecture-core", "reason": "mode:doc"},
            {"name": "ddd-architecture", "reason": "mode:doc"},
            {"name": "app-shell-error-contract", "reason": "mode:doc"},
        ])
    );
    let render_rel = doc_render["payload"]["render_ref"]["path"]
        .as_str()
        .unwrap();
    let render_text = fs::read_to_string(common.join("agent-flow").join(render_rel)).unwrap();
    assert!(render_text.contains("bundle/experience/rust-compiler/INDEX.md"));
    assert!(render_text.contains("bundle/experience/rust-compiler/EXPERIENCE.md"));

    let st_code = run_cmd(
        &installed,
        &[
            "start",
            "--composition",
            "core-stage1@1",
            "--spec",
            spec_arg,
        ],
        &leader,
        &home,
    );
    assert_eq!(
        st_code.code, 0,
        "core-stage1 start failed: {}{}",
        st_code.stdout, st_code.stderr
    );
    let code_body: Value = serde_json::from_str(st_code.stdout.lines().next().unwrap()).unwrap();
    let code_run = code_body["run"].as_str().unwrap().to_owned();
    let code_recs = read_ledger_records(&common, &code_run);
    let code_bundle = code_recs
        .iter()
        .find(|r| r["type"] == "bundle.pinned")
        .expect("bundle.pinned");
    assert_eq!(
        code_bundle["payload"]["skills_skipped"]["work"],
        json!([
            {"name": "clean-architecture-core", "reason": "architecture:compiler"},
            {"name": "ddd-architecture", "reason": "architecture:compiler"},
            {"name": "app-shell-error-contract", "reason": "architecture:compiler"},
        ])
    );
    assert!(code_bundle["payload"]["skills"]["ideation-partner"].is_object());
    assert!(code_bundle["payload"]["skills"]["clean-architecture-core"].is_null());
}
