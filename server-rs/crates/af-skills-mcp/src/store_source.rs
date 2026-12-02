use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use af_skill_bundle::SkillBundleError;
use af_skill_bundle::store::channel::ChannelSignature;
use af_skill_bundle::store::frontmatter::{SkillFrontmatter, parse_skill_frontmatter};
use af_skill_bundle::store::paths::{validate_channel_name, validate_skill_name, validate_version};
use af_skill_bundle::store::signing::ReleaseEnvelope;
use af_skill_bundle::store::{ChannelState, ReleaseManifest, SKILL_MD, SkillStore};
use af_skill_bundle::tree::compute_desk_tree_v1;

use crate::catalog::{
    PublishedSkillEntry, PublishedSkillFile, RpcErr, SkillCatalog, canonical_skill_uri,
    native_skill_uri,
};

pub const LIST_PAGE_SIZE: usize = 50;
const NATIVE_URI_PREFIX: &str = "skill://desk/releases/";

/// Release-backed skill source whose channel pointer is re-read on every request.
#[derive(Debug, Clone)]
pub struct StoreSource {
    store: SkillStore,
    channel: String,
    only: Option<String>,
    page_size: usize,
    excluded: Arc<Mutex<BTreeMap<(String, String), String>>>,
}

/// One consistent view of a channel taken at the start of a request.
#[derive(Debug)]
pub struct StoreSnapshot<'a> {
    source: &'a StoreSource,
    state: ChannelState,
    signature: ChannelSignature,
}

/// A release that failed verification and was left out of a listing, with its machine-readable code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcludedRelease {
    pub release: String,
    pub code: String,
}

/// The verified active skills of a snapshot together with the releases that were left out.
#[derive(Debug, Default)]
pub struct ActiveSkills {
    pub skills: Vec<VerifiedSkill>,
    pub excluded: Vec<ExcludedRelease>,
}

/// A release whose files all matched `release.json` when the request read them.
#[derive(Debug, Clone)]
pub struct VerifiedSkill {
    pub name: String,
    pub version: String,
    pub manifest: Arc<ReleaseManifest>,
    pub frontmatter: SkillFrontmatter,
    pub skill_md: Vec<u8>,
    pub binary_paths: BTreeSet<String>,
    pub signature: Option<ReleaseEnvelope>,
}

impl VerifiedSkill {
    /// Returns the manifest paths with `SKILL.md` first and the rest in manifest order.
    pub fn ordered_paths(&self) -> Vec<&str> {
        let rest = self
            .manifest
            .files
            .iter()
            .map(|file| file.path.as_str())
            .filter(|path| *path != SKILL_MD);
        std::iter::once(SKILL_MD).chain(rest).collect()
    }

    /// Returns true when the file is served as base64 `blob` rather than `text`.
    pub fn is_binary(&self, rel_path: &str) -> bool {
        self.binary_paths.contains(rel_path)
    }

    /// Computes the canonical `sha256:<desk-tree-v1>` digest of this verified release matching `release.tree.sha256`.
    pub fn tree_digest(&self) -> String {
        let entries: Vec<(String, u64, String)> = self
            .manifest
            .files
            .iter()
            .map(|file| (file.path.clone(), file.size, file.sha256.clone()))
            .collect();
        format!("sha256:{}", compute_desk_tree_v1(&entries))
    }
}

/// Parsed pieces of a native `skill://desk/releases/<version>/<name>/<path>` URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeUri<'a> {
    pub version: &'a str,
    pub name: &'a str,
    pub rel_path: &'a str,
}

/// Splits a native release URI, returning `None` for anything that is not shaped like one.
pub fn parse_native_uri(uri: &str) -> Option<NativeUri<'_>> {
    let rest = uri.strip_prefix(NATIVE_URI_PREFIX)?;
    let (version, rest) = rest.split_once('/')?;
    let (name, rel_path) = rest.split_once('/')?;
    if rel_path.is_empty()
        || validate_version(version).is_err()
        || validate_skill_name(name).is_err()
    {
        return None;
    }
    Some(NativeUri {
        version,
        name,
        rel_path,
    })
}

