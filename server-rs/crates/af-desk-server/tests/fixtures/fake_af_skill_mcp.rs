#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead};
use std::process::ExitCode;

use af_skill_bundle::tree::sha256_lower_hex;
use af_skills_mcp::catalog::{
    PublishedSkillEntry, PublishedSkillFile, RpcErr, SkillCatalog, canonical_resource_uri,
    canonical_skill_uri, text_mime_type_for,
};
use af_skills_mcp::mcp_standard::{handle_resources_read, handle_tools_call, handle_tools_list};
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ServerMode {
    Af,
    DeskSkills,
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    schema: Value,
    #[serde(default)]
    skills: Vec<Skill>,
}

#[derive(Clone, Deserialize)]
struct Pin {
    path: String,
    bytes: u64,
    sha256: String,
}

impl Pin {
    fn read(&self, mismatch: String) -> Result<String, String> {
        let raw = fs::read(&self.path).map_err(|e| e.to_string())?;
        if self.bytes != raw.len() as u64 || self.sha256 != sha256_lower_hex(&raw) {
            invalid_pin(&mismatch);
        }
        String::from_utf8(raw).map_err(|e| e.to_string())
    }

    fn read_live(&self) -> Result<String, RpcErr> {
        let raw = fs::read(&self.path)
            .map_err(|_| (-32002, format!("resource unavailable: {}", self.path)))?;
        if self.bytes != raw.len() as u64 || self.sha256 != sha256_lower_hex(&raw) {
            return Err((-32002, "pinned resource digest mismatch".into()));
        }
        String::from_utf8(raw).map_err(|_| (-32002, "pinned resource is not valid utf-8".into()))
    }
}

#[derive(Deserialize)]
struct Companion {
    rel: String,
    #[serde(flatten)]
    pin: Pin,
}

#[derive(Deserialize)]
struct Skill {
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    mandatory: bool,
    #[serde(flatten)]
    pin: Pin,
    #[serde(default)]
    files: Vec<Companion>,
}

struct ServerState {
    mode: ServerMode,
    catalog: SkillCatalog,
    pins_by_key: BTreeMap<(String, String), Pin>,
    pins_by_uri: BTreeMap<String, Pin>,
}

impl Skill {
    fn verify(
        self,
        mode: ServerMode,
        pins_by_key: &mut BTreeMap<(String, String), Pin>,
        pins_by_uri: &mut BTreeMap<String, Pin>,
    ) -> Result<PublishedSkillEntry, String> {
        let name = self.name;
        let version = match mode {
            ServerMode::Af => self.version,
            ServerMode::DeskSkills => {
                if self.version.is_empty() {
                    "1.0.0".to_string()
                } else {
                    self.version
                }
            }
        };
        let raw_text = self.pin.read(format!("sha mismatch for {name}"))?;
        let skill_uri = match mode {
            ServerMode::Af => format!("skill://{name}"),
            ServerMode::DeskSkills => canonical_skill_uri(&name, &version),
        };
        pins_by_key.insert((name.clone(), "SKILL.md".into()), self.pin.clone());
        pins_by_uri.insert(skill_uri.clone(), self.pin.clone());

        let mut files = Vec::new();
        if mode == ServerMode::DeskSkills {
            files.push(PublishedSkillFile {
                uri: skill_uri.clone(),
                native_uri: String::new(),
                mime_type: text_mime_type_for("SKILL.md").into(),
                raw_text: raw_text.clone(),
                byte_len: self.pin.bytes,
                digest: format!("sha256:{}", self.pin.sha256),
                rel_path: "SKILL.md".into(),
            });
        }
        for Companion { rel, pin } in self.files {
            let text = pin.read(format!("companion sha mismatch for {name}/{rel}"))?;
            let file_uri = match mode {
                ServerMode::Af => format!("skill://{name}/{rel}"),
                ServerMode::DeskSkills => canonical_resource_uri(&name, &version, &rel),
            };
            pins_by_key.insert((name.clone(), rel.clone()), pin.clone());
            pins_by_uri.insert(file_uri.clone(), pin.clone());
            let file_digest = match mode {
                ServerMode::Af => pin.sha256,
                ServerMode::DeskSkills => format!("sha256:{}", pin.sha256),
            };
            files.push(PublishedSkillFile {
                uri: file_uri,
                native_uri: String::new(),
                mime_type: text_mime_type_for(&rel).into(),
                raw_text: text,
                byte_len: pin.bytes,
                digest: file_digest,
                rel_path: rel,
            });
        }
        let digest = match mode {
            ServerMode::Af => self.pin.sha256.clone(),
            ServerMode::DeskSkills => format!("sha256:{}", self.pin.sha256),
        };
        Ok(PublishedSkillEntry {
            uri: skill_uri,
            native_uri: String::new(),
            id: name.clone(),
            name,
            version,
            description: self.description,
            raw_text,
            byte_len: self.pin.bytes,
            tree_digest: self.pin.sha256,
            digest,
            manifest: [("mandatory".into(), json!(self.mandatory))]
                .into_iter()
                .collect(),
            files,
        })
    }
}

