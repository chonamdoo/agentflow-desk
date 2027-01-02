use super::{
    BTreeMap, BTreeSet, Deserialize, Digest, Path, PathBuf, ResolvedAutoSkill,
    SHARED_PROJECT_SKILLS_DIR, Serialize, Sha256, Value, json, parse_local_markdown_entry,
    project_skill_dirs, reviewed_releases,
};
use af_skill_bundle::fs_no_follow::{DirEntryKind, DirIdentity, PinnedDirHandle};
use af_skill_bundle::store::{MAX_TEXT_FILE_BYTES, MAX_TOTAL_BYTES};
use af_skill_bundle::tree::sha256_lower_hex;
use std::io::Read;

pub const PROJECT_APPROVED_CATALOG_SOURCE: &str = "project_approved";

const MAX_FILES: usize = 128;
const MAX_APPROVALS: usize = 24;
const MAX_BYTES: u64 = (af_skill_bundle::skill_md::MAX_SKILL_BODY_BYTES
    + af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES) as u64;
const MAX_SKILL_TREE_DEPTH: usize = 8;
const MAX_PERSISTED_PINS_BYTES: usize = 512 * 1024;
const MAX_PROJECT_EXPOSURE_LOG_READ_BYTES: u64 = 512 * 1024;
const PROJECT_SKILL_TREE_DOMAIN: &[u8] = b"af-project-skill-tree-v1\0";
const FORBIDDEN_TREE_SEGMENTS: &[&str] = &[".git", ".agent-flow", "agent-flow"];
const OS_METADATA_FILES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub slug: String,
    pub source: String,
    pub sha256: String,
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedSkillFilePin {
    pub rel_path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedProjectSkillPin {
    pub approval: Approval,
    pub version: String,
    pub name: String,
    pub description: String,
    pub skill_md_sha256: String,
    pub skill_md_bytes: u64,
    pub tree_sha256: String,
    pub files: Vec<ApprovedSkillFilePin>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersistedSkillFilePin {
    rel_path: String,
    sha256: String,
    bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersistedSkillPin {
    approval: Approval,
    version: String,
    name: String,
    description: String,
    skill_md_sha256: String,
    skill_md_bytes: u64,
    tree_sha256: String,
    files: Vec<PersistedSkillFilePin>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersistedProjectSkillPinSet {
    approval_version: u64,
    scope: String,
    root_dev: u64,
    root_ino: u64,
    pins: Vec<PersistedSkillPin>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSkillExposureSnapshot {
    pub project_id: String,
    pub approval_version: u64,
    pub scope: String,
    pub root_dev: u64,
    pub root_ino: u64,
    pub pin_version: String,
    pub tree_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersistedProjectSkillExposureLine {
    session_id_sha256: String,
    resume_token_sha256: String,
    project_id: String,
    approval_version: u64,
    scope: String,
    root_dev: u64,
    root_ino: u64,
    pin_version: String,
    tree_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSkillApprovalBinding {
    pub project_id: String,
    pub project_root: PathBuf,
    pub data_dir: PathBuf,
    pub approval_version: u64,
    pub scope: String,
    pub root_dev: u64,
    pub root_ino: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSkillCatalogSnapshot {
    pub binding: ProjectSkillApprovalBinding,
    pub pinned_approvals: Vec<Approval>,
    pub pins: Vec<ApprovedProjectSkillPin>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectSkillExclusionKind {
    Security(&'static str),
    Capacity(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectSkillVerifyError {
    VersionChanged,
    Revoked,
    RootUnavailable,
    UnknownFile,
    IntegrityMismatch,
    Excluded(ProjectSkillExclusionKind),
}

impl ProjectSkillVerifyError {
    pub fn revokes_session(&self) -> bool {
        matches!(
            self,
            Self::VersionChanged | Self::Revoked | Self::RootUnavailable
        )
    }
}

pub fn project_verify_error_reason(err: ProjectSkillVerifyError) -> &'static str {
    match err {
        ProjectSkillVerifyError::RootUnavailable => "project_skills_root_unavailable",
        ProjectSkillVerifyError::Excluded(ProjectSkillExclusionKind::Security(_)) => {
            "project_skills_excluded_security"
        }
        ProjectSkillVerifyError::Excluded(ProjectSkillExclusionKind::Capacity(_)) => {
            "project_skills_excluded_capacity"
        }
        ProjectSkillVerifyError::Revoked
        | ProjectSkillVerifyError::VersionChanged
        | ProjectSkillVerifyError::IntegrityMismatch
        | ProjectSkillVerifyError::UnknownFile => "project_skills_reapproval_required",
    }
}

pub struct Candidate {
    pub approval: Approval,
    pub skill: ResolvedAutoSkill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollisionEntry {
    pub slug_key: String,
    pub source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    RootUnavailable,
    DirectoryLimitExceeded { source: &'static str, limit: usize },
}

pub struct ScanReport {
    pub candidates: Vec<Candidate>,
    pub collisions: Vec<CollisionEntry>,
    pub reserved_matches: Vec<CollisionEntry>,
    unavailable_sources: BTreeSet<SkillSource>,
    root_identity: DirIdentity,
    scope: String,
    excluded_security: usize,
    excluded_capacity: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PatchValidationError {
    InvalidFormat,
    RootUnavailable,
    DirectoryLimitExceeded { source: &'static str, limit: usize },
    Collision,
    Mismatch,
    Excluded(ProjectSkillExclusionKind),
}

pub fn real_project_folder(registered: &str) -> Option<PathBuf> {
    let registered = PathBuf::from(registered.trim());
    let has_parent_dir = registered
        .components()
        .any(|part| part == std::path::Component::ParentDir);
    let no_symlinks = registered.is_absolute()
        && !has_parent_dir
        && PinnedDirHandle::open_trusted_root(&registered).is_ok();
    let folder = if !registered.is_absolute() || has_parent_dir || no_symlinks {
        registered
    } else {
        std::fs::canonicalize(&registered).unwrap_or(registered)
    };
    af_protocol::policy::resolve_path_for_policy_strict(&folder)
        .is_some()
        .then_some(folder)
}

fn scope_for_root(pid: &str, path_str: &str, ino: u64) -> String {
    format!("{:x}", Sha256::digest(format!("{pid}\0{path_str}\0{ino}")))
}

fn open_and_check_project_root(
    pid: &str,
    root: &Path,
) -> Result<(PinnedDirHandle, DirIdentity, String), ScanError> {
    let (project, path) =
        PinnedDirHandle::open_trusted_root(root).map_err(|_| ScanError::RootUnavailable)?;
    let identity = project.identity().map_err(|_| ScanError::RootUnavailable)?;
    let path_str = path.to_str().ok_or(ScanError::RootUnavailable)?;
    let scope = scope_for_root(pid, path_str, identity.ino);
    Ok((project, identity, scope))
}

fn project_skill_source_dirs() -> BTreeSet<&'static str> {
    project_skill_dirs()
        .into_iter()
        .map(|(dir, _)| dir)
        .chain([SHARED_PROJECT_SKILLS_DIR])
        .collect()
}

pub fn catalog_origin_for_source(source: &str) -> Option<&'static str> {
    match source {
        SHARED_PROJECT_SKILLS_DIR => Some("project-shared"),
        ".agents/skills" => Some("project-agents"),
        ".claude/skills" => Some("project-claude"),
        _ => None,
    }
}

fn is_os_metadata_file(name: &str) -> bool {
    OS_METADATA_FILES
        .iter()
        .any(|item| name.eq_ignore_ascii_case(item))
}

fn is_forbidden_tree_entry(name: &str) -> bool {
    name.is_empty()
        || name == "."
        || name == ".."
        || name.starts_with('.')
        || FORBIDDEN_TREE_SEGMENTS
            .iter()
            .any(|seg| name.eq_ignore_ascii_case(seg))
}

fn open_checked_regular_file_no_follow(
    dir: &PinnedDirHandle,
    name: &str,
    max_bytes: u64,
) -> Result<(std::fs::File, std::fs::Metadata), ProjectSkillExclusionKind> {
    let (file, meta) =
        dir.open_child_regular_file_no_follow(name)
            .map_err(|err| match err.code() {
                "symlink_rejected" => ProjectSkillExclusionKind::Security("symlink_rejected"),
                "non_regular_file" => ProjectSkillExclusionKind::Security("non_regular_file"),
                _ => ProjectSkillExclusionKind::Security("integrity_mismatch"),
            })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(ProjectSkillExclusionKind::Security("non_regular_file"));
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err(ProjectSkillExclusionKind::Security("hardlink_rejected"));
    }
    if meta.len() > max_bytes {
        return Err(ProjectSkillExclusionKind::Capacity("file_too_large"));
    }
    Ok((file, meta))
}

fn read_regular_file_bytes_no_follow(
    dir: &PinnedDirHandle,
    name: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, ProjectSkillExclusionKind> {
    let (file, meta) = open_checked_regular_file_no_follow(dir, name, max_bytes)?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ProjectSkillExclusionKind::Security("integrity_mismatch"))?;
    if bytes.len() as u64 != meta.len() {
        return Err(ProjectSkillExclusionKind::Security("integrity_mismatch"));
    }
    Ok(bytes)
}

fn collect_skill_companions_no_follow(
    dir: &PinnedDirHandle,
    prefix: &str,
    depth: usize,
    file_count: &mut usize,
    total_bytes: &mut u64,
    mut out: Option<&mut Vec<ApprovedSkillFilePin>>,
) -> Result<(), ProjectSkillExclusionKind> {
    if depth > MAX_SKILL_TREE_DEPTH {
        return Err(ProjectSkillExclusionKind::Capacity("tree_depth_exceeded"));
    }
    let (entries, overflow) = dir
        .read_dir_entries_no_follow(MAX_FILES)
        .map_err(|_| ProjectSkillExclusionKind::Security("root_unavailable"))?;
    if overflow {
        return Err(ProjectSkillExclusionKind::Capacity("file_limit_exceeded"));
    }
    for entry in entries {
        if entry.kind == DirEntryKind::RegularFile && is_os_metadata_file(&entry.name) {
            continue;
        }
        if is_forbidden_tree_entry(&entry.name) {
            return Err(ProjectSkillExclusionKind::Security("path_escape"));
        }
        let rel = if prefix.is_empty() {
            entry.name.clone()
        } else {
            format!("{prefix}/{}", entry.name)
        };
        match entry.kind {
            DirEntryKind::Symlink => {
                return Err(ProjectSkillExclusionKind::Security("symlink_rejected"));
            }
            DirEntryKind::Other => {
                return Err(ProjectSkillExclusionKind::Security("non_regular_file"));
            }
            DirEntryKind::Directory => {
                let child =
                    dir.open_child_dir_no_follow(&entry.name)
                        .map_err(|err| match err.code() {
                            "symlink_rejected" => {
                                ProjectSkillExclusionKind::Security("symlink_rejected")
                            }
                            _ => ProjectSkillExclusionKind::Security("non_regular_file"),
                        })?;
                collect_skill_companions_no_follow(
                    &child,
                    &rel,
                    depth + 1,
                    file_count,
                    total_bytes,
                    out.as_deref_mut(),
                )?;
            }
            DirEntryKind::RegularFile => {
                if depth == 0 && entry.name == "SKILL.md" {
                    continue;
                }
                if !crate::skill_mcp::is_safe_skill_rel_path(&rel) {
                    return Err(ProjectSkillExclusionKind::Security("path_escape"));
                }
                if *file_count >= MAX_FILES {
                    return Err(ProjectSkillExclusionKind::Capacity("file_limit_exceeded"));
                }
                if entry.size_bytes > MAX_TEXT_FILE_BYTES {
                    return Err(ProjectSkillExclusionKind::Capacity("file_too_large"));
                }
                let next_total = match out.as_deref_mut() {
                    Some(pins) => {
                        let bytes = read_regular_file_bytes_no_follow(
                            dir,
                            &entry.name,
                            MAX_TEXT_FILE_BYTES,
                        )?;
                        if std::str::from_utf8(&bytes).is_err() {
                            return Err(ProjectSkillExclusionKind::Security("invalid_utf8"));
                        }
                        let len = bytes.len() as u64;
                        let next_total = total_bytes.saturating_add(len);
                        if next_total > MAX_TOTAL_BYTES {
                            return Err(ProjectSkillExclusionKind::Capacity("total_size_exceeded"));
                        }
                        pins.push(ApprovedSkillFilePin {
                            rel_path: rel,
                            sha256: sha256_lower_hex(&bytes),
                            bytes: len,
                        });
                        next_total
                    }
                    None => {
                        let (_file, meta) = open_checked_regular_file_no_follow(
                            dir,
                            &entry.name,
                            MAX_TEXT_FILE_BYTES,
                        )?;
                        let next_total = total_bytes.saturating_add(meta.len());
                        if next_total > MAX_TOTAL_BYTES {
                            return Err(ProjectSkillExclusionKind::Capacity("total_size_exceeded"));
                        }
                        next_total
                    }
                };
                *total_bytes = next_total;
                *file_count += 1;
            }
        }
    }
    Ok(())
}

fn push_len_prefixed_u64(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn compute_tree_sha256(
    skill_md_sha256: &str,
    skill_md_bytes: u64,
    files: &[ApprovedSkillFilePin],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(PROJECT_SKILL_TREE_DOMAIN);
    push_len_prefixed_u64(&mut hasher, b"SKILL.md");
    push_len_prefixed_u64(&mut hasher, skill_md_sha256.as_bytes());
    hasher.update(skill_md_bytes.to_be_bytes());
    hasher.update((files.len() as u64).to_be_bytes());
    for file in files {
        push_len_prefixed_u64(&mut hasher, file.rel_path.as_bytes());
        push_len_prefixed_u64(&mut hasher, file.sha256.as_bytes());
        hasher.update(file.bytes.to_be_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn read_skill_raw(
    dir: &PinnedDirHandle,
    slug: &str,
) -> Result<(ResolvedAutoSkill, Vec<u8>, PinnedDirHandle), ProjectSkillExclusionKind> {
    let child = dir
        .open_child_dir_no_follow(slug)
        .map_err(|err| match err.code() {
            "symlink_rejected" => ProjectSkillExclusionKind::Security("symlink_rejected"),
            _ => ProjectSkillExclusionKind::Security("root_unavailable"),
        })?;
    let bytes = read_regular_file_bytes_no_follow(&child, "SKILL.md", MAX_BYTES)?;
    let raw = std::str::from_utf8(&bytes)
        .map_err(|_| ProjectSkillExclusionKind::Security("invalid_utf8"))?;
    let skill = parse_local_markdown_entry(raw, slug, PROJECT_APPROVED_CATALOG_SOURCE)
        .ok_or(ProjectSkillExclusionKind::Security("invalid_frontmatter"))?;
    if skill.name != slug {
        return Err(ProjectSkillExclusionKind::Security("invalid_frontmatter"));
    }
    Ok((skill, bytes, child))
}

fn scan_skill_companions(
    child: &PinnedDirHandle,
    skill_md_bytes: u64,
) -> Result<Vec<ApprovedSkillFilePin>, ProjectSkillExclusionKind> {
    let mut file_count = 1usize;
    let mut total_bytes = skill_md_bytes;
    let mut files = Vec::new();
    collect_skill_companions_no_follow(
        child,
        "",
        0,
        &mut file_count,
        &mut total_bytes,
        Some(&mut files),
    )?;
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(files)
}

fn check_skill_companions_metadata(
    child: &PinnedDirHandle,
    skill_md_bytes: u64,
) -> Result<(), ProjectSkillExclusionKind> {
    let mut file_count = 1usize;
    let mut total_bytes = skill_md_bytes;
    collect_skill_companions_no_follow(child, "", 0, &mut file_count, &mut total_bytes, None)
}

fn active_product_skill_keys() -> Result<BTreeSet<String>, ()> {
    reviewed_releases().map_err(|_| ()).map(|list| {
        list.iter()
            .filter(|r| {
                !r.release.revoked
                    && !r.release.purged
                    && r.id != af_skill_bundle::auto_resolve::MANDATORY_CODING_PRINCIPLES_SKILL_ID
            })
            .map(|r| r.id.to_ascii_lowercase())
            .collect()
    })
}

fn blocked_reserved_keys(settings: Option<&Value>, pid: &str) -> Result<BTreeSet<String>, ()> {
    let releases = reviewed_releases().map_err(|_| ())?;
    let active: BTreeSet<String> = releases
        .iter()
        .filter(|r| {
            !r.release.revoked
                && !r.release.purged
                && r.id != af_skill_bundle::auto_resolve::MANDATORY_CODING_PRINCIPLES_SKILL_ID
        })
        .map(|r| r.id.to_ascii_lowercase())
        .collect();
    let project_choices = settings
        .map(|s| af_desk_db::settings::read_project_skill_source_choices(s, pid))
        .unwrap_or_default();
    let mut blocked: BTreeSet<String> = releases
        .iter()
        .map(|r| r.id.to_ascii_lowercase())
        .filter(|key| {
            !(active.contains(key)
                && project_choices.get(key).map(String::as_str) == Some("project"))
        })
        .collect();
    blocked.insert(
        af_skill_bundle::auto_resolve::MANDATORY_CODING_PRINCIPLES_SKILL_ID.to_ascii_lowercase(),
    );
    Ok(blocked)
}

fn scan(
    pid: &str,
    root: &Path,
    requested: Option<&[Approval]>,
    settings: Option<&Value>,
) -> Result<ScanReport, ScanError> {
    let (project, root_identity, scope) = open_and_check_project_root(pid, root)?;
    let bundled_reserved =
        blocked_reserved_keys(settings, pid).map_err(|_| ScanError::RootUnavailable)?;
    let mut shadowed_keys = BTreeSet::new();
    let mut unavailable_sources = BTreeSet::new();
    let mut standalone_symlinks = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let mut handles = BTreeMap::new();
    let dirs = project_skill_source_dirs();
    for dir in dirs {
        let open_result = dir.split('/').try_fold(
            project
                .try_clone_cloexec()
                .map_err(|_| ScanError::RootUnavailable)?,
            |parent, segment| parent.open_child_dir_no_follow(segment),
        );
        let handle = match open_result {
            Ok(handle) => handle,
            Err(af_skill_bundle::SkillBundleError::Io(io_err))
                if io_err.kind() == std::io::ErrorKind::NotFound =>
            {
                continue;
            }
            Err(err) if err.code() == "symlink_rejected" => {
                unavailable_sources
                    .insert(SkillSource::from_dir(dir).ok_or(ScanError::RootUnavailable)?);
                continue;
            }
            Err(_) => return Err(ScanError::RootUnavailable),
        };
        let (entries, overflow) = handle
            .read_dir_entries_no_follow(MAX_FILES)
            .map_err(|_| ScanError::RootUnavailable)?;
        if overflow {
            return Err(ScanError::DirectoryLimitExceeded {
                source: dir,
                limit: MAX_FILES,
            });
        }
        handles.insert(dir, handle);
        for entry in entries {
            let key = entry.name.to_ascii_lowercase();
            if sources.contains_key(&key) || entry.kind != DirEntryKind::Directory {
                shadowed_keys.insert(key.clone());
                if entry.kind == DirEntryKind::Symlink {
                    standalone_symlinks.entry(key).or_insert(dir);
                }
            } else if af_skill_bundle::skill_md::is_valid_skill_name(&entry.name) {
                sources.insert(key, (dir, entry.name));
            } else {
                shadowed_keys.insert(key);
            }
        }
    }
    let mut candidates = Vec::new();
    let mut collisions = Vec::new();
    let mut reserved_matches = Vec::new();
    let mut excluded_security = 0usize;
    let mut excluded_capacity = 0usize;
    for (key, (dir, slug)) in sources {
        if shadowed_keys.contains(&key) {
            collisions.push(CollisionEntry {
                slug_key: key,
                source: dir,
            });
            continue;
        }
        if bundled_reserved.contains(&key) {
            reserved_matches.push(CollisionEntry {
                slug_key: key,
                source: dir,
            });
            continue;
        }
        if requested.is_some_and(|list| {
            !list
                .iter()
                .any(|item| item.slug == slug && item.scope == scope && item.source == dir)
        }) {
            continue;
        }
        let Some(handle) = handles.get(dir) else {
            continue;
        };
        let (skill, skill_md_bytes, child) = match read_skill_raw(handle, &slug) {
            Ok(tuple) => tuple,
            Err(kind) => {
                if requested.is_none() {
                    match kind {
                        ProjectSkillExclusionKind::Security(_) => excluded_security += 1,
                        ProjectSkillExclusionKind::Capacity(_) => excluded_capacity += 1,
                    }
                }
                continue;
            }
        };
        let approval = Approval {
            slug,
            source: dir.to_owned(),
            sha256: skill.sha256.clone(),
            scope: scope.clone(),
        };
        if requested.is_some_and(|list| !list.contains(&approval)) {
            continue;
        }
        if let Err(kind) = check_skill_companions_metadata(&child, skill_md_bytes.len() as u64) {
            match kind {
                ProjectSkillExclusionKind::Security(_) => excluded_security += 1,
                ProjectSkillExclusionKind::Capacity(_) => excluded_capacity += 1,
            }
            continue;
        }
        candidates.push(Candidate { approval, skill });
    }
    for (key, dir) in standalone_symlinks {
        if !collisions.iter().any(|c| c.slug_key == key) {
            collisions.push(CollisionEntry {
                slug_key: key,
                source: dir,
            });
        }
    }
    Ok(ScanReport {
        candidates,
        collisions,
        reserved_matches,
        unavailable_sources,
        root_identity,
        scope,
        excluded_security,
        excluded_capacity,
    })
}

pub fn scan_report(pid: &str, root: &Path) -> Result<ScanReport, ScanError> {
    scan(pid, root, None, None)
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_valid_approval(item: &Approval) -> bool {
    af_skill_bundle::skill_md::is_valid_skill_name(&item.slug)
        && SkillSource::from_dir(&item.source).is_some()
        && item
            .sha256
            .strip_prefix("sha256:")
            .is_some_and(is_lower_hex_64)
        && is_lower_hex_64(&item.scope)
}

fn parse(value: &Value) -> Option<Vec<Approval>> {
    if value.as_array()?.len() > MAX_APPROVALS {
        return None;
    }
    let list: Vec<Approval> = serde_json::from_value(value.clone()).ok()?;
    list.iter().all(is_valid_approval).then_some(list)
}

pub(super) fn saved_approvals(settings: &Value, pid: &str) -> Vec<Approval> {
    af_desk_db::settings::read_project_settings_entry(settings, pid)
        .and_then(|p| p.get("approvedSkills"))
        .and_then(Value::as_array)
        .filter(|list| list.len() <= MAX_APPROVALS)
        .into_iter()
        .flatten()
        .filter_map(|item| serde_json::from_value(item.clone()).ok())
        .filter(is_valid_approval)
        .collect()
}

pub fn allowed(settings: &Value, pid: &str, root: &Path) -> Vec<Candidate> {
    if af_desk_db::settings::checked_project_skill_approval_version(settings, pid).is_none() {
        return Vec::new();
    }
    let list = saved_approvals(settings, pid);
    if list.is_empty() {
        return Vec::new();
    }
    match scan(pid, root, Some(&list), Some(settings)) {
        Ok(report) => report.candidates,
        Err(ScanError::DirectoryLimitExceeded { source, limit }) => {
            eprintln!(
                "project_skill_trust: directory {source} exceeded {limit}-entry limit; failing closed"
            );
            Vec::new()
        }
        Err(ScanError::RootUnavailable) => Vec::new(),
    }
}

fn open_source_dirs_checked(
    project: &PinnedDirHandle,
) -> Result<
    (
        BTreeMap<&'static str, PinnedDirHandle>,
        BTreeSet<&'static str>,
    ),
    ScanError,
> {
    let mut handles = BTreeMap::new();
    let mut symlinked_sources = BTreeSet::new();
    for dir in project_skill_source_dirs() {
        let open_result = dir.split('/').try_fold(
            project
                .try_clone_cloexec()
                .map_err(|_| ScanError::RootUnavailable)?,
            |parent, segment| parent.open_child_dir_no_follow(segment),
        );
        match open_result {
            Ok(handle) => {
                handles.insert(dir, handle);
            }
            Err(af_skill_bundle::SkillBundleError::Io(io_err))
                if io_err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) if err.code() == "symlink_rejected" => {
                symlinked_sources.insert(dir);
            }
            Err(_) => return Err(ScanError::RootUnavailable),
        }
    }
    Ok((handles, symlinked_sources))
}

fn collect_unique_sources(
    handles: &BTreeMap<&'static str, PinnedDirHandle>,
) -> Result<(BTreeMap<String, (&'static str, String)>, BTreeSet<String>), ScanError> {
    let mut shadowed_keys = BTreeSet::new();
    let mut sources = BTreeMap::new();
    for (&dir, handle) in handles {
        let (entries, overflow) = handle
            .read_dir_entries_no_follow(MAX_FILES)
            .map_err(|_| ScanError::RootUnavailable)?;
        if overflow {
            return Err(ScanError::DirectoryLimitExceeded {
                source: dir,
                limit: MAX_FILES,
            });
        }
        for entry in entries {
            let key = entry.name.to_ascii_lowercase();
            if sources.contains_key(&key) || entry.kind != DirEntryKind::Directory {
                shadowed_keys.insert(key);
            } else if af_skill_bundle::skill_md::is_valid_skill_name(&entry.name) {
                sources.insert(key, (dir, entry.name));
            } else {
                shadowed_keys.insert(key);
            }
        }
    }
    Ok((sources, shadowed_keys))
}

fn check_persisted_approvals<'a>(
    settings: &'a Value,
    pid: &str,
) -> Result<(Option<&'a serde_json::Map<String, Value>>, Vec<Approval>), ProjectSkillVerifyError> {
    let entry = af_desk_db::settings::read_project_settings_entry(settings, pid);
    let raw_list =
        match entry.and_then(|p| p.get(af_desk_db::settings::PROJECT_APPROVED_SKILLS_KEY)) {
            None => None,
            Some(Value::Array(list)) => Some(list),
            Some(_) => return Err(ProjectSkillVerifyError::Revoked),
        };
    if raw_list.is_some_and(|list| list.len() > MAX_APPROVALS) {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Capacity("approval_limit_exceeded"),
        ));
    }
    let saved = saved_approvals(settings, pid);
    let raw_len = raw_list.map_or(0, Vec::len);
    if raw_len != saved.len() {
        return Err(ProjectSkillVerifyError::Revoked);
    }
    Ok((entry, saved))
}

fn verify_persisted_pin_set(
    settings: &Value,
    pid: &str,
    approval_version: u64,
    root_identity: &DirIdentity,
    scope: &str,
    required_approvals: &[Approval],
) -> Result<Vec<ApprovedProjectSkillPin>, ProjectSkillVerifyError> {
    let (entry, saved) = check_persisted_approvals(settings, pid)?;
    if required_approvals.iter().any(|item| !saved.contains(item)) {
        return Err(ProjectSkillVerifyError::Revoked);
    }
    if saved.is_empty() {
        return Ok(Vec::new());
    }
    if approval_version == 0 {
        return Err(ProjectSkillVerifyError::Revoked);
    }
    let raw_pins = entry
        .and_then(|p| p.get(af_desk_db::settings::PROJECT_APPROVED_SKILLS_PINS_KEY))
        .ok_or(ProjectSkillVerifyError::Revoked)?;
    if !serde_json::to_vec(raw_pins).is_ok_and(|bytes| bytes.len() <= MAX_PERSISTED_PINS_BYTES) {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Capacity("pins_size_exceeded"),
        ));
    }
    let pin_set: PersistedProjectSkillPinSet =
        serde_json::from_value(raw_pins.clone()).map_err(|_| ProjectSkillVerifyError::Revoked)?;
    if pin_set.approval_version != approval_version
        || pin_set.scope != scope
        || pin_set.root_ino != root_identity.ino
        || pin_set.pins.len() != saved.len()
    {
        return Err(ProjectSkillVerifyError::Revoked);
    }
    let mut saved_keys = BTreeSet::new();
    for item in &saved {
        if item.scope != scope
            || catalog_origin_for_source(&item.source).is_none()
            || !saved_keys.insert(item.slug.to_ascii_lowercase())
        {
            return Err(ProjectSkillVerifyError::Revoked);
        }
    }
    let active_product =
        active_product_skill_keys().map_err(|_| ProjectSkillVerifyError::RootUnavailable)?;
    let bundled_reserved = blocked_reserved_keys(Some(settings), pid)
        .map_err(|_| ProjectSkillVerifyError::RootUnavailable)?;
    let mut seen_slugs = BTreeSet::new();
    let mut pins = Vec::with_capacity(pin_set.pins.len());
    for pin in pin_set.pins {
        if !is_valid_approval(&pin.approval)
            || pin.approval.scope != scope
            || !saved.contains(&pin.approval)
            || catalog_origin_for_source(&pin.approval.source).is_none()
        {
            return Err(ProjectSkillVerifyError::Revoked);
        }
        let slug_key = pin.approval.slug.to_ascii_lowercase();
        if !seen_slugs.insert(slug_key.clone()) {
            return Err(ProjectSkillVerifyError::Revoked);
        }
        if bundled_reserved.contains(&slug_key) {
            if active_product.contains(&slug_key) && !required_approvals.contains(&pin.approval) {
                continue;
            }
            return Err(ProjectSkillVerifyError::Revoked);
        }
        if !af_skill_bundle::skill_md::is_valid_skill_name(&pin.name)
            || pin.name != pin.approval.slug
            || pin.description.is_empty()
            || crate::skill_mcp::sanitize_mcp_description(&pin.description) != pin.description
            || !is_lower_hex_64(&pin.skill_md_sha256)
            || format!("sha256:{}", pin.skill_md_sha256) != pin.approval.sha256
            || pin.skill_md_bytes > MAX_BYTES
            || !is_lower_hex_64(&pin.tree_sha256)
        {
            return Err(ProjectSkillVerifyError::Revoked);
        }
        if pin.files.len() + 1 > MAX_FILES {
            return Err(ProjectSkillVerifyError::Revoked);
        }
        let mut total_bytes = pin.skill_md_bytes;
        let mut prev_rel: Option<String> = None;
        let mut files = Vec::with_capacity(pin.files.len());
        for file in pin.files {
            if prev_rel
                .as_deref()
                .is_some_and(|prev| prev >= file.rel_path.as_str())
                || file.rel_path == "SKILL.md"
                || !crate::skill_mcp::is_safe_skill_rel_path(&file.rel_path)
                || file.rel_path.split('/').any(is_forbidden_tree_entry)
                || file.rel_path.split('/').count() > MAX_SKILL_TREE_DEPTH + 1
                || !is_lower_hex_64(&file.sha256)
                || file.bytes > MAX_TEXT_FILE_BYTES
            {
                return Err(ProjectSkillVerifyError::Revoked);
            }
            total_bytes = total_bytes
                .checked_add(file.bytes)
                .filter(|sum| *sum <= MAX_TOTAL_BYTES)
                .ok_or(ProjectSkillVerifyError::Revoked)?;
            prev_rel = Some(file.rel_path.clone());
            files.push(ApprovedSkillFilePin {
                rel_path: file.rel_path,
                sha256: file.sha256,
                bytes: file.bytes,
            });
        }
        let tree_sha256 = compute_tree_sha256(&pin.skill_md_sha256, pin.skill_md_bytes, &files);
        let expected_version = format!("v{approval_version}-{}", &tree_sha256[..12]);
        if tree_sha256 != pin.tree_sha256 || pin.version != expected_version {
            return Err(ProjectSkillVerifyError::Revoked);
        }
        pins.push(ApprovedProjectSkillPin {
            approval: pin.approval,
            version: pin.version,
            name: pin.name,
            description: pin.description,
            skill_md_sha256: pin.skill_md_sha256,
            skill_md_bytes: pin.skill_md_bytes,
            tree_sha256: pin.tree_sha256,
            files,
        });
    }
    pins.sort_by(|a, b| {
        a.approval
            .source
            .cmp(&b.approval.source)
            .then_with(|| a.approval.slug.cmp(&b.approval.slug))
    });
    Ok(pins)
}

fn verify_binding_settings_and_root(
    binding: &ProjectSkillApprovalBinding,
    required_approvals: &[Approval],
) -> Result<(PinnedDirHandle, Vec<ApprovedProjectSkillPin>), ProjectSkillVerifyError> {
    let settings = af_desk_db::settings::try_read_persisted_settings_json(&binding.data_dir)
        .map_err(|_| ProjectSkillVerifyError::Revoked)?;
    let current_version = af_desk_db::settings::checked_project_skill_approval_version(
        &settings,
        &binding.project_id,
    )
    .ok_or(ProjectSkillVerifyError::Revoked)?;
    if current_version != binding.approval_version {
        return Err(ProjectSkillVerifyError::VersionChanged);
    }
    let (project, identity, scope) =
        open_and_check_project_root(&binding.project_id, &binding.project_root)
            .map_err(|_| ProjectSkillVerifyError::RootUnavailable)?;
    if identity.dev != binding.root_dev
        || identity.ino != binding.root_ino
        || scope != binding.scope
    {
        return Err(ProjectSkillVerifyError::RootUnavailable);
    }
    let pins = verify_persisted_pin_set(
        &settings,
        &binding.project_id,
        current_version,
        &identity,
        &scope,
        required_approvals,
    )?;
    Ok((project, pins))
}

pub fn verify_project_approval_for_list(
    binding: &ProjectSkillApprovalBinding,
    pinned_approvals: &[Approval],
) -> Result<(), ProjectSkillVerifyError> {
    verify_binding_settings_and_root(binding, pinned_approvals).map(|_| ())
}

pub fn allowed_catalog_snapshot(
    data_dir: &Path,
    pid: &str,
    root: &Path,
) -> Result<ProjectSkillCatalogSnapshot, ProjectSkillVerifyError> {
    let settings = af_desk_db::settings::try_read_persisted_settings_json(data_dir)
        .map_err(|_| ProjectSkillVerifyError::Revoked)?;
    let approval_version =
        af_desk_db::settings::checked_project_skill_approval_version(&settings, pid)
            .ok_or(ProjectSkillVerifyError::Revoked)?;
    let (_entry, saved) = check_persisted_approvals(&settings, pid)?;
    if saved.is_empty() {
        return Ok(ProjectSkillCatalogSnapshot {
            binding: ProjectSkillApprovalBinding {
                project_id: pid.to_owned(),
                project_root: root.to_path_buf(),
                data_dir: data_dir.to_path_buf(),
                approval_version,
                scope: String::new(),
                root_dev: 0,
                root_ino: 0,
            },
            pinned_approvals: Vec::new(),
            pins: Vec::new(),
        });
    }
    let (project, identity, scope) = open_and_check_project_root(pid, root)
        .map_err(|_| ProjectSkillVerifyError::RootUnavailable)?;
    drop(project);
    let binding = ProjectSkillApprovalBinding {
        project_id: pid.to_owned(),
        project_root: root.to_path_buf(),
        data_dir: data_dir.to_path_buf(),
        approval_version,
        scope: scope.clone(),
        root_dev: identity.dev,
        root_ino: identity.ino,
    };
    let pins = verify_persisted_pin_set(&settings, pid, approval_version, &identity, &scope, &[])?;
    let pinned_approvals = pins.iter().map(|pin| pin.approval.clone()).collect();
    Ok(ProjectSkillCatalogSnapshot {
        binding,
        pinned_approvals,
        pins,
    })
}

pub fn verify_and_read_project_skill_file(
    binding: &ProjectSkillApprovalBinding,
    pin: &ApprovedProjectSkillPin,
    rel_path: &str,
) -> Result<Vec<u8>, ProjectSkillVerifyError> {
    let (project, persisted_pins) =
        verify_binding_settings_and_root(binding, std::slice::from_ref(&pin.approval))?;
    if !persisted_pins.iter().any(|saved| saved == pin) {
        return Err(ProjectSkillVerifyError::Revoked);
    }
    let (expected_sha256, expected_bytes, max_bytes) = if rel_path == "SKILL.md" {
        (pin.skill_md_sha256.as_str(), pin.skill_md_bytes, MAX_BYTES)
    } else {
        let file = pin
            .files
            .iter()
            .find(|item| item.rel_path == rel_path)
            .ok_or(ProjectSkillVerifyError::UnknownFile)?;
        (file.sha256.as_str(), file.bytes, MAX_TEXT_FILE_BYTES)
    };
    let slug_key = pin.approval.slug.to_ascii_lowercase();
    let settings = af_desk_db::settings::try_read_persisted_settings_json(&binding.data_dir)
        .map_err(|_| ProjectSkillVerifyError::Revoked)?;
    let bundled_reserved = blocked_reserved_keys(Some(&settings), &binding.project_id)
        .map_err(|_| ProjectSkillVerifyError::RootUnavailable)?;
    if bundled_reserved.contains(&slug_key) {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Security("reserved"),
        ));
    }
    let (handles, symlinked_sources) =
        open_source_dirs_checked(&project).map_err(|_| ProjectSkillVerifyError::RootUnavailable)?;
    if symlinked_sources.contains(pin.approval.source.as_str()) {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Security("symlink_rejected"),
        ));
    }
    let (sources, shadowed_keys) = match collect_unique_sources(&handles) {
        Ok(pair) => pair,
        Err(ScanError::DirectoryLimitExceeded { .. }) => {
            return Err(ProjectSkillVerifyError::Excluded(
                ProjectSkillExclusionKind::Capacity("directory_limit_exceeded"),
            ));
        }
        Err(ScanError::RootUnavailable) => {
            return Err(ProjectSkillVerifyError::RootUnavailable);
        }
    };
    if shadowed_keys.contains(&slug_key) {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Security("collision"),
        ));
    }
    let Some(&(dir, ref found_slug)) = sources.get(&slug_key) else {
        return Err(ProjectSkillVerifyError::IntegrityMismatch);
    };
    if dir != pin.approval.source || found_slug != &pin.approval.slug {
        return Err(ProjectSkillVerifyError::IntegrityMismatch);
    }
    let Some(source_handle) = handles.get(dir) else {
        return Err(ProjectSkillVerifyError::RootUnavailable);
    };
    let child = source_handle
        .open_child_dir_no_follow(&pin.approval.slug)
        .map_err(|err| match err.code() {
            "symlink_rejected" => ProjectSkillVerifyError::Excluded(
                ProjectSkillExclusionKind::Security("symlink_rejected"),
            ),
            _ => ProjectSkillVerifyError::Excluded(ProjectSkillExclusionKind::Security(
                "root_unavailable",
            )),
        })?;
    let (file, meta) = if rel_path == "SKILL.md" {
        child
            .open_child_regular_file_no_follow("SKILL.md")
            .map_err(|err| match err.code() {
                "symlink_rejected" => ProjectSkillVerifyError::Excluded(
                    ProjectSkillExclusionKind::Security("symlink_rejected"),
                ),
                "non_regular_file" => ProjectSkillVerifyError::Excluded(
                    ProjectSkillExclusionKind::Security("non_regular_file"),
                ),
                _ => ProjectSkillVerifyError::IntegrityMismatch,
            })?
    } else {
        if !crate::skill_mcp::is_safe_skill_rel_path(rel_path) {
            return Err(ProjectSkillVerifyError::Excluded(
                ProjectSkillExclusionKind::Security("path_escape"),
            ));
        }
        let segments: Vec<&str> = rel_path.split('/').collect();
        if segments.iter().any(|seg| is_forbidden_tree_entry(seg)) {
            return Err(ProjectSkillVerifyError::Excluded(
                ProjectSkillExclusionKind::Security("path_escape"),
            ));
        }
        child
            .traverse_and_open_regular_file_no_follow(&segments, |_, _| Ok(()))
            .map_err(|err| match err.code() {
                "symlink_rejected" => ProjectSkillVerifyError::Excluded(
                    ProjectSkillExclusionKind::Security("symlink_rejected"),
                ),
                "non_regular_file" => ProjectSkillVerifyError::Excluded(
                    ProjectSkillExclusionKind::Security("non_regular_file"),
                ),
                _ => ProjectSkillVerifyError::IntegrityMismatch,
            })?
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Security("non_regular_file"),
        ));
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Security("hardlink_rejected"),
        ));
    }
    if meta.len() > max_bytes {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Capacity("file_too_large"),
        ));
    }
    if meta.len() != expected_bytes {
        return Err(ProjectSkillVerifyError::IntegrityMismatch);
    }
    let mut bytes = Vec::new();
    file.take(expected_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ProjectSkillVerifyError::IntegrityMismatch)?;
    if bytes.len() as u64 != expected_bytes || sha256_lower_hex(&bytes) != expected_sha256 {
        return Err(ProjectSkillVerifyError::IntegrityMismatch);
    }
    if std::str::from_utf8(&bytes).is_err() {
        return Err(ProjectSkillVerifyError::Excluded(
            ProjectSkillExclusionKind::Security("invalid_utf8"),
        ));
    }
    Ok(bytes)
}

