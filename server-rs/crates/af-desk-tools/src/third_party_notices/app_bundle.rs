mod license_texts;
mod parts;
mod web_source;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use self::license_texts::{LicenseTexts, Supplement};
use super::{
    AGENTFLOW_NOTICE_HEADING, CollectOptions, NOTICES_TITLE, NOTICES_TITLE_RULE, NoticeRow,
    ToolRunner, UPSTREAM_NOTICE_HEADING, collect_cargo_rows, collect_npm_rows,
    format_package_lines, parse_cargo_metadata, parse_npm_licenses,
    resolve_default_agentflow_dir_with, resolve_path, trim_js,
};

const INTRO: &str = "Generated while building this app from cargo metadata, pnpm licenses and the image and font files it ships. License texts are copied from the sources of those parts.";
const FONT_EXTENSIONS: [&str; 5] = ["ttf", "otf", "ttc", "woff", "woff2"];
const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "icns"];
const SOURCE_EXTENSIONS: [&str; 6] = ["ts", "tsx", "js", "jsx", "mjs", "css"];
const MARKUP_EXTENSIONS: [&str; 2] = ["tsx", "jsx"];
const STYLE_EXTENSIONS: [&str; 1] = ["css"];
const THIRD_PARTY_MARK_DIR: &str = "brands";
const CREDITS_FILE: &str = "credits.json";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct BundleOptions {
    require_licenses: bool,
    without_agentflow: bool,
    without_web: bool,
    target: Option<String>,
    binaries: Vec<String>,
    cargo_manifests: Vec<PathBuf>,
    dep_infos: Vec<PathBuf>,
    assets: Vec<PathBuf>,
    own_assets: Vec<PathBuf>,
    notice_files: Vec<PathBuf>,
    web_sources: Vec<PathBuf>,
    web_runtime_packages: Vec<String>,
    license_supplement: Option<PathBuf>,
}

fn flag_value<'a>(
    flag: &str,
    inline: Option<&'a str>,
    remaining: &mut std::slice::Iter<'a, String>,
) -> Result<&'a str, String> {
    inline
        .or_else(|| remaining.next().map(String::as_str))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{flag} requires a value"))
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
        let mut value = || flag_value(flag, inline, &mut remaining);
        match flag {
            "--require-licenses" if inline.is_none() => options.require_licenses = true,
            "--without-agentflow" if inline.is_none() => options.without_agentflow = true,
            "--without-web" if inline.is_none() => options.without_web = true,
            "--target" => options.target = Some(value()?.to_string()),
            "--binary" => options.binaries.push(value()?.to_string()),
            "--web-runtime-package" => options.web_runtime_packages.push(value()?.to_string()),
            "--cargo-manifest" => options.cargo_manifests.push(value()?.into()),
            "--dep-info" => options.dep_infos.push(value()?.into()),
            "--asset" => options.assets.push(value()?.into()),
            "--own-assets" => options.own_assets.push(value()?.into()),
            "--notice-file" => options.notice_files.push(value()?.into()),
            "--web-source" => options.web_sources.push(value()?.into()),
            "--license-supplement" => options.license_supplement = Some(value()?.into()),
            _ => rest.push(arg.clone()),
        }
    }
    let used = options != BundleOptions::default();
    Ok((used.then_some(options), rest))
}

#[derive(Default)]
struct WebSources {
    imported: BTreeSet<String>,
    marks: Vec<(PathBuf, String, Vec<String>)>,
    comments: Vec<(PathBuf, String)>,
}

fn read_web_sources(dirs: &[PathBuf], cwd: &Path) -> Result<WebSources, String> {
    let mut files = BTreeSet::new();
    for dir in dirs {
        collect_files(&resolve_path(cwd, dir), &mut files)?;
    }
    let mut found = WebSources::default();
    for file in files {
        if !has_extension(&file, &SOURCE_EXTENSIONS) {
            continue;
        }
        let source = read_text(&file, "source")?;
        let blocks = web_source::license_comment_blocks(&source);
        if has_extension(&file, &STYLE_EXTENSIONS) {
            found
                .imported
                .extend(web_source::imported_packages(&source));
        }
        if has_extension(&file, &MARKUP_EXTENSIONS) {
            for id in web_source::inline_marks(&source) {
                found
                    .marks
                    .push((file.clone(), id.to_string(), blocks.clone()));
            }
        }
        found
            .comments
            .extend(blocks.into_iter().map(|block| (file.clone(), block)));
    }
    Ok(found)
}

