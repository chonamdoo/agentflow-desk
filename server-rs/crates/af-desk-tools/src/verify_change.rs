use crate::completion_report::{
    CommandOutput, CommandRunner, CommandSpec, ProcessCommandRunner, ReportOptions,
    ensure_clean_working_tree, generate_scoped_report, run_git_raw, run_git_trimmed,
};
use af_journey_runner::schema::{JourneyTier, StepTier, parse_and_validate_journey};
use af_review_gate::{
    git_io::{load_git_diff_and_paths, load_policy_from_base_blob, resolve_commit_sha},
    manifest::{DiffIntegrity, ManifestBuildInput, ReviewManifest, build_manifest},
    policy::DEFAULT_POLICY_REL_PATH,
    readiness::{DIRECTORY_ENV, Target, private_directory, review_pair},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
const USAGE: &str = "verify-change [--round N] --plan <base-ref> | verify-change [--round N] <base-ref> <project> <run> <left.json> <right.json>";

fn manifest(root: &Path, base_ref: &str, head: &str, round: u8) -> Result<ReviewManifest, String> {
    ensure_clean_working_tree(root)?;
    let base_tip = resolve_commit_sha(root, base_ref)?;
    let base = run_git_trimmed(root, &["merge-base", &base_tip, head])?;
    if base == head {
        return Err("empty_change".into());
    }
    let policy = load_policy_from_base_blob(root, &base, DEFAULT_POLICY_REL_PATH)?;
    let diff = load_git_diff_and_paths(root, &base, &base, head, Some(8 * 1024 * 1024))?;
    let m = build_manifest(&ManifestBuildInput {
        base_sha: &base,
        head_sha: head,
        range_base_sha: &base,
        round,
        diff_text: &diff.diff_text,
        expected_paths: Some(&diff.expected_paths),
        diff_truncated: diff.truncated,
        policy: &policy.policy,
        policy_sha256: Some(&policy.policy_sha256),
    });
    if m.integrity != DiffIntegrity::Complete || m.reviewable_paths().is_empty() {
        return Err("incomplete_or_empty_diff".into());
    }
    if !m.secret_excluded_paths().is_empty() || !m.policy_paths_touched.is_empty() {
        return Err("human_review_required".into());
    }
    Ok(m)
}

fn regressions(root: &Path, sha: &str) -> Result<BTreeSet<String>, String> {
    let files = run_git_raw(
        root,
        &[
            "ls-tree",
            "-r",
            "--name-only",
            "-z",
            sha,
            "--",
            "tests/journeys/regression/",
        ],
    )?;
    Ok(files
        .split_terminator('\0')
        .filter(|p| p.ends_with(".journey.json") && !p.ends_with("/TEMPLATE.journey.json"))
        .map(String::from)
        .collect())
}

fn checked_output(root: &Path, path: &str, out: &str) -> Result<(), String> {
    let invalid = || format!("missing_or_mismatched_steps: {path}");
    let raw = fs::read_to_string(root.join(path)).map_err(|_| invalid())?;
    let spec = parse_and_validate_journey(&raw).map_err(|_| invalid())?;
    let expected = spec
        .steps
        .iter()
        .filter(|step| step.tier != StepTier::T1)
        .count();
    let result: Value = serde_json::from_str(out).map_err(|_| invalid())?;
    let reports = result["reports"].as_array().ok_or_else(invalid)?;
    if !spec.tiers.contains(&JourneyTier::T0Fake)
        || expected == 0
        || result["t0"] != "pass"
        || reports.len() != 1
        || reports[0]["id"] != spec.id
        || reports[0]["stepsExecuted"].as_u64() != Some(expected as u64)
    {
        return Err(invalid());
    }
    Ok(())
}

struct CheckedRunner<'a>(&'a mut dyn CommandRunner);
impl CommandRunner for CheckedRunner<'_> {
    fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String> {
        let out = self.0.run(spec)?;
        if !out.succeeded() {
            return Err(format!("{} failed (exit {})", spec.id, out.exit_code));
        }
        if let Some(path) = spec.id.strip_prefix("journey:") {
            checked_output(&spec.cwd, path, &out.stdout)?;
        }
        Ok(out)
    }
}

fn submission(root: &Path, file: &str) -> Result<String, String> {
    let path = Path::new(file);
    let error = "invalid_review_file";
    let meta = path.symlink_metadata().map_err(|_| error)?;
    if !meta.is_file()
        || meta.len() > 1048576
        || path.canonicalize().map_err(|_| error)?.starts_with(root)
    {
        return Err(error.into());
    }
    let mut s = String::new();
    fs::File::open(path)
        .and_then(|file| file.take(1048577).read_to_string(&mut s))
        .map_err(|_| error)?;
    if s.len() > 1048576 {
        return Err(error.into());
    }
    Ok(s)
}

