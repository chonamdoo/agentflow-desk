use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use af_skill_bundle::lock::{read_skill_lock_file, verify_lock_against_repo};
use af_skill_bundle::materialize::{
    ClientTarget, builtin_client_targets, materialize_release, verify_materialized,
};

fn print_usage() {
    let clients = builtin_client_targets()
        .iter()
        .map(|spec| spec.id.as_str())
        .collect::<Vec<_>>()
        .join("|");
    eprintln!(
        "Usage:\n  af-skills verify --repo-root <dir> --lock <file> [--base-lock <file>]\n  af-skills verify --materialized --client <{clients}|custom> [--project-skills-dir <rel>] [--project-shadow-dir <rel>] [--user-shadow-dir <rel>] --cwd <dir> --id <id> --version <ver> [--client-version <ver>]\n  af-skills materialize --client <{clients}|custom> [--project-skills-dir <rel>] [--project-shadow-dir <rel>] [--user-shadow-dir <rel>] --cwd <dir> --id <id> --version <ver>"
    );
}

fn next_flag_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("Missing value for {flag}"))
}

fn run_verify(args: &[String]) -> Result<String, String> {
    let mut materialized = false;
    let mut repo_root = PathBuf::from(".");
    let mut lock_path = PathBuf::from("skills/skills.lock.json");
    let mut base_lock_path: Option<PathBuf> = None;
    let mut client_raw: Option<String> = None;
    let mut project_skills_dir: Option<String> = None;
    let mut project_shadow_dirs: Vec<String> = Vec::new();
    let mut user_shadow_dirs: Vec<String> = Vec::new();
    let mut client_version = String::from("unknown");
    let mut cwd: Option<PathBuf> = None;
    let mut skill_id = String::from("qa-summary");
    let mut version = String::from("1.0.0");

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--materialized" => materialized = true,
            "--repo-root" => {
                repo_root = PathBuf::from(next_flag_value(args, &mut i, "--repo-root")?);
            }
            "--lock" => lock_path = PathBuf::from(next_flag_value(args, &mut i, "--lock")?),
            "--base-lock" => {
                base_lock_path = Some(PathBuf::from(next_flag_value(args, &mut i, "--base-lock")?));
            }
            "--client" => {
                client_raw = Some(next_flag_value(args, &mut i, "--client")?);
            }
            "--project-skills-dir" => {
                project_skills_dir = Some(next_flag_value(args, &mut i, "--project-skills-dir")?);
            }
            "--project-shadow-dir" => {
                project_shadow_dirs.push(next_flag_value(args, &mut i, "--project-shadow-dir")?);
            }
            "--user-shadow-dir" => {
                user_shadow_dirs.push(next_flag_value(args, &mut i, "--user-shadow-dir")?);
            }
            "--client-version" => {
                client_version = next_flag_value(args, &mut i, "--client-version")?;
            }
            "--cwd" => cwd = Some(PathBuf::from(next_flag_value(args, &mut i, "--cwd")?)),
            "--id" => skill_id = next_flag_value(args, &mut i, "--id")?,
            "--version" => version = next_flag_value(args, &mut i, "--version")?,
            other => return Err(format!("Unknown verify option: {other}")),
        }
        i += 1;
    }

    if let Some(ref raw_client) = client_raw {
        let client_val = ClientTarget::parse_or_override(
            raw_client,
            project_skills_dir.as_deref(),
            &project_shadow_dirs,
            &user_shadow_dirs,
            None,
        )
        .map_err(|e| e.to_string())?;
        if materialized {
            let cwd_val = cwd.ok_or_else(|| "--cwd is required with --materialized".to_string())?;
            let home_dir = env::var_os("HOME").map(PathBuf::from);
            let report = verify_materialized(
                client_val,
                &client_version,
                &cwd_val,
                home_dir.as_deref(),
                &skill_id,
                &version,
            )
            .map_err(|e| e.to_string())?;
            return serde_json::to_string_pretty(&report).map_err(|e| e.to_string());
        }
    } else if materialized {
        return Err("--client is required with --materialized".to_string());
    }

    let lock = read_skill_lock_file(&lock_path).map_err(|e| e.to_string())?;
    let base = match base_lock_path {
        Some(ref p) => Some(read_skill_lock_file(p).map_err(|e| e.to_string())?),
        None => None,
    };
    verify_lock_against_repo(&repo_root, &lock, base.as_ref()).map_err(|e| e.to_string())?;
    Ok(format!(
        "{{\"ok\":true,\"verifiedSkills\":{}}}",
        lock.skills.len()
    ))
}

fn run_materialize(args: &[String]) -> Result<String, String> {
    let mut client_raw: Option<String> = None;
    let mut project_skills_dir: Option<String> = None;
    let mut project_shadow_dirs: Vec<String> = Vec::new();
    let mut user_shadow_dirs: Vec<String> = Vec::new();
    let mut cwd: Option<PathBuf> = None;
    let mut skill_id = String::from("qa-summary");
    let mut version = String::from("1.0.0");

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--client" => {
                client_raw = Some(next_flag_value(args, &mut i, "--client")?);
            }
            "--project-skills-dir" => {
                project_skills_dir = Some(next_flag_value(args, &mut i, "--project-skills-dir")?);
            }
            "--project-shadow-dir" => {
                project_shadow_dirs.push(next_flag_value(args, &mut i, "--project-shadow-dir")?);
            }
            "--user-shadow-dir" => {
                user_shadow_dirs.push(next_flag_value(args, &mut i, "--user-shadow-dir")?);
            }
            "--cwd" => cwd = Some(PathBuf::from(next_flag_value(args, &mut i, "--cwd")?)),
            "--id" => skill_id = next_flag_value(args, &mut i, "--id")?,
            "--version" => version = next_flag_value(args, &mut i, "--version")?,
            other => return Err(format!("Unknown materialize option: {other}")),
        }
        i += 1;
    }

    let raw_client = client_raw.ok_or_else(|| "--client is required".to_string())?;
    let client_val = ClientTarget::parse_or_override(
        &raw_client,
        project_skills_dir.as_deref(),
        &project_shadow_dirs,
        &user_shadow_dirs,
        None,
    )
    .map_err(|e| e.to_string())?;
    let cwd_val = cwd.ok_or_else(|| "--cwd is required".to_string())?;
    let path = materialize_release(client_val, &cwd_val, &skill_id, &version)
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "{{\"ok\":true,\"path\":{}}}",
        serde_json::to_string(&path.to_string_lossy().into_owned()).map_err(|e| e.to_string())?
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return ExitCode::from(2);
    };

    let result = match cmd {
        "verify" => run_verify(&args[1..]),
        "materialize" => run_materialize(&args[1..]),
        _ => {
            print_usage();
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}
