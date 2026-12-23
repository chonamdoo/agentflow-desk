use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{
    AGENTFLOW_NOTICE_HEADING, CollectOptions, NOTICES_TITLE, NOTICES_TITLE_RULE, NoticeRow,
    ToolRunner, UPSTREAM_NOTICE_HEADING, collect_cargo_rows, collect_npm_rows,
    format_package_lines, read_cargo_metadata, read_npm_licenses,
    resolve_default_agentflow_dir_with, resolve_path, trim_js,
};

const INTRO: &str = "Generated while building this app from cargo metadata, pnpm licenses and the image and font files it ships.";
const FONT_EXTENSIONS: [&str; 5] = ["ttf", "otf", "ttc", "woff", "woff2"];
const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "icns"];
const SOURCE_EXTENSIONS: [&str; 6] = ["ts", "tsx", "js", "jsx", "mjs", "css"];
const THIRD_PARTY_MARK_DIR: &str = "brands";
const CREDITS_FILE: &str = "credits.json";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct BundleOptions {
    require_licenses: bool,
    without_agentflow: bool,
    without_web: bool,
    cargo_manifests: Vec<PathBuf>,
    dep_infos: Vec<PathBuf>,
    assets: Vec<PathBuf>,
    own_assets: Vec<PathBuf>,
    notice_files: Vec<PathBuf>,
    license_comment_dirs: Vec<PathBuf>,
}

pub(super) fn split_args(args: &[String]) -> Result<(Option<BundleOptions>, Vec<String>), String> {
    let mut options = BundleOptions::default();
    let mut rest = Vec::new();
    let mut remaining = args.iter();
    while let Some(arg) = remaining.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (arg.as_str(), None),
        };
        match flag {
            "--require-licenses" if inline.is_none() => options.require_licenses = true,
            "--without-agentflow" if inline.is_none() => options.without_agentflow = true,
            "--without-web" if inline.is_none() => options.without_web = true,
            _ => {
                let list = match flag {
                    "--cargo-manifest" => &mut options.cargo_manifests,
                    "--dep-info" => &mut options.dep_infos,
                    "--asset" => &mut options.assets,
                    "--own-assets" => &mut options.own_assets,
                    "--notice-file" => &mut options.notice_files,
                    "--license-comments" => &mut options.license_comment_dirs,
                    _ => {
                        rest.push(arg.clone());
                        continue;
                    }
                };
                let value = inline.or_else(|| remaining.next().map(String::as_str));
                match value.filter(|value| !value.is_empty()) {
                    Some(value) => list.push(PathBuf::from(value)),
                    None => return Err(format!("{flag} requires a path argument")),
                }
            }
        }
    }
    let used = options != BundleOptions::default();
    Ok((used.then_some(options), rest))
}