fn invalid_utf8_reason_at(index: usize) -> &'static str {
    const REASONS: [&str; MAX_APPROVALS] = [
        "invalid_utf8:index=0",
        "invalid_utf8:index=1",
        "invalid_utf8:index=2",
        "invalid_utf8:index=3",
        "invalid_utf8:index=4",
        "invalid_utf8:index=5",
        "invalid_utf8:index=6",
        "invalid_utf8:index=7",
        "invalid_utf8:index=8",
        "invalid_utf8:index=9",
        "invalid_utf8:index=10",
        "invalid_utf8:index=11",
        "invalid_utf8:index=12",
        "invalid_utf8:index=13",
        "invalid_utf8:index=14",
        "invalid_utf8:index=15",
        "invalid_utf8:index=16",
        "invalid_utf8:index=17",
        "invalid_utf8:index=18",
        "invalid_utf8:index=19",
        "invalid_utf8:index=20",
        "invalid_utf8:index=21",
        "invalid_utf8:index=22",
        "invalid_utf8:index=23",
    ];
    REASONS.get(index).copied().unwrap_or("invalid_utf8")
}

fn project_exposures_file_name(session_id: &str) -> String {
    let mut path =
        crate::agent_instructions::session_skill_receipts_path(Path::new(""), session_id);
    path.set_extension("project-exposures.jsonl");
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "session.project-exposures.jsonl".to_owned())
}