struct Collected {
    sections: Vec<String>,
    unknown: Vec<String>,
    texts: LicenseTexts,
}

impl Collected {
    fn add_packages(&mut self, kind: &str, heading: &str, rows: &[NoticeRow], sources: &Sources) {
        self.unknown.extend(unknown_packages(kind, rows));
        for row in rows {
            let part = format!("{kind}:{}@{}", row.name, row.version);
            let added = match sources.get(&(row.name.clone(), row.version.clone())) {
                Some((root, declared)) => {
                    self.texts
                        .add(&part, &row.license, root, declared.as_deref())
                }
                None => Err(format!("{part} (source not reported)")),
            };
            if let Err(problem) = added {
                self.unknown.push(problem);
            }
        }
        push_section(
            &mut self.sections,
            &format!("{heading} ({})", rows.len()),
            format_package_lines(rows),
        );
    }
}

type Sources = BTreeMap<(String, String), (PathBuf, Option<PathBuf>)>;

fn cargo_sources(packages: &[Value]) -> Sources {
    packages
        .iter()
        .filter(|package| {
            package
                .get("source")
                .is_some_and(|source| !source.is_null())
        })
        .filter_map(|package| {
            let name = package.get("name").and_then(Value::as_str)?;
            let version = package.get("version").and_then(Value::as_str)?;
            let manifest = Path::new(package.get("manifest_path").and_then(Value::as_str)?);
            let declared = text_field(package, "license_file").map(PathBuf::from);
            Some((
                (name.to_string(), version.to_string()),
                (manifest.parent()?.to_path_buf(), declared),
            ))
        })
        .collect()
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
    let has_cargo_parts = agentflow_root.is_some() || !bundle.cargo_manifests.is_empty();
    if has_cargo_parts && bundle.binaries.is_empty() {
        return Err("name every bundled program with --binary".to_string());
    }
    let supplement = match &bundle.license_supplement {
        Some(manifest) => Supplement::read(&resolve_path(cwd, manifest))?,
        None => Supplement::default(),
    };
    let mut collected = Collected {
        sections: vec![
            NOTICES_TITLE.to_string(),
            NOTICES_TITLE_RULE.to_string(),
            String::new(),
            INTRO.to_string(),
            String::new(),
        ],
        unknown: Vec::new(),
        texts: LicenseTexts::with_supplement(supplement),
    };

    let upstream = read_text(&app_root.join("LICENSE"), "upstream LICENSE")?;
    push_section(
        &mut collected.sections,
        UPSTREAM_NOTICE_HEADING,
        [trim_js(&upstream).to_string()],
    );
    if let Some(core) = &agentflow_root {
        let license = read_text(&core.join("LICENSE"), "agentFlow LICENSE")
            .map_err(|err| format!("unknown license, cannot bundle: af ({err})"))?;
        push_section(
            &mut collected.sections,
            AGENTFLOW_NOTICE_HEADING,
            [trim_js(&license).to_string()],
        );
    }
    for notice in &bundle.notice_files {
        let path = resolve_path(cwd, notice);
        let text = read_text(&path, "notice file")?;
        push_section(
            &mut collected.sections,
            &display_path(&path, &repo_root),
            [trim_js(&text).to_string()],
        );
    }

    let web = read_web_sources(&bundle.web_sources, cwd)?;
    if !bundle.without_web {
        let all = parse_npm_licenses(&runner.pnpm_licenses_json(&app_root)?)?;
        let production = parse_npm_licenses(&runner.pnpm_prod_licenses_json(&app_root)?)?;
        let also: BTreeSet<String> = web
            .imported
            .iter()
            .chain(&bundle.web_runtime_packages)
            .cloned()
            .collect();
        let (selected, missing) = parts::npm_shipment(&all, &production, &also);
        collected.unknown.extend(
            missing
                .iter()
                .map(|name| format!("npm:{name} (not listed by pnpm licenses)")),
        );
        let sources: Sources = parts::npm_sources(&selected)
            .into_iter()
            .map(|(key, root)| (key, (root, None)))
            .collect();
        collected.add_packages(
            "npm",
            "JavaScript / Node Packages",
            &collect_npm_rows(&selected),
            &sources,
        );
    }

    let binaries: BTreeSet<&str> = bundle.binaries.iter().map(String::as_str).collect();
    let mut programs: BTreeSet<String> = BTreeSet::new();
    let mut shipped_from = |manifest: &Path| -> Result<Vec<Value>, String> {
        let raw = runner.cargo_target_metadata_json(manifest, bundle.target.as_deref())?;
        let shipment = parts::cargo_shipment(&parse_cargo_metadata(&raw)?, &binaries)?;
        programs.extend(shipment.programs);
        Ok(shipment.packages)
    };
    let core_packages = match &agentflow_root {
        Some(core) => Some(shipped_from(&core.join("Cargo.toml"))?),
        None => None,
    };
    let mut app_packages = Vec::new();
    for manifest in &bundle.cargo_manifests {
        app_packages.extend(shipped_from(&resolve_path(cwd, manifest))?);
    }
    let app_packages = (!bundle.cargo_manifests.is_empty()).then_some(app_packages);
    for (heading, packages) in [
        ("Rust Crates (agentFlow / af)", core_packages),
        ("Rust Crates (Mac app and bundled tools)", app_packages),
    ] {
        let Some(packages) = packages else {
            continue;
        };
        let sources = cargo_sources(&packages);
        let rows = collect_cargo_rows(&serde_json::json!({ "packages": packages }));
        collected.add_packages("cargo", heading, &rows, &sources);
    }
    if has_cargo_parts {
        collected.unknown.extend(
            binaries
                .iter()
                .filter(|name| !programs.contains(**name))
                .map(|name| format!("program:{name}")),
        );
    }

    let own_roots: Vec<PathBuf> = bundle
        .own_assets
        .iter()
        .map(|root| resolve_path(cwd, root))
        .collect();
    let mut asset_lines = BTreeSet::new();
    for asset in shipped_assets(bundle, cwd)? {
        let name = display_path(&asset, &repo_root);
        let license = asset_license(&asset, &own_roots)?;
        asset_lines.insert(asset_line(&mut collected.unknown, name, license));
    }
    for (file, id, blocks) in &web.marks {
        let name = format!("{}#{id}", display_path(file, &repo_root));
        let license = match credited(file, id)? {
            Some(Some(credit)) => Some(credit),
            _ => web_source::names_mark(blocks, id)
                .then(|| "(license notice in the same file)".to_string()),
        };
        asset_lines.insert(asset_line(&mut collected.unknown, name, license));
    }
    push_section(
        &mut collected.sections,
        &format!("Images and Fonts ({})", asset_lines.len()),
        asset_lines,
    );

    for (file, block) in &web.comments {
        push_section(
            &mut collected.sections,
            &display_path(file, &repo_root),
            [block.clone()],
        );
    }
    collected.texts.push_into(&mut collected.sections);

    let mut reported = BTreeSet::new();
    collected
        .unknown
        .retain(|problem| reported.insert(problem.clone()));
    if bundle.require_licenses && !collected.unknown.is_empty() {
        return Err(format!(
            "unknown license, cannot bundle: {}",
            collected.unknown.join(", ")
        ));
    }
    Ok(collected.sections.join("\n"))
}

