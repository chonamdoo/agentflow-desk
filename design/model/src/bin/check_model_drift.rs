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

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn validate_commit_sha(sha: &str, line_no: usize, col: &str) -> Result<(), String> {
    if !(7..=40).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "line {line_no}: {col} '{sha}' must be a 7..=40 ASCII hex commit SHA"
        ));
    }
    Ok(())
}

fn validate_symbol_syntax(sym: &str, line_no: usize) -> Result<(), String> {
    let parts: Vec<&str> = sym.split("::").collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(format!(
            "line {line_no}: covered_symbols entry '{sym}' has an empty path segment"
        ));
    }
    for part in parts {
        if !part.bytes().all(is_ident_byte) {
            return Err(format!(
                "line {line_no}: covered_symbols entry '{sym}' contains invalid identifier '{part}'"
            ));
        }
    }
    Ok(())
}

fn contains_ident(haystack: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    for (idx, _) in haystack.match_indices(ident) {
        let left_ok = idx == 0 || !is_ident_byte(bytes[idx - 1]);
        let right_idx = idx + ident.len();
        let right_ok = right_idx == bytes.len() || !is_ident_byte(bytes[right_idx]);
        if left_ok && right_ok {
            return true;
        }
    }
    false
}

fn file_matches_symbol(rel_path: &str, content: &str, sym: &str) -> bool {
    let parts: Vec<&str> = sym.split("::").collect();
    let Some((&member, prefixes)) = parts.split_last() else {
        return false;
    };
    if !contains_ident(content, member) {
        return false;
    }
    if prefixes.is_empty() {
        return true;
    }
    let path = Path::new(rel_path);
    let stem = path.file_stem().and_then(|s| s.to_str());
    prefixes.iter().all(|prefix| {
        stem == Some(*prefix)
            || path
                .components()
                .any(|c| c.as_os_str().to_str() == Some(*prefix))
            || contains_ident(content, prefix)
    })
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
    if p.components().next().is_none()
        || path
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(format!(
            "line {line_no}: covered_files path '{path}' contains invalid path segment"
        ));
    }
    for comp in p.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) | Component::CurDir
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
        validate_commit_sha(&sync_commit, line_no, "sync_commit")?;
        let covered_files = parse_list_cell(cols[2], ',', line_no, "covered_files")?;
        for f in &covered_files {
            validate_local_rel_path(f, line_no)?;
        }
        let covered_symbols = parse_list_cell(cols[3], ';', line_no, "covered_symbols")?;
        for sym in &covered_symbols {
            validate_symbol_syntax(sym, line_no)?;
        }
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
        if let Some(ref ack_commit) = ack_drift_commit {
            validate_commit_sha(ack_commit, line_no, "ack_drift_commit")?;
        }
        let ack_drift_files = parse_list_cell(cols[6], ',', line_no, "ack_drift_files")?;
        for f in &ack_drift_files {
            validate_local_rel_path(f, line_no)?;
        }
        let covered_set: BTreeSet<&str> = covered_files.iter().map(String::as_str).collect();
        for f in &ack_drift_files {
            if !covered_set.contains(f.as_str()) {
                return Err(format!(
                    "line {line_no}: model '{model}' ack_drift_files entry '{f}' is not in covered_files"
                ));
            }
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
    if !(7..=40).contains(&rev.len()) || !rev.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("commit '{rev}' must be a 7..=40 ASCII hex SHA"));
    }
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
    let resolved = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !resolved
        .to_ascii_lowercase()
        .starts_with(&rev.to_ascii_lowercase())
    {
        return Err(format!(
            "ref '{rev}' resolved to '{resolved}' instead of a matching commit SHA"
        ));
    }
    Ok(resolved)
}

