#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use af_journey_runner::bench_server::{ServerBenchConfig, run_server_bench};
use af_journey_runner::fake_cli::{run_fake_af_main, run_fake_cli_main, run_fake_gh_main};
use af_journey_runner::runner::{
    ExpectFailOutcome, JourneyError, evaluate_expect_fail, run_journey_t0_classified, serve_for_l2,
};
use af_journey_runner::sandbox::{
    find_repo_root, resolve_default_paths, resolve_fixtures_dir_for_journey_path,
    resolve_schema_path_for_journey_path,
};
use af_journey_runner::schema::{
    JourneySpec, parse_and_validate_journey, validate_schema_document,
};
use af_journey_runner::self_test::run_class_a_self_tests;
use af_journey_runner::state_model::{
    EXIT_CODE_DIFFERENT_FAILURE, EXIT_CODE_FAILURE_OR_REPRODUCED, EXIT_CODE_FLAKY_PASS,
    EXIT_CODE_HARNESS_OR_CONTRACT, EXIT_CODE_SIGNATURE_REJECTED, EXIT_CODE_TRUSTED_PASS,
    EvidenceAuthority, GeneratorConfig, GuardControl, ModelProvider, ProvenanceSigningKey,
    ReplayBuildPolicy, ReplayExecutionOptions, ReplayVerdict, RuntimeBuildContext,
    StateModelRunReport, execute_and_shrink_real_server_with_key, parse_surface,
    redact_text_with_key, replay_counterexample_with_options,
};
use serde_json::json;

#[derive(Debug, Default, PartialEq, Eq)]
struct CliOpts {
    tier: String,
    only: Option<String>,
    dir: Option<PathBuf>,
    srv: Option<PathBuf>,
    mig: Option<PathBuf>,
    strict_ui: bool,
    cache_dir: Option<PathBuf>,
    expected_commit: Option<String>,
    serve_l2: bool,
    exit_stdin: bool,
    expect_fail: bool,
    cold_runs: usize,
    warm_requests: usize,
    seed: u64,
    surface: String,
    provider: String,
    length: usize,
    commit_sha: Option<String>,
    build_id: Option<String>,
    class_b_off: bool,
    artifact_dir: Option<PathBuf>,
    replay: Option<PathBuf>,
    allow_cross_build_fix_verification: bool,
}

fn flag_val<'a>(args: &'a [String], i: &mut usize, name: &str) -> Result<&'a str, String> {
    let ok = |v: &&String| !v.is_empty() && !v.starts_with("--");
    let v = args
        .get(*i + 1)
        .filter(ok)
        .ok_or_else(|| format!("missing value for {name}"))?;
    *i += 2;
    Ok(v.as_str())
}

fn parse_seed(raw: &str) -> Result<u64, String> {
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|_| format!("invalid --seed: {raw}"))
    } else {
        raw.parse::<u64>()
            .map_err(|_| format!("invalid --seed: {raw}"))
    }
}

