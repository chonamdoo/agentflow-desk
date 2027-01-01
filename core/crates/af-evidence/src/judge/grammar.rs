use af_core::paths;

use crate::glob;
use crate::judge::casefold;
use crate::judge::tables::{
    CARGO_FLAGS, FIXED_COMMANDS, GRADLE_FLAGS, INTERPRETER_WORDS, PYTEST_SINGLE_FLAGS,
    PYTEST_TB_STYLES,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrammarCtx {
    pub test_paths: Vec<String>,
}

fn forbidden_token(tok: &str) -> Option<&'static str> {
    if tok.is_empty() {
        return Some("empty_token");
    }
    if tok.starts_with('@') {
        return Some("at_file");
    }
    let bytes = tok.as_bytes();
    let win_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if tok.starts_with('/') || tok.starts_with('\\') || win_drive {
        return Some("absolute_path");
    }
    if tok.contains("..") {
        return Some("dotdot");
    }
    if tok == "--" {
        return Some("double_dash");
    }
    None
}

fn check_common_tokens(tokens: &[String]) -> Result<(), String> {
    for tok in tokens {
        if let Some(why) = forbidden_token(tok) {
            return Err(format!("forbidden token ({why}): '{tok}'"));
        }
    }
    Ok(())
}

fn is_gradle_task(tok: &str) -> bool {
    let body = tok.strip_prefix(':').unwrap_or(tok);
    if body.is_empty() {
        return false;
    }
    body.split(':').all(|seg| {
        let mut chars = seg.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        (first.is_ascii_alphanumeric() || first == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
}

fn check_pytest(args: &[String], ctx: &GrammarCtx) -> Result<(), String> {
    check_common_tokens(args)?;
    let folded_tests: Vec<String> = ctx.test_paths.iter().map(|p| casefold(p)).collect();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if PYTEST_SINGLE_FLAGS.contains(&arg.as_str()) {
            i += 1;
            continue;
        }
        if arg == "-p" {
            let Some(next) = args.get(i + 1) else {
                return Err("missing value after pytest -p".into());
            };
            let Some(plugin) = next.strip_prefix("no:") else {
                return Err(format!("pytest -p only permits no:<name>, got '{next}'"));
            };
            if plugin.is_empty() || plugin.starts_with('-') {
                return Err(format!("invalid pytest -p plugin '{next}'"));
            }
            i += 2;
            continue;
        }
        if arg == "-k" || arg == "-m" {
            let Some(expr) = args.get(i + 1) else {
                return Err(format!("missing expression after pytest {arg}"));
            };
            if expr.is_empty() || expr.starts_with('-') || expr.starts_with('@') {
                return Err(format!("invalid pytest {arg} expression '{expr}'"));
            }
            i += 2;
            continue;
        }
        if let Some(n) = arg.strip_prefix("--maxfail=") {
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("invalid pytest --maxfail value '{arg}'"));
            }
            i += 1;
            continue;
        }
        if let Some(style) = arg.strip_prefix("--tb=") {
            if !PYTEST_TB_STYLES.contains(&style) {
                return Err(format!("invalid pytest --tb value '{arg}'"));
            }
            i += 1;
            continue;
        }
        if arg.starts_with('-') {
            return Err(format!("unsupported pytest option '{arg}'"));
        }
        let path_part = arg.split("::").next().unwrap_or(arg);
        if path_part.contains('\\') {
            return Err(format!("unsupported path separator in '{arg}'"));
        }
        let rel = path_part.strip_prefix("./").unwrap_or(path_part);
        let folded_rel = casefold(rel);
        if rel.is_empty() || !glob::any(&folded_tests, &folded_rel) {
            return Err(format!(
                "pytest positional argument outside test_paths: '{arg}'"
            ));
        }
        i += 1;
    }
    Ok(())
}

fn check_gradle(args: &[String]) -> Result<(), String> {
    check_common_tokens(args)?;
    let mut i = 0;
    let mut tasks = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if GRADLE_FLAGS.contains(&arg.as_str()) {
            i += 1;
            continue;
        }
        if arg == "-x" {
            let Some(next) = args.get(i + 1) else {
                return Err("missing task after gradle -x".into());
            };
            if !is_gradle_task(next) {
                return Err(format!("invalid gradle -x task '{next}'"));
            }
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            return Err(format!("unsupported gradle option '{arg}'"));
        }
        if !is_gradle_task(arg) {
            return Err(format!("invalid gradle task '{arg}'"));
        }
        tasks += 1;
        i += 1;
    }
    if tasks == 0 {
        return Err("gradle gate requires at least one task".into());
    }
    Ok(())
}