fn resolve_af_skill_key(params: &Value) -> Result<String, RpcErr> {
    let empty = Map::new();
    let args = match params.get("arguments") {
        None => &empty,
        Some(Value::Object(map)) => map,
        Some(_) => return Err((-32602, "arguments must be an object".into())),
    };
    for (key, value) in args {
        if !matches!(key.as_str(), "id" | "name") {
            return Err((-32602, format!("Unknown argument '{key}'")));
        }
        if !value.is_string() {
            return Err((-32602, format!("Argument '{key}' must be a string")));
        }
    }
    let id = args.get("id").and_then(Value::as_str);
    let name = args.get("name").and_then(Value::as_str);
    match (id, name) {
        (Some(skill_id), None) => Ok(skill_id.to_owned()),
        (None, Some(skill_name)) => Ok(skill_name.to_owned()),
        (Some(skill_id), Some(skill_name)) if skill_id == skill_name => Ok(skill_id.to_owned()),
        (Some(_), Some(_)) => Err((-32602, "conflicting 'id' and 'name' arguments".into())),
        (None, None) => Err((-32602, "missing 'id' or 'name' argument".into())),
    }
}

fn respond_af(state: &ServerState, request: &Value) -> Result<Value, RpcErr> {
    let params = &request["params"];
    match request["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let version = if params["protocolVersion"] == "2025-11-25" {
                "2025-11-25"
            } else {
                "2026-07-28"
            };
            Ok(
                json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"af-skill-mcp"}}),
            )
        }
        "tools/list" => Ok(
            json!({"tools":[{"name":"skills_list"},{"name":"skills_get"},{"name":"search_skills"}]}),
        ),
        "tools/call" => match params["name"].as_str() {
            Some("skills_list") => {
                let items: Vec<_> = state
                    .catalog
                    .entries()
                    .iter()
                    .map(|s| {
                        json!({
                            "name":s.name, "description":s.description, "sha256":s.digest,
                            "bytes":s.byte_len, "mandatory":s.manifest["mandatory"]
                        })
                    })
                    .collect();
                Ok(json!({"content":[{"type":"text","text":json!({"skills":items}).to_string()}]}))
            }
            Some("skills_get") => {
                let key = resolve_af_skill_key(params)?;
                let skill = state
                    .catalog
                    .get_by_uri(&format!("skill://{key}"))
                    .ok_or((-32602, "unknown skill".into()))?;
                let live_text = state
                    .pins_by_key
                    .get(&(key, "SKILL.md".into()))
                    .ok_or((-32002, "missing skill pin".into()))?
                    .read_live()?;
                Ok(json!({
                    "content":[{"type":"text","text":live_text}],
                    "sha256":skill.digest,
                    "isError":false
                }))
            }
            Some("search_skills") => handle_tools_call(&state.catalog, params),
            None => Err((-32602, "missing tool name".into())),
            _ => Err((-32601, "unknown tool".into())),
        },
        "resources/read" => {
            let uri = params["uri"].as_str().unwrap_or_default();
            let (name, rel) = uri
                .strip_prefix("skill://")
                .and_then(|p| p.split_once('/'))
                .ok_or((-32602, "bad uri".into()))?;
            let _ = state
                .catalog
                .get_by_uri(&format!("skill://{name}"))
                .and_then(|s| s.files.iter().rev().find(|f| f.rel_path == rel))
                .ok_or((-32002, "resource not found".into()))?;
            let live_text = state
                .pins_by_key
                .get(&(name.into(), rel.into()))
                .ok_or((-32002, "missing resource pin".into()))?
                .read_live()?;
            Ok(json!({"contents":[{"uri":uri,"text":live_text}]}))
        }
        _ => Err((-32601, "method not found".into())),
    }
}