fn parse_cli(cmd: &str, args: &[String]) -> Result<CliOpts, String> {
    let mut o = CliOpts {
        tier: "fake".into(),
        cold_runs: 5,
        warm_requests: 50,
        seed: 0x855,
        surface: "web".into(),
        provider: af_journey_runner::fake_cli::SESSION_PROVIDERS[0].into(),
        length: 6,
        ..CliOpts::default()
    };
    let (mut pos, mut i) = (Vec::new(), 0);
    while i < args.len() {
        match args[i].as_str() {
            "--server-bin" if cmd != "validate" => {
                o.srv = Some(flag_val(args, &mut i, "--server-bin")?.into())
            }
            "--migrations-dir" if cmd != "validate" => {
                o.mig = Some(flag_val(args, &mut i, "--migrations-dir")?.into())
            }
            "--dir" if !matches!(cmd, "self-test" | "state-model") => {
                o.dir = Some(flag_val(args, &mut i, "--dir")?.into())
            }
            "--tier" if cmd == "run" => o.tier = flag_val(args, &mut i, "--tier")?.into(),
            "--only" if cmd == "run" => o.only = Some(flag_val(args, &mut i, "--only")?.into()),
            "--strict-replay" | "--strict-cache" if cmd == "run" => {
                o.strict_ui = true;
                i += 1;
            }
            "--cache-dir" if cmd == "run" => {
                o.cache_dir = Some(flag_val(args, &mut i, "--cache-dir")?.into())
            }
            "--expected-commit" if cmd == "run" => {
                o.expected_commit = Some(flag_val(args, &mut i, "--expected-commit")?.into())
            }
            "--serve-for-l2" if cmd == "run" => {
                o.serve_l2 = true;
                i += 1;
            }
            "--exit-with-stdin" if cmd == "run" => {
                o.exit_stdin = true;
                i += 1;
            }
            "--expect-fail" if cmd == "run" => {
                o.expect_fail = true;
                i += 1;
            }
            "--cold-runs" if cmd == "bench-server" => {
                let raw = flag_val(args, &mut i, "--cold-runs")?;
                o.cold_runs = raw
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --cold-runs: {raw}"))?;
            }
            "--warm-requests" if cmd == "bench-server" => {
                let raw = flag_val(args, &mut i, "--warm-requests")?;
                o.warm_requests = raw
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --warm-requests: {raw}"))?;
            }
            "--seed" if cmd == "state-model" => {
                o.seed = parse_seed(flag_val(args, &mut i, "--seed")?)?;
            }
            "--surface" if cmd == "state-model" => {
                o.surface = flag_val(args, &mut i, "--surface")?.into();
            }
            "--provider" if cmd == "state-model" => {
                o.provider = flag_val(args, &mut i, "--provider")?.into();
            }
            "--length" if cmd == "state-model" => {
                let raw = flag_val(args, &mut i, "--length")?;
                o.length = raw
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0 && *n <= 64)
                    .ok_or_else(|| format!("invalid --length: {raw}"))?;
            }
            "--commit-sha" if cmd == "state-model" => {
                o.commit_sha = Some(flag_val(args, &mut i, "--commit-sha")?.into());
            }
            "--build-id" if cmd == "state-model" => {
                o.build_id = Some(flag_val(args, &mut i, "--build-id")?.into());
            }
            "--class-b-off" if cmd == "state-model" => {
                o.class_b_off = true;
                i += 1;
            }
            "--artifact-dir" if cmd == "state-model" => {
                o.artifact_dir = Some(flag_val(args, &mut i, "--artifact-dir")?.into());
            }
            "--replay" if cmd == "state-model" => {
                o.replay = Some(flag_val(args, &mut i, "--replay")?.into());
            }
            "--allow-cross-build-fix-verification" if cmd == "state-model" => {
                o.allow_cross_build_fix_verification = true;
                i += 1;
            }
            other if other.starts_with('-') => return Err(format!("unexpected argument: {other}")),
            other => {
                pos.push(PathBuf::from(other));
                i += 1;
            }
        }
    }
    if (cmd != "validate" && !pos.is_empty()) || pos.len() > 1 {
        return Err(format!("unexpected positional argument for {cmd}"));
    }
    if o.expect_fail && o.serve_l2 {
        return Err("--expect-fail cannot be combined with --serve-for-l2".into());
    }
    if o.strict_ui && (o.expect_fail || o.serve_l2 || o.exit_stdin)
        || o.cache_dir.is_some() && o.serve_l2
        || o.expected_commit.is_some() && !o.strict_ui
    {
        return Err("incompatible UI replay flags".into());
    }
    if o.allow_cross_build_fix_verification && o.replay.is_none() {
        return Err("--allow-cross-build-fix-verification requires --replay".into());
    }
    if cmd == "validate" {
        o.dir = pos.into_iter().next().or(o.dir);
    }
    Ok(o)
}

