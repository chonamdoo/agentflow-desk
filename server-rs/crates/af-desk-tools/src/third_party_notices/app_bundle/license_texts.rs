use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::{has_extension, push_section};

const TEXT_NAME_PREFIXES: [&str; 5] = ["license", "licence", "copying", "unlicense", "notice"];
const NOTICE_NAME_PREFIX: &str = "notice";
const LICENSE_DIR_NAMES: [&str; 3] = ["license", "licenses", "licences"];
const SKIPPED_DIR_NAMES: [&str; 3] = [".git", "node_modules", "target"];
const NON_TEXT_EXTENSIONS: [&str; 18] = [
    "rs", "js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts", "py", "sh", "json", "toml", "map",
    "png", "jpg", "svg", "webp",
];
const GROUP_RULE: &str = "----------";

#[derive(Debug, Default)]
pub(super) struct LicenseTexts {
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
        find_text_files(root, root, &mut files)
            .map_err(|err| format!("{part} (unreadable source: {err})"))?;
        if let Some(declared) = declared {
            let path = root.join(declared);
            if !path.is_file() {
                return Err(format!(
                    "{part} (declared license file {} not found)",
                    declared.display()
                ));
            }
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
            if text.is_empty() {
                continue;
            }
            has_license_text |= file.of_the_part_itself;
            self.users_by_text
                .entry(text)
                .or_default()
                .entry(part.to_string())
                .or_default()
                .insert(file.label);
        }
        if !has_license_text {
            self.without_text.insert(format!("- {part} ({license})"));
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
        found.push(TextFile {
            label: relative.display().to_string(),
            of_the_part_itself: at_top && !name.starts_with(NOTICE_NAME_PREFIX),
            path,
        });
    }
    Ok(())
}

fn is_license_dir(dir: &Path) -> bool {
    dir.file_name().and_then(OsStr::to_str).is_some_and(|name| {
        LICENSE_DIR_NAMES
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
    })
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