fn read_project_skill_exposure_lines(
    data_dir: &Path,
    session_id: &str,
) -> Result<Vec<PersistedProjectSkillExposureLine>, String> {
    let (root, _) = PinnedDirHandle::open_trusted_root(data_dir).map_err(|err| match err {
        af_skill_bundle::SkillBundleError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            "not_found".to_owned()
        }
        other => other.to_string(),
    })?;
    let dir = root
        .open_child_dir_no_follow("session-skill-receipts")
        .map_err(|err| match err {
            af_skill_bundle::SkillBundleError::Io(io)
                if io.kind() == std::io::ErrorKind::NotFound =>
            {
                "not_found".to_owned()
            }
            other => other.to_string(),
        })?;
    let file_name = project_exposures_file_name(session_id);
    let (file, meta) =
        dir.open_child_regular_file_no_follow(&file_name)
            .map_err(|err| match err {
                af_skill_bundle::SkillBundleError::Io(io)
                    if io.kind() == std::io::ErrorKind::NotFound =>
                {
                    "not_found".to_owned()
                }
                other => other.to_string(),
            })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("non_regular_file".to_owned());
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err("hardlink_rejected".to_owned());
    }
    if meta.len() > MAX_PROJECT_EXPOSURE_LOG_READ_BYTES {
        return Err("exposure_log_too_large".to_owned());
    }
    let mut bytes = Vec::new();
    file.take(MAX_PROJECT_EXPOSURE_LOG_READ_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() as u64 > MAX_PROJECT_EXPOSURE_LOG_READ_BYTES {
        return Err("exposure_log_too_large".to_owned());
    }
    let raw = String::from_utf8(bytes).map_err(|_| "invalid_utf8".to_owned())?;
    let mut records = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: PersistedProjectSkillExposureLine =
            serde_json::from_str(trimmed).map_err(|err| err.to_string())?;
        records.push(parsed);
    }
    Ok(records)
}