fn asset_line(unknown: &mut Vec<String>, name: String, license: Option<String>) -> String {
    let license = license.unwrap_or_else(|| {
        unknown.push(format!("asset:{name}"));
        "(Unknown)".to_string()
    });
    format!("- {name} {license}")
}

fn push_section(sections: &mut Vec<String>, heading: &str, body: impl IntoIterator<Item = String>) {
    sections.push(heading.to_string());
    sections.push("-".repeat(heading.chars().count()));
    sections.extend(body);
    sections.push(String::new());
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

fn credited(path: &Path, key: &str) -> Result<Option<Option<String>>, String> {
    let Some(credits_path) = path.parent().map(|dir| dir.join(CREDITS_FILE)) else {
        return Ok(None);
    };
    if !credits_path.is_file() {
        return Ok(None);
    }
    let credits: Value = serde_json::from_str(&read_text(&credits_path, "credits")?)
        .map_err(|err| format!("invalid credits JSON at {}: {err}", credits_path.display()))?;
    Ok(Some(credits.get(key).and_then(credit_line)))
}

fn asset_license(asset: &Path, own_roots: &[PathBuf]) -> Result<Option<String>, String> {
    let stem = asset
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    if let Some(credit) = credited(asset, stem)? {
        return Ok(credit);
    }
    let needs_credit = has_extension(asset, &FONT_EXTENSIONS)
        || asset.parent().and_then(Path::file_name) == Some(OsStr::new(THIRD_PARTY_MARK_DIR));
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