fn verify(
    root: &Path,
    dir: &Path,
    args: [&str; 5],
    round: u8,
    target_dir: Option<PathBuf>,
    runner: &mut dyn CommandRunner,
) -> Result<Value, String> {
    let [base, project, run, left, right] = args;
    let head = resolve_commit_sha(root, "HEAD")?;
    let target = Target::new(project, run, &head)?;
    let dir = private_directory(dir, root)?;
    let path = target.path(&dir);
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|_| "lock_unavailable")?;
    lock.try_lock().map_err(|_| "verification_busy")?;
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err("cannot_revoke_receipt".into()),
    }
    let m = manifest(root, base, &head, round)?;
    let pair = review_pair(&m, [&submission(root, left)?, &submission(root, right)?])?;
    let suites = regressions(root, &head)?;
    let count = suites.len();
    if count == 0
        || !regressions(root, &m.base_sha)?.is_subset(&suites)
        || suites
            .iter()
            .any(|p| !root.join(p).symlink_metadata().is_ok_and(|m| m.is_file()))
    {
        return Err("missing_regressions".into());
    }
    let options = ReportOptions {
        repo_root: Some(root.to_owned()),
        base_ref: m.base_sha.clone(),
        cargo_target_dir: target_dir,
        strict: true,
        ..Default::default()
    };
    let report = generate_scoped_report(
        &options,
        &mut CheckedRunner(runner),
        Some(suites.into_iter().collect()),
    )?;
    if report.commit_sha != head
        || report.base_sha != m.base_sha
        || report.environment.runner_bin_sha256.is_none()
        || report.environment.server_bin_sha256.is_none()
        || report.summary.journeys_passed != count
        || report.commands.len() != count + 4
        || report
            .commands
            .iter()
            .any(|c| c.status != "executed" || c.exit_code != Some(0))
        || ![
            "lint",
            "policy_model",
            "check_model_drift",
            "build_server_and_runner",
        ]
        .iter()
        .all(|id| report.commands.iter().any(|c| c.id == *id))
    {
        return Err("incomplete_execution".into());
    }
    let bytes = serde_json::to_vec(&report).map_err(|_| "report_encoding")?;
    let receipt = pair.receipt(target, count, &bytes)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|_| "cannot_stage_receipt")?;
    tmp.write_all(&receipt)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| "receipt_write_failed")?;
    if resolve_commit_sha(root, "HEAD")? != head
        || manifest(root, base, &head, round)?.canonical_sha256() != m.canonical_sha256()
    {
        return Err("checkout_changed".into());
    }
    tmp.persist(&path).map_err(|_| "cannot_publish_receipt")?;
    Ok(
        json!({"head_sha":head,"base_sha":m.base_sha,"regressions":count,"receipt":path.file_name().and_then(|s|s.to_str()),"report_sha256":af_review_gate::sha256_hex(&bytes)}),
    )
}

fn ensure_root(root: &Path) -> Result<(), String> {
    if !run_git_raw(root, &["rev-parse", "--show-prefix"])?
        .trim_end_matches(['\r', '\n'])
        .is_empty()
    {
        return Err("run_at_repo_root".into());
    }
    Ok(())
}

