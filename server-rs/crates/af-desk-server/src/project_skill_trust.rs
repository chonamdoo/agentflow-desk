use super::{
    BTreeMap, BTreeSet, Deserialize, Digest, Path, ResolvedAutoSkill, SHARED_PROJECT_SKILLS_DIR,
    Serialize, Sha256, Value, json, parse_local_markdown_entry, project_skill_dirs,
    reviewed_releases,
};
use af_skill_bundle::fs_no_follow::{DirEntryKind, PinnedDirHandle};
use std::io::Read;

const MAX_FILES: usize = 128;
const MAX_APPROVALS: usize = 24;
const MAX_BYTES: u64 = (af_skill_bundle::skill_md::MAX_SKILL_BODY_BYTES
    + af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES) as u64;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub slug: String,
    pub source: String,
    pub sha256: String,
    pub scope: String,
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
}

#[derive(Debug, PartialEq, Eq)]
pub enum PatchValidationError {
    InvalidFormat,
    RootUnavailable,
    DirectoryLimitExceeded { source: &'static str, limit: usize },
    Collision,
    Mismatch,
}

fn read_skill(dir: &PinnedDirHandle, slug: &str) -> Option<ResolvedAutoSkill> {
    let child = dir.open_child_dir_no_follow(slug).ok()?;
    let (file, meta) = child.open_child_regular_file_no_follow("SKILL.md").ok()?;
    if meta.len() > MAX_BYTES {
        return None;
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return None;
    }
    let mut raw = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut raw).ok()?;
    if raw.len() as u64 != meta.len() {
        return None;
    }
    let skill = parse_local_markdown_entry(&raw, slug, "project_approved")?;
    (skill.name == slug).then_some(skill)
}

fn scan(pid: &str, root: &Path, requested: Option<&[Approval]>) -> Result<ScanReport, ScanError> {
    let (project, path) =
        PinnedDirHandle::open_trusted_root(root).map_err(|_| ScanError::RootUnavailable)?;
    let identity = project.identity().map_err(|_| ScanError::RootUnavailable)?;
    let path_str = path.to_str().ok_or(ScanError::RootUnavailable)?;
    let scope = format!(
        "{:x}",
        Sha256::digest(format!("{pid}\0{path_str}\0{}", identity.ino))
    );
    let bundled_reserved = reviewed_releases()
        .map_err(|_| ScanError::RootUnavailable)?
        .iter()
        .map(|r| r.id.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let mut shadowed_keys = BTreeSet::new();
    let mut sources = BTreeMap::new();
    let mut handles = BTreeMap::new();
    let dirs = project_skill_dirs()
        .into_iter()
        .map(|(dir, _)| dir)
        .chain([SHARED_PROJECT_SKILLS_DIR])
        .collect::<BTreeSet<_>>();
    for dir in dirs {
        let Ok(handle) = dir.split('/').try_fold(
            project
                .try_clone_cloexec()
                .map_err(|_| ScanError::RootUnavailable)?,
            |parent, segment| parent.open_child_dir_no_follow(segment),
        ) else {
            continue;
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
                shadowed_keys.insert(key);
            } else if crate::slash_skill::is_safe_skill_slug(&entry.name) {
                sources.insert(key, (dir, entry.name));
            }
        }
    }
    let mut candidates = Vec::new();
    let mut collisions = Vec::new();
    let mut reserved_matches = Vec::new();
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
        let Some(skill) = read_skill(handle, &slug) else {
            continue;
        };
        let approval = Approval {
            slug,
            source: dir.to_owned(),
            sha256: skill.sha256.clone(),
            scope: scope.clone(),
        };
        if requested.is_none_or(|list| list.contains(&approval)) {
            candidates.push(Candidate { approval, skill });
        }
    }
    Ok(ScanReport {
        candidates,
        collisions,
        reserved_matches,
    })
}

pub fn scan_report(pid: &str, root: &Path) -> Result<ScanReport, ScanError> {
    scan(pid, root, None)
}

fn parse(value: &Value) -> Option<Vec<Approval>> {
    if value.as_array()?.len() > MAX_APPROVALS {
        return None;
    }
    serde_json::from_value(value.clone()).ok()
}

pub fn allowed(settings: &Value, pid: &str, root: &Path) -> Vec<Candidate> {
    let Some(list) = af_desk_db::settings::read_project_settings_entry(settings, pid)
        .and_then(|p| p.get("approvedSkills"))
        .and_then(parse)
        .filter(|list| !list.is_empty())
    else {
        return Vec::new();
    };
    match scan(pid, root, Some(&list)) {
        Ok(report) => report.candidates,
        Err(ScanError::DirectoryLimitExceeded { source, limit }) => {
            eprintln!(
                "project_skill_trust: directory {source} exceeded {limit}-entry limit for project {pid}; failing closed"
            );
            Vec::new()
        }
        Err(ScanError::RootUnavailable) => Vec::new(),
    }
}

pub fn validate_patch(pid: &str, root: &Path, value: &Value) -> Result<(), PatchValidationError> {
    let list = parse(value).ok_or(PatchValidationError::InvalidFormat)?;
    if list.is_empty() {
        return Ok(());
    }
    let report = scan(pid, root, Some(&list)).map_err(|err| match err {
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

pub fn catalog(settings: &Value, pid: &str, root: &Path) -> Value {
    let saved = af_desk_db::settings::read_project_settings_entry(settings, pid)
        .and_then(|p| p.get("approvedSkills"))
        .and_then(parse)
        .unwrap_or_default();
    let candidates = match scan(pid, root, None) {
        Ok(report) => {
            if !report.collisions.is_empty() || !report.reserved_matches.is_empty() {
                eprintln!(
                    "project_skill_trust: skipped {} colliding and {} reserved project skill entries for project {pid}",
                    report.collisions.len(),
                    report.reserved_matches.len()
                );
            }
            report
                .candidates
                .into_iter()
                .map(|item| {
                    json!({
                        "approval":item.approval,
                        "description":item.skill.description.chars().take(512).collect::<String>(),
                        "approved":saved.contains(&item.approval)
                    })
                })
                .collect::<Vec<_>>()
        }
        Err(ScanError::DirectoryLimitExceeded { source, limit }) => {
            eprintln!(
                "project_skill_trust: directory {source} exceeded {limit}-entry limit for project {pid}; failing closed"
            );
            Vec::new()
        }
        Err(ScanError::RootUnavailable) => Vec::new(),
    };
    let version = af_desk_db::settings::read_project_skill_approval_version(settings, pid);
    json!({"candidates":candidates,"saved":saved,"limit":MAX_APPROVALS,"version":version})
}
