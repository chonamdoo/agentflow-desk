#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use af_journey_runner::bench_server::{ServerBenchConfig, run_server_bench};
use af_journey_runner::fake_cli::{run_fake_af_main, run_fake_cli_main, run_fake_gh_main};
use af_journey_runner::runner::{run_journey_t0, serve_for_l2};
use af_journey_runner::sandbox::{
    find_repo_root, resolve_default_paths, resolve_fixtures_dir_for_journey_path,
    resolve_schema_path_for_journey_path,
};
use af_journey_runner::schema::{
    JourneySpec, parse_and_validate_journey, validate_schema_document,
};
use af_journey_runner::self_test::run_class_a_self_tests;
use serde_json::json;

#[derive(Debug, Default, PartialEq, Eq)]
struct CliOpts {
    tier: String,
    only: Option<String>,
    dir: Option<PathBuf>,
    srv: Option<PathBuf>,
    mig: Option<PathBuf>,
    serve_l2: bool,
    exit_stdin: bool,
    cold_runs: usize,
    warm_requests: usize,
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

fn parse_cli(cmd: &str, args: &[String]) -> Result<CliOpts, String> {
    let mut o = CliOpts {
        tier: "fake".into(),
        cold_runs: 5,
        warm_requests: 50,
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
            "--dir" if cmd != "self-test" => o.dir = Some(flag_val(args, &mut i, "--dir")?.into()),
            "--tier" if cmd == "run" => o.tier = flag_val(args, &mut i, "--tier")?.into(),
            "--only" if cmd == "run" => o.only = Some(flag_val(args, &mut i, "--only")?.into()),
            "--serve-for-l2" if cmd == "run" => {
                o.serve_l2 = true;
                i += 1;
            }
            "--exit-with-stdin" if cmd == "run" => {
                o.exit_stdin = true;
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
    let fallback = || find_repo_root().map(|r| r.join("tests/journeys"));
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

async fn execute(cmd: &str, o: CliOpts) -> Result<(), String> {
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
            Ok(())
        }
        "self-test" => {
            let paths = resolve_default_paths(o.srv.as_deref(), o.mig.as_deref())?;
            run_class_a_self_tests(&paths).await?;
            println!("{}", json!({"selfTests": "pass", "count": 3}));
            Ok(())
        }
        "run" => {
            if o.tier != "fake" {
                return Err(format!("unsupported tier '{}'", o.tier));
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
                return serve_for_l2(spec.as_ref(), &paths, o.exit_stdin).await;
            }
            let files = match &o.only {
                Some(sel) if Path::new(sel).is_file() => {
                    let p = PathBuf::from(sel);
                    paths.fixtures_dir = Some(resolve_fixtures_dir_for_journey_path(&p));
                    vec![p]
                }
                _ => {
                    let dir = default_dir(o.dir)?;
                    paths.fixtures_dir = Some(resolve_fixtures_dir_for_journey_path(&dir));
                    collect_journeys(&dir)?
                }
            };
            let mut reports = Vec::new();
            for f in files {
                let spec = load_spec(&f)?;
                if o.only
                    .as_deref()
                    .is_some_and(|s| !Path::new(s).is_file() && spec.id != s)
                {
                    continue;
                }
                reports.push(run_journey_t0(&spec, &paths).await?);
            }
            if reports.is_empty() {
                return Err("no matching journeys".into());
            }
            let out = json!({"t0":"pass","live":{"pass":0,"fail":0,"notRun":0},"reports":reports});
            println!("{out}");
            Ok(())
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
            Ok(())
        }
        _ => Err(format!("unknown command: {cmd}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!("Usage: af-journey-runner <run|self-test|validate|bench-server> [args...]");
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
        println!("Usage: af-journey-runner <run|self-test|validate|bench-server> [args...]");
        return ExitCode::SUCCESS;
    }
    if !matches!(
        cmd.as_str(),
        "self-test" | "validate" | "run" | "bench-server"
    ) {
        eprintln!("ERROR: unknown command: {cmd}");
        return ExitCode::from(1);
    }
    let opts = match parse_cli(cmd, rest) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("ERROR: {err}");
            return ExitCode::from(2);
        }
    };
    let Ok(rt) = tokio::runtime::Runtime::new() else {
        return ExitCode::from(1);
    };
    match rt.block_on(execute(cmd, opts)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("ERROR: {err}");
            ExitCode::from(1)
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
    }
}