fn execute(args: &[String]) -> Result<Value, String> {
    let root = env::current_dir()
        .and_then(|p| p.canonicalize())
        .map_err(|_| "invalid_working_directory")?;
    ensure_root(&root)?;
    let (round, args) = match args {
        [flag, value, rest @ ..] if flag == "--round" => {
            let n = value.parse::<u8>().map_err(|_| "invalid_round")?;
            if !(1..=af_review_gate::rounds::MAX_REVIEW_ROUNDS).contains(&n) {
                return Err("invalid_round".into());
            }
            (n, rest)
        }
        _ => (1, args),
    };
    match args {
        [flag, base] if flag == "--plan" => {
            let head = resolve_commit_sha(&root, "HEAD")?;
            let m = manifest(&root, base, &head, round)?;
            Ok(
                json!({"base_sha":m.base_sha,"head_sha":head,"manifest_sha256":m.canonical_sha256(),"round":m.round,"paths":m.reviewable_paths()}),
            )
        }
        [base, project, run, a, b] => verify(
            &root,
            &PathBuf::from(env::var_os(DIRECTORY_ENV).ok_or("missing_evidence_directory")?),
            [base, project, run, a, b],
            round,
            env::var_os("CARGO_TARGET_DIR").map(PathBuf::from),
            &mut ProcessCommandRunner,
        ),
        _ => Err(USAGE.into()),
    }
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    if matches!(args,[flag] if flag=="--help" || flag=="-h") {
        let _ = writeln!(stdout, "{USAGE}");
        return 0;
    }
    match execute(args) {
        Ok(result) => {
            if writeln!(stdout, "{result}").is_ok() {
                0
            } else {
                1
            }
        }
        Err(error) => {
            let _ = writeln!(stderr, "verify-change: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journey(tiers: &[&str]) -> String {
        let steps = tiers
            .iter()
            .enumerate()
            .map(|(i, tier)| {
                json!({
                    "id":format!("s{i}"), "tier":tier, "actor":"clientA", "intent":"read",
                    "api":{"method":"GET","path":"/api/snapshot","expectStatus":200}
                })
            })
            .collect::<Vec<_>>();
        json!({"schemaVersion":1,"id":"smoke","title":"run", "category":"regression",
            "ciBucket":"ci2","clients":["clientA"],"tiers":["T0_fake","T1_live"],"steps":steps})
        .to_string()
    }

    #[test]
    fn only_exact_nonempty_fake_step_counts_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let check = |tiers: &[&str], count: usize| {
            fs::write(dir.path().join("spec"), journey(tiers)).unwrap();
            let out = json!({"t0":"pass","reports":[{"id":"smoke","stepsExecuted":count}]});
            checked_output(dir.path(), "spec", &out.to_string()).is_ok()
        };
        let mixed = ["T0", "both", "T1"];
        let accepted: Vec<_> = (0..=3).filter(|n| check(&mixed, *n)).collect();
        assert_eq!(accepted, vec![2]);
        assert!(!check(&["T1"], 1));
        assert!(!check(&["unknown"], 1));
        assert!(!check(&[], 1));
    }

    struct Fixture(&'static str);
    impl CommandRunner for Fixture {
        fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String> {
            if self.0 == "dirty" && spec.id.starts_with("journey:") {
                fs::write(spec.cwd.join("untracked"), b"changed").unwrap();
            }
            let count = match self.0 {
                "empty" => 0,
                "partial" => 1,
                "extra" => 3,
                _ => 2,
            };
            let id = if self.0 == "wrong" { "other" } else { "smoke" };
            let stdout =
                json!({"t0":"pass","reports":[{"id":id,"stepsExecuted":count}]}).to_string();
            Ok(CommandOutput {
                stdout,
                stderr: String::new(),
                exit_code: i32::from(spec.id == self.0),
                terminated_by_signal: None,
            })
        }
    }

    #[test]
    fn verify_change_publishes_only_current_success_and_revokes_on_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let root = dir.join("repo");
        fs::create_dir_all(root.join("tests/journeys/regression")).unwrap();
        fs::create_dir_all(root.join("tools")).unwrap();
        fs::write(
            root.join("tests/journeys/regression/test.journey.json"),
            journey(&["T0", "both", "T1"]),
        )
        .unwrap();
        fs::write(root.join("tools/ci-unrun-tests-pending.txt"), "").unwrap();
        let git = |args: &[&str]| run_git_raw(&root, args).unwrap().trim().to_string();
        git(&["init", "-q"]);
        ensure_root(&root).unwrap();
        assert_eq!(
            ensure_root(&root.join("tools")).unwrap_err(),
            "run_at_repo_root"
        );
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        let commit = || {
            git(&["add", "."]);
            git(&["-c", "commit.gpgsign=false", "commit", "-qm", "test"]);
            git(&["rev-parse", "HEAD"])
        };
        let base = commit();
        fs::write(root.join("feature.rs"), "fn example() {}\n").unwrap();
        let head = commit();
        let m = manifest(&root, &base, &head, 1).unwrap();
        assert_ne!(
            m.canonical_sha256(),
            manifest(&root, &base, &head, 2).unwrap().canonical_sha256()
        );
        let review = |id: &str| {
            let p = dir.join(id);
            fs::write(&p,json!({"reviewer":{"provider":id,"model":id,"session":id},"head_sha":head,"manifest_sha256":m.canonical_sha256(),"round":1,"verdict":"approve","coverage":[{"path":"feature.rs","state":{"status":"reviewed"}}]}).to_string()).unwrap();
            p.to_str().unwrap().to_owned()
        };
        let (a, b) = (review("alpha"), review("beta"));
        let bins = dir.join("target/debug");
        fs::create_dir_all(&bins).unwrap();
        for bin in ["af-desk-server", "af-journey-runner"] {
            fs::write(
                bins.join(format!("{bin}{}", env::consts::EXE_SUFFIX)),
                b"fixture",
            )
            .unwrap();
        }
        let check = |mode| {
            verify(
                &root,
                &dir,
                [&base, "desk", "r", &a, &b],
                1,
                Some(dir.join("target")),
                &mut Fixture(mode),
            )
        };
        let target = Target::new("desk", "r", &head).unwrap();
        let path = target.path(&dir);
        for mode in [
            "build_server_and_runner",
            "empty",
            "wrong",
            "partial",
            "extra",
            "dirty",
        ] {
            assert_eq!(check("success").unwrap()["regressions"], 1);
            let bytes = fs::read(&path).unwrap();
            assert!(target.accepts(&bytes));
            assert!(!String::from_utf8(bytes).unwrap().contains("alpha"));
            assert!(check(mode).is_err());
            assert!(!path.exists());
        }
        fs::remove_file(root.join("untracked")).unwrap();
        check("success").unwrap();
        fs::write(&b, "{}").unwrap();
        assert!(check("success").is_err());
        assert!(!path.exists());
        assert!(private_directory(&root, &root).is_err());
    }
}
