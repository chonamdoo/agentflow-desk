use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::{has_extension, push_section, read_text};

const TEXT_NAME_PREFIXES: [&str; 5] = ["license", "licence", "copying", "unlicense", "notice"];
const NOTICE_NAME_PREFIX: &str = "notice";
const LICENSE_DIR_NAMES: [&str; 3] = ["license", "licenses", "licences"];
const SKIPPED_DIR_NAMES: [&str; 3] = [".git", "node_modules", "target"];
const NON_TEXT_EXTENSIONS: [&str; 18] = [
    "rs", "js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts", "py", "sh", "json", "toml", "map",
    "png", "jpg", "svg", "webp",
];
const GROUP_RULE: &str = "----------";
const SHORT_COMMIT_LENGTH: usize = 10;

#[derive(Debug, Default)]
pub(super) struct Supplement {
    base: PathBuf,
    entries: serde_json::Map<String, Value>,
}

impl Supplement {
    pub(super) fn read(manifest: &Path) -> Result<Self, String> {
        let entries =
            serde_json::from_str(&read_text(manifest, "license supplement")?).map_err(|err| {
                format!(
                    "invalid license supplement JSON at {}: {err}",
                    manifest.display()
                )
            })?;
        Ok(Self {
            base: manifest.parent().map(Path::to_path_buf).unwrap_or_default(),
            entries,
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct LicenseTexts {
    supplement: Supplement,
    users_by_text: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    without_text: BTreeSet<String>,
}

#[derive(Debug)]
struct TextFile {
    path: PathBuf,
    label: String,
    of_the_part_itself: bool,
}

impl LicenseTexts {
    pub(super) fn with_supplement(supplement: Supplement) -> Self {
        Self {
            supplement,
            ..Self::default()
        }
    }

    pub(super) fn add(
        &mut self,
        part: &str,
        license: &str,
        root: &Path,
        declared: Option<&Path>,
    ) -> Result<(), String> {
        if !root.is_dir() {
            return Err(format!(
                "{part} (source not found, install dependencies first)"
            ));
        }
        let mut files = Vec::new();
        let canon_root = fs::canonicalize(root)
            .map_err(|err| format!("{part} (unreadable source root: {err})"))?;
        find_text_files(&canon_root, &canon_root, &mut files)
            .map_err(|err| format!("{part} (unreadable source: {err})"))?;
        if let Some(declared) = declared {
            let path = resolve_contained_file(&canon_root, declared, "declared license file")
                .map_err(|err| format!("{part} ({err})"))?;
            files.retain(|file| file.path != path);
            files.push(TextFile {
                label: declared.display().to_string(),
                of_the_part_itself: true,
                path,
            });
        }

        let mut has_license_text = false;
        for file in files {
            let text = read_normalized(&file.path)
                .map_err(|err| format!("{part} (unreadable {}: {err})", file.label))?;
            if text.is_empty() || names_another_file(&text) {
                continue;
            }
            has_license_text |= file.of_the_part_itself;
            self.record(text, part, file.label);
        }
        if has_license_text {
            return Ok(());
        }
        match self.supplement.entries.get(part).cloned() {
            Some(entry) => self.add_recorded(part, license, &entry),
            None => {
                self.without_text.insert(format!("- {part} ({license})"));
                Ok(())
            }
        }
    }

    fn record(&mut self, text: String, part: &str, label: String) {
        self.users_by_text
            .entry(text)
            .or_default()
            .entry(part.to_string())
            .or_default()
            .insert(label);
    }

    fn add_recorded(&mut self, part: &str, license: &str, entry: &Value) -> Result<(), String> {
        let incomplete = || format!("{part} (incomplete license supplement entry)");
        let field = |value: &Value, name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .filter(|found| !found.is_empty())
                .map(str::to_string)
        };
        let repository = field(entry, "repository").ok_or_else(incomplete)?;
        let commit = field(entry, "commit").ok_or_else(incomplete)?;
        let commit: String = commit.chars().take(SHORT_COMMIT_LENGTH).collect();
        let files = entry
            .get("files")
            .and_then(Value::as_array)
            .filter(|files| !files.is_empty())
            .ok_or_else(incomplete)?;
        let canon_base = fs::canonicalize(&self.supplement.base)
            .map_err(|err| format!("{part} (unreadable license supplement base: {err})"))?;
        for file in files {
            let path = field(file, "path").ok_or_else(incomplete)?;
            let stored = field(file, "text").ok_or_else(incomplete)?;
            let resolved = resolve_contained_file(&canon_base, Path::new(&stored), &stored)
                .map_err(|err| format!("{part} ({err})"))?;
            let text = read_normalized(&resolved)
                .map_err(|err| format!("{part} (unreadable {stored}: {err})"))?;
            if text.is_empty() {
                return Err(format!("{part} (empty {stored})"));
            }
            self.record(text, part, format!("{path} from {repository} at {commit}"));
        }
        if let Some(gap) = field(entry, "gap") {
            self.without_text
                .insert(format!("- {part} ({license}): {gap}"));
        }
        Ok(())
    }

    pub(super) fn push_into(&self, sections: &mut Vec<String>) {
        push_section(
            sections,
            &format!(
                "Parts Without a License Text File ({})",
                self.without_text.len()
            ),
            self.without_text.iter().cloned(),
        );

        let mut groups: Vec<(Vec<String>, &str)> = self
            .users_by_text
            .iter()
            .map(|(text, users)| {
                let lines: Vec<String> = users
                    .iter()
                    .map(|(part, labels)| {
                        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                        format!("- {part} ({})", labels.join(", "))
                    })
                    .collect();
                (lines, text.as_str())
            })
            .collect();
        groups.sort();

        let count = groups.len();
        let body = groups.into_iter().flat_map(|(users, text)| {
            let mut block = vec!["Used by:".to_string()];
            block.extend(users);
            block.extend([
                String::new(),
                text.to_string(),
                String::new(),
                GROUP_RULE.to_string(),
                String::new(),
            ]);
            block
        });
        push_section(sections, &format!("License Texts ({count})"), body);
    }
}

fn find_text_files(root: &Path, dir: &Path, found: &mut Vec<TextFile>) -> std::io::Result<()> {
    let mut entries = fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if path.is_dir() {
            if !path.is_symlink() && !SKIPPED_DIR_NAMES.contains(&name.as_str()) {
                find_text_files(root, &path, found)?;
            }
            continue;
        }
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let in_license_dir = dir != root && is_license_dir(dir);
        let named_as_text = TEXT_NAME_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix));
        if !(named_as_text || in_license_dir) || has_extension(&path, &NON_TEXT_EXTENSIONS) {
            continue;
        }
        let at_top = dir == root || (in_license_dir && dir.parent() == Some(root));
        let resolved = resolve_contained_file(root, relative, &relative.display().to_string())
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err))?;
        found.push(TextFile {
            label: relative.display().to_string(),
            of_the_part_itself: at_top && !name.starts_with(NOTICE_NAME_PREFIX),
            path: resolved,
        });
    }
    Ok(())
}

