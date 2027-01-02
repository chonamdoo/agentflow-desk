//! The installation record `kit.json` schema 2 and the runtime-root layout
//! (packaging r1 §4.1·§4.3).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::fsutil;

pub const SCHEMA: u64 = 2;
/// `af providers --json`, the worker and cost records, and a managed start
/// without a model (design §8.4). It enables no provider.
pub const CODING_WORKERS: &str = "afdesk/10";
/// Custom `disposition: report` workflows with `findings` and `approval`
/// nodes (design §10.5 V10r·V11·V12, `chonamdoo/agentflow-desk#2874`).
pub const CUSTOM_REPORT_WORKFLOWS: &str = "afdesk/12";
pub const SELECTED_INPUT: &str = "selected-input/1";
pub const CURRENT_CAPABILITIES: &[&str] = &[
    "afdesk/1",
    "afdesk/2",
    "afdesk/3",
    "afdesk/4",
    "afdesk/5",
    CODING_WORKERS,
    CUSTOM_REPORT_WORKFLOWS,
    SELECTED_INPUT,
];

/// Paths of one repository's runtime root `<common>/agent-flow/`.
#[derive(Clone, Debug)]
pub struct Layout {
    pub leader: PathBuf,
    pub common: PathBuf,
}

impl Layout {
    pub fn new(leader: &Path, common: &Path) -> Layout {
        Layout {
            leader: leader.to_path_buf(),
            common: common.to_path_buf(),
        }
    }
    pub fn runtime(&self) -> PathBuf {
        self.common.join("agent-flow")
    }
    pub fn kit(&self) -> PathBuf {
        self.runtime().join("kit")
    }
    pub fn binary(&self) -> PathBuf {
        self.kit().join("bin").join("af")
    }
    pub fn kit_json(&self) -> PathBuf {
        self.kit().join("kit.json")
    }
    pub fn receipt(&self) -> PathBuf {
        self.kit().join("kit-assets.json")
    }
    pub fn journal(&self) -> PathBuf {
        self.kit().join("install.journal.json")
    }
    pub fn lock(&self) -> PathBuf {
        self.runtime().join("install.lock")
    }
    pub fn gitconfig(&self) -> PathBuf {
        self.runtime().join("gitconfig")
    }
    pub fn agent_flow(&self) -> PathBuf {
        self.leader.join(".agent-flow")
    }
    /// The v1 install record location (P8: refused).
    pub fn v1_kit_json(&self) -> PathBuf {
        self.agent_flow().join("kit.json")
    }
}

/// A validated kit.json (the required schema 2 fields are present and typed).
#[derive(Clone, Debug)]
pub struct KitRecord {
    pub value: Map<String, Value>,
}

fn obj<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a Map<String, Value>, String> {
    map.get(key)
        .and_then(Value::as_object)
        .ok_or_else(|| format!("`{key}` is missing or not an object"))
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    map.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("`{key}` is missing or not a string"))
}

fn digest(map: &Map<String, Value>, key: &str) -> Result<(), String> {
    let value = text(map, key)?;
    if value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        Ok(())
    } else {
        Err(format!("`{key}` is not a sha256 digest"))
    }
}

