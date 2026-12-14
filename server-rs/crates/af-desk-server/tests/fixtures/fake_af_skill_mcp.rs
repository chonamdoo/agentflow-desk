#![forbid(unsafe_code)]

use std::fs;
use std::io::{self, BufRead};
use std::process::ExitCode;

use af_skill_bundle::tree::sha256_lower_hex;
use af_skills_mcp::catalog::{PublishedSkillEntry, PublishedSkillFile, RpcErr, SkillCatalog};
use af_skills_mcp::mcp_standard::handle_tools_call;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    schema: Value,
    #[serde(default)]
    skills: Vec<Skill>,
}

#[derive(Deserialize)]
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
    description: String,
    #[serde(default)]
    mandatory: bool,
    #[serde(flatten)]
    pin: Pin,
    #[serde(default)]
    files: Vec<Companion>,
}

impl Skill {
    fn verify(self) -> Result<PublishedSkillEntry, String> {
        let name = self.name;
        let raw_text = self.pin.read(format!("sha mismatch for {name}"))?;
        let mut files = Vec::new();
        for Companion { rel, pin } in self.files {
            let text = pin.read(format!("companion sha mismatch for {name}/{rel}"))?;
            files.push(PublishedSkillFile {
                uri: format!("skill://{name}/{rel}"),
                native_uri: String::new(),
                mime_type: "text/plain".into(),
                raw_text: text,
                byte_len: pin.bytes,
                digest: pin.sha256,
                rel_path: rel,
            });
        }
        Ok(PublishedSkillEntry {
            uri: format!("skill://{name}"),
            native_uri: String::new(),
            id: name.clone(),
            name,
            version: String::new(),
            description: self.description,
            raw_text,
            byte_len: self.pin.bytes,
            tree_digest: self.pin.sha256.clone(),
            digest: self.pin.sha256,
            manifest: [("mandatory".into(), json!(self.mandatory))]
                .into_iter()
                .collect(),
            files,
        })
    }
}

fn respond(catalog: &SkillCatalog, request: &Value) -> Result<Value, RpcErr> {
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
                let items: Vec<_> = catalog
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
                let skill = params["arguments"]["name"]
                    .as_str()
                    .and_then(|n| catalog.get_by_uri(&format!("skill://{n}")))
                    .ok_or((-32602, "unknown skill".into()))?;
                Ok(json!({"content":[{"type":"text","text":skill.raw_text}],"sha256":skill.digest}))
            }
            Some("search_skills") => handle_tools_call(catalog, params),
            None => Err((-32602, "missing tool name".into())),
            _ => Err((-32601, "unknown tool".into())),
        },
        "resources/read" => {
            let uri = params["uri"].as_str().unwrap_or_default();
            let (name, rel) = uri
                .strip_prefix("skill://")
                .and_then(|p| p.split_once('/'))
                .ok_or((-32602, "bad uri".into()))?;
            let file = catalog
                .get_by_uri(&format!("skill://{name}"))
                .and_then(|s| s.files.iter().rev().find(|f| f.rel_path == rel))
                .ok_or((-32002, "resource not found".into()))?;
            Ok(json!({"contents":[{"uri":uri,"text":file.raw_text}]}))
        }
        _ => Err((-32601, "method not found".into())),
    }
}

fn invalid_pin(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

fn serve(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(path)?)?;
    if manifest.schema != json!(1) {
        invalid_pin("bad schema");
    }
    let entries = manifest
        .skills
        .into_iter()
        .map(Skill::verify)
        .collect::<Result<_, _>>()?;
    let catalog = SkillCatalog::from_entries(entries, 50);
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
        match respond(&catalog, &request) {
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
        if let Err(e) = serve(&args[3]) {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    } else {
        eprintln!("unsupported args");
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
