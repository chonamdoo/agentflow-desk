use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

const EXPECTED_HEADER: &str = "model\tsync_commit\tcovered_files\tcovered_symbols\texternal_refs\tack_drift_commit\tack_drift_files\tack_drift_reason";
const EXTERNAL_PREFIX: &str = "external_repo:";
const DRIFT_BANNER: &str = "verification drift vs. code change";

#[derive(Debug, Clone, PartialEq, Eq)]
struct CoverageRow {
    model: String,
    sync_commit: String,
    covered_files: Vec<String>,
    covered_symbols: Vec<String>,
    external_refs: Vec<String>,
    ack_drift_commit: Option<String>,
    ack_drift_files: Vec<String>,
    ack_drift_reason: Option<String>,
}

#[derive(Debug, Clone)]
struct CliArgs {
    repo_root: PathBuf,
    coverage_path: PathBuf,
    strict: bool,
}

#[derive(Debug, Default)]
struct CheckReport {
    lines: Vec<String>,
    failures: usize,
    acknowledged_drifts: usize,
}

fn parse_optional_cell(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "-" {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parse_list_cell(raw: &str, sep: char, line_no: usize, col: &str) -> Result<Vec<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "-" {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for part in trimmed.split(sep) {
        let item = part.trim();
        if item.is_empty() {
            return Err(format!("line {line_no}: empty entry in {col}"));
        }
        items.push(item.to_string());
    }
    Ok(items)
}

fn validate_local_rel_path(path: &str, line_no: usize) -> Result<(), String> {
    if path.starts_with(EXTERNAL_PREFIX) {
        return Err(format!(
            "line {line_no}: external_repo entry '{path}' must be in external_refs column"
        ));
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return Err(format!(
            "line {line_no}: covered_files path '{path}' must be relative"
        ));
    }
    for comp in p.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(format!(
                "line {line_no}: covered_files path '{path}' contains forbidden path component"
            ));
        }
    }
    Ok(())
}

fn parse_coverage_tsv(content: &str) -> Result<Vec<CoverageRow>, String> {
    let mut lines = content.lines().enumerate().peekable();
    let Some((_, first_line)) = lines.find(|(_, l)| !l.trim().is_empty()) else {
        return Err("coverage.tsv is empty".to_string());
    };
    if first_line.trim_end_matches('\r') != EXPECTED_HEADER {
        return Err(format!(
            "invalid coverage.tsv header: expected '{EXPECTED_HEADER}', got '{first_line}'"
        ));
    }

    let mut rows = Vec::new();
    let mut seen_models = BTreeSet::new();
    for (idx, raw_line) in lines {
        let line_no = idx + 1;
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 8 {
            return Err(format!(
                "line {line_no}: expected 8 tab-separated columns, got {}",
                cols.len()
            ));
        }
        let model = cols[0].trim().to_string();
        if model.is_empty() {
            return Err(format!("line {line_no}: model name must not be empty"));
        }
        if !seen_models.insert(model.clone()) {
            return Err(format!("line {line_no}: duplicate model '{model}'"));
        }
        let sync_commit = cols[1].trim().to_string();
        if sync_commit.is_empty() || sync_commit == "-" {
            return Err(format!(
                "line {line_no}: model '{model}' missing sync_commit"
            ));
        }
        let covered_files = parse_list_cell(cols[2], ',', line_no, "covered_files")?;
        for f in &covered_files {
            validate_local_rel_path(f, line_no)?;
        }
        let covered_symbols = parse_list_cell(cols[3], ';', line_no, "covered_symbols")?;
        let external_refs = parse_list_cell(cols[4], ',', line_no, "external_refs")?;
        for ext in &external_refs {
            if !ext.starts_with(EXTERNAL_PREFIX) || ext.len() <= EXTERNAL_PREFIX.len() {
                return Err(format!(
                    "line {line_no}: external_refs entry '{ext}' must start with '{EXTERNAL_PREFIX}'"
                ));
            }
        }
        if covered_files.is_empty() && external_refs.is_empty() {
            return Err(format!(
                "line {line_no}: model '{model}' must declare covered_files or external_refs"
            ));
        }
        let ack_drift_commit = parse_optional_cell(cols[5]);
        let ack_drift_files = parse_list_cell(cols[6], ',', line_no, "ack_drift_files")?;
        for f in &ack_drift_files {
            validate_local_rel_path(f, line_no)?;
        }
        let ack_drift_reason = parse_optional_cell(cols[7]);
        let has_any_ack =
            ack_drift_commit.is_some() || !ack_drift_files.is_empty() || ack_drift_reason.is_some();
        if has_any_ack
            && (ack_drift_commit.is_none()
                || ack_drift_files.is_empty()
                || ack_drift_reason.is_none())
        {
            return Err(format!(
                "line {line_no}: model '{model}' has incomplete ack_drift fields"
            ));
        }
        rows.push(CoverageRow {
            model,
            sync_commit,
            covered_files,
            covered_symbols,
            external_refs,
            ack_drift_commit,
            ack_drift_files,
            ack_drift_reason,
        });
    }
    if rows.is_empty() {
        return Err("coverage.tsv contains no model rows".to_string());
    }
    Ok(rows)
}