pub fn persist_project_skill_exposures(
    data_dir: &Path,
    session_id: &str,
    resume_token: &str,
    exposures: &[ProjectSkillExposureSnapshot],
) -> Result<(), String> {
    let trimmed_token = resume_token.trim();
    if trimmed_token.is_empty() || exposures.is_empty() {
        return Ok(());
    }
    let (root, canonical_data_dir) =
        PinnedDirHandle::open_trusted_root(data_dir).map_err(|err| err.to_string())?;
    let receipts_dir = root
        .create_or_open_child_dir_no_follow("session-skill-receipts")
        .map_err(|err| err.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            canonical_data_dir.join("session-skill-receipts"),
            std::fs::Permissions::from_mode(0o700),
        );
    }
    drop(receipts_dir);
    let existing = match read_project_skill_exposure_lines(&canonical_data_dir, session_id) {
        Ok(lines) => lines,
        Err(err) if err == "not_found" => Vec::new(),
        Err(err) => return Err(err),
    };
    let session_id_sha256 = sha256_lower_hex(session_id.as_bytes());
    let resume_token_sha256 = sha256_lower_hex(trimmed_token.as_bytes());
    let mut pending_lines = Vec::new();
    for exposure in exposures {
        let record = PersistedProjectSkillExposureLine {
            session_id_sha256: session_id_sha256.clone(),
            resume_token_sha256: resume_token_sha256.clone(),
            project_id: exposure.project_id.clone(),
            approval_version: exposure.approval_version,
            scope: exposure.scope.clone(),
            root_dev: exposure.root_dev,
            root_ino: exposure.root_ino,
            pin_version: exposure.pin_version.clone(),
            tree_sha256: exposure.tree_sha256.clone(),
        };
        if !existing.contains(&record) {
            let line = serde_json::to_string(&record).map_err(|err| err.to_string())?;
            if !pending_lines.contains(&line) {
                pending_lines.push(line);
            }
        }
    }
    if pending_lines.is_empty() {
        return Ok(());
    }
    let file_path = canonical_data_dir
        .join("session-skill-receipts")
        .join(project_exposures_file_name(session_id));
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(&file_path).map_err(|err| err.to_string())?;
    let meta = file.metadata().map_err(|err| err.to_string())?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("non_regular_file".to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        use std::os::unix::fs::PermissionsExt;
        if meta.nlink() != 1 {
            return Err("hardlink_rejected".to_owned());
        }
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    let additional_bytes: u64 = pending_lines.iter().map(|line| line.len() as u64 + 1).sum();
    if meta.len().saturating_add(additional_bytes) > MAX_PROJECT_EXPOSURE_LOG_READ_BYTES {
        return Err("exposure_log_too_large".to_owned());
    }
    use std::io::Write;
    for line in pending_lines {
        file.write_all(line.as_bytes())
            .map_err(|err| err.to_string())?;
        file.write_all(b"\n").map_err(|err| err.to_string())?;
    }
    file.flush().map_err(|err| err.to_string())?;
    file.sync_data().map_err(|err| err.to_string())?;
    Ok(())
}