fn collect_journeys(root: &Path) -> Result<Vec<PathBuf>, String> {
    if root.is_file() {
        return Ok(vec![root.to_path_buf()]);
    }
    let (mut out, mut stack) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let p = e.map_err(|e| e.to_string())?.path();
            let name = p.file_name().and_then(|n| n.to_str());
            if p.is_dir() {
                stack.push(p);
            } else if name
                .is_some_and(|n| n.ends_with(".journey.json") && n != "TEMPLATE.journey.json")
            {
                out.push(p);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn load_spec(path: &Path) -> Result<JourneySpec, String> {
    let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
    parse_and_validate_journey(&raw).map_err(|e| format!("{}: {e}", path.display()))
}

fn default_dir(dir: Option<PathBuf>) -> Result<PathBuf, String> {
    default_dir_for_run(dir, false)
}

fn default_dir_for_run(dir: Option<PathBuf>, expect_fail: bool) -> Result<PathBuf, String> {
    let sub = if expect_fail {
        "tests/journeys-redlist"
    } else {
        "tests/journeys"
    };
    let fallback = || find_repo_root().map(|r| r.join(sub));
    dir.or_else(fallback).ok_or_else(|| "specify --dir".into())
}

fn find_spec(sel: &str, dir: Option<&Path>) -> Result<JourneySpec, String> {
    if Path::new(sel).is_file() {
        return load_spec(Path::new(sel));
    }
    for f in collect_journeys(&default_dir(dir.map(Path::to_path_buf))?)? {
        let spec = load_spec(&f)?;
        if spec.id == sel {
            return Ok(spec);
        }
    }
    Err(format!("journey not found: {sel}"))
}

async fn execute(cmd: &str, o: CliOpts) -> Result<ExitCode, String> {
    match cmd {
        "validate" => {
            let root = default_dir(o.dir)?;
            if let Some(p) = resolve_schema_path_for_journey_path(&root) {
                validate_schema_document(&fs::read_to_string(&p).map_err(|e| e.to_string())?)?;
            }
            for f in collect_journeys(&root)? {
                let _ = load_spec(&f)?;
            }
            println!("{}", json!({"ok": true}));
            Ok(ExitCode::SUCCESS)
        }
        "self-test" => {
            let paths = resolve_default_paths(o.srv.as_deref(), o.mig.as_deref())?;
            run_class_a_self_tests(&paths).await?;
            println!("{}", json!({"selfTests": "pass", "count": 3}));
            Ok(ExitCode::SUCCESS)
        }
        "run" => {
            if o.tier != "fake" {
                return Err(format!("unsupported tier '{}'", o.tier));
            }
            let cache_for = |file: &Path| {
                o.cache_dir
                    .clone()
                    .unwrap_or_else(|| file.parent().unwrap_or(Path::new(".")).join(".e2e/cache"))
            };
            if o.strict_ui {
                let files = match o.only {
                    Some(ref name) if Path::new(name).is_file() => vec![PathBuf::from(name)],
                    _ => collect_journeys(&default_dir(o.dir)?)?,
                };
                let mut operations = 0;
                for file in files {
                    let spec = load_spec(&file).map_err(|_| "invalid strict UI journey")?;
                    if o.only
                        .as_deref()
                        .is_some_and(|name| !Path::new(name).is_file() && name != spec.id)
                    {
                        continue;
                    }
                    match af_journey_runner::ui_core::replay::strict_journey_for_build(
                        &spec,
                        &cache_for(&file),
                        o.expected_commit.as_deref(),
                    )
                    .await
                    {
                        Ok(count) => operations += count,
                        Err(af_journey_runner::ui_core::ReplayError::Harness(message)) => {
                            eprintln!("{message}");
                            return Ok(ExitCode::from(2));
                        }
                        Err(error) => return Err(error.to_string()),
                    }
                }
                if operations == 0 {
                    return Err("no matching UI steps".into());
                }
                println!("{}", json!({"operations":operations}));
                return Ok(ExitCode::SUCCESS);
            }
            let mut paths = resolve_default_paths(o.srv.as_deref(), o.mig.as_deref())?;
            run_class_a_self_tests(&paths).await?;
            if o.serve_l2 {
                let only_file = o.only.as_deref().map(Path::new).filter(|p| p.is_file());
                let dir = if only_file.is_some() {
                    None
                } else {
                    Some(default_dir(o.dir.clone())?)
                };
                let anchor = only_file.or(dir.as_deref()).ok_or("specify --dir")?;
                paths.fixtures_dir = Some(resolve_fixtures_dir_for_journey_path(anchor));
                let spec = o
                    .only
                    .as_deref()
                    .map(|s| find_spec(s, dir.as_deref()))
                    .transpose()?;
                serve_for_l2(spec.as_ref(), &paths, o.exit_stdin).await?;
                return Ok(ExitCode::SUCCESS);
            }
            let files = match &o.only {
                Some(sel) if Path::new(sel).is_file() => {
                    let p = PathBuf::from(sel);
                    paths.fixtures_dir = Some(resolve_fixtures_dir_for_journey_path(&p));
                    vec![p]
                }
                _ => {
                    let dir = default_dir_for_run(o.dir, o.expect_fail)?;
                    paths.fixtures_dir = Some(resolve_fixtures_dir_for_journey_path(&dir));
                    collect_journeys(&dir)?
                }
            };
            if o.expect_fail {
                let mut matched = 0usize;
                let mut has_harness_error = false;
                let mut has_unexpected_pass = false;
                for f in files {
                    let spec = load_spec(&f)?;
                    if o.only
                        .as_deref()
                        .is_some_and(|s| !Path::new(s).is_file() && spec.id != s)
                    {
                        continue;
                    }
                    matched += 1;
                    paths.ui_cache_dir = Some(cache_for(&f));
                    let res = run_journey_t0_classified(&spec, &paths).await;
                    let outcome = evaluate_expect_fail(&spec.id, &f, res);
                    match &outcome {
                        ExpectFailOutcome::StillRed { .. } => {
                            println!("{}", outcome.format_message());
                        }
                        ExpectFailOutcome::UnexpectedPass { .. } => {
                            has_unexpected_pass = true;
                            eprintln!("ERROR: {}", outcome.format_message());
                        }
                        ExpectFailOutcome::HarnessError { .. } => {
                            has_harness_error = true;
                            eprintln!("ERROR: {}", outcome.format_message());
                        }
                    }
                }
                if matched == 0 {
                    return Err("no matching journeys".into());
                }
                if has_harness_error {
                    return Ok(ExitCode::from(2));
                }
                if has_unexpected_pass {
                    return Ok(ExitCode::from(1));
                }
                return Ok(ExitCode::SUCCESS);
            }
            let mut reports = Vec::new();
            for f in files {
                let spec = load_spec(&f)?;
                if o.only
                    .as_deref()
                    .is_some_and(|s| !Path::new(s).is_file() && spec.id != s)
                {
                    continue;
                }
                paths.ui_cache_dir = Some(cache_for(&f));
                match run_journey_t0_classified(&spec, &paths).await {
                    Ok(report) => reports.push(report),
                    Err(JourneyError::Harness(message)) => {
                        eprintln!("{message}");
                        return Ok(ExitCode::from(2));
                    }
                    Err(error) => return Err(error.to_string()),
                }
            }
            if reports.is_empty() {
                return Err("no matching journeys".into());
            }
            let out = json!({"t0":"pass","live":{"pass":0,"fail":0,"notRun":0},"reports":reports});
            println!("{out}");
            Ok(ExitCode::SUCCESS)
        }
        "bench-server" => {
            let paths = resolve_default_paths(o.srv.as_deref(), o.mig.as_deref())?;
            let cfg = ServerBenchConfig {
                server_bin: paths.server_bin,
                migrations_dir: Some(paths.migrations_dir),
                cold_runs: o.cold_runs,
                warm_requests: o.warm_requests,
            };
            let report = run_server_bench(&cfg).await?;
            println!(
                "{}",
                serde_json::to_string(&report).map_err(|e| e.to_string())?
            );
            Ok(ExitCode::SUCCESS)
        }
        "state-model" => {
            let signing_key = match ProvenanceSigningKey::try_from_env() {
                Ok(key) => key,
                Err(err) => {
                    eprintln!("ERROR: {}", redact_text_with_key(&err.to_string(), None));
                    return Ok(ExitCode::from(err.exit_code()));
                }
            };
            let paths = match resolve_default_paths(o.srv.as_deref(), o.mig.as_deref()) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!(
                        "ERROR: {}",
                        redact_text_with_key(&err, signing_key.as_ref())
                    );
                    return Ok(ExitCode::from(EXIT_CODE_HARNESS_OR_CONTRACT));
                }
            };
            let build = match RuntimeBuildContext::from_runtime(
                &paths,
                o.commit_sha.as_deref(),
                o.build_id.as_deref(),
            ) {
                Ok(b) => b,
                Err(err) => {
                    eprintln!(
                        "ERROR: {}",
                        redact_text_with_key(&err, signing_key.as_ref())
                    );
                    return Ok(ExitCode::from(EXIT_CODE_HARNESS_OR_CONTRACT));
                }
            };
            if let Some(replay_path) = o.replay {
                let policy = if o.allow_cross_build_fix_verification {
                    ReplayBuildPolicy::AllowCrossBuildFixVerification
                } else {
                    ReplayBuildPolicy::SameBuildOnly
                };
                let verdict = match replay_counterexample_with_options(
                    &replay_path,
                    &build,
                    &paths,
                    ReplayExecutionOptions {
                        policy,
                        class_b_off: o.class_b_off,
                        guard: GuardControl::Enforced,
                        signing_key: signing_key.as_ref(),
                    },
                )
                .await
                {
                    Ok(v) => v,
                    Err(err) => {
                        eprintln!(
                            "ERROR: {}",
                            redact_text_with_key(&err.to_string(), signing_key.as_ref())
                        );
                        return Ok(ExitCode::from(err.exit_code()));
                    }
                };
                let code = match &verdict {
                    ReplayVerdict::FixedPass {
                        authority: EvidenceAuthority::ClassARunner,
                        keyed_hmac_verified: true,
                        same_server_binary: false,
                        ..
                    } => match signing_key
                        .as_ref()
                        .map(|k| verdict.verify_current_run_mac(k))
                    {
                        Some(Ok(())) => ExitCode::from(EXIT_CODE_TRUSTED_PASS),
                        Some(Err(err)) => {
                            eprintln!(
                                "ERROR: {}",
                                redact_text_with_key(&err.to_string(), signing_key.as_ref())
                            );
                            return Ok(ExitCode::from(err.exit_code()));
                        }
                        None => ExitCode::from(EXIT_CODE_SIGNATURE_REJECTED),
                    },
                    ReplayVerdict::FixedPass { .. } => ExitCode::from(EXIT_CODE_SIGNATURE_REJECTED),
                    ReplayVerdict::Reproduced { .. } => {
                        ExitCode::from(EXIT_CODE_FAILURE_OR_REPRODUCED)
                    }
                    ReplayVerdict::HarnessError { error } => {
                        eprintln!(
                            "ERROR: {}",
                            redact_text_with_key(error, signing_key.as_ref())
                        );
                        return Ok(ExitCode::from(EXIT_CODE_HARNESS_OR_CONTRACT));
                    }
                    ReplayVerdict::DifferentFailure { .. } => {
                        ExitCode::from(EXIT_CODE_DIFFERENT_FAILURE)
                    }
                    ReplayVerdict::FlakyPass { .. } => ExitCode::from(EXIT_CODE_FLAKY_PASS),
                };
                let raw = match serde_json::to_string(&verdict) {
                    Ok(s) => s,
                    Err(err) => {
                        eprintln!(
                            "ERROR: {}",
                            redact_text_with_key(&err.to_string(), signing_key.as_ref())
                        );
                        return Ok(ExitCode::from(EXIT_CODE_HARNESS_OR_CONTRACT));
                    }
                };
                println!("{}", redact_text_with_key(&raw, signing_key.as_ref()));
                return Ok(code);
            }
            let surface = match parse_surface(&o.surface) {
                Ok(s) => s,
                Err(err) => {
                    eprintln!(
                        "ERROR: {}",
                        redact_text_with_key(&err, signing_key.as_ref())
                    );
                    return Ok(ExitCode::from(EXIT_CODE_HARNESS_OR_CONTRACT));
                }
            };
            let provider = match ModelProvider::parse(&o.provider) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!(
                        "ERROR: {}",
                        redact_text_with_key(&err, signing_key.as_ref())
                    );
                    return Ok(ExitCode::from(EXIT_CODE_HARNESS_OR_CONTRACT));
                }
            };
            let cfg = GeneratorConfig {
                seed: o.seed,
                surface,
                provider,
                length: o.length,
                build,
                class_b_off: o.class_b_off,
            };
            let report = match execute_and_shrink_real_server_with_key(
                &cfg,
                GuardControl::Enforced,
                &paths,
                o.artifact_dir.as_deref(),
                signing_key.as_ref(),
            )
            .await
            {
                Ok(r) => r,
                Err(err) => {
                    eprintln!(
                        "ERROR: {}",
                        redact_text_with_key(&err.to_string(), signing_key.as_ref())
                    );
                    return Ok(ExitCode::from(err.exit_code()));
                }
            };
            let code = match &report {
                StateModelRunReport::Passed {
                    authority: EvidenceAuthority::ClassARunner,
                    keyed_hmac_verified: true,
                    ..
                } => match signing_key
                    .as_ref()
                    .map(|k| report.verify_current_run_mac(k))
                {
                    Some(Ok(())) => ExitCode::from(EXIT_CODE_TRUSTED_PASS),
                    Some(Err(err)) => {
                        eprintln!(
                            "ERROR: {}",
                            redact_text_with_key(&err.to_string(), signing_key.as_ref())
                        );
                        return Ok(ExitCode::from(err.exit_code()));
                    }
                    None => ExitCode::from(EXIT_CODE_SIGNATURE_REJECTED),
                },
                StateModelRunReport::Passed { .. } => ExitCode::from(EXIT_CODE_SIGNATURE_REJECTED),
                StateModelRunReport::Failed { .. } => {
                    ExitCode::from(EXIT_CODE_FAILURE_OR_REPRODUCED)
                }
            };
            let raw = match serde_json::to_string(&report) {
                Ok(s) => s,
                Err(err) => {
                    eprintln!(
                        "ERROR: {}",
                        redact_text_with_key(&err.to_string(), signing_key.as_ref())
                    );
                    return Ok(ExitCode::from(EXIT_CODE_HARNESS_OR_CONTRACT));
                }
            };
            println!("{}", redact_text_with_key(&raw, signing_key.as_ref()));
            Ok(code)
        }
        _ => Err(format!("unknown command: {cmd}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!(
            "Usage: af-journey-runner <run|self-test|validate|bench-server|state-model> [args...]"
        );
        return ExitCode::from(2);
    };
    if cmd == "fake-cli" {
        return ExitCode::from(u8::try_from(run_fake_cli_main(rest)).unwrap_or(1));
    }
    if cmd == "fake-af" {
        return ExitCode::from(u8::try_from(run_fake_af_main(rest)).unwrap_or(1));
    }
    if cmd == "fake-gh" {
        return ExitCode::from(u8::try_from(run_fake_gh_main(rest)).unwrap_or(1));
    }
    if matches!(cmd.as_str(), "-h" | "--help") {
        println!(
            "Usage: af-journey-runner <run|self-test|validate|bench-server|state-model> [args...]"
        );
        return ExitCode::SUCCESS;
    }
    let env_key = ProvenanceSigningKey::try_from_env().ok().flatten();
    if !matches!(
        cmd.as_str(),
        "self-test" | "validate" | "run" | "bench-server" | "state-model"
    ) {
        eprintln!(
            "ERROR: unknown command: {}",
            redact_text_with_key(cmd, env_key.as_ref())
        );
        return ExitCode::from(1);
    }
    let opts = match parse_cli(cmd, rest) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("ERROR: {}", redact_text_with_key(&err, env_key.as_ref()));
            return ExitCode::from(2);
        }
    };
    let expect_fail = opts.expect_fail;
    let Ok(rt) = tokio::runtime::Runtime::new() else {
        return ExitCode::from(if expect_fail || cmd == "state-model" {
            2
        } else {
            1
        });
    };
    match rt.block_on(execute(cmd, opts)) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("ERROR: {}", redact_text_with_key(&err, env_key.as_ref()));
            ExitCode::from(if expect_fail || cmd == "state-model" {
                2
            } else {
                1
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).into()).collect()
    }

    #[test]
    fn parse_cli_validates_flags_and_rejects_dangling_or_extra() {
        let st = parse_cli(
            "self-test",
            &v(&["--server-bin", "/s", "--migrations-dir", "/m"]),
        )
        .expect("st");
        assert_eq!((st.srv, st.mig), (Some("/s".into()), Some("/m".into())));
        assert!(parse_cli("self-test", &v(&["--server-bin"])).is_err());
        assert!(parse_cli("self-test", &v(&["--server-bin", "--migrations-dir", "/m"])).is_err());
        assert!(parse_cli("self-test", &v(&["extra"])).is_err());
        let rn = parse_cli(
            "run",
            &v(&["--serve-for-l2", "--exit-with-stdin", "--only", "S01"]),
        )
        .expect("run");
        assert!((rn.serve_l2, rn.exit_stdin, rn.only.as_deref()) == (true, true, Some("S01")));
        assert!(parse_cli("run", &v(&["extra-pos"])).is_err());
        let val = parse_cli("validate", &v(&["tests/journeys"])).expect("v");
        assert_eq!(val.dir, Some("tests/journeys".into()));

        let ef = parse_cli(
            "run",
            &v(&["--tier", "fake", "--expect-fail", "--only", "X01"]),
        )
        .expect("expect-fail");
        assert!(ef.expect_fail);
        assert_eq!(ef.only.as_deref(), Some("X01"));
        assert!(parse_cli("validate", &v(&["--expect-fail"])).is_err());
        assert!(parse_cli("run", &v(&["--expect-fail", "--serve-for-l2"])).is_err());

        let red_dir = default_dir_for_run(None, true).expect("redlist dir");
        assert!(
            red_dir.ends_with("tests/journeys-redlist"),
            "{}",
            red_dir.display()
        );
        let norm_dir = default_dir_for_run(None, false).expect("journeys dir");
        assert!(
            norm_dir.ends_with("tests/journeys"),
            "{}",
            norm_dir.display()
        );
        let custom = PathBuf::from("/tmp/custom-journeys");
        assert_eq!(
            default_dir_for_run(Some(custom.clone()), true).expect("custom"),
            custom
        );

        let sm = parse_cli(
            "state-model",
            &v(&[
                "--seed",
                "0x855",
                "--surface",
                "gpui",
                "--provider",
                "codex",
                "--length",
                "8",
                "--class-b-off",
                "--build-id",
                "build-855",
            ]),
        )
        .expect("state-model");
        assert_eq!(sm.seed, 0x855);
        assert_eq!(sm.surface, "gpui");
        assert_eq!(sm.provider, "codex");
        assert_eq!(sm.length, 8);
        assert!(sm.class_b_off);
        assert_eq!(sm.build_id.as_deref(), Some("build-855"));
        assert!(sm.commit_sha.is_none());
        assert!(parse_cli("run", &v(&["--expected-commit", &"a".repeat(40)])).is_err());
        let strict_build = parse_cli(
            "run",
            &v(&["--strict-replay", "--expected-commit", &"a".repeat(40)]),
        )
        .expect("strict build");
        assert_eq!(strict_build.expected_commit, Some("a".repeat(40)));
    }
}
