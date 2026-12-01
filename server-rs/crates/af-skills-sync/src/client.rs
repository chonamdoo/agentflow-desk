use af_skill_bundle::store::paths::validate_rel_path;
use serde_json::{Value, json};

use crate::b64;
use crate::error::SyncError;
use crate::transport::McpTransport;

pub const META_PREFIX: &str = "com.agentflow.skills/";
const MAX_PAGES: usize = 64;
const MAX_LIST_RESTARTS: usize = 3;
pub const MIN_TTL_MS: u64 = 1_000;

fn meta_key(name: &str) -> String {
    format!("{META_PREFIX}{name}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceRef {
    pub uri: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct SkillEntry {
    pub uri: String,
    pub resources: Vec<ResourceRef>,
    pub release: Option<Value>,
}

impl SkillEntry {
    pub fn root_uri(&self) -> Result<&str, SyncError> {
        self.uri
            .strip_suffix("SKILL.md")
            .filter(|prefix| prefix.ends_with('/'))
            .ok_or_else(|| {
                SyncError::Protocol(format!("skill uri {} does not end in /SKILL.md", self.uri))
            })
    }

    pub fn identity(&self) -> Option<(String, String)> {
        let mut parts = self.uri.rsplit('/');
        let (file, name, version) = (parts.next()?, parts.next()?, parts.next()?);
        (file == "SKILL.md").then(|| (name.to_string(), version.to_string()))
    }

    pub fn rel_path<'a>(&self, resource: &'a ResourceRef) -> Result<&'a str, SyncError> {
        let rel = resource.uri.strip_prefix(self.root_uri()?).ok_or_else(|| {
            SyncError::Protocol(format!(
                "resource {} lies outside the skill {}",
                resource.uri, self.uri
            ))
        })?;
        validate_rel_path(rel).map_err(|err| SyncError::Protocol(err.to_string()))?;
        Ok(rel)
    }
}

#[derive(Debug, Clone)]
pub struct ListSnapshot {
    pub revision: u64,
    pub signature_status: String,
    pub channel: Option<Value>,
    pub skills: Vec<SkillEntry>,
    pub excluded: Vec<Value>,
    pub ttl_ms: u64,
}

fn parse_resource(value: &Value) -> Result<ResourceRef, SyncError> {
    let bad = |what: &str| SyncError::Protocol(format!("resource entry has {what}"));
    let uri = value["uri"].as_str().ok_or_else(|| bad("no uri"))?;
    let digest = value["digest"].as_str().ok_or_else(|| bad("no digest"))?;
    let sha256 = digest
        .strip_prefix("sha256:")
        .filter(|hex| af_skill_bundle::lock::is_lower_hex(hex, 64))
        .ok_or_else(|| bad("a digest that is not sha256:<64 hex>"))?;
    let size = value["size"].as_u64().ok_or_else(|| bad("no size"))?;
    Ok(ResourceRef {
        uri: uri.to_string(),
        sha256: sha256.to_string(),
        size,
    })
}

fn parse_skill(value: &Value) -> Result<SkillEntry, SyncError> {
    let uri = value["uri"]
        .as_str()
        .ok_or_else(|| SyncError::Protocol("skill entry has no uri".to_string()))?
        .to_string();
    let resources = value["resources"]
        .as_array()
        .ok_or_else(|| SyncError::Protocol(format!("skill {uri} has no resources")))?
        .iter()
        .map(parse_resource)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SkillEntry {
        uri,
        resources,
        release: value["_meta"].get(meta_key("release")).cloned(),
    })
}

fn require_complete(result: &Value) -> Result<(), SyncError> {
    if result["resultType"] == "complete" {
        return Ok(());
    }
    Err(SyncError::Protocol(
        "the reply is not a complete result".to_string(),
    ))
}

struct Page {
    revision: u64,
    signature_status: String,
    channel: Option<Value>,
    excluded: Vec<Value>,
    ttl_ms: u64,
    skills: Vec<SkillEntry>,
    next_cursor: Option<String>,
}