pub fn resume_token_needs_project_skill_reseed(
    db: &af_desk_db::DeskDb,
    data_dir: &Path,
    session_id: &str,
    session_project_id: Option<&str>,
    resume_token: &str,
) -> bool {
    let trimmed_token = resume_token.trim();
    if trimmed_token.is_empty() {
        return false;
    }
    let records = match read_project_skill_exposure_lines(data_dir, session_id) {
        Ok(lines) => lines,
        Err(err) if err == "not_found" => return false,
        Err(_) => return true,
    };
    let session_id_sha256 = sha256_lower_hex(session_id.as_bytes());
    let resume_token_sha256 = sha256_lower_hex(trimmed_token.as_bytes());
    let matching: Vec<&PersistedProjectSkillExposureLine> = records
        .iter()
        .filter(|rec| {
            rec.session_id_sha256 == session_id_sha256
                && rec.resume_token_sha256 == resume_token_sha256
        })
        .collect();
    if matching.is_empty() {
        return false;
    }
    let Ok(settings) = af_desk_db::settings::try_read_persisted_settings_json(data_dir) else {
        return true;
    };
    for record in matching {
        if session_project_id != Some(record.project_id.as_str()) {
            return true;
        }
        let Ok(project) = db.get_project(&record.project_id) else {
            return true;
        };
        if project.archived_at.is_some() {
            return true;
        }
        if af_desk_db::settings::checked_project_skill_approval_version(
            &settings,
            &record.project_id,
        ) != Some(record.approval_version)
        {
            return true;
        }
        let Some(resolved_root) = real_project_folder(&project.path) else {
            return true;
        };
        let Ok((_project_dir, identity, scope)) =
            open_and_check_project_root(&record.project_id, &resolved_root)
        else {
            return true;
        };
        if identity.dev != record.root_dev
            || identity.ino != record.root_ino
            || scope != record.scope
        {
            return true;
        }
        let Ok(pins) = verify_persisted_pin_set(
            &settings,
            &record.project_id,
            record.approval_version,
            &identity,
            &scope,
            &[],
        ) else {
            return true;
        };
        if !pins
            .iter()
            .any(|pin| pin.version == record.pin_version && pin.tree_sha256 == record.tree_sha256)
        {
            return true;
        }
    }
    false
}