fn discover_model_bins(repo_root: &Path) -> Result<BTreeSet<String>, String> {
    let bin_dir = repo_root.join("design/model/src/bin");
    let entries =
        fs::read_dir(&bin_dir).map_err(|e| format!("failed to read {}: {e}", bin_dir.display()))?;
    let mut models = BTreeSet::new();
    for entry_res in entries {
        let entry = entry_res.map_err(|e| format!("failed to read dir entry: {e}"))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|s| s.to_str())
            && let Some(stem) = name.strip_suffix(".rs")
            && stem.ends_with("_model")
        {
            models.insert(stem.to_string());
        }
    }
    Ok(models)
}

fn git_verify_commit(repo_root: &Path, rev: &str) -> Result<String, String> {
    let spec = format!("{rev}^{{commit}}");
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .arg("rev-parse")
        .arg("--verify")
        .arg(&spec)
        .output()
        .map_err(|e| format!("failed to spawn git rev-parse: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("commit '{rev}' does not resolve: {stderr}"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn git_diff_covered_files(
    repo_root: &Path,
    base_commit: &str,
    covered_files: &[String],
) -> Result<Vec<String>, String> {
    if covered_files.is_empty() {
        return Ok(Vec::new());
    }
    let range = format!("{base_commit}..HEAD");
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo_root)
        .arg("diff")
        .arg("--name-only")
        .arg(&range)
        .arg("--");
    for f in covered_files {
        cmd.arg(f);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("failed to spawn git diff: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("git diff {range} failed: {stderr}"));
    }
    let mut changed: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect();
    changed.sort();
    changed.dedup();
    Ok(changed)
}

fn run_check(repo_root: &Path, coverage_path: &Path, strict: bool) -> CheckReport {
    let mut report = CheckReport::default();
    let content = match fs::read_to_string(coverage_path) {
        Ok(c) => c,
        Err(e) => {
            report.lines.push(format!(
                "ERROR: failed to read {}: {e}",
                coverage_path.display()
            ));
            report.failures += 1;
            return report;
        }
    };
    let rows = match parse_coverage_tsv(&content) {
        Ok(r) => r,
        Err(e) => {
            report.lines.push(format!("ERROR: {e}"));
            report.failures += 1;
            return report;
        }
    };

    let mut row_map: BTreeMap<String, &CoverageRow> = BTreeMap::new();
    for row in &rows {
        row_map.insert(row.model.clone(), row);
    }

    match discover_model_bins(repo_root) {
        Ok(disk_models) => {
            for disk_model in &disk_models {
                if !row_map.contains_key(disk_model) {
                    report.lines.push(format!(
                        "ERROR: model binary 'design/model/src/bin/{disk_model}.rs' is missing from coverage.tsv"
                    ));
                    report.failures += 1;
                }
            }
            for row in &rows {
                let bin_path = repo_root
                    .join("design/model/src/bin")
                    .join(format!("{}.rs", row.model));
                if !bin_path.is_file() {
                    report.lines.push(format!(
                        "ERROR: coverage.tsv model '{}' has no binary at {}",
                        row.model,
                        bin_path.display()
                    ));
                    report.failures += 1;
                }
            }
        }
        Err(e) => {
            report.lines.push(format!("ERROR: {e}"));
            report.failures += 1;
        }
    }

    for row in &rows {
        let mut row_invalid = false;
        if let Err(e) = git_verify_commit(repo_root, &row.sync_commit) {
            report
                .lines
                .push(format!("ERROR {}: invalid sync_commit ({e})", row.model));
            report.failures += 1;
            row_invalid = true;
        }
        for rel in &row.covered_files {
            let full = repo_root.join(rel);
            if !full.is_file() {
                report.lines.push(format!(
                    "ERROR {}: covered file '{}' does not exist",
                    row.model, rel
                ));
                report.failures += 1;
                row_invalid = true;
            }
        }
        if row_invalid {
            continue;
        }

        let changed = if row.covered_files.is_empty() {
            Vec::new()
        } else {
            match git_diff_covered_files(repo_root, &row.sync_commit, &row.covered_files) {
                Ok(c) => c,
                Err(e) => {
                    report.lines.push(format!("ERROR {}: {e}", row.model));
                    report.failures += 1;
                    continue;
                }
            }
        };

        if changed.is_empty() {
            if row.ack_drift_commit.is_some() {
                report.lines.push(format!(
                    "ERROR {}: stale ack_drift_commit present with 0 drifted files",
                    row.model
                ));
                report.failures += 1;
                continue;
            }
            report.lines.push(format!(
                "OK {} (sync_commit={}, files={}, symbols={}, external={})",
                row.model,
                row.sync_commit,
                row.covered_files.len(),
                row.covered_symbols.len(),
                row.external_refs.len()
            ));
            continue;
        }

        report.lines.push(format!(
            "DRIFT {}: {} (sync_commit={}, changed={})",
            row.model,
            DRIFT_BANNER,
            row.sync_commit,
            changed.join(",")
        ));

        let mut ack_valid = false;
        if !strict
            && let (Some(ack_commit), Some(ack_reason)) =
                (&row.ack_drift_commit, &row.ack_drift_reason)
        {
            let ack_set: BTreeSet<&str> = row.ack_drift_files.iter().map(String::as_str).collect();
            let all_listed = changed.iter().all(|f| ack_set.contains(f.as_str()));
            if !all_listed {
                report.lines.push(format!(
                    "  UNACKNOWLEDGED drift: changed files not covered by ack_drift_files ({})",
                    row.ack_drift_files.join(",")
                ));
            } else if let Err(e) = git_verify_commit(repo_root, ack_commit) {
                report
                    .lines
                    .push(format!("  ERROR: invalid ack_drift_commit ({e})"));
            } else {
                match git_diff_covered_files(repo_root, ack_commit, &row.covered_files) {
                    Ok(newer) if newer.is_empty() => {
                        ack_valid = true;
                        report.acknowledged_drifts += 1;
                        report
                            .lines
                            .push(format!("  acknowledged up to {ack_commit}: {ack_reason}"));
                    }
                    Ok(newer) => {
                        report.lines.push(format!(
                            "  UNACKNOWLEDGED drift after ack_drift_commit {ack_commit}: {}",
                            newer.join(",")
                        ));
                    }
                    Err(e) => {
                        report
                            .lines
                            .push(format!("  ERROR checking ack_drift_commit: {e}"));
                    }
                }
            }
        } else if strict {
            report
                .lines
                .push("  STRICT mode: drift is not allowed".to_string());
        } else {
            report
                .lines
                .push("  UNACKNOWLEDGED drift — update model or sync_commit".to_string());
        }

        if !ack_valid {
            report.failures += 1;
        }
    }

    report
}

fn default_repo_root() -> PathBuf {
    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent);
    if let Some(root) = manifest_root
        && root.join("design/model/coverage.tsv").exists()
    {
        return root.to_path_buf();
    }
    if let Ok(output) = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !text.is_empty() {
            return PathBuf::from(text);
        }
    }
    PathBuf::from(".")
}