/// Maps a store error to a JSON-RPC error: a path outside the release is `-32602`, everything else `-32603`.
pub fn rpc_error_from(err: &SkillBundleError) -> RpcErr {
    match err.code() {
        "unknown_file" => (-32602, err.to_string()),
        _ => (-32603, err.to_string()),
    }
}

impl StoreSource {
    /// Opens the store directory and binds the source to one channel.
    pub fn open(dir: &Path, channel: &str, only: Option<&str>) -> Result<Self, String> {
        validate_channel_name(channel).map_err(|e| e.to_string())?;
        let store = SkillStore::open(dir).map_err(|e| e.to_string())?;
        Ok(Self {
            store,
            channel: channel.to_string(),
            only: only.map(ToString::to_string),
            page_size: LIST_PAGE_SIZE,
            excluded: Arc::default(),
        })
    }

    /// Sets the number of entries per list page (minimum 1).
    pub fn with_page_size(mut self, page_size: usize) -> Self {
        self.page_size = page_size.max(1);
        self
    }

    /// Returns the number of entries per list page.
    pub fn page_size(&self) -> usize {
        self.page_size
    }

    fn note_verified(&self, name: &str, version: &str, outcome: Result<(), &SkillBundleError>) {
        let key = (name.to_string(), version.to_string());
        let Ok(mut excluded) = self.excluded.lock() else {
            return;
        };
        match outcome {
            Ok(()) => {
                excluded.remove(&key);
            }
            Err(err) => {
                let code = err.code().to_string();
                if excluded.insert(key, code.clone()).as_ref() != Some(&code) {
                    let _ = writeln!(
                        std::io::stderr(),
                        "release {name}@{version} excluded: {code}"
                    );
                }
            }
        }
    }

    /// Reads the channel pointer once and returns the snapshot every part of one request must use.
    pub fn snapshot(&self) -> Result<StoreSnapshot<'_>, RpcErr> {
        let view = self
            .store
            .read_channel_view(&self.channel)
            .map_err(|e| rpc_error_from(&e))?;
        Ok(StoreSnapshot {
            source: self,
            state: view.state,
            signature: view.signature,
        })
    }

    fn serves(&self, name: &str) -> bool {
        self.only.as_deref().is_none_or(|only| only == name)
    }
}

