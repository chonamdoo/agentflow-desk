use std::cmp::Ordering;
use std::collections::HashMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde_json::Value;

mod app_bundle;

const NOTICES_TITLE: &str = "Nara Third-Party Notices";
const NOTICES_TITLE_RULE: &str = "==================================";
const NOTICES_INTRO_LINE_1: &str =
    "This distribution incorporates CodeDen (MIT), agentFlow (MIT), and open-source";
const NOTICES_INTRO_LINE_2: &str = "JavaScript/Node and Rust packages listed below.";
const UPSTREAM_NOTICE_HEADING: &str = "CodeDen Upstream Notice";
const UPSTREAM_NOTICE_RULE: &str = "-----------------------";
const AGENTFLOW_NOTICE_HEADING: &str = "agentFlow Core Notice";
const AGENTFLOW_NOTICE_RULE: &str = "---------------------";
const JS_PACKAGES_RULE: &str = "-----------------------------------------";
const RUST_CRATES_RULE: &str = "-----------------------------------------------";
const AGENTFLOW_CORE_DIR_ENV: &str = "AGENTFLOW_CORE_DIR";
const MISSING_AGENTFLOW_ERR: &str =
    "Could not locate agentFlow checkout; pass --agentflow-dir or AGENTFLOW_CORE_DIR";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeRow {
    pub name: String,
    pub version: String,
    pub license: String,
    pub source: String,
}

#[derive(Debug, Clone, Copy)]
pub struct NoticesInput<'a> {
    pub upstream_license: &'a str,
    pub agentflow_license: &'a str,
    pub npm_licenses_json: &'a Value,
    pub cargo_metadata_json: &'a Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectOptions {
    pub app_root: PathBuf,
    pub agentflow_dir: Option<PathBuf>,
}

pub trait ToolRunner {
    fn pnpm_licenses_json(&self, app_root: &Path) -> Result<String, String>;
    fn cargo_metadata_json(&self, manifest_path: &Path) -> Result<String, String>;
    fn pnpm_prod_licenses_json(&self, app_root: &Path) -> Result<String, String>;
    fn cargo_target_metadata_json(
        &self,
        manifest_path: &Path,
        target: Option<&str>,
    ) -> Result<String, String>;
    fn git_toplevel(&self, cwd: &Path) -> Result<String, String>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemToolRunner;

impl ToolRunner for SystemToolRunner {
    fn pnpm_licenses_json(&self, app_root: &Path) -> Result<String, String> {
        run_command_stdout("pnpm", &pnpm_licenses_args(app_root)?)
    }

    fn cargo_metadata_json(&self, manifest_path: &Path) -> Result<String, String> {
        run_command_stdout("cargo", &cargo_metadata_args(manifest_path))
    }

    fn pnpm_prod_licenses_json(&self, app_root: &Path) -> Result<String, String> {
        let mut args = pnpm_licenses_args(app_root)?;
        args.push(OsString::from("--prod"));
        run_command_stdout("pnpm", &args)
    }

    fn cargo_target_metadata_json(
        &self,
        manifest_path: &Path,
        target: Option<&str>,
    ) -> Result<String, String> {
        let mut args = cargo_metadata_args(manifest_path).to_vec();
        if let Some(target) = target {
            args.extend([OsStr::new("--filter-platform"), OsStr::new(target)]);
        }
        run_command_stdout("cargo", &args)
    }

    fn git_toplevel(&self, cwd: &Path) -> Result<String, String> {
        run_command_stdout(
            "git",
            &[
                OsStr::new("-C"),
                cwd.as_os_str(),
                OsStr::new("rev-parse"),
                OsStr::new("--show-toplevel"),
            ],
        )
    }
}

fn pnpm_licenses_args(app_root: &Path) -> Result<Vec<OsString>, String> {
    let mut args = vec![
        OsString::from("--dir"),
        app_root.as_os_str().to_owned(),
        OsString::from("licenses"),
        OsString::from("list"),
        OsString::from("--json"),
    ];
    if let Some(store) = installed_virtual_store(app_root)? {
        let mut option = OsString::from("--config.virtual-store-dir=");
        option.push(store);
        args.push(option);
    }
    Ok(args)
}

fn installed_virtual_store(app_root: &Path) -> Result<Option<PathBuf>, String> {
    let Ok(modules_dir) = fs::canonicalize(app_root.join("node_modules")) else {
        return Ok(None);
    };
    let state_path = modules_dir.join(".modules.yaml");
    let state = match fs::read_to_string(&state_path) {
        Ok(state) => state,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("failed to read {}: {err}", state_path.display())),
    };
    let recorded = recorded_virtual_store(&state).ok_or_else(|| {
        format!(
            "could not read virtualStoreDir from {}",
            state_path.display()
        )
    })?;
    Ok(Some(modules_dir.join(recorded)))
}