fn respond_desk_skills(state: &ServerState, request: &Value) -> Result<Value, RpcErr> {
    let params = &request["params"];
    match request["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let version = if params["protocolVersion"] == "2025-11-25" {
                "2025-11-25"
            } else {
                "2026-07-28"
            };
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": {}, "resources": {} },
                "serverInfo": { "name": "desk-skills" }
            }))
        }
        "tools/list" => Ok(handle_tools_list()),
        "tools/call" => {
            let result = handle_tools_call(&state.catalog, params)?;
            if params["name"].as_str() == Some("skills_get")
                && let Some(skill_id) = result["structuredContent"]["skill"]["id"].as_str()
                && let Some(files) = result["structuredContent"]["skill"]["files"].as_array()
            {
                for file in files {
                    if let Some(rel) = file["relPath"].as_str() {
                        let pin = state
                            .pins_by_key
                            .get(&(skill_id.to_owned(), rel.to_owned()))
                            .ok_or((-32002, "missing file pin".into()))?;
                        let _ = pin.read_live()?;
                    }
                }
            }
            Ok(result)
        }
        "resources/read" => {
            let result = handle_resources_read(&state.catalog, params)?;
            let uri = params["uri"].as_str().unwrap_or_default();
            let pin = state
                .pins_by_uri
                .get(uri)
                .ok_or((-32002, "missing resource pin".into()))?;
            let _ = pin.read_live()?;
            Ok(result)
        }
        _ => Err((-32601, "method not found".into())),
    }
}

fn respond(state: &ServerState, request: &Value) -> Result<Value, RpcErr> {
    match state.mode {
        ServerMode::Af => respond_af(state, request),
        ServerMode::DeskSkills => respond_desk_skills(state, request),
    }
}

fn invalid_pin(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

fn serve(path: &str, mode: ServerMode) -> Result<(), Box<dyn std::error::Error>> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(path)?)?;
    if manifest.schema != json!(1) {
        invalid_pin("bad schema");
    }
    let mut pins_by_key = BTreeMap::new();
    let mut pins_by_uri = BTreeMap::new();
    let entries = manifest
        .skills
        .into_iter()
        .map(|skill| skill.verify(mode, &mut pins_by_key, &mut pins_by_uri))
        .collect::<Result<_, _>>()?;
    let state = ServerState {
        mode,
        catalog: SkillCatalog::from_entries(entries, 50),
        pins_by_key,
        pins_by_uri,
    };
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = serde_json::from_str(&line)?;
        if request.get("id").is_none() {
            continue;
        }
        let mut reply = json!({"jsonrpc":"2.0","id":request["id"]});
        match respond(&state, &request) {
            Ok(result) => reply["result"] = result,
            Err((code, message)) => reply["error"] = json!({"code":code,"message":message}),
        }
        println!("{reply}");
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["skill", "mcp", "--help"] {
        println!("Usage: af skill mcp (--run <uuidv7> | --worktree <id> | --pin-manifest <path>)");
    } else if args.len() == 4 && args[..3] == ["skill", "mcp", "--pin-manifest"] {
        if let Err(e) = serve(&args[3], ServerMode::Af) {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    } else if args.len() == 6
        && args[..3] == ["skill", "mcp", "--pin-manifest"]
        && args[4] == "--mode"
    {
        let mode = match args[5].as_str() {
            "af" => ServerMode::Af,
            "desk-skills" => ServerMode::DeskSkills,
            _ => {
                eprintln!("unsupported mode");
                return ExitCode::from(2);
            }
        };
        if let Err(e) = serve(&args[3], mode) {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    } else {
        eprintln!("unsupported args");
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
