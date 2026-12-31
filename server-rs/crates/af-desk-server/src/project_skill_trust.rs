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
    unavailable_sources: BTreeSet<SkillSource>,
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
    let mut unavailable_sources = BTreeSet::new();
    let mut standalone_symlinks = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let mut handles = BTreeMap::new();
    let dirs = project_skill_dirs()
        .into_iter()
        .map(|(dir, _)| dir)
        .chain([SHARED_PROJECT_SKILLS_DIR])
        .collect::<BTreeSet<_>>();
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
    })
}

pub fn scan_report(pid: &str, root: &Path) -> Result<ScanReport, ScanError> {
    scan(pid, root, None)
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

fn saved_approvals(settings: &Value, pid: &str) -> Vec<Approval> {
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

pub fn catalog(settings: &Value, pid: &str, root: &Path) -> Value {
    let Some(version) = af_desk_db::settings::checked_project_skill_approval_version(settings, pid)
    else {
        return json!({"candidates":[],"saved":[],"limit":MAX_APPROVALS,"issues":[CatalogIssue::Unavailable { source: None }]});
    };
    let saved = saved_approvals(settings, pid);
    let (candidates, issues) = match scan(pid, root, None) {
        Ok(report) => {
            if !report.collisions.is_empty() || !report.reserved_matches.is_empty() {
                eprintln!(
                    "project_skill_trust: skipped {} colliding and {} reserved project skill entries for project {pid}",
                    report.collisions.len(),
                    report.reserved_matches.len()
                );
            }
            let mut issue_set = BTreeSet::new();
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
                        "description":item.skill.description.chars().take(512).collect::<String>(),
                        "approved":saved.contains(&item.approval)
                    })
                })
                .collect::<Vec<_>>();
            (candidates, issue_set.into_iter().collect::<Vec<_>>())
        }
        Err(ScanError::DirectoryLimitExceeded { source, limit }) => {
            eprintln!(
                "project_skill_trust: directory {source} exceeded {limit}-entry limit for project {pid}; failing closed"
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