fn recorded_virtual_store(install_state: &str) -> Option<String> {
    let recorded = if install_state.trim_start().starts_with('{') {
        serde_json::from_str::<Value>(install_state)
            .ok()?
            .get("virtualStoreDir")?
            .as_str()?
            .to_string()
    } else {
        let scalar = install_state
            .lines()
            .find_map(|line| line.strip_prefix("virtualStoreDir:"))?
            .trim();
        match scalar.strip_prefix('\'') {
            Some(quoted) => quoted.strip_suffix('\'')?.replace("''", "'"),
            None if scalar.starts_with(['"', '>', '|']) => return None,
            None => scalar.to_string(),
        }
    };
    (!recorded.is_empty()).then_some(recorded)
}

fn cargo_metadata_args(manifest_path: &Path) -> [&OsStr; 7] {
    [
        OsStr::new("metadata"),
        OsStr::new("--format-version"),
        OsStr::new("1"),
        OsStr::new("--locked"),
        OsStr::new("--offline"),
        OsStr::new("--manifest-path"),
        manifest_path.as_os_str(),
    ]
}

fn run_command_stdout(program: &str, args: &[impl AsRef<OsStr>]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|err| format!("failed to run {program}: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            return Err(format!("{program} exited with {}", output.status));
        }
        return Err(format!("{program} exited with {}: {detail}", output.status));
    }
    String::from_utf8(output.stdout)
        .map_err(|err| format!("{program} output was not valid UTF-8: {err}"))
}

fn trim_js(raw: &str) -> &str {
    raw.trim_matches(|ch: char| ch != '\u{0085}' && (ch.is_whitespace() || ch == '\u{FEFF}'))
}

fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn normalize_url(raw: Option<&Value>) -> Option<&str> {
    let text = raw.and_then(Value::as_str)?;
    let trimmed = trim_js(text);
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn is_json_truthy(raw: Option<&Value>) -> bool {
    match raw {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0 && !v.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

fn sort_rows(rows: &mut [NoticeRow]) {
    rows.sort_by(|a, b| {
        cmp_utf16(&a.name, &b.name)
            .then_with(|| cmp_utf16(&a.version, &b.version))
            .then_with(|| cmp_utf16(&a.license, &b.license))
    });
}

pub fn collect_npm_rows(npm_licenses_json: &Value) -> Vec<NoticeRow> {
    let Some(groups) = npm_licenses_json.as_object() else {
        return Vec::new();
    };
    let mut seen: HashMap<String, NoticeRow> = HashMap::new();
    for (group_license, entries_val) in groups {
        let Some(entries) = entries_val.as_array() else {
            continue;
        };
        for entry in entries {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(name) = obj.get("name").and_then(Value::as_str) else {
                continue;
            };
            let versions = obj
                .get("versions")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let license = obj
                .get("license")
                .and_then(Value::as_str)
                .map(trim_js)
                .filter(|s| !s.is_empty())
                .unwrap_or(group_license.as_str());
            let source = normalize_url(obj.get("homepage"))
                .or_else(|| normalize_url(obj.get("author")))
                .unwrap_or("");
            for version_val in versions {
                let Some(raw_version) = version_val.as_str() else {
                    continue;
                };
                let trimmed_version = trim_js(raw_version);
                if trimmed_version.is_empty() {
                    continue;
                }
                let key = format!("{name}@{trimmed_version}\0{license}");
                seen.entry(key).or_insert_with(|| NoticeRow {
                    name: name.to_string(),
                    version: trimmed_version.to_string(),
                    license: license.to_string(),
                    source: source.to_string(),
                });
            }
        }
    }
    let mut rows: Vec<NoticeRow> = seen.into_values().collect();
    sort_rows(&mut rows);
    rows
}

pub fn collect_cargo_rows(cargo_metadata_json: &Value) -> Vec<NoticeRow> {
    let Some(packages) = cargo_metadata_json
        .as_object()
        .and_then(|obj| obj.get("packages"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut seen: HashMap<String, NoticeRow> = HashMap::new();
    for pkg in packages {
        let Some(obj) = pkg.as_object() else {
            continue;
        };
        let Some(name) = obj.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(version) = obj.get("version").and_then(Value::as_str) else {
            continue;
        };
        if !matches!(obj.get("source"), Some(val) if !val.is_null()) {
            continue;
        }
        let license = obj
            .get("license")
            .and_then(Value::as_str)
            .map(trim_js)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if is_json_truthy(obj.get("license_file")) {
                    "see crate license file"
                } else {
                    "Unknown"
                }
            });
        let source = normalize_url(obj.get("repository"))
            .or_else(|| normalize_url(obj.get("homepage")))
            .or_else(|| {
                obj.get("authors")
                    .and_then(Value::as_array)
                    .and_then(|authors| authors.first())
                    .and_then(Value::as_str)
                    .map(trim_js)
            })
            .unwrap_or("");
        let key = format!("{name}@{version}\0{license}");
        seen.entry(key).or_insert_with(|| NoticeRow {
            name: name.to_string(),
            version: version.to_string(),
            license: license.to_string(),
            source: source.to_string(),
        });
    }
    let mut rows: Vec<NoticeRow> = seen.into_values().collect();
    sort_rows(&mut rows);
    rows
}

fn format_package_lines(rows: &[NoticeRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            if row.source.is_empty() {
                format!("- {}@{} ({})", row.name, row.version, row.license)
            } else {
                format!(
                    "- {}@{} ({}) - {}",
                    row.name, row.version, row.license, row.source
                )
            }
        })
        .collect()
}

pub fn build_third_party_notices(input: NoticesInput<'_>) -> String {
    let js_rows = collect_npm_rows(input.npm_licenses_json);
    let rust_rows = collect_cargo_rows(input.cargo_metadata_json);

    let mut sections = vec![
        NOTICES_TITLE.to_string(),
        NOTICES_TITLE_RULE.to_string(),
        String::new(),
        NOTICES_INTRO_LINE_1.to_string(),
        NOTICES_INTRO_LINE_2.to_string(),
        String::new(),
        UPSTREAM_NOTICE_HEADING.to_string(),
        UPSTREAM_NOTICE_RULE.to_string(),
        trim_js(input.upstream_license).to_string(),
        String::new(),
        AGENTFLOW_NOTICE_HEADING.to_string(),
        AGENTFLOW_NOTICE_RULE.to_string(),
        trim_js(input.agentflow_license).to_string(),
        String::new(),
        format!("JavaScript / Node Packages ({})", js_rows.len()),
        JS_PACKAGES_RULE.to_string(),
    ];
    sections.extend(format_package_lines(&js_rows));
    sections.push(String::new());
    sections.push(format!(
        "Rust Crates (agentFlow / af) ({})",
        rust_rows.len()
    ));
    sections.push(RUST_CRATES_RULE.to_string());
    sections.extend(format_package_lines(&rust_rows));
    sections.push(String::new());
    sections.join("\n")
}

fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                );
                if can_pop {
                    normalized.pop();
                } else if !normalized.is_absolute() {
                    normalized.push(comp.as_os_str());
                }
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    if normalized.as_os_str().is_empty() {
        return PathBuf::from(".");
    }
    normalized
}