pub fn capture_approval_pins(
    pid: &str,
    root: &Path,
    value: &Value,
    next_version: u64,
) -> Result<Option<Value>, PatchValidationError> {
    capture_approval_pins_with_settings(None, pid, root, value, next_version)
}

pub fn capture_approval_pins_with_settings(
    settings: Option<&Value>,
    pid: &str,
    root: &Path,
    value: &Value,
    next_version: u64,
) -> Result<Option<Value>, PatchValidationError> {
    let list = parse(value).ok_or(PatchValidationError::InvalidFormat)?;
    if list.is_empty() {
        return Ok(None);
    }
    if next_version == 0 || next_version > af_desk_db::settings::AF_ATTACH_SAFE_INTEGER_MAX {
        return Err(PatchValidationError::InvalidFormat);
    }
    let mut requested_keys = BTreeSet::new();
    for item in &list {
        if !requested_keys.insert(item.slug.to_ascii_lowercase()) {
            return Err(PatchValidationError::Collision);
        }
    }
    let (project, identity, scope) =
        open_and_check_project_root(pid, root).map_err(|err| match err {
            ScanError::RootUnavailable => PatchValidationError::RootUnavailable,
            ScanError::DirectoryLimitExceeded { source, limit } => {
                PatchValidationError::DirectoryLimitExceeded { source, limit }
            }
        })?;
    let bundled_reserved =
        blocked_reserved_keys(settings, pid).map_err(|_| PatchValidationError::RootUnavailable)?;
    let (handles, symlinked_sources) =
        open_source_dirs_checked(&project).map_err(|_| PatchValidationError::RootUnavailable)?;
    let (sources, shadowed_keys) = collect_unique_sources(&handles).map_err(|err| match err {
        ScanError::RootUnavailable => PatchValidationError::RootUnavailable,
        ScanError::DirectoryLimitExceeded { source, limit } => {
            PatchValidationError::DirectoryLimitExceeded { source, limit }
        }
    })?;
    let mut pins = Vec::with_capacity(list.len());
    for (index, approval) in list.into_iter().enumerate() {
        if approval.scope != scope || catalog_origin_for_source(&approval.source).is_none() {
            return Err(PatchValidationError::Mismatch);
        }
        if symlinked_sources.contains(approval.source.as_str()) {
            return Err(PatchValidationError::Excluded(
                ProjectSkillExclusionKind::Security("symlink_rejected"),
            ));
        }
        let slug_key = approval.slug.to_ascii_lowercase();
        if shadowed_keys.contains(&slug_key) || bundled_reserved.contains(&slug_key) {
            return Err(PatchValidationError::Collision);
        }
        let Some(&(dir, ref found_slug)) = sources.get(&slug_key) else {
            return Err(PatchValidationError::Mismatch);
        };
        if dir != approval.source || found_slug != &approval.slug {
            return Err(PatchValidationError::Mismatch);
        }
        let Some(handle) = handles.get(dir) else {
            return Err(PatchValidationError::RootUnavailable);
        };
        let (skill, skill_md_bytes, child) =
            read_skill_raw(handle, &approval.slug).map_err(|kind| match kind {
                ProjectSkillExclusionKind::Security("root_unavailable") => {
                    PatchValidationError::Mismatch
                }
                ProjectSkillExclusionKind::Security("invalid_utf8") => {
                    PatchValidationError::Excluded(ProjectSkillExclusionKind::Security(
                        invalid_utf8_reason_at(index),
                    ))
                }
                other => PatchValidationError::Excluded(other),
            })?;
        let description = crate::skill_mcp::sanitize_mcp_description(&skill.description);
        let description = if description.is_empty() {
            skill.name.clone()
        } else {
            description
        };
        if skill.sha256 != approval.sha256 {
            return Err(PatchValidationError::Mismatch);
        }
        let skill_md_sha256 = sha256_lower_hex(&skill_md_bytes);
        if format!("sha256:{skill_md_sha256}") != approval.sha256 {
            return Err(PatchValidationError::Mismatch);
        }
        let files =
            scan_skill_companions(&child, skill_md_bytes.len() as u64).map_err(
                |kind| match kind {
                    ProjectSkillExclusionKind::Security("invalid_utf8") => {
                        PatchValidationError::Excluded(ProjectSkillExclusionKind::Security(
                            invalid_utf8_reason_at(index),
                        ))
                    }
                    other => PatchValidationError::Excluded(other),
                },
            )?;
        let tree_sha256 =
            compute_tree_sha256(&skill_md_sha256, skill_md_bytes.len() as u64, &files);
        let version = format!("v{next_version}-{}", &tree_sha256[..12]);
        pins.push(PersistedSkillPin {
            approval,
            version,
            name: skill.name,
            description,
            skill_md_sha256,
            skill_md_bytes: skill_md_bytes.len() as u64,
            tree_sha256,
            files: files
                .into_iter()
                .map(|file| PersistedSkillFilePin {
                    rel_path: file.rel_path,
                    sha256: file.sha256,
                    bytes: file.bytes,
                })
                .collect(),
        });
    }
    pins.sort_by(|a, b| {
        a.approval
            .source
            .cmp(&b.approval.source)
            .then_with(|| a.approval.slug.cmp(&b.approval.slug))
    });
    let pin_set = PersistedProjectSkillPinSet {
        approval_version: next_version,
        scope,
        root_dev: identity.dev,
        root_ino: identity.ino,
        pins,
    };
    let pin_bytes =
        serde_json::to_vec(&pin_set).map_err(|_| PatchValidationError::InvalidFormat)?;
    if pin_bytes.len() > MAX_PERSISTED_PINS_BYTES {
        return Err(PatchValidationError::Excluded(
            ProjectSkillExclusionKind::Capacity("pins_size_exceeded"),
        ));
    }
    serde_json::from_slice(&pin_bytes)
        .map(Some)
        .map_err(|_| PatchValidationError::InvalidFormat)
}