fn git_is_ancestor(repo_root: &Path, ancestor: &str, descendant: &str) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .arg("merge-base")
        .arg("--is-ancestor")
        .arg(ancestor)
        .arg(descendant)
        .output()
        .map_err(|e| format!("failed to spawn git merge-base: {e}"))?;
    if output.status.success() {
        Ok(())
    } else if output.status.code() == Some(1) {
        Err(format!(
            "commit '{ancestor}' is not an ancestor of '{descendant}'"
        ))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!(
            "git merge-base --is-ancestor {ancestor} {descendant} failed: {stderr}"
        ))
    }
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
                if !disk_models.contains(&row.model) {
                    report.lines.push(format!(
                        "ERROR: coverage.tsv model '{}' is not a valid *_model binary in design/model/src/bin",
                        row.model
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
        let sync_sha = match git_verify_commit(repo_root, &row.sync_commit)
            .and_then(|sha| git_is_ancestor(repo_root, &sha, "HEAD").map(|()| sha))
        {
            Ok(sha) => Some(sha),
            Err(e) => {
                report
                    .lines
                    .push(format!("ERROR {}: invalid sync_commit ({e})", row.model));
                report.failures += 1;
                row_invalid = true;
                None
            }
        };
        let ack_sha = if let Some(ack_commit) = &row.ack_drift_commit {
            match git_verify_commit(repo_root, ack_commit).and_then(|sha| {
                if let Some(ref base) = sync_sha {
                    git_is_ancestor(repo_root, base, &sha)?;
                }
                git_is_ancestor(repo_root, &sha, "HEAD")?;
                Ok(sha)
            }) {
                Ok(sha) => Some(sha),
                Err(e) => {
                    report.lines.push(format!(
                        "ERROR {}: invalid ack_drift_commit ({e})",
                        row.model
                    ));
                    report.failures += 1;
                    row_invalid = true;
                    None
                }
            }
        } else {
            None
        };
        let mut loaded_files: Vec<(&str, String)> = Vec::with_capacity(row.covered_files.len());
        for rel in &row.covered_files {
            let full = repo_root.join(rel);
            if !full.is_file() {
                report.lines.push(format!(
                    "ERROR {}: covered file '{}' does not exist",
                    row.model, rel
                ));
                report.failures += 1;
                row_invalid = true;
            } else {
                match fs::read_to_string(&full) {
                    Ok(text) => loaded_files.push((rel.as_str(), text)),
                    Err(e) => {
                        report.lines.push(format!(
                            "ERROR {}: failed to read covered file '{}': {e}",
                            row.model, rel
                        ));
                        report.failures += 1;
                        row_invalid = true;
                    }
                }
            }
        }
        for sym in &row.covered_symbols {
            if !loaded_files
                .iter()
                .any(|(rel, text)| file_matches_symbol(rel, text, sym))
            {
                report.lines.push(format!(
                    "ERROR {}: covered symbol '{}' not found in declared covered_files",
                    row.model, sym
                ));
                report.failures += 1;
                row_invalid = true;
            }
        }
        if row_invalid {
            continue;
        }
        let Some(sync_sha) = sync_sha else {
            continue;
        };

        let changed = if row.covered_files.is_empty() {
            Vec::new()
        } else {
            match git_diff_covered_files(repo_root, &sync_sha, &row.covered_files) {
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
            && let (Some(ack_commit), Some(ack_sha), Some(ack_reason)) =
                (&row.ack_drift_commit, &ack_sha, &row.ack_drift_reason)
        {
            let ack_set: BTreeSet<&str> = row.ack_drift_files.iter().map(String::as_str).collect();
            let all_listed = changed.iter().all(|f| ack_set.contains(f.as_str()));
            if !all_listed {
                report.lines.push(format!(
                    "  UNACKNOWLEDGED drift: changed files not covered by ack_drift_files ({})",
                    row.ack_drift_files.join(",")
                ));
            } else {
                match git_diff_covered_files(repo_root, ack_sha, &row.covered_files) {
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
        let content = fs::read_to_string(&cov).expect("read coverage.tsv");
        let rows = parse_coverage_tsv(&content).expect("parse coverage.tsv");
        let factory_has_ack_drift = rows
            .iter()
            .find(|r| r.model == "factory_loop_model")
            .is_some_and(|r| r.ack_drift_commit.is_some());
        if factory_has_ack_drift {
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

    #[test]
    fn rejects_nonexistent_and_malformed_covered_symbols() {
        let (tmp, sha) = init_synthetic_repo("bad-symbol");
        let cov = tmp.path.join("design/model/coverage.tsv");

        let missing_plain = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tnonexistent_fn\t-\t-\t-\t-\n"
        );
        fs::write(&cov, missing_plain).expect("write missing plain symbol");
        let r1 = run_check(&tmp.path, &cov, false);
        assert!(
            r1.failures > 0,
            "missing plain symbol must fail: {:?}",
            r1.lines
        );

        let missing_prefix = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tFakeType::v1\t-\t-\t-\t-\n"
        );
        fs::write(&cov, missing_prefix).expect("write missing qualified symbol");
        let r2 = run_check(&tmp.path, &cov, false);
        assert!(
            r2.failures > 0,
            "missing qualified prefix must fail: {:?}",
            r2.lines
        );

        let prefix_match = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tcovered::v1\t-\t-\t-\t-\n"
        );
        fs::write(&cov, prefix_match).expect("write file-stem qualified symbol");
        let r3 = run_check(&tmp.path, &cov, false);
        assert_eq!(
            r3.failures, 0,
            "file-stem qualified symbol should pass: {:?}",
            r3.lines
        );

        let ext_with_sym = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha}\t-\tv1\texternal_repo:agentFlow/crates/af-cli/src/control.rs\t-\t-\t-\n"
        );
        fs::write(&cov, ext_with_sym).expect("write external-only with symbol");
        let r4 = run_check(&tmp.path, &cov, false);
        assert!(
            r4.failures > 0,
            "symbol with no local covered_files must fail: {:?}",
            r4.lines
        );

        let bad_syntax =
            format!("{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tFoo::\t-\t-\t-\t-\n");
        assert!(parse_coverage_tsv(&bad_syntax).is_err());
    }

    #[test]
    fn rejects_non_hex_symbolic_refs_and_non_ancestor_commits() {
        let (tmp, sha1) = init_synthetic_repo("commit-pin");
        let cov = tmp.path.join("design/model/coverage.tsv");

        for bad_ref in ["HEAD", "main", "master", "v1.0.0", "abc123", "zzzzzzz"] {
            let tsv = format!(
                "{EXPECTED_HEADER}\ndemo_model\t{bad_ref}\tsrc/covered.rs\tv1\t-\t-\t-\t-\n"
            );
            assert!(
                parse_coverage_tsv(&tsv).is_err(),
                "expected parse rejection for sync_commit={bad_ref}"
            );
            fs::write(&cov, tsv).expect("write bad ref tsv");
            assert!(
                run_check(&tmp.path, &cov, false).failures > 0,
                "expected run_check failure for sync_commit={bad_ref}"
            );
        }

        let head_ack = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha1}\tsrc/covered.rs\tv1\t-\tHEAD\tsrc/covered.rs\tbad ack\n"
        );
        assert!(parse_coverage_tsv(&head_ack).is_err());

        let base_branch = git(&tmp.path, &["rev-parse", "--abbrev-ref", "HEAD"]);
        fs::write(
            tmp.path.join("src/covered.rs"),
            "pub fn v1() -> i32 { 2 }\n",
        )
        .expect("modify on main");
        git(&tmp.path, &["add", "src/covered.rs"]);
        git(&tmp.path, &["commit", "-q", "-m", "main commit"]);
        let sha2 = git(&tmp.path, &["rev-parse", "--short=9", "HEAD"]);

        git(&tmp.path, &["checkout", "-q", "-b", "side-branch"]);
        fs::write(
            tmp.path.join("src/other.rs"),
            "pub fn other() -> i32 { 99 }\n",
        )
        .expect("modify other on side branch");
        git(&tmp.path, &["add", "src/other.rs"]);
        git(&tmp.path, &["commit", "-q", "-m", "side commit"]);
        let side_sha = git(&tmp.path, &["rev-parse", "--short=9", "HEAD"]);

        git(&tmp.path, &["checkout", "-q", &base_branch]);

        let non_ancestor_sync =
            format!("{EXPECTED_HEADER}\ndemo_model\t{side_sha}\tsrc/covered.rs\tv1\t-\t-\t-\t-\n");
        fs::write(&cov, non_ancestor_sync).expect("write non-ancestor sync");
        let r_side_sync = run_check(&tmp.path, &cov, false);
        assert!(
            r_side_sync.failures > 0,
            "non-ancestor sync_commit must fail: {:?}",
            r_side_sync.lines
        );

        let non_ancestor_ack = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha1}\tsrc/covered.rs\tv1\t-\t{side_sha}\tsrc/covered.rs\tside ack\n"
        );
        fs::write(&cov, non_ancestor_ack).expect("write non-ancestor ack");
        let r_side_ack = run_check(&tmp.path, &cov, false);
        assert!(
            r_side_ack.failures > 0,
            "non-ancestor ack_drift_commit must fail: {:?}",
            r_side_ack.lines
        );

        let reversed_ack = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha2}\tsrc/covered.rs\tv1\t-\t{sha1}\tsrc/covered.rs\treversed\n"
        );
        fs::write(&cov, reversed_ack).expect("write reversed ack");
        let r_rev = run_check(&tmp.path, &cov, false);
        assert!(
            r_rev.failures > 0,
            "ack_drift_commit older than sync_commit must fail: {:?}",
            r_rev.lines
        );

        git(&tmp.path, &["branch", "deadbeef", &side_sha]);
        let hex_branch_tsv =
            format!("{EXPECTED_HEADER}\ndemo_model\tdeadbeef\tsrc/covered.rs\tv1\t-\t-\t-\t-\n");
        fs::write(&cov, hex_branch_tsv).expect("write hex-named branch");
        let r_hex_branch = run_check(&tmp.path, &cov, false);
        assert!(
            r_hex_branch.failures > 0,
            "hex-named branch ref must fail: {:?}",
            r_hex_branch.lines
        );
    }

    #[test]
    fn rejects_non_model_bins_ack_file_not_in_covered_and_curdir_paths() {
        let (tmp, sha) = init_synthetic_repo("minor2-guards");
        let cov = tmp.path.join("design/model/coverage.tsv");

        fs::write(
            tmp.path.join("design/model/src/bin/check_model_drift.rs"),
            "fn main() {}\n",
        )
        .expect("write helper bin");
        fs::write(tmp.path.join("design/model/src/lib.rs"), "pub fn x() {}\n")
            .expect("write lib.rs");

        for bogus_model in ["check_model_drift", "../lib"] {
            let tsv = format!(
                "{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tv1\t-\t-\t-\t-\n{bogus_model}\t{sha}\tsrc/covered.rs\tv1\t-\t-\t-\t-\n"
            );
            fs::write(&cov, tsv).expect("write non-model bin row");
            let r = run_check(&tmp.path, &cov, false);
            assert!(
                r.failures > 0,
                "non-*_model binary '{bogus_model}' must fail: {:?}",
                r.lines
            );
        }

        for curdir_path in ["./src/covered.rs", "src/./covered.rs", "."] {
            let tsv =
                format!("{EXPECTED_HEADER}\ndemo_model\t{sha}\t{curdir_path}\tv1\t-\t-\t-\t-\n");
            assert!(
                parse_coverage_tsv(&tsv).is_err(),
                "CurDir path '{curdir_path}' must be rejected"
            );
        }

        let ack_curdir = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tv1\t-\t{sha}\t./src/covered.rs\treason\n"
        );
        assert!(parse_coverage_tsv(&ack_curdir).is_err());

        fs::write(tmp.path.join("src/other.rs"), "pub fn o() -> i32 { 1 }\n")
            .expect("write other.rs");
        let ack_not_covered = format!(
            "{EXPECTED_HEADER}\ndemo_model\t{sha}\tsrc/covered.rs\tv1\t-\t{sha}\tsrc/other.rs\treason\n"
        );
        assert!(
            parse_coverage_tsv(&ack_not_covered).is_err(),
            "ack_drift_files outside covered_files must be rejected"
        );
        fs::write(&cov, ack_not_covered).expect("write non-subset ack_drift_files");
        assert!(run_check(&tmp.path, &cov, false).failures > 0);
    }
}