pub fn resolve_path(base: &Path, input: &Path) -> PathBuf {
    if input.is_absolute() {
        normalize_lexical_path(input)
    } else {
        normalize_lexical_path(&base.join(input))
    }
}

pub fn resolve_default_agentflow_dir_with(
    app_root: &Path,
    cwd: &Path,
    env_core_dir: Option<&OsStr>,
) -> Result<PathBuf, String> {
    if let Some(raw_env) = env_core_dir.filter(|val| !val.is_empty()) {
        return Ok(resolve_path(cwd, Path::new(raw_env)));
    }
    let core_dir = resolve_path(app_root, Path::new("../core"));
    if core_dir.join("Cargo.toml").exists() {
        Ok(core_dir)
    } else {
        Err(MISSING_AGENTFLOW_ERR.to_string())
    }
}

fn resolve_default_app_root(cwd: &Path, runner: &dyn ToolRunner) -> PathBuf {
    for ancestor in cwd.ancestors() {
        let app_dir = ancestor.join("app");
        if app_dir.join("package.json").is_file() && app_dir.join("LICENSE").is_file() {
            return app_dir;
        }
        if ancestor.join("package.json").is_file() && ancestor.join("LICENSE").is_file() {
            return ancestor.to_path_buf();
        }
    }
    if let Ok(top_raw) = runner.git_toplevel(cwd) {
        let top_trimmed = trim_js(&top_raw);
        if !top_trimmed.is_empty() {
            return resolve_path(cwd, Path::new(top_trimmed)).join("app");
        }
    }
    cwd.join("app")
}

pub fn collect_third_party_notices_with(
    opts: &CollectOptions,
    cwd: &Path,
    env_core_dir: Option<&OsStr>,
    runner: &dyn ToolRunner,
) -> Result<String, String> {
    let resolved_app = resolve_path(cwd, &opts.app_root);
    let resolved_core = match &opts.agentflow_dir {
        Some(dir) => resolve_path(cwd, dir),
        None => resolve_default_agentflow_dir_with(&resolved_app, cwd, env_core_dir)?,
    };

    let upstream_license_path = resolved_app.join("LICENSE");
    let upstream_license = fs::read_to_string(&upstream_license_path).map_err(|err| {
        format!(
            "failed to read upstream LICENSE at {}: {err}",
            upstream_license_path.display()
        )
    })?;

    let agentflow_license_path = resolved_core.join("LICENSE");
    let agentflow_license = fs::read_to_string(&agentflow_license_path).map_err(|err| {
        format!(
            "failed to read agentFlow LICENSE at {}: {err}",
            agentflow_license_path.display()
        )
    })?;

    let npm_licenses_json = parse_npm_licenses(&runner.pnpm_licenses_json(&resolved_app)?)?;
    let cargo_metadata_json =
        parse_cargo_metadata(&runner.cargo_metadata_json(&resolved_core.join("Cargo.toml"))?)?;

    Ok(build_third_party_notices(NoticesInput {
        upstream_license: &upstream_license,
        agentflow_license: &agentflow_license,
        npm_licenses_json: &npm_licenses_json,
        cargo_metadata_json: &cargo_metadata_json,
    }))
}