fn has_only_relative_normal_components(candidate: &Path) -> bool {
    if candidate.is_absolute() || candidate.as_os_str().is_empty() {
        return false;
    }
    candidate
        .components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

fn resolve_contained_file(
    canon_root: &Path,
    candidate: &Path,
    label: &str,
) -> Result<PathBuf, String> {
    if !has_only_relative_normal_components(candidate) {
        return Err(format!(
            "{label} escapes allowed root: {}",
            candidate.display()
        ));
    }
    let joined = canon_root.join(candidate);
    let canon_path = fs::canonicalize(&joined).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("{label} {} not found", candidate.display())
        } else {
            format!("{label} {} unreadable: {err}", candidate.display())
        }
    })?;
    if !canon_path.starts_with(canon_root) {
        return Err(format!(
            "{label} resolves outside allowed root: {}",
            candidate.display()
        ));
    }
    let meta = fs::metadata(&canon_path)
        .map_err(|err| format!("{label} {} unreadable: {err}", candidate.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "{label} {} is not a regular file",
            candidate.display()
        ));
    }
    Ok(canon_path)
}

fn is_license_dir(dir: &Path) -> bool {
    dir.file_name().and_then(OsStr::to_str).is_some_and(|name| {
        LICENSE_DIR_NAMES
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
    })
}