fn check_cargo(args: &[String]) -> Result<(), String> {
    let Some((subcmd, rest)) = args.split_first() else {
        return Err("cargo gate requires a subcommand".into());
    };
    match subcmd.as_str() {
        "fmt" => {
            check_common_tokens(rest)?;
            let mut has_check = false;
            for tok in rest {
                match tok.as_str() {
                    "--check" => has_check = true,
                    "--all" => {}
                    _ => return Err(format!("unsupported cargo fmt token '{tok}'")),
                }
            }
            if !has_check {
                return Err("cargo fmt requires --check".into());
            }
            Ok(())
        }
        "test" | "build" | "check" => {
            check_common_tokens(rest)?;
            for tok in rest {
                if !CARGO_FLAGS.contains(&tok.as_str()) {
                    return Err(format!("unsupported cargo {subcmd} token '{tok}'"));
                }
            }
            Ok(())
        }
        "clippy" => {
            let head = if rest.len() >= 3
                && rest[rest.len() - 3..]
                    .iter()
                    .map(String::as_str)
                    .eq(["--", "-D", "warnings"])
            {
                &rest[..rest.len() - 3]
            } else {
                rest
            };
            check_common_tokens(head)?;
            for tok in head {
                if !CARGO_FLAGS.contains(&tok.as_str()) {
                    return Err(format!("unsupported cargo clippy token '{tok}'"));
                }
            }
            Ok(())
        }
        _ => Err(format!("unsupported cargo subcommand '{subcmd}'")),
    }
}

pub fn grammar(argv: &[String], ctx: &GrammarCtx) -> Result<(), String> {
    let Some((word, rest)) = argv.split_first() else {
        return Err("empty gate argv".into());
    };
    if let Some(why) = forbidden_token(word) {
        return Err(format!("forbidden token ({why}): '{word}'"));
    }
    match word.as_str() {
        "pytest" | "py.test" => return check_pytest(rest, ctx),
        "python" | "python3"
            if rest.first().map(String::as_str) == Some("-m")
                && rest.get(1).map(String::as_str) == Some("pytest") =>
        {
            return check_pytest(&rest[2..], ctx);
        }
        "./gradlew" | "gradle" => return check_gradle(rest),
        "cargo" => return check_cargo(rest),
        _ => {}
    }
    check_common_tokens(rest)?;
    if FIXED_COMMANDS
        .iter()
        .any(|fixed| argv.iter().map(String::as_str).eq(fixed.iter().copied()))
    {
        return Ok(());
    }
    Err(format!("command outside closed gate grammar: '{word}'"))
}

pub fn normalize_repo_rel(root: &str, rel: &str) -> Option<String> {
    if rel.is_empty() || rel.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    let trimmed_root = root.trim_matches('/');
    if !trimmed_root.is_empty() && trimmed_root != "." {
        for seg in trimmed_root.split('/') {
            if seg.is_empty() || seg == "." || seg == ".." {
                return None;
            }
            parts.push(seg);
        }
    }
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(paths::encode(parts.join("/").as_bytes()))
}

pub fn argv_script_paths(root: &str, gates: &[Vec<String>]) -> Vec<String> {
    let mut out = Vec::new();
    for argv in gates {
        let Some(word) = argv.first() else {
            continue;
        };
        if word.contains('/')
            && let Some(path) = normalize_repo_rel(root, word)
        {
            out.push(path);
        }
        let base = word.rsplit('/').next().unwrap_or(word.as_str());
        if !INTERPRETER_WORDS.contains(&base) {
            continue;
        }
        let mut iter = argv[1..].iter();
        while let Some(tok) = iter.next() {
            if matches!(tok.as_str(), "-c" | "-e" | "-m") {
                break;
            }
            if tok == "--" {
                if let Some(script) = iter.next()
                    && !script.starts_with('-')
                    && let Some(path) = normalize_repo_rel(root, script)
                {
                    out.push(path);
                }
                break;
            }
            if tok.starts_with('-') {
                if matches!(tok.as_str(), "-W" | "-X") {
                    let _ = iter.next();
                }
                continue;
            }
            if let Some(path) = normalize_repo_rel(root, tok) {
                out.push(path);
            }
            break;
        }
    }
    out
}
