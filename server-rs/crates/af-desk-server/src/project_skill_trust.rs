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

fn scan(pid: &str, root: &Path, requested: Option<&[Approval]>) -> Option<Vec<Candidate>> {
    let (project, path) = PinnedDirHandle::open_trusted_root(root).ok()?;
    let identity = project.identity().ok()?;
    let scope = format!(
        "{:x}",
        Sha256::digest(format!(
            "{pid}\0{}\0{}:{}",
            path.to_str()?,
            identity.dev,
            identity.ino
        ))
    );
    let mut reserved = reviewed_releases()
        .ok()?
        .iter()
        .map(|r| r.id.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let mut sources = BTreeMap::new();
    let mut handles = BTreeMap::new();
    let dirs = project_skill_dirs()
        .into_iter()
        .map(|(dir, _)| dir)
        .chain([SHARED_PROJECT_SKILLS_DIR])
        .collect::<BTreeSet<_>>();
    for dir in dirs {
        let Ok(handle) = dir
            .split('/')
            .try_fold(project.try_clone_cloexec().ok()?, |parent, segment| {
                parent.open_child_dir_no_follow(segment)
            })
        else {
            continue;
        };
        let (entries, overflow) = handle.read_dir_entries_no_follow(MAX_FILES).ok()?;
        if overflow {
            return None;
        }
        handles.insert(dir, handle);
        for entry in entries {
            let key = entry.name.to_ascii_lowercase();
            if sources.contains_key(&key) || entry.kind != DirEntryKind::Directory {
                reserved.insert(key);
            } else if crate::slash_skill::is_safe_skill_slug(&entry.name) {
                sources.insert(key, (dir, entry.name));
            }
        }
    }
    let mut result = Vec::new();
    for (key, (dir, slug)) in sources {
        if reserved.contains(&key)
            || requested.is_some_and(|list| {
                !list
                    .iter()
                    .any(|item| item.slug == slug && item.scope == scope && item.source == dir)
            })
        {
            continue;
        }
        let Some(skill) = read_skill(handles.get(dir)?, &slug) else {
            continue;
        };
        let approval = Approval {
            slug,
            source: dir.to_owned(),
            sha256: skill.sha256.clone(),
            scope: scope.clone(),
        };
        if requested.is_none_or(|list| list.contains(&approval)) {
            result.push(Candidate { approval, skill });
        }
    }
    Some(result)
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
    scan(pid, root, Some(&list)).unwrap_or_default()
}

pub fn valid_patch(pid: &str, root: &Path, value: &Value) -> bool {
    let Some(list) = parse(value) else {
        return false;
    };
    list.is_empty() || scan(pid, root, Some(&list)).is_some_and(|items| items.len() == list.len())
}

pub fn catalog(settings: &Value, pid: &str, root: &Path) -> Value {
    let saved = af_desk_db::settings::read_project_settings_entry(settings, pid)
        .and_then(|p| p.get("approvedSkills"))
        .and_then(parse)
        .unwrap_or_default();
    let candidates = scan(pid, root, None)
        .unwrap_or_default()
        .into_iter()
        .map(|item| {
            json!({
                "approval":item.approval,
                "description":item.skill.description.chars().take(512).collect::<String>(),
                "approved":saved.contains(&item.approval)
            })
        })
        .collect::<Vec<_>>();
    json!({"candidates":candidates,"saved":saved,"limit":MAX_APPROVALS})
}