fn parse_npm_licenses(raw: &str) -> Result<Value, String> {
    let licenses: Value =
        serde_json::from_str(raw).map_err(|err| format!("invalid pnpm licenses JSON: {err}"))?;
    if !licenses.is_object() {
        return Err("pnpm licenses JSON root must be an object".to_string());
    }
    Ok(licenses)
}

fn parse_cargo_metadata(raw: &str) -> Result<Value, String> {
    let metadata: Value =
        serde_json::from_str(raw).map_err(|err| format!("invalid cargo metadata JSON: {err}"))?;
    if !metadata.get("packages").is_some_and(Value::is_array) {
        return Err("cargo metadata JSON must contain a packages array".to_string());
    }
    Ok(metadata)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CliConfig {
    app_root: Option<PathBuf>,
    agentflow_dir: Option<PathBuf>,
    out: Option<PathBuf>,
    check: bool,
}

fn parse_flag_path(raw: &str, flag: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err(format!("{flag} path cannot be empty"));
    }
    Ok(PathBuf::from(raw))
}

fn take_flag_value(args: &[String], index: &mut usize, flag: &str) -> Result<PathBuf, String> {
    let Some(next) = args.get(*index + 1) else {
        return Err(format!("{flag} requires a path argument"));
    };
    *index += 1;
    parse_flag_path(next, flag)
}

fn parse_cli_args(args: &[String]) -> Result<Option<CliConfig>, String> {
    let mut cfg = CliConfig {
        app_root: None,
        agentflow_dir: None,
        out: None,
        check: false,
    };
    let mut idx = 0usize;
    while idx < args.len() {
        let arg = &args[idx];
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--check" => cfg.check = true,
            "--app-root" => cfg.app_root = Some(take_flag_value(args, &mut idx, "--app-root")?),
            "--agentflow-dir" => {
                cfg.agentflow_dir = Some(take_flag_value(args, &mut idx, "--agentflow-dir")?);
            }
            "--out" => cfg.out = Some(take_flag_value(args, &mut idx, "--out")?),
            _ => {
                if let Some(val) = arg.strip_prefix("--app-root=") {
                    cfg.app_root = Some(parse_flag_path(val, "--app-root")?);
                } else if let Some(val) = arg.strip_prefix("--agentflow-dir=") {
                    cfg.agentflow_dir = Some(parse_flag_path(val, "--agentflow-dir")?);
                } else if let Some(val) = arg.strip_prefix("--out=") {
                    cfg.out = Some(parse_flag_path(val, "--out")?);
                } else {
                    return Err(format!("unknown argument: {arg}"));
                }
            }
        }
        idx += 1;
    }
    Ok(Some(cfg))
}

fn verify_or_write_notices(out_path: &Path, text: &str, check: bool) -> Result<(), String> {
    if check {
        if !out_path.exists() {
            return Err(format!("Missing notices file: {}", out_path.display()));
        }
        let existing = fs::read_to_string(out_path).map_err(|err| {
            format!(
                "failed to read notices file at {}: {err}",
                out_path.display()
            )
        })?;
        if existing != text {
            return Err(format!(
                "THIRD_PARTY_NOTICES.txt is out of date at {}",
                out_path.display()
            ));
        }
        return Ok(());
    }
    fs::write(out_path, text).map_err(|err| {
        format!(
            "failed to write notices file at {}: {err}",
            out_path.display()
        )
    })
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let cwd = match env::current_dir() {
        Ok(dir) => dir,
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: failed to read current directory: {err}");
            return 1;
        }
    };
    let env_core_dir = env::var_os(AGENTFLOW_CORE_DIR_ENV);
    run_cli_with(
        args,
        &cwd,
        env_core_dir.as_deref(),
        &SystemToolRunner,
        stdout,
        stderr,
    )
}