impl StoreSnapshot<'_> {
    /// Returns the channel revision this snapshot was read at.
    pub fn revision(&self) -> u64 {
        self.state.revision
    }

    /// Returns how the channel's stored signature pairs with the channel state of this snapshot.
    pub fn channel_signature(&self) -> &ChannelSignature {
        &self.signature
    }

    fn anchor(&self, name: &str, version: &str) -> Result<&str, SkillBundleError> {
        self.state
            .retained_entry(name, version)
            .map(|entry| entry.manifest_sha256.as_str())
            .ok_or_else(|| {
                SkillBundleError::rejected(
                    "unknown_release",
                    format!("{name}@{version} is not retained on this channel"),
                )
            })
    }

    fn load(&self, name: &str, version: &str) -> Result<VerifiedSkill, SkillBundleError> {
        let anchor = self.anchor(name, version)?;
        let release = self
            .source
            .store
            .verify_release_anchored(name, version, anchor)?;
        let text = std::str::from_utf8(&release.skill_md).map_err(|_| {
            SkillBundleError::rejected(
                "invalid_release",
                format!("{name}@{version} SKILL.md is not UTF-8"),
            )
        })?;
        let frontmatter = parse_skill_frontmatter(text)?;
        if frontmatter.name != name {
            return Err(SkillBundleError::rejected(
                "invalid_release",
                format!(
                    "{name}@{version} SKILL.md declares name '{}'",
                    frontmatter.name
                ),
            ));
        }
        let signature = self
            .source
            .store
            .read_release_signature(&release.manifest)?;
        Ok(VerifiedSkill {
            name: name.to_string(),
            version: version.to_string(),
            manifest: release.manifest,
            frontmatter,
            skill_md: release.skill_md,
            binary_paths: release.binary_paths,
            signature,
        })
    }

    /// Returns the verified active release of every skill in name order and the releases left out, with their codes.
    pub fn active_report(&self) -> ActiveSkills {
        let mut report = ActiveSkills::default();
        for (name, version) in self
            .state
            .active
            .iter()
            .filter(|(name, _)| self.source.serves(name))
        {
            let loaded = self.load(name, version);
            self.source
                .note_verified(name, version, loaded.as_ref().map(|_| ()));
            match loaded {
                Ok(skill) => report.skills.push(skill),
                Err(err) => report.excluded.push(ExcludedRelease {
                    release: format!("{name}@{version}"),
                    code: err.code().to_string(),
                }),
            }
        }
        report
    }

    /// Returns the active release of every skill in name order, leaving out any that fail verification.
    pub fn active_skills(&self) -> Vec<VerifiedSkill> {
        self.active_report().skills
    }

    /// Returns a verified release that was ever activated on the channel, whether or not it is current.
    pub fn retained_skill(&self, name: &str, version: &str) -> Result<VerifiedSkill, RpcErr> {
        self.ensure_retained(name, version)?;
        self.load(name, version).map_err(|e| rpc_error_from(&e))
    }

    /// Reads one verified file of a retained release.
    pub fn read_file(&self, uri: &NativeUri<'_>) -> Result<Vec<u8>, RpcErr> {
        self.ensure_retained(uri.name, uri.version)?;
        let store = &self.source.store;
        let anchor = self
            .anchor(uri.name, uri.version)
            .map_err(|e| rpc_error_from(&e))?;
        let manifest = store
            .anchored_manifest(uri.name, uri.version, anchor)
            .map_err(|e| rpc_error_from(&e))?;
        store
            .read_verified_file(&manifest, uri.rel_path)
            .map_err(|e| rpc_error_from(&e))
    }

    fn ensure_retained(&self, name: &str, version: &str) -> Result<(), RpcErr> {
        if self.source.serves(name) && self.state.is_revoked(name, version) {
            return Err((
                -32602,
                format!(
                    "Skill release {name}@{version} is revoked on this channel and is not served"
                ),
            ));
        }
        if self.source.serves(name) && self.state.is_retained(name, version) {
            return Ok(());
        }
        Err((
            -32602,
            format!(
                "Unknown skill release {name}@{version}: it is not retained on this channel (never published or pruned)"
            ),
        ))
    }

    /// Builds the legacy single-file catalog of the active releases for standard tools, prompts and URIs.
    pub fn legacy_catalog(&self) -> SkillCatalog {
        let entries = self
            .active_skills()
            .into_iter()
            .filter_map(legacy_entry)
            .collect();
        SkillCatalog::from_entries(entries, self.source.page_size)
    }
}

fn legacy_entry(skill: VerifiedSkill) -> Option<PublishedSkillEntry> {
    let tree_digest = skill.tree_digest();
    let raw_text = String::from_utf8(skill.skill_md).ok()?;
    let skill_md = skill.manifest.file(SKILL_MD)?;
    let uri = canonical_skill_uri(&skill.name, &skill.version);
    let native_uri = native_skill_uri(&skill.version, &skill.name);
    let digest = format!("sha256:{}", skill_md.sha256);
    let files = vec![PublishedSkillFile {
        rel_path: SKILL_MD.to_string(),
        uri: uri.clone(),
        native_uri: native_uri.clone(),
        mime_type: "text/markdown".to_string(),
        raw_text: raw_text.clone(),
        byte_len: skill_md.size,
        digest: digest.clone(),
    }];
    Some(PublishedSkillEntry {
        uri,
        native_uri,
        id: skill.name.clone(),
        version: skill.version,
        name: skill.name,
        description: skill.frontmatter.description,
        raw_text,
        byte_len: skill_md.size,
        tree_digest,
        digest,
        manifest: skill.frontmatter.fields,
        files,
    })
}
