use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::SkillBundleError;
use crate::fs_no_follow::read_bounded;
use crate::store::frontmatter::parse_skill_frontmatter;
use crate::store::fsio::{
    DirGuard, atomic_write, make_read_only, sync_dir, sync_tree, unique_suffix, write_new_synced,
};
use crate::store::gate::{GateFile, enforce_publish_gate};
use crate::store::paths::{
    is_allowed_top_entry, is_safe_segment, validate_rel_path, validate_version,
};
use crate::store::safe_fs::{HeldDir, ItemKind};
use crate::store::{
    MAX_FILES, MAX_TEXT_FILE_BYTES, MAX_TEXT_TOTAL_BYTES, MAX_TOTAL_BYTES, ReleaseFileEntry,
    ReleaseManifest, SKILL_MD, STORE_SCHEMA, SkillStore,
};
use crate::tree::sha256_lower_hex;

const MAX_DEPTH: usize = 16;

/// Result of adding a release to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddOutcome {
    Created(ReleaseManifest),
    AlreadyPresent(ReleaseManifest),
}

impl AddOutcome {
    /// Returns the manifest of the release now present in the store.
    pub fn manifest(&self) -> &ReleaseManifest {
        match self {
            Self::Created(manifest) | Self::AlreadyPresent(manifest) => manifest,
        }
    }
}

/// Returns the bytes as text when they are valid UTF-8 without NUL, otherwise `None`.
pub fn as_text(bytes: &[u8]) -> Option<&str> {
    if bytes.contains(&0) {
        return None;
    }
    std::str::from_utf8(bytes).ok()
}

/// Returns true when bytes are valid UTF-8 without NUL and therefore served as text.
pub fn is_text_content(bytes: &[u8]) -> bool {
    as_text(bytes).is_some()
}

struct SourceFile {
    path: String,
    bytes: Vec<u8>,
}

struct SourceTree {
    name: String,
    files: Vec<SourceFile>,
}

fn reject(code: &'static str, message: impl Into<String>) -> SkillBundleError {
    SkillBundleError::rejected(code, message)
}

fn collect_files(
    dir: &HeldDir,
    prefix: &str,
    depth: usize,
    out: &mut Vec<SourceFile>,
    total: &mut u64,
) -> Result<(), SkillBundleError> {
    if depth > MAX_DEPTH {
        return Err(reject("path_not_allowed", "Directory nesting is too deep"));
    }
    for item in dir.entries()? {
        let segment = item.name.as_str();
        if !is_safe_segment(segment) {
            return Err(reject(
                "path_not_allowed",
                format!("Unsafe or hidden file name {segment:?}"),
            ));
        }
        let rel = if prefix.is_empty() {
            segment.to_string()
        } else {
            format!("{prefix}/{segment}")
        };
        match item.kind {
            ItemKind::Symlink => {
                return Err(reject(
                    "symlink_rejected",
                    format!("Symlink rejected: {rel}"),
                ));
            }
            ItemKind::Dir => {
                if prefix.is_empty() && !is_allowed_top_entry(segment, true) {
                    return Err(reject(
                        "path_not_allowed",
                        format!("Top-level directory not allowed: {rel}"),
                    ));
                }
                collect_files(&dir.open_child(segment)?, &rel, depth + 1, out, total)?;
                continue;
            }
            ItemKind::Other => {
                return Err(reject(
                    "non_regular_file",
                    format!("Not a regular file: {rel}"),
                ));
            }
            ItemKind::File => {}
        }
        validate_rel_path(&rel)?;
        if out.len() >= MAX_FILES {
            return Err(reject(
                "too_many_files",
                format!("A release may hold at most {MAX_FILES} files"),
            ));
        }
        let (file, meta) = dir.open_file(segment)?;
        let budget = MAX_TOTAL_BYTES - *total;
        if meta.len() > budget {
            return Err(too_large());
        }
        let bytes =
            read_bounded(file, budget, Path::new(&rel)).map_err(|err| match err.code() {
                "file_too_large" => too_large(),
                _ => err,
            })?;
        *total += bytes.len() as u64;
        out.push(SourceFile { path: rel, bytes });
    }
    Ok(())
}

fn too_large() -> SkillBundleError {
    reject(
        "release_too_large",
        format!("A release may hold at most {MAX_TOTAL_BYTES} bytes in total"),
    )
}

fn enforce_text_limits(files: &[SourceFile]) -> Result<(), SkillBundleError> {
    let mut text_total = 0u64;
    for file in files.iter().filter(|f| is_text_content(&f.bytes)) {
        let len = file.bytes.len() as u64;
        if len > MAX_TEXT_FILE_BYTES {
            return Err(reject(
                "text_file_too_large",
                format!(
                    "Text file {} is {len} bytes; the limit is {MAX_TEXT_FILE_BYTES}",
                    file.path
                ),
            ));
        }
        text_total += len;
    }
    if text_total > MAX_TEXT_TOTAL_BYTES {
        return Err(reject(
            "skill_text_too_large",
            format!("Text files total {text_total} bytes; the limit is {MAX_TEXT_TOTAL_BYTES}"),
        ));
    }
    Ok(())
}