pub(super) fn collect(
    bundle: &BundleOptions,
    opts: &CollectOptions,
    cwd: &Path,
    env_core_dir: Option<&OsStr>,
    runner: &dyn ToolRunner,
) -> Result<String, String> {
    let app_root = resolve_path(cwd, &opts.app_root);
    let repo_root = resolve_path(&app_root, Path::new(".."));
    let agentflow_root = if bundle.without_agentflow {
        None
    } else {
        Some(match &opts.agentflow_dir {
            Some(dir) => resolve_path(cwd, dir),
            None => resolve_default_agentflow_dir_with(&app_root, cwd, env_core_dir, runner)
                .map_err(|err| format!("unknown license, cannot bundle: af ({err})"))?,
        })
    };
    let mut unknown = Vec::new();
    let mut sections = vec![
        NOTICES_TITLE.to_string(),
        NOTICES_TITLE_RULE.to_string(),
        String::new(),
        INTRO.to_string(),
        String::new(),
    ];

    let upstream = read_text(&app_root.join("LICENSE"), "upstream LICENSE")?;
    push_section(
        &mut sections,
        UPSTREAM_NOTICE_HEADING,
        [trim_js(&upstream).to_string()],
    );
    if let Some(core) = &agentflow_root {
        let license = read_text(&core.join("LICENSE"), "agentFlow LICENSE")
            .map_err(|err| format!("unknown license, cannot bundle: af ({err})"))?;
        push_section(
            &mut sections,
            AGENTFLOW_NOTICE_HEADING,
            [trim_js(&license).to_string()],
        );
    }
    for notice in &bundle.notice_files {
        let path = resolve_path(cwd, notice);
        let text = read_text(&path, "notice file")?;
        push_section(
            &mut sections,
            &display_path(&path, &repo_root),
            [trim_js(&text).to_string()],
        );
    }

    if !bundle.without_web {
        let rows = collect_npm_rows(&read_npm_licenses(runner, &app_root)?);
        unknown.extend(unknown_packages("npm", &rows));
        push_packages(&mut sections, "JavaScript / Node Packages", &rows);
    }
    if let Some(core) = &agentflow_root {
        let metadata = read_cargo_metadata(runner, &core.join("Cargo.toml"))?;
        let rows = collect_cargo_rows(&metadata);
        unknown.extend(unknown_packages("cargo", &rows));
        push_packages(&mut sections, "Rust Crates (agentFlow / af)", &rows);
    }
    let mut packages = Vec::new();
    for manifest in &bundle.cargo_manifests {
        let metadata = read_cargo_metadata(runner, &resolve_path(cwd, manifest))?;
        if let Some(found) = metadata.get("packages").and_then(Value::as_array) {
            packages.extend(found.iter().cloned());
        }
    }
    if !bundle.cargo_manifests.is_empty() {
        let rows = collect_cargo_rows(&json!({ "packages": packages }));
        unknown.extend(unknown_packages("cargo", &rows));
        push_packages(
            &mut sections,
            "Rust Crates (Mac app and bundled tools)",
            &rows,
        );
    }

    let own_roots: Vec<PathBuf> = bundle
        .own_assets
        .iter()
        .map(|root| resolve_path(cwd, root))
        .collect();
    let mut asset_lines = Vec::new();
    for asset in shipped_assets(bundle, cwd)? {
        let name = display_path(&asset, &repo_root);
        let license = match asset_license(&asset, &own_roots)? {
            Some(license) => license,
            None => {
                unknown.push(format!("asset:{name}"));
                "(Unknown)".to_string()
            }
        };
        asset_lines.push(format!("- {name} {license}"));
    }
    push_section(
        &mut sections,
        &format!("Images and Fonts ({})", asset_lines.len()),
        asset_lines,
    );

    for dir in &bundle.license_comment_dirs {
        let mut files = BTreeSet::new();
        collect_files(&resolve_path(cwd, dir), &mut files)?;
        for file in files {
            if !has_extension(&file, &SOURCE_EXTENSIONS) {
                continue;
            }
            for block in license_comment_blocks(&read_text(&file, "source")?) {
                push_section(&mut sections, &display_path(&file, &repo_root), [block]);
            }
        }
    }

    if bundle.require_licenses && !unknown.is_empty() {
        return Err(format!(
            "unknown license, cannot bundle: {}",
            unknown.join(", ")
        ));
    }
    Ok(sections.join("\n"))
}

fn push_section(sections: &mut Vec<String>, heading: &str, body: impl IntoIterator<Item = String>) {
    sections.push(heading.to_string());
    sections.push("-".repeat(heading.chars().count()));
    sections.extend(body);
    sections.push(String::new());
}

fn push_packages(sections: &mut Vec<String>, heading: &str, rows: &[NoticeRow]) {
    push_section(
        sections,
        &format!("{heading} ({})", rows.len()),
        format_package_lines(rows),
    );
}

fn unknown_packages(kind: &str, rows: &[NoticeRow]) -> Vec<String> {
    rows.iter()
        .filter(|row| {
            let license = row.license.to_ascii_lowercase();
            license.is_empty()
                || license == "unknown"
                || license == "unlicensed"
                || license.starts_with("see license")
        })
        .map(|row| format!("{kind}:{}@{}", row.name, row.version))
        .collect()
}

fn read_text(path: &Path, what: &str) -> Result<String, String> {
    fs::read_to_string(path)
        .map_err(|err| format!("failed to read {what} at {}: {err}", path.display()))
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|found| {
            extensions
                .iter()
                .any(|known| found.eq_ignore_ascii_case(known))
        })
}

