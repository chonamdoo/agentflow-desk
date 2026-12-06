pub mod imports;
pub mod lexer;
pub mod report;
pub mod rewrite;
pub mod scan;
pub mod table;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use report::FileSummary;
use rewrite::{Plan, SubstitutionKind, apply_plan, plan_source};
use scan::scan_source;
use table::TokenTable;

pub const DEFAULT_ROOT: &str = "experiments/desk-gpui/crates/desk-gpui/src";
const THEME_FILE: &str = "theme.rs";
const RUSTFMT: &str = "rustfmt";
const RUSTFMT_ARGS: [&str; 2] = ["--edition", "2024"];
const EXCLUDED_FILES: [&str; 3] = ["theme.rs", "design_tokens.rs", "ui_components.rs"];
const EXCLUDED_DIRS: [&str; 2] = ["ui_components/", "gallery/"];
const TEST_DIR_SEGMENTS: [&str; 6] = [
    "tests",
    "test",
    "androidTest",
    "__tests__",
    "e2e",
    "fixtures",
];
const TEST_FILE_SUFFIXES: [&str; 2] = ["_test.rs", "_tests.rs"];
const USAGE: &str = "Usage: af-token-codemod [--root <dir>] [--theme <file>] [--file <path-under-root>]... [--report | --dry-run | --apply]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Report,
    DryRun,
    Apply,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub root: PathBuf,
    pub theme: Option<PathBuf>,
    pub files: Vec<String>,
    pub mode: Mode,
}

pub fn parse_args(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options {
        root: PathBuf::from(DEFAULT_ROOT),
        theme: None,
        files: Vec::new(),
        mode: Mode::DryRun,
    };
    let mut mode_flags = 0usize;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = |flag: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--root" => options.root = PathBuf::from(value("--root")?),
            "--theme" => options.theme = Some(PathBuf::from(value("--theme")?)),
            "--file" => options.files.push(value("--file")?),
            "--report" | "--dry-run" | "--apply" => {
                mode_flags += 1;
                options.mode = match arg.as_str() {
                    "--report" => Mode::Report,
                    "--apply" => Mode::Apply,
                    _ => Mode::DryRun,
                };
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    if mode_flags > 1 {
        return Err("choose one of --report, --dry-run, --apply".into());
    }
    Ok(Some(options))
}

pub fn is_target(rel: &str) -> bool {
    if !rel.ends_with(".rs") || EXCLUDED_FILES.contains(&rel) {
        return false;
    }
    if EXCLUDED_DIRS.iter().any(|dir| rel.starts_with(dir)) {
        return false;
    }
    let segments: Vec<&str> = rel.split('/').collect();
    let (file, dirs) = segments.split_last().unwrap_or((&"", &[]));
    if dirs.iter().any(|d| TEST_DIR_SEGMENTS.contains(d)) {
        return false;
    }
    !TEST_FILE_SUFFIXES.iter().any(|s| file.ends_with(s))
}

pub fn collect_targets(root: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    walk(root, root, &mut found)?;
    found.retain(|rel| is_target(rel));
    found.sort();
    Ok(found)
}

fn walk(root: &Path, dir: &Path, found: &mut Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            walk(root, &path, found)?;
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        found.push(rel);
    }
    Ok(())
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let options = match parse_args(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            let _ = writeln!(stdout, "{USAGE}");
            return 0;
        }
        Err(msg) => {
            let _ = writeln!(stderr, "ERROR: {msg}\n{USAGE}");
            return 2;
        }
    };
    match run(&options, stdout) {
        Ok(()) => 0,
        Err(msg) => {
            let _ = writeln!(stderr, "ERROR: {msg}");
            2
        }
    }
}