fn parse_cli_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliArgs, String> {
    let mut repo_root: Option<PathBuf> = None;
    let mut coverage_path: Option<PathBuf> = None;
    let mut strict = false;
    let mut iter = args.into_iter();
    let _bin = iter.next();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--repo-root" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--repo-root requires a path".to_string())?;
                repo_root = Some(PathBuf::from(val));
            }
            "--coverage" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--coverage requires a path".to_string())?;
                coverage_path = Some(PathBuf::from(val));
            }
            "--strict" => {
                strict = true;
            }
            other => {
                return Err(format!(
                    "unknown argument '{other}' (usage: check_model_drift [--repo-root <path>] [--coverage <path>] [--strict])"
                ));
            }
        }
    }
    let root = repo_root.unwrap_or_else(default_repo_root);
    let cov = coverage_path.unwrap_or_else(|| root.join("design/model/coverage.tsv"));
    Ok(CliArgs {
        repo_root: root,
        coverage_path: cov,
        strict,
    })
}

fn main() -> ExitCode {
    let cli = match parse_cli_args(env::args()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("check_model_drift: {e}");
            return ExitCode::FAILURE;
        }
    };
    let report = run_check(&cli.repo_root, &cli.coverage_path, cli.strict);
    for line in &report.lines {
        println!("{line}");
    }
    if report.failures == 0 {
        println!(
            "check_model_drift: PASS (acknowledged_drifts={})",
            report.acknowledged_drifts
        );
        ExitCode::SUCCESS
    } else {
        println!(
            "check_model_drift: FAIL (failures={}, acknowledged_drifts={})",
            report.failures, report.acknowledged_drifts
        );
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = env::temp_dir().join(format!(
                "af-model-drift-test-{label}-{}-{seq}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn init_synthetic_repo(label: &str) -> (TempDir, String) {
        let tmp = TempDir::new(label);
        git(&tmp.path, &["init", "-q"]);
        git(&tmp.path, &["config", "user.name", "Test User"]);
        git(&tmp.path, &["config", "user.email", "test@example.invalid"]);
        fs::create_dir_all(tmp.path.join("design/model/src/bin")).expect("bin dir");
        fs::create_dir_all(tmp.path.join("src")).expect("src dir");
        fs::write(
            tmp.path.join("design/model/src/bin/demo_model.rs"),
            "fn main() {}\n",
        )
        .expect("write demo_model");
        fs::write(
            tmp.path.join("src/covered.rs"),
            "pub fn v1() -> i32 { 1 }\n",
        )
        .expect("write covered.rs");
        git(&tmp.path, &["add", "."]);
        git(&tmp.path, &["commit", "-q", "-m", "initial"]);
        let sha = git(&tmp.path, &["rev-parse", "--short=9", "HEAD"]);
        let tsv = format!("{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tv1\t-\t-\t-\t-\n");
        fs::write(tmp.path.join("design/model/coverage.tsv"), tsv).expect("write coverage.tsv");
        (tmp, sha)
    }

    #[test]
    fn parse_rejects_malformed_rows_and_bad_external_prefix() {
        let bad_header = "wrong\theader\n";
        assert!(parse_coverage_tsv(bad_header).is_err());

        let bad_ext =
            format!("{EXPECTED_HEADER}\ndemo_model\tabc1234\t-\t-\tagentFlow/foo.rs\t-\t-\t-\n");
        assert!(parse_coverage_tsv(&bad_ext).is_err());

        let dup = format!(
            "{EXPECTED_HEADER}\ndemo_model\tabc1234\tsrc/a.rs\tf1\t-\t-\t-\t-\ndemo_model\tabc1234\tsrc/a.rs\tf1\t-\t-\t-\t-\n"
        );
        assert!(parse_coverage_tsv(&dup).is_err());

        let partial_ack =
            format!("{EXPECTED_HEADER}\ndemo_model\tabc1234\tsrc/a.rs\tf1\t-\tdef5678\t-\t-\n");
        assert!(parse_coverage_tsv(&partial_ack).is_err());
    }

    #[test]
    fn synthetic_repo_passes_when_synced_and_detects_unacknowledged_drift() {
        let (tmp, _sha) = init_synthetic_repo("sync-drift");
        let cov = tmp.path.join("design/model/coverage.tsv");

        let clean = run_check(&tmp.path, &cov, false);
        assert_eq!(clean.failures, 0, "expected clean check: {:?}", clean.lines);
        assert!(clean.lines.iter().any(|l| l.starts_with("OK demo_model")));

        fs::write(
            tmp.path.join("src/covered.rs"),
            "pub fn v1() -> i32 { 2 }\n",
        )
        .expect("modify covered.rs");
        git(&tmp.path, &["add", "src/covered.rs"]);
        git(&tmp.path, &["commit", "-q", "-m", "change covered"]);

        let drifted = run_check(&tmp.path, &cov, false);
        assert!(
            drifted.failures > 0,
            "expected unacknowledged drift failure: {:?}",
            drifted.lines
        );
        assert!(
            drifted.lines.iter().any(|l| l.contains(DRIFT_BANNER)),
            "expected '{}' in output: {:?}",
            DRIFT_BANNER,
            drifted.lines
        );
    }

    #[test]
    fn synthetic_repo_acknowledged_drift_fails_on_new_change_and_in_strict_mode() {
        let (tmp, sha1) = init_synthetic_repo("ack-drift");
        let cov = tmp.path.join("design/model/coverage.tsv");

        fs::write(
            tmp.path.join("src/covered.rs"),
            "pub fn v1() -> i32 { 2 }\n",
        )
        .expect("modify covered.rs");
        git(&tmp.path, &["add", "src/covered.rs"]);
        git(&tmp.path, &["commit", "-q", "-m", "drift 1"]);
        let sha2 = git(&tmp.path, &["rev-parse", "--short=9", "HEAD"]);

        let tsv = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha1}\tsrc/covered.rs\tv1\t-\t{sha2}\tsrc/covered.rs\tdeferred follow-up\n"
        );
        fs::write(&cov, tsv).expect("write ack coverage.tsv");

        let acked = run_check(&tmp.path, &cov, false);
        assert_eq!(acked.failures, 0, "expected acked pass: {:?}", acked.lines);
        assert_eq!(acked.acknowledged_drifts, 1);
        assert!(acked.lines.iter().any(|l| l.contains(DRIFT_BANNER)));

        let strict = run_check(&tmp.path, &cov, true);
        assert!(
            strict.failures > 0,
            "expected strict mode failure: {:?}",
            strict.lines
        );

        fs::write(
            tmp.path.join("src/covered.rs"),
            "pub fn v1() -> i32 { 3 }\n",
        )
        .expect("modify covered.rs again");
        git(&tmp.path, &["add", "src/covered.rs"]);
        git(&tmp.path, &["commit", "-q", "-m", "drift 2"]);

        let newer = run_check(&tmp.path, &cov, false);
        assert!(
            newer.failures > 0,
            "expected failure on new change after ack_drift_commit: {:?}",
            newer.lines
        );
    }

    #[test]
    fn synthetic_repo_fails_on_missing_file_bad_commit_and_uncovered_model_and_allows_external_ref()
    {
        let (tmp, sha) = init_synthetic_repo("invalid-cases");
        let cov = tmp.path.join("design/model/coverage.tsv");

        let ext_tsv = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tv1\texternal_repo:agentFlow/crates/af-cli/src/control.rs\t-\t-\t-\n"
        );
        fs::write(&cov, ext_tsv).expect("write ext coverage.tsv");
        let ok_ext = run_check(&tmp.path, &cov, false);
        assert_eq!(
            ok_ext.failures, 0,
            "external_repo ref should pass: {:?}",
            ok_ext.lines
        );

        let missing_file_tsv = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/does_not_exist.rs\tv1\t-\t-\t-\t-\n"
        );
        fs::write(&cov, missing_file_tsv).expect("write missing file tsv");
        assert!(run_check(&tmp.path, &cov, false).failures > 0);

        let bad_commit_tsv = format!(
            "{EXPECTED_HEADER}\ndemo_model\tdeadbeef0000\tsrc/covered.rs\tv1\t-\t-\t-\t-\n"
        );
        fs::write(&cov, bad_commit_tsv).expect("write bad commit tsv");
        assert!(run_check(&tmp.path, &cov, false).failures > 0);

        fs::write(
            tmp.path.join("design/model/src/bin/extra_model.rs"),
            "fn main() {}\n",
        )
        .expect("write extra_model");
        let ok_tsv =
            format!("{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tv1\t-\t-\t-\t-\n");
        fs::write(&cov, ok_tsv).expect("restore tsv");
        assert!(run_check(&tmp.path, &cov, false).failures > 0);
    }

    #[test]
    fn real_repo_coverage_tsv_passes_default_check_and_reports_factory_drift() {
        let root = default_repo_root();
        let cov = root.join("design/model/coverage.tsv");
        let report = run_check(&root, &cov, false);
        assert_eq!(
            report.failures, 0,
            "real repo coverage.tsv failed: {:?}",
            report.lines
        );
        assert!(
            report
                .lines
                .iter()
                .any(|l| l.contains("factory_loop_model") && l.contains(DRIFT_BANNER)),
            "expected factory_loop_model drift banner: {:?}",
            report.lines
        );
    }
}