pub fn run_cli_with(
    args: &[String],
    cwd: &Path,
    env_core_dir: Option<&OsStr>,
    runner: &dyn ToolRunner,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let (bundle, args) = match app_bundle::split_args(args) {
        Ok(split) => split,
        Err(msg) => {
            let _ = writeln!(stderr, "ERROR: {msg}");
            return 2;
        }
    };
    let parsed = match parse_cli_args(&args) {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            let _ = writeln!(
                stdout,
                "Usage: af-desk-tools gen-third-party-notices [--app-root <dir>] [--agentflow-dir <dir>] [--out <file>] [--check]\nApp bundle: [--require-licenses] [--without-agentflow] [--without-web] [--cargo-manifest <Cargo.toml>]... [--dep-info <file.d>]... [--asset <path>]... [--own-assets <dir>]... [--notice-file <file>]... [--target <triple>] [--binary <name>]... [--web-source <dir>]... [--web-runtime-package <name>]... [--license-supplement <sources.json>]"
            );
            return 0;
        }
        Err(msg) => {
            let _ = writeln!(stderr, "ERROR: {msg}");
            return 2;
        }
    };

    let app_root = match parsed.app_root {
        Some(path) => resolve_path(cwd, &path),
        None => resolve_default_app_root(cwd, runner),
    };
    let out_path = match parsed.out {
        Some(path) => resolve_path(cwd, &path),
        None => app_root.join("THIRD_PARTY_NOTICES.txt"),
    };
    let opts = CollectOptions {
        app_root,
        agentflow_dir: parsed.agentflow_dir,
    };
    let collected = match &bundle {
        Some(bundle) => app_bundle::collect(bundle, &opts, cwd, env_core_dir, runner),
        None => collect_third_party_notices_with(&opts, cwd, env_core_dir, runner),
    };
    let text = match collected {
        Ok(rendered) => rendered,
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            return 1;
        }
    };
    if let Err(err) = verify_or_write_notices(&out_path, &text, parsed.check) {
        let _ = writeln!(stderr, "ERROR: {err}");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "af-third-party-notices-unit-{}-{label}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    struct FakeRunner {
        pnpm_result: Result<String, String>,
        cargo_result: Result<String, String>,
        git_toplevel_result: Result<String, String>,
    }

    impl FakeRunner {
        fn with_outputs(pnpm: Result<&str, &str>, cargo: Result<&str, &str>) -> Self {
            Self {
                pnpm_result: pnpm.map(str::to_string).map_err(str::to_string),
                cargo_result: cargo.map(str::to_string).map_err(str::to_string),
                git_toplevel_result: Err("not a git repo".to_string()),
            }
        }
    }

    impl ToolRunner for FakeRunner {
        fn pnpm_licenses_json(&self, _app_root: &Path) -> Result<String, String> {
            self.pnpm_result.clone()
        }

        fn cargo_metadata_json(&self, _manifest_path: &Path) -> Result<String, String> {
            self.cargo_result.clone()
        }

        fn pnpm_prod_licenses_json(&self, _app_root: &Path) -> Result<String, String> {
            self.pnpm_result.clone()
        }

        fn cargo_target_metadata_json(
            &self,
            _manifest_path: &Path,
            _target: Option<&str>,
        ) -> Result<String, String> {
            self.cargo_result.clone()
        }

        fn git_toplevel(&self, _cwd: &Path) -> Result<String, String> {
            self.git_toplevel_result.clone()
        }
    }

    #[test]
    fn build_third_party_notices_matches_legacy_empty_output_byte_for_byte() {
        let npm = json!({});
        let cargo = json!({ "packages": [] });
        let actual = build_third_party_notices(NoticesInput {
            upstream_license: "\n  MIT License\n\nCopyright (c) 2026 Leon van Zyl  \n",
            agentflow_license: "\nMIT License\n\nCopyright (c) 2026 조남두\n\n",
            npm_licenses_json: &npm,
            cargo_metadata_json: &cargo,
        });
        let expected = concat!(
            "Nara Third-Party Notices\n==================================\n\n",
            "This distribution incorporates CodeDen (MIT), agentFlow (MIT), and open-source\n",
            "JavaScript/Node and Rust packages listed below.\n\n",
            "CodeDen Upstream Notice\n-----------------------\n",
            "MIT License\n\nCopyright (c) 2026 Leon van Zyl\n\n",
            "agentFlow Core Notice\n---------------------\n",
            "MIT License\n\nCopyright (c) 2026 조남두\n\n",
            "JavaScript / Node Packages (0)\n-----------------------------------------\n\n",
            "Rust Crates (agentFlow / af) (0)\n-----------------------------------------------\n",
        );
        assert_eq!(actual, expected);
    }

    #[test]
    fn build_third_party_notices_matches_legacy_complex_fixture_byte_for_byte() {
        let npm: Value = serde_json::from_str(
            r#"{
                "not-an-array": "ignored",
                "MIT": [
                    null,
                    {"versions": ["1.0.0"]},
                    {"name": "zeta", "versions": ["1.0.0"], "license": "MIT", "homepage": "  https://zeta.example  ", "author": "Ignored Author"},
                    {"name": "alpha", "versions": ["2.0.0", "1.0.0", "   ", 42], "license": "  ", "homepage": "   ", "author": "  Alice Dev  "},
                    {"name": "@scope/pkg", "versions": ["0.1.0"], "license": "Apache-2.0", "homepage": "https://scope.example"},
                    {"name": "alpha", "versions": ["1.0.0"], "license": "MIT", "homepage": "https://duplicate-ignored.example"},
                    {"name": "alpha", "versions": ["1.0.0"], "license": "ISC", "homepage": ""},
                    {"name": "bare", "versions": [" 3.0.0 "], "homepage": null, "author": null}
                ],
                "BSD-2-Clause": [{"name": "beta", "versions": ["0.9.0"]}]
            }"#,
        )
        .expect("parse npm fixture");
        let cargo: Value = serde_json::from_str(
            r#"{"packages": [
                {"name": "local-null", "version": "0.1.0", "license": "MIT", "source": null},
                {"name": "local-missing", "version": "0.1.0", "license": "MIT"},
                {"name": "serde", "version": "1.0.229", "license": " MIT OR Apache-2.0 ", "source": "registry+https://github.com/rust-lang/crates.io-index", "repository": "https://github.com/serde-rs/serde", "homepage": "https://serde.rs"},
                {"name": "serde", "version": "1.0.229", "license": "MIT OR Apache-2.0", "source": "registry+x", "repository": "https://duplicate-ignored.example"},
                {"name": "custom-lic", "version": "0.2.0", "license": "   ", "license_file": "LICENSE-CUSTOM", "source": "registry+x", "repository": "  ", "homepage": "https://custom.example"},
                {"name": "author-only", "version": "1.2.3", "license": null, "license_file": "LICENSE", "source": "registry+x", "authors": ["  Crate Author <dev@example.com>  ", "Second"]},
                {"name": "unknown-bare", "version": "0.1.0", "license": null, "license_file": "", "source": "registry+x", "authors": ["   "]},
                {"name": "hashbrown", "version": "0.17.2", "license": "MIT OR Apache-2.0", "source": "registry+x", "repository": "https://github.com/rust-lang/hashbrown"},
                {"name": "hashbrown", "version": "0.15.5", "license": "MIT OR Apache-2.0", "source": "registry+x", "repository": "https://github.com/rust-lang/hashbrown"}
            ]}"#,
        )
        .expect("parse cargo fixture");

        let actual = build_third_party_notices(NoticesInput {
            upstream_license: "\nMIT License\n\nCopyright (c) 2026 Leon van Zyl\n",
            agentflow_license: "MIT License\n\nCopyright (c) 2026 조남두\n\n",
            npm_licenses_json: &npm,
            cargo_metadata_json: &cargo,
        });
        let expected = concat!(
            "Nara Third-Party Notices\n==================================\n\n",
            "This distribution incorporates CodeDen (MIT), agentFlow (MIT), and open-source\n",
            "JavaScript/Node and Rust packages listed below.\n\n",
            "CodeDen Upstream Notice\n-----------------------\n",
            "MIT License\n\nCopyright (c) 2026 Leon van Zyl\n\n",
            "agentFlow Core Notice\n---------------------\n",
            "MIT License\n\nCopyright (c) 2026 조남두\n\n",
            "JavaScript / Node Packages (7)\n-----------------------------------------\n",
            "- @scope/pkg@0.1.0 (Apache-2.0) - https://scope.example\n",
            "- alpha@1.0.0 (ISC)\n",
            "- alpha@1.0.0 (MIT) - Alice Dev\n",
            "- alpha@2.0.0 (MIT) - Alice Dev\n",
            "- bare@3.0.0 (MIT)\n",
            "- beta@0.9.0 (BSD-2-Clause)\n",
            "- zeta@1.0.0 (MIT) - https://zeta.example\n\n",
            "Rust Crates (agentFlow / af) (6)\n-----------------------------------------------\n",
            "- author-only@1.2.3 (see crate license file) - Crate Author <dev@example.com>\n",
            "- custom-lic@0.2.0 (see crate license file) - https://custom.example\n",
            "- hashbrown@0.15.5 (MIT OR Apache-2.0) - https://github.com/rust-lang/hashbrown\n",
            "- hashbrown@0.17.2 (MIT OR Apache-2.0) - https://github.com/rust-lang/hashbrown\n",
            "- serde@1.0.229 (MIT OR Apache-2.0) - https://github.com/serde-rs/serde\n",
            "- unknown-bare@0.1.0 (Unknown)\n",
        );
        assert_eq!(actual, expected);
    }

    #[test]
    fn output_is_deterministic_regardless_of_input_ordering() {
        let npm_a = json!({"MIT": [
            {"name": "zeta", "versions": ["1.0.0"], "license": "MIT", "homepage": "https://zeta.test"},
            {"name": "alpha", "versions": ["2.0.0", "1.0.0"], "license": "MIT", "author": "A"}
        ]});
        let npm_b = json!({"MIT": [
            {"name": "alpha", "versions": ["1.0.0", "2.0.0"], "license": "MIT", "author": "A"},
            {"name": "zeta", "versions": ["1.0.0"], "license": "MIT", "homepage": "https://zeta.test"}
        ]});
        let cargo_a = json!({"packages": [
            {"name": "local-crate", "version": "0.1.0", "license": "MIT", "source": null},
            {"name": "tokio", "version": "1.40.0", "license": "MIT", "source": "registry+x", "repository": "r"},
            {"name": "anyhow", "version": "1.0.90", "license": "MIT OR Apache-2.0", "source": "registry+x"}
        ]});
        let mut rev = cargo_a["packages"].as_array().expect("packages").clone();
        rev.reverse();
        let cargo_b = json!({"packages": rev});

        let out_a = build_third_party_notices(NoticesInput {
            upstream_license: "MIT License\n\nCopyright (c) 2026 Leon van Zyl\n",
            agentflow_license: "MIT License\n\nCopyright (c) 2026 조남두\n",
            npm_licenses_json: &npm_a,
            cargo_metadata_json: &cargo_a,
        });
        let out_b = build_third_party_notices(NoticesInput {
            upstream_license: "MIT License\n\nCopyright (c) 2026 Leon van Zyl\n",
            agentflow_license: "MIT License\n\nCopyright (c) 2026 조남두\n",
            npm_licenses_json: &npm_b,
            cargo_metadata_json: &cargo_b,
        });
        assert_eq!(out_a, out_b);
        assert!(out_a.find("alpha@1.0.0") < out_a.find("alpha@2.0.0"));
        assert!(out_a.find("alpha@2.0.0") < out_a.find("zeta@1.0.0"));
        assert!(out_a.find("anyhow@1.0.90") < out_a.find("tokio@1.40.0"));
        assert!(!out_a.contains("local-crate"));
    }

    #[test]
    fn resolve_default_agentflow_dir_prefers_env_then_the_repository_core() {
        let root = temp_dir("resolve-core");
        let app = root.join("desk").join("app");
        let core = root.join("desk").join("core");
        let sibling = root.join("agentFlow");
        for dir in [&app, &core, &sibling] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        for dir in [&core, &sibling] {
            fs::write(dir.join("Cargo.toml"), "[package]\n").expect("write Cargo.toml");
        }
        let env_dir = root.join("explicit-env");
        for (env_core_dir, expected) in [
            (Some(env_dir.as_os_str()), &env_dir),
            (Some(OsStr::new("")), &core),
            (None, &core),
        ] {
            assert_eq!(
                resolve_default_agentflow_dir_with(&app, &root, env_core_dir).as_ref(),
                Ok(expected)
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_default_agentflow_dir_errors_when_checkout_missing() {
        let root = temp_dir("missing-core");
        let app = root.join("desk").join("app");
        fs::create_dir_all(&app).expect("mkdir app");
        let err = resolve_default_agentflow_dir_with(&app, &root, None)
            .expect_err("must error when checkout missing");
        assert_eq!(err, MISSING_AGENTFLOW_ERR);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_cli_args_supports_inline_and_separate_flags_and_rejects_bad_flags() {
        assert_eq!(parse_cli_args(&["--help".to_string()]), Ok(None));
        assert_eq!(parse_cli_args(&["-h".to_string()]), Ok(None));
        let inline = parse_cli_args(&[
            "--app-root=/a".to_string(),
            "--agentflow-dir=/b".to_string(),
            "--out=/c".to_string(),
            "--check".to_string(),
        ])
        .expect("parse inline")
        .expect("config");
        assert_eq!(
            inline,
            CliConfig {
                app_root: Some(PathBuf::from("/a")),
                agentflow_dir: Some(PathBuf::from("/b")),
                out: Some(PathBuf::from("/c")),
                check: true,
            }
        );
        assert!(parse_cli_args(&["--unknown".to_string()]).is_err());
        assert!(parse_cli_args(&["--app-root".to_string()]).is_err());
        assert!(parse_cli_args(&["--out=".to_string()]).is_err());
        assert!(parse_cli_args(&["extra-positional".to_string()]).is_err());
    }

    #[test]
    fn collect_third_party_notices_with_rejects_invalid_inputs_and_missing_files() {
        let root = temp_dir("collect-errors");
        let app_dir = root.join("app");
        let core_dir = root.join("agentFlow");
        fs::create_dir_all(&app_dir).expect("mkdir app");
        fs::create_dir_all(&core_dir).expect("mkdir core");
        fs::write(core_dir.join("Cargo.toml"), "[workspace]\n").expect("write Cargo.toml");

        let ok_runner = FakeRunner::with_outputs(Ok("{}"), Ok(r#"{"packages":[]}"#));
        let opts = CollectOptions {
            app_root: app_dir.clone(),
            agentflow_dir: Some(core_dir.clone()),
        };

        assert!(
            collect_third_party_notices_with(&opts, &root, None, &ok_runner)
                .expect_err("missing app LICENSE")
                .contains("upstream LICENSE")
        );
        fs::write(app_dir.join("LICENSE"), "MIT\n").expect("write app LICENSE");
        assert!(
            collect_third_party_notices_with(&opts, &root, None, &ok_runner)
                .expect_err("missing agentFlow LICENSE")
                .contains("agentFlow LICENSE")
        );
        fs::write(core_dir.join("LICENSE"), "MIT\n").expect("write core LICENSE");

        let bad_pnpm = FakeRunner::with_outputs(Ok("[]"), Ok(r#"{"packages":[]}"#));
        assert!(
            collect_third_party_notices_with(&opts, &root, None, &bad_pnpm)
                .expect_err("non-object pnpm JSON")
                .contains("object")
        );

        let bad_cargo = FakeRunner::with_outputs(Ok("{}"), Ok("{}"));
        assert!(
            collect_third_party_notices_with(&opts, &root, None, &bad_cargo)
                .expect_err("cargo JSON without packages")
                .contains("packages")
        );

        let failed_pnpm = FakeRunner::with_outputs(Err("pnpm failed"), Ok(r#"{"packages":[]}"#));
        assert_eq!(
            collect_third_party_notices_with(&opts, &root, None, &failed_pnpm)
                .expect_err("pnpm error"),
            "pnpm failed"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_path_normalizes_dot_segments_without_empty_output() {
        assert_eq!(
            resolve_path(Path::new("."), Path::new(".")),
            PathBuf::from(".")
        );
        assert_eq!(
            resolve_path(Path::new("/a/b/c"), Path::new("../d/./e")),
            PathBuf::from("/a/b/d/e")
        );
    }

    #[test]
    fn js_trim_and_utf16_sort_match_ecmascript_semantics() {
        assert_eq!(trim_js("\u{FEFF} \t\nMIT\r\n "), "MIT");
        assert_eq!(trim_js("\u{0085}MIT\u{0085}"), "\u{0085}MIT\u{0085}");
        let npm = json!({"MIT": [
            {"name": "\u{E000}-bmp", "versions": ["1.0.0"], "license": "\u{0085}MIT"},
            {"name": "\u{1F600}-astral", "versions": ["1.0.0"], "license": "\u{FEFF} MIT "}
        ]});
        let rows = collect_npm_rows(&npm);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "\u{1F600}-astral");
        assert_eq!(rows[0].license, "MIT");
        assert_eq!(rows[1].name, "\u{E000}-bmp");
        assert_eq!(rows[1].license, "\u{0085}MIT");
    }

    #[test]
    fn resolve_default_app_root_finds_app_from_repo_root_and_nested_dirs() {
        let root = temp_dir("default-app-root");
        let app_dir = root.join("app");
        let nested = app_dir.join("apps").join("web");
        let server_dir = root.join("server-rs");
        fs::create_dir_all(&nested).expect("mkdir nested");
        fs::create_dir_all(&server_dir).expect("mkdir server");
        fs::write(app_dir.join("package.json"), "{}\n").expect("write app pkg");
        fs::write(app_dir.join("LICENSE"), "MIT\n").expect("write app LICENSE");
        fs::write(nested.join("package.json"), "{}\n").expect("write web pkg");

        let runner = FakeRunner::with_outputs(Ok("{}"), Ok(r#"{"packages":[]}"#));
        assert_eq!(resolve_default_app_root(&root, &runner), app_dir);
        assert_eq!(resolve_default_app_root(&app_dir, &runner), app_dir);
        assert_eq!(resolve_default_app_root(&nested, &runner), app_dir);
        assert_eq!(resolve_default_app_root(&server_dir, &runner), app_dir);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn virtual_store_is_read_from_recorded_install_state() {
        let cases = [
            ("layoutVersion: 5\nvirtualStoreDir: .pnpm\n", Some(".pnpm")),
            ("{\n  \"virtualStoreDir\": \".pnpm\"\n}", Some(".pnpm")),
            ("virtualStoreDir: '@store'\n", Some("@store")),
            ("virtualStoreDir: 'a'': b'\n", Some("a': b")),
            ("virtualStoreDir: ../my store\n", Some("../my store")),
            ("virtualStoreDir: \"a\\tb\"\n", None),
            ("virtualStoreDir: ''\n", None),
            ("{\"storeDir\": \"x\"}", None),
        ];
        for (state, expected) in cases {
            assert_eq!(
                recorded_virtual_store(state).as_deref(),
                expected,
                "{state}"
            );
        }
    }
}