fn run(options: &Options, stdout: &mut dyn Write) -> Result<(), String> {
    let theme_path = options
        .theme
        .clone()
        .unwrap_or_else(|| options.root.join(THEME_FILE));
    let theme_src = fs::read_to_string(&theme_path)
        .map_err(|e| format!("read {}: {e}", theme_path.display()))?;
    let table = TokenTable::parse(&theme_src)?;
    let files = selected_files(options)?;
    let io = |e: std::io::Error| e.to_string();
    writeln!(stdout, "rustfmt: {}", rustfmt_version()).map_err(io)?;
    match options.mode {
        Mode::Report => {
            let mut summaries = Vec::new();
            for rel in &files {
                let src = read(&options.root, rel)?;
                summaries.push(FileSummary {
                    path: rel.clone(),
                    scan: scan_source(&src, &table),
                });
            }
            let root = options.root.display().to_string();
            write!(
                stdout,
                "{}",
                report::render(&root, table.entries().len(), &summaries)
            )
            .map_err(io)?;
        }
        Mode::DryRun | Mode::Apply => {
            let apply = options.mode == Mode::Apply;
            let mut total = 0usize;
            let mut imports = 0usize;
            let mut listing = Vec::new();
            let mut outputs = Vec::new();
            for rel in &files {
                let src = read(&options.root, rel)?;
                let plan = plan_source(&src, &table).map_err(|e| format!("{rel}: {e}"))?;
                if plan.is_empty() {
                    continue;
                }
                write_plan(&mut listing, rel, &plan).map_err(io)?;
                total += plan.substitutions.len();
                imports += usize::from(plan.import.is_some());
                if apply {
                    let rewritten = keep_rustfmt_clean(&src, apply_plan(&src, &plan))
                        .map_err(|e| format!("{rel}: {e}; no file was written"))?;
                    outputs.push((options.root.join(rel), rewritten));
                } else {
                    outputs.push((options.root.join(rel), String::new()));
                }
            }
            if apply {
                for (path, content) in &outputs {
                    fs::write(path, content)
                        .map_err(|e| format!("write {}: {e}", path.display()))?;
                }
            }
            stdout.write_all(&listing).map_err(io)?;
            let verb = if apply { "applied" } else { "dry-run" };
            writeln!(
                stdout,
                "{verb}: {total} substitutions and {imports} import edits in {} files",
                outputs.len()
            )
            .map_err(io)?;
        }
    }
    Ok(())
}

fn rustfmt_version() -> String {
    Command::new(RUSTFMT)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map_or_else(|| "unavailable".to_string(), |v| v.trim().to_string())
}

fn keep_rustfmt_clean(original: &str, rewritten: String) -> Result<String, String> {
    if rustfmt(original)? != original {
        return Ok(rewritten);
    }
    rustfmt(&rewritten)
}

fn rustfmt(src: &str) -> Result<String, String> {
    let mut child = Command::new(RUSTFMT)
        .args(RUSTFMT_ARGS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("run {RUSTFMT}: {e}"))?;
    child
        .stdin
        .take()
        .ok_or_else(|| format!("{RUSTFMT} stdin unavailable"))?
        .write_all(src.as_bytes())
        .map_err(|e| format!("write to {RUSTFMT}: {e}"))?;
    let output = child
        .wait_with_output()
        .map_err(|e| format!("wait for {RUSTFMT}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{RUSTFMT} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("{RUSTFMT} output: {e}"))
}

fn selected_files(options: &Options) -> Result<Vec<String>, String> {
    let targets = collect_targets(&options.root)?;
    if options.files.is_empty() {
        return Ok(targets);
    }
    let mut chosen = Vec::new();
    for file in &options.files {
        if !targets.contains(file) {
            return Err(format!("`{file}` is not a codemod target under the root"));
        }
        chosen.push(file.clone());
    }
    chosen.sort();
    chosen.dedup();
    Ok(chosen)
}

fn read(root: &Path, rel: &str) -> Result<String, String> {
    let path = root.join(rel);
    fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))
}

fn write_plan(out: &mut dyn Write, rel: &str, plan: &Plan) -> std::io::Result<()> {
    if let Some(import) = &plan.import {
        writeln!(
            out,
            "{rel}:{}: import crate::theme::{{{}}}",
            import.line,
            import.added.join(", ")
        )?;
    }
    for sub in &plan.substitutions {
        match sub.kind {
            SubstitutionKind::PxLiteral => {
                writeln!(
                    out,
                    "{rel}:{}: px({}) -> px({})",
                    sub.line, sub.before, sub.after
                )?;
            }
            SubstitutionKind::Helper => {
                writeln!(out, "{rel}:{}: .{} -> .{}", sub.line, sub.before, sub.after)?;
            }
        }
    }
    Ok(())
}