fn names_another_file(text: &str) -> bool {
    text.contains(['/', '\\']) && !text.contains(char::is_whitespace)
}

fn read_normalized(path: &Path) -> std::io::Result<String> {
    let text = String::from_utf8(fs::read(path)?)
        .unwrap_or_else(|not_utf8| not_utf8.into_bytes().into_iter().map(char::from).collect());
    let lines: Vec<&str> = text
        .trim_start_matches('\u{FEFF}')
        .lines()
        .map(str::trim_end)
        .collect();
    Ok(lines.join("\n").trim_matches('\n').to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use serde_json::json;

    use super::*;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "af-license-texts-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn declared_and_supplement_reject_absolute_and_parent_traversal() {
        let root = temp_dir("traversal");
        let pkg = root.join("pkg");
        let supp_dir = root.join("supp");
        let outside = root.join("outside.txt");
        fs::create_dir_all(&pkg).expect("mkdir pkg");
        fs::create_dir_all(&supp_dir).expect("mkdir supp");
        fs::write(&outside, "secret").expect("write outside");

        for bad in [PathBuf::from("../outside.txt"), outside.clone()] {
            let mut texts = LicenseTexts::default();
            let err = texts
                .add("cargo:demo@1.0.0", "MIT", &pkg, Some(&bad))
                .expect_err("traversal must fail");
            assert!(err.contains("escapes allowed root"), "{err}");

            let mut entries = serde_json::Map::new();
            entries.insert(
                "cargo:demo@1.0.0".to_string(),
                json!({
                    "repository": "https://example.invalid/repo",
                    "commit": "0123456789abcdef",
                    "files": [{ "path": "LICENSE", "text": bad.display().to_string() }]
                }),
            );
            let mut texts = LicenseTexts::with_supplement(Supplement {
                base: supp_dir.clone(),
                entries,
            });
            let err = texts
                .add("cargo:demo@1.0.0", "MIT", &pkg, None)
                .expect_err("supplement traversal must fail");
            assert!(err.contains("escapes allowed root"), "{err}");
        }

        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn escaping_symlink_is_rejected_for_scan_declared_and_supplement() {
        let root = temp_dir("symlink");
        let pkg = root.join("pkg");
        let supp_dir = root.join("supp");
        let outside = root.join("outside-license.txt");
        fs::create_dir_all(&pkg).expect("mkdir pkg");
        fs::create_dir_all(&supp_dir).expect("mkdir supp");
        fs::write(&outside, "outside text").expect("write outside");

        let pkg_link = pkg.join("LICENSE");
        std::os::unix::fs::symlink(&outside, &pkg_link).expect("link pkg license");
        let mut texts = LicenseTexts::default();
        let err = texts
            .add("cargo:demo@1.0.0", "MIT", &pkg, None)
            .expect_err("escaping symlink scan must fail");
        assert!(err.contains("outside allowed root"), "{err}");
        let err = texts
            .add("cargo:demo@1.0.0", "MIT", &pkg, Some(Path::new("LICENSE")))
            .expect_err("escaping declared symlink must fail");
        assert!(err.contains("outside allowed root"), "{err}");
        fs::remove_file(&pkg_link).expect("remove pkg link");

        std::os::unix::fs::symlink(&outside, supp_dir.join("LINK-LICENSE"))
            .expect("link supp license");
        let mut entries = serde_json::Map::new();
        entries.insert(
            "cargo:demo@1.0.0".to_string(),
            json!({
                "repository": "https://example.invalid/repo",
                "commit": "0123456789abcdef",
                "files": [{ "path": "LICENSE", "text": "LINK-LICENSE" }]
            }),
        );
        let mut texts = LicenseTexts::with_supplement(Supplement {
            base: supp_dir,
            entries,
        });
        let err = texts
            .add("cargo:demo@1.0.0", "MIT", &pkg, None)
            .expect_err("escaping supplement symlink must fail");
        assert!(err.contains("outside allowed root"), "{err}");

        fs::remove_dir_all(&root).expect("cleanup");
    }
}