fn read_source_tree(from: &Path) -> Result<SourceTree, SkillBundleError> {
    let root = HeldDir::open(from)?;
    let dir_name = from
        .canonicalize()?
        .file_name()
        .and_then(|n| n.to_str())
        .map(ToString::to_string)
        .ok_or_else(|| reject("invalid_skill_name", "Source directory has no usable name"))?;

    let mut files = Vec::new();
    let mut total = 0u64;
    collect_files(&root, "", 0, &mut files, &mut total)?;

    let skill_md = files
        .iter()
        .find(|f| f.path == SKILL_MD)
        .ok_or_else(|| reject("missing_skill_md", "SKILL.md is required at the skill root"))?;
    let text = std::str::from_utf8(&skill_md.bytes)
        .map_err(|_| reject("invalid_skill_markdown", "SKILL.md must be valid UTF-8"))?;
    let frontmatter = parse_skill_frontmatter(text)?;
    if frontmatter.name != dir_name {
        return Err(reject(
            "name_mismatch",
            format!(
                "Frontmatter name '{}' must equal the skill directory name '{dir_name}'",
                frontmatter.name
            ),
        ));
    }
    enforce_text_limits(&files)?;
    let gate_files: Vec<GateFile<'_>> = files
        .iter()
        .map(|file| GateFile {
            path: &file.path,
            bytes: &file.bytes,
        })
        .collect();
    enforce_publish_gate(&frontmatter.name, &gate_files)?;
    Ok(SourceTree {
        name: frontmatter.name,
        files,
    })
}

fn build_manifest(
    tree: &SourceTree,
    version: &str,
    provenance: BTreeMap<String, String>,
) -> ReleaseManifest {
    let mut files: Vec<ReleaseFileEntry> = tree
        .files
        .iter()
        .map(|file| ReleaseFileEntry {
            path: file.path.clone(),
            sha256: sha256_lower_hex(&file.bytes),
            size: file.bytes.len() as u64,
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    ReleaseManifest {
        schema: STORE_SCHEMA,
        name: tree.name.clone(),
        version: version.to_string(),
        files,
        provenance,
    }
}

fn first_difference(existing: &ReleaseManifest, incoming: &ReleaseManifest) -> String {
    for file in &incoming.files {
        match existing.file(&file.path) {
            None => return format!("{} is new", file.path),
            Some(old) if old != file => return format!("{} has different bytes", file.path),
            Some(_) => {}
        }
    }
    match existing
        .files
        .iter()
        .find(|old| incoming.file(&old.path).is_none())
    {
        Some(old) => format!("{} is missing", old.path),
        None => "file set differs".to_string(),
    }
}

fn stage_release(
    staging: &Path,
    tree: &SourceTree,
    manifest: &ReleaseManifest,
) -> Result<(), SkillBundleError> {
    let files_dir = staging.join("files");
    fs::create_dir_all(&files_dir)?;
    for file in &tree.files {
        let target = files_dir.join(&file.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        write_new_synced(&target, &file.bytes)?;
        make_read_only(&target)?;
    }
    sync_tree(&files_dir)?;
    let encoded = serde_json::to_vec_pretty(manifest)?;
    let release_json = staging.join("release.json");
    atomic_write(&release_json, &encoded)?;
    make_read_only(&release_json)?;
    sync_dir(staging)?;
    Ok(())
}

impl SkillStore {
    /// Adds an immutable release from a skill directory; an identical re-add is a no-op.
    pub fn add_release(
        &self,
        from: &Path,
        version: &str,
        provenance: BTreeMap<String, String>,
    ) -> Result<AddOutcome, SkillBundleError> {
        validate_version(version)?;
        let tree = read_source_tree(from)?;
        let manifest = build_manifest(&tree, version, provenance);
        let final_dir = self.release_path(&tree.name, version);

        if final_dir.exists() {
            return self.reconcile_existing(&manifest);
        }

        let releases_dir = self.root().join("releases");
        let name_dir = releases_dir.join(&tree.name);
        fs::create_dir_all(&name_dir)?;
        let staging = name_dir.join(format!(".staging-{}", unique_suffix()));
        let mut guard = DirGuard::new(&staging);
        stage_release(&staging, &tree, &manifest)?;

        match fs::rename(&staging, &final_dir) {
            Ok(()) => {
                guard.disarm();
                sync_dir(&name_dir)?;
                sync_dir(&releases_dir)?;
                sync_dir(self.root())?;
                Ok(AddOutcome::Created(manifest))
            }
            Err(_) if final_dir.exists() => self.reconcile_existing(&manifest),
            Err(err) => Err(err.into()),
        }
    }

    fn reconcile_existing(
        &self,
        incoming: &ReleaseManifest,
    ) -> Result<AddOutcome, SkillBundleError> {
        let existing = self.manifest(&incoming.name, &incoming.version)?;
        if !existing.same_files_as(incoming) {
            return Err(reject(
                "release_conflict",
                format!(
                    "Release {}@{} already exists with different content ({}); releases are immutable",
                    incoming.name,
                    incoming.version,
                    first_difference(&existing, incoming)
                ),
            ));
        }
        self.verify_release(&incoming.name, &incoming.version)?;
        Ok(AddOutcome::AlreadyPresent((*existing).clone()))
    }
}