pub fn validate_patch(pid: &str, root: &Path, value: &Value) -> Result<(), PatchValidationError> {
    let list = parse(value).ok_or(PatchValidationError::InvalidFormat)?;
    if list.is_empty() {
        return Ok(());
    }
    let report = scan(pid, root, Some(&list), None).map_err(|err| match err {
        ScanError::RootUnavailable => PatchValidationError::RootUnavailable,
        ScanError::DirectoryLimitExceeded { source, limit } => {
            PatchValidationError::DirectoryLimitExceeded { source, limit }
        }
    })?;
    if report.candidates.len() == list.len() {
        return Ok(());
    }
    let has_collision = list.iter().any(|item| {
        let key = item.slug.to_ascii_lowercase();
        report.collisions.iter().any(|c| c.slug_key == key)
            || report.reserved_matches.iter().any(|r| r.slug_key == key)
    });
    if has_collision {
        Err(PatchValidationError::Collision)
    } else {
        Err(PatchValidationError::Mismatch)
    }
}

pub fn valid_patch(pid: &str, root: &Path, value: &Value) -> bool {
    validate_patch(pid, root, value).is_ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
enum SkillSource {
    #[serde(rename = ".agent-flow/skills")]
    Shared,
    #[serde(rename = ".agents/skills")]
    Agents,
    #[serde(rename = ".claude/skills")]
    ClaudeDir,
}

impl SkillSource {
    fn from_dir(dir: &str) -> Option<Self> {
        match dir {
            SHARED_PROJECT_SKILLS_DIR => Some(Self::Shared),
            ".agents/skills" => Some(Self::Agents),
            ".claude/skills" => Some(Self::ClaudeDir),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
enum CatalogIssue {
    DirectoryLimit {
        source: SkillSource,
        limit: usize,
    },
    Collision {
        source: SkillSource,
    },
    Reserved {
        source: SkillSource,
    },
    Unavailable {
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<SkillSource>,
    },
}

pub fn unavailable_catalog() -> Value {
    json!({"candidates":[],"saved":[],"limit":MAX_APPROVALS,"issues":[CatalogIssue::Unavailable { source: None }]})
}

pub fn catalog(settings: &Value, pid: &str, root: &Path) -> Value {
    let Some(version) = af_desk_db::settings::checked_project_skill_approval_version(settings, pid)
    else {
        return unavailable_catalog();
    };
    let saved = saved_approvals(settings, pid);
    let (candidates, issues) = match scan(pid, root, None, Some(settings)) {
        Ok(report) => {
            if !report.collisions.is_empty() || !report.reserved_matches.is_empty() {
                eprintln!(
                    "project_skill_trust: skipped {} colliding and {} reserved project skill entries",
                    report.collisions.len(),
                    report.reserved_matches.len()
                );
            }
            if report.excluded_security > 0 || report.excluded_capacity > 0 {
                eprintln!(
                    "project_skill_trust: excluded {} security-blocked and {} capacity-limited project skill entries",
                    report.excluded_security, report.excluded_capacity
                );
            }
            let mut issue_set = BTreeSet::new();
            if !saved.is_empty()
                && verify_persisted_pin_set(
                    settings,
                    pid,
                    version,
                    &report.root_identity,
                    &report.scope,
                    &[],
                )
                .is_err()
            {
                issue_set.insert(CatalogIssue::Unavailable { source: None });
            }
            for source in report.unavailable_sources {
                issue_set.insert(CatalogIssue::Unavailable {
                    source: Some(source),
                });
            }
            for entry in &report.collisions {
                issue_set.insert(match SkillSource::from_dir(entry.source) {
                    Some(source) => CatalogIssue::Collision { source },
                    None => CatalogIssue::Unavailable { source: None },
                });
            }
            for entry in &report.reserved_matches {
                issue_set.insert(match SkillSource::from_dir(entry.source) {
                    Some(source) => CatalogIssue::Reserved { source },
                    None => CatalogIssue::Unavailable { source: None },
                });
            }
            let candidates = report
                .candidates
                .into_iter()
                .map(|item| {
                    json!({
                        "approval":item.approval,
                        "description":item.skill.description,
                        "approved":saved.contains(&item.approval)
                    })
                })
                .collect::<Vec<_>>();
            (candidates, issue_set.into_iter().collect::<Vec<_>>())
        }
        Err(ScanError::DirectoryLimitExceeded { source, limit }) => {
            eprintln!(
                "project_skill_trust: directory {source} exceeded {limit}-entry limit; failing closed"
            );
            let issue = match SkillSource::from_dir(source) {
                Some(source) => CatalogIssue::DirectoryLimit { source, limit },
                None => CatalogIssue::Unavailable { source: None },
            };
            (Vec::new(), vec![issue])
        }
        Err(ScanError::RootUnavailable) => {
            (Vec::new(), vec![CatalogIssue::Unavailable { source: None }])
        }
    };
    let mut payload =
        json!({"candidates":candidates,"saved":saved,"limit":MAX_APPROVALS,"version":version});
    if !issues.is_empty() {
        payload["issues"] = json!(issues);
    }
    payload
}
