use std::fs;
use std::io::Read;
use std::path::Path;

use serde_json::{Value, json};

use super::bot_templates::{redact_secrets, scan_blockers, unquote_yaml};

pub(crate) const SOURCE_ID: &str = "local_markdown";
const SOURCE_DIR: &str = "bot-imports";
const LABEL: &str = "로컬 마크다운 봇";
const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_FILES: usize = 16;
const ROOT_FILES: [&str; 7] = [
    "soul.md",
    "agent.md",
    "bot.md",
    "readme.md",
    "persona.md",
    "metadata.json",
    "recipe.json",
];
const DENIED_SKILL_DIRS: [&str; 6] = [
    "credentials",
    "sessions",
    "identity",
    "vault",
    "mcp-tokens",
    "logs",
];
const DENIED_WORDS: [&str; 8] = [
    "secret",
    "token",
    "credential",
    "password",
    "apikey",
    "api_key",
    "cookie",
    "keychain",
];

#[derive(Default)]
pub(crate) struct LocalDocs {
    pub(crate) docs: Vec<(String, String)>,
    pub(crate) skipped: Vec<String>,
}

impl LocalDocs {
    fn take(&mut self, rel_path: String, text: Option<String>) {
        match text {
            Some(text) if self.docs.len() < MAX_FILES => {
                self.docs.push((rel_path, text));
            }
            _ => self.skipped.push(rel_path),
        }
    }
}

pub(crate) fn candidates(data_dir: &Path) -> Value {
    json!([{
        "sourceId": SOURCE_ID,
        "label": LABEL,
        "detected": is_real_dir(&data_dir.join(SOURCE_DIR))
    }])
}

pub(crate) fn read_docs(data_dir: &Path) -> Option<LocalDocs> {
    let root = data_dir.join(SOURCE_DIR);
    if !is_real_dir(&root) {
        return None;
    }
    let mut out = LocalDocs::default();
    let mut skills = None;
    for name in sorted_names(&root) {
        let path = root.join(&name);
        if is_real_dir(&path) {
            if name == "skills" {
                skills = Some(path);
            } else {
                out.skipped.push(format!("{name}/"));
            }
            continue;
        }
        let allowed = ROOT_FILES.contains(&name.to_ascii_lowercase().as_str());
        let text = allowed.then(|| read_text(&path)).flatten();
        out.take(name, text);
    }
    if let Some(skills) = skills {
        read_skills(&skills, &mut out);
    }
    Some(out)
}

pub(crate) fn blockers(docs: &[(String, String)]) -> Vec<Value> {
    let mut findings = Vec::new();
    for (rel_path, text) in docs {
        let parsed = serde_json::from_str::<Value>(text).ok();
        let mut views = vec![text.as_str()];
        if let Some(parsed) = &parsed {
            collect_strings(parsed, &mut views);
        }
        let mut found = Vec::new();
        for view in views {
            scan_blockers(rel_path, view, &mut found);
            let has_private_key = view.lines().any(|line| {
                let low = line.to_ascii_lowercase();
                low.contains("-----begin ") && low.contains("private key")
            });
            if has_private_key {
                found.push(json!({
                    "code": "private_key_material",
                    "severity": "blocker",
                    "locator": rel_path
                }));
            }
        }
        for finding in found {
            if !findings.contains(&finding) {
                findings.push(finding);
            }
        }
    }
    findings
}

fn collect_strings<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => out.push(text),
        Value::Array(items) => items.iter().for_each(|item| collect_strings(item, out)),
        Value::Object(map) => map.values().for_each(|item| collect_strings(item, out)),
        _ => {}
    }
}

pub(crate) struct Bundle {
    pub(crate) text: String,
    pub(crate) used: Vec<String>,
    pub(crate) unused: Vec<String>,
}

pub(crate) fn bundle(docs: &[(String, String)]) -> Bundle {
    let (mut name, mut summary, mut chunks) = (None::<String>, None::<String>, Vec::new());
    let (mut used, mut unused) = (Vec::new(), Vec::new());
    for (rel_path, text) in docs {
        if rel_path.to_ascii_lowercase().ends_with(".json") {
            let meta = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
            let pick = |keys: &[&str]| {
                keys.iter()
                    .filter_map(|key| meta[*key].as_str().map(str::trim))
                    .find(|value| !value.is_empty())
                    .map(|value| redact_secrets(value).0)
            };
            let title = pick(&["name", "displayName", "title"]);
            let about = pick(&["description", "role", "summary"]);
            let body = pick(&[
                "soulTemplate",
                "instructions",
                "instructionsMd",
                "systemPrompt",
            ]);
            if title.is_none() && about.is_none() && body.is_none() {
                unused.push(rel_path.clone());
                continue;
            }
            name = title.or(name);
            summary = about.or(summary);
            chunks.extend(body);
        } else {
            let text = redact_secrets(text).0;
            let (header, body) = split_header(&text);
            name = name
                .or_else(|| header_value(header, &["name", "title", "displayName"]))
                .or_else(|| {
                    body.lines()
                        .find_map(|line| line.strip_prefix("# "))
                        .map(|heading| heading.trim().to_string())
                        .filter(|heading| !heading.is_empty())
                });
            summary = summary.or_else(|| header_value(header, &["description", "role", "summary"]));
            chunks.push(body.trim().to_string());
        }
        used.push(rel_path.clone());
    }
    let name: String = one_line(name.as_deref().unwrap_or(LABEL), 80);
    let summary =
        summary.unwrap_or_else(|| format!("{LABEL} 폴더의 안전한 파일만 가져온 봇입니다."));
    let summary = one_line(&summary, 280);
    let instructions = chunks.join("\n\n");
    let text = format!("---\nname: {name}\ndescription: {summary}\n---\n{instructions}\n");
    Bundle { text, used, unused }
}

fn split_header(text: &str) -> (&str, &str) {
    text.strip_prefix("---\n")
        .and_then(|after| after.split_once("\n---"))
        .unwrap_or(("", text))
}

fn header_value(header: &str, keys: &[&str]) -> Option<String> {
    header
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(key, _)| keys.contains(&key.trim()))
        .map(|(_, value)| unquote_yaml(value))
        .find(|value| !value.is_empty())
}

fn one_line(value: &str, limit: usize) -> String {
    value
        .replace(['\r', '\n'], " ")
        .chars()
        .take(limit)
        .collect()
}

fn read_skills(skills: &Path, out: &mut LocalDocs) {
    for name in sorted_names(skills) {
        let dir = skills.join(&name);
        let rel_path = format!("skills/{name}/SKILL.md");
        let text = (!is_denied_skill(&name) && is_real_dir(&dir))
            .then(|| read_text(&dir.join("SKILL.md")))
            .flatten();
        out.take(rel_path, text);
    }
}

fn is_denied_skill(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.starts_with('.')
        || DENIED_SKILL_DIRS.contains(&low.as_str())
        || DENIED_WORDS.iter().any(|word| low.contains(word))
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn sorted_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn read_text(path: &Path) -> Option<String> {
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
        return None;
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut bytes = Vec::new();
    options
        .open(path)
        .ok()?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_FILE_BYTES || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}