fn parse_page(result: &Value) -> Result<Page, SyncError> {
    require_complete(result)?;
    let meta = &result["_meta"];
    let revision = meta[meta_key("revision")]
        .as_u64()
        .ok_or_else(|| SyncError::Protocol("the list has no channel revision".to_string()))?;
    let skills = result["skills"]
        .as_array()
        .ok_or_else(|| SyncError::Protocol("the list has no skills array".to_string()))?
        .iter()
        .map(parse_skill)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Page {
        revision,
        signature_status: meta[meta_key("channelSignature")]
            .as_str()
            .unwrap_or("unsigned")
            .to_string(),
        channel: meta.get(meta_key("channel")).cloned(),
        excluded: meta[meta_key("excluded")]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        ttl_ms: result["ttlMs"].as_u64().unwrap_or(0).max(MIN_TTL_MS),
        skills,
        next_cursor: result["nextCursor"].as_str().map(str::to_string),
    })
}

fn read_pages(transport: &mut dyn McpTransport) -> Result<Option<ListSnapshot>, SyncError> {
    let mut snapshot: Option<ListSnapshot> = None;
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let params = match &cursor {
            Some(cursor) => json!({ "cursor": cursor }),
            None => json!({}),
        };
        let page = parse_page(&transport.call("skills/list", params, None)?)?;
        match snapshot.as_mut() {
            None => {
                snapshot = Some(ListSnapshot {
                    revision: page.revision,
                    signature_status: page.signature_status,
                    channel: page.channel,
                    skills: page.skills,
                    excluded: page.excluded,
                    ttl_ms: page.ttl_ms,
                })
            }
            Some(first) if first.revision != page.revision => return Ok(None),
            Some(first) => {
                first.skills.extend(page.skills);
                first.ttl_ms = first.ttl_ms.min(page.ttl_ms);
            }
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => return Ok(snapshot),
        }
    }
    Err(SyncError::Protocol(format!(
        "the list has more than {MAX_PAGES} pages"
    )))
}

pub fn list_all(transport: &mut dyn McpTransport) -> Result<ListSnapshot, SyncError> {
    for _ in 0..MAX_LIST_RESTARTS {
        if let Some(snapshot) = read_pages(transport)? {
            return Ok(snapshot);
        }
    }
    Err(SyncError::Protocol(
        "the channel revision kept changing while the list was read".to_string(),
    ))
}

pub struct FetchedSkill {
    pub entry: SkillEntry,
    pub revision: u64,
}

pub fn get_skill(transport: &mut dyn McpTransport, uri: &str) -> Result<FetchedSkill, SyncError> {
    let result = transport.call("skills/get", json!({ "uri": uri }), None)?;
    require_complete(&result)?;
    let revision = result["_meta"][meta_key("revision")]
        .as_u64()
        .ok_or_else(|| SyncError::Protocol("skills/get has no channel revision".to_string()))?;
    let entry = parse_skill(&result["skill"])?;
    if entry.uri != uri {
        return Err(SyncError::Protocol(format!(
            "skills/get answered {} for {uri}",
            entry.uri
        )));
    }
    Ok(FetchedSkill { entry, revision })
}

pub fn read_resource(transport: &mut dyn McpTransport, uri: &str) -> Result<Vec<u8>, SyncError> {
    let result = transport.call("resources/read", json!({ "uri": uri }), Some(uri))?;
    require_complete(&result)?;
    let contents = result["contents"]
        .as_array()
        .filter(|contents| contents.len() == 1)
        .ok_or_else(|| {
            SyncError::Protocol(format!("resources/read of {uri} has no single content"))
        })?;
    let content = &contents[0];
    if content["uri"] != uri {
        return Err(SyncError::Protocol(format!(
            "resources/read answered {} for {uri}",
            content["uri"]
        )));
    }
    if let Some(text) = content["text"].as_str() {
        return Ok(text.as_bytes().to_vec());
    }
    content["blob"]
        .as_str()
        .and_then(b64::decode)
        .ok_or_else(|| SyncError::Protocol(format!("{uri} has neither text nor a valid blob")))
}