fn collect_files(path: &Path, files: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    let failed = |err: std::io::Error| format!("failed to read asset at {}: {err}", path.display());
    if !fs::metadata(path).map_err(failed)?.is_dir() {
        files.insert(path.to_path_buf());
        return Ok(());
    }
    for entry in fs::read_dir(path).map_err(failed)? {
        collect_files(&entry.map_err(failed)?.path(), files)?;
    }
    Ok(())
}

fn dep_info_paths(text: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in text.lines() {
        let Some((_, listed)) = line.split_once(": ") else {
            continue;
        };
        let mut current = String::new();
        let mut chars = listed.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\\' && chars.peek() == Some(&' ') {
                current.push(' ');
                chars.next();
            } else if ch != ' ' {
                current.push(ch);
            } else if !current.is_empty() {
                paths.push(PathBuf::from(std::mem::take(&mut current)));
            }
        }
        if !current.is_empty() {
            paths.push(PathBuf::from(current));
        }
    }
    paths
}

fn shipped_assets(bundle: &BundleOptions, cwd: &Path) -> Result<BTreeSet<PathBuf>, String> {
    let mut files = BTreeSet::new();
    for asset in &bundle.assets {
        collect_files(&resolve_path(cwd, asset), &mut files)?;
    }
    for dep_info in &bundle.dep_infos {
        let path = resolve_path(cwd, dep_info);
        let listed = dep_info_paths(&read_text(&path, "dep-info")?);
        if listed.is_empty() {
            return Err(format!("no files listed in dep-info at {}", path.display()));
        }
        files.extend(listed.iter().map(|file| resolve_path(cwd, file)));
    }
    files.retain(|file| {
        has_extension(file, &IMAGE_EXTENSIONS) || has_extension(file, &FONT_EXTENSIONS)
    });
    Ok(files)
}

fn text_field<'a>(entry: &'a Value, name: &str) -> Option<&'a str> {
    entry
        .get(name)
        .and_then(Value::as_str)
        .map(trim_js)
        .filter(|text| !text.is_empty())
}

fn credit_line(entry: &Value) -> Option<String> {
    let license = text_field(entry, "license")?;
    let owner = text_field(entry, "owner")?;
    let source = text_field(entry, "source")
        .map(|source| format!(", {source}"))
        .unwrap_or_default();
    Some(format!("({license}) - {owner}{source}"))
}

fn asset_license(asset: &Path, own_roots: &[PathBuf]) -> Result<Option<String>, String> {
    let Some(dir) = asset.parent() else {
        return Ok(None);
    };
    let credits_path = dir.join(CREDITS_FILE);
    if credits_path.is_file() {
        let credits: Value = serde_json::from_str(&read_text(&credits_path, "credits")?)
            .map_err(|err| format!("invalid credits JSON at {}: {err}", credits_path.display()))?;
        return Ok(asset
            .file_stem()
            .and_then(OsStr::to_str)
            .and_then(|stem| credit_line(credits.get(stem)?)));
    }
    let needs_credit = has_extension(asset, &FONT_EXTENSIONS)
        || dir.file_name() == Some(OsStr::new(THIRD_PARTY_MARK_DIR));
    let own = !needs_credit && own_roots.iter().any(|root| asset.starts_with(root));
    Ok(own.then(|| "(project artwork)".to_string()))
}

fn display_path(path: &Path, repo_root: &Path) -> String {
    let base = path
        .ancestors()
        .skip(1)
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(repo_root);
    match path.strip_prefix(base) {
        Ok(relative) => relative.display().to_string(),
        Err(_) => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

fn license_comment_blocks(source: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in source.lines() {
        if open.is_none() && line.trim_start().starts_with("/*") {
            open = Some(Vec::new());
        }
        let Some(lines) = open.as_mut() else {
            continue;
        };
        lines.push(line);
        if line.contains("*/") {
            let block = lines.join("\n");
            if block.contains("@license") {
                blocks.push(block);
            }
            open = None;
        }
    }
    blocks
}