impl KitRecord {
    /// Parse and validate; any damage is an error (never read as absent).
    pub fn parse(bytes: &[u8]) -> Result<KitRecord, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
        let map = value.as_object().ok_or("not a JSON object")?.clone();
        match map.get("schema").and_then(Value::as_u64) {
            Some(SCHEMA) => {}
            Some(other) => return Err(format!("unsupported schema {other}")),
            None => return Err("`schema` is missing".to_owned()),
        }
        map.get("generation")
            .and_then(Value::as_u64)
            .filter(|g| *g >= 1)
            .ok_or("`generation` is missing")?;
        let kit = obj(&map, "kit")?;
        text(kit, "version")?;
        text(kit, "target")?;
        digest(kit, "artifact_digest")?;
        let root = obj(&map, "root")?;
        text(root, "leader")?;
        text(root, "common_dir")?;
        let binary = obj(&map, "binary")?;
        let path = text(binary, "path")?;
        if !Path::new(path).is_absolute() {
            return Err("`binary.path` is not absolute".to_owned());
        }
        digest(binary, "sha256")?;
        obj(&map, "hooks")?;
        obj(&map, "managed_hooks")?;
        obj(&map, "host_registrations")?;
        Ok(KitRecord { value: map })
    }

    pub fn generation(&self) -> u64 {
        self.value["generation"].as_u64().expect("validated")
    }
    /// Capabilities advertised in `kit.capabilities` (CONTRACTS.md §14).
    pub fn capabilities(&self) -> Vec<&str> {
        self.value
            .get("kit")
            .and_then(|k| k.get("capabilities"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }

    /// True when `kit.capabilities` contains `cap` (CONTRACTS.md §14).
    pub fn has_capability(&self, cap: &str) -> bool {
        self.capabilities().contains(&cap)
    }

    pub fn version(&self) -> &str {
        self.value["kit"]["version"].as_str().expect("validated")
    }
    /// The recorded leader when it is not where the installation is read
    /// from now: the repository moved or was renamed (§14.1 v2.10.15 R2).
    pub fn moved_from(&self, layout: &Layout) -> Option<PathBuf> {
        let recorded = PathBuf::from(self.value["root"]["leader"].as_str().expect("validated"));
        let same = |a: &Path, b: &Path| {
            a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
        };
        (!same(&recorded, &layout.leader)).then_some(recorded)
    }
    pub fn binary_path(&self) -> PathBuf {
        PathBuf::from(self.value["binary"]["path"].as_str().expect("validated"))
    }
    pub fn binary_sha256(&self) -> &str {
        self.value["binary"]["sha256"].as_str().expect("validated")
    }
    pub fn links(&self) -> Vec<PathBuf> {
        self.value["binary"]
            .get("links")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn str_at(&self, outer: &str, key: &str) -> Option<&str> {
        self.value.get(outer)?.get(key)?.as_str()
    }
    /// The pinned absolute path of host toolchain entry `name` (§13 (ii)).
    pub fn toolchain_path(&self, name: &str) -> Option<PathBuf> {
        let path = self
            .value
            .get("toolchain")?
            .get(name)?
            .get("path")?
            .as_str()?;
        Path::new(path).is_absolute().then(|| PathBuf::from(path))
    }
}

/// How the install state of a repository reads.
#[derive(Debug)]
pub enum Installed {
    Missing,
    Damaged(String),
    Present(KitRecord),
}

pub fn read(layout: &Layout) -> Installed {
    match fsutil::read_regular(&layout.kit_json()) {
        Ok(None) => Installed::Missing,
        Ok(Some(bytes)) => match KitRecord::parse(&bytes) {
            Ok(record) => Installed::Present(record),
            Err(e) => Installed::Damaged(format!("kit.json: {e}")),
        },
        Err(e) => Installed::Damaged(format!("kit.json: {e}")),
    }
}

/// `kit_origin.kind` from where the origin binary lives (packaging r1 §4.3).
pub fn origin_kind(path: &Path) -> &'static str {
    let text = path.to_string_lossy();
    if text.contains("/_npx/") {
        "ephemeral"
    } else if text.contains("/node_modules/") {
        "npm"
    } else if path
        .parent()
        .and_then(Path::parent)
        .is_some_and(|p| p.ends_with("share/agent-flow/versions"))
    {
        "installer"
    } else {
        "path"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_kinds() {
        assert_eq!(
            origin_kind(Path::new("/h/.local/share/agent-flow/versions/2.0.0/af")),
            "installer"
        );
        assert_eq!(origin_kind(Path::new("/h/.npm/_npx/x/af")), "ephemeral");
        assert_eq!(origin_kind(Path::new("/w/target/release/af")), "path");
    }

    #[test]
    fn damage_is_an_error() {
        assert!(KitRecord::parse(b"{").is_err());
        assert!(KitRecord::parse(b"{\"schema\": 1}").is_err());
        assert!(KitRecord::parse(b"{\"project_launcher_digest\": \"x\"}").is_err());
    }

    #[test]
    fn current_capabilities_include_afdesk_5() {
        for cap in [
            "afdesk/1",
            "afdesk/2",
            "afdesk/3",
            "afdesk/4",
            "afdesk/5",
            "afdesk/10",
            "afdesk/12",
            "selected-input/1",
        ] {
            assert!(CURRENT_CAPABILITIES.contains(&cap), "missing {cap}");
        }
    }
}
