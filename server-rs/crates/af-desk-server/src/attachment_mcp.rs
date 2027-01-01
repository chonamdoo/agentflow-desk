use std::fs::{self, File};
use std::io::{self, BufRead, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;

use serde_json::{Value, json};

use crate::chat_attachments::{MAX_SINGLE_ATTACHMENT_BYTES, SavedChatAttachment};
use crate::mcp_contract::{
    err_tool_call_result, ok_tool_call_result, validate_value_against_schema,
};
use crate::mcp_http::{LATEST_PROTOCOL_VERSION, PROTOCOL_VERSIONS};

pub const SUBCOMMAND: &str = "attachment-mcp";
pub const SERVER_NAME: &str = "afdesk_attachments";
pub const TOOL_READ_ATTACHMENT_FILE: &str = "read_attachment_file";
const ALLOW_FILE_FLAG: &str = "--allow-file";
const MAX_REQUEST_LINE_BYTES: u64 = 1024 * 1024;
const MAX_RESPONSE_CHARS: usize = 200_000;

static STDIO_HOST: OnceLock<PathBuf> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentMcpSpec {
    pub server_name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub allowed_tool_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedAttachment {
    canonical_path: PathBuf,
    canonical_parent: PathBuf,
    file_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentReadOutput {
    pub path: String,
    pub content: String,
    pub byte_len: usize,
    pub truncated: bool,
}

pub fn stdio_entry() -> Option<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(SUBCOMMAND) {
        return Some(match run_stdio_from_args(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                let _ = writeln!(io::stderr(), "af-desk-server {SUBCOMMAND}: {err}");
                ExitCode::FAILURE
            }
        });
    }
    if let Ok(path) = std::env::current_exe() {
        let _ = STDIO_HOST.set(path);
    }
    None
}

pub fn codex_mcp_spec(attachments: &[SavedChatAttachment]) -> Option<AttachmentMcpSpec> {
    let allowed = collect_allowed_files(attachments);
    if allowed.is_empty() {
        return None;
    }
    let command = STDIO_HOST
        .get()
        .cloned()
        .or_else(|| std::env::current_exe().ok())?;
    let mut args = Vec::with_capacity(1 + allowed.len() * 2);
    args.push(SUBCOMMAND.to_string());
    for entry in allowed {
        args.push(ALLOW_FILE_FLAG.to_string());
        args.push(entry.canonical_path.display().to_string());
    }
    Some(AttachmentMcpSpec {
        server_name: SERVER_NAME.to_string(),
        command,
        args,
        allowed_tool_names: vec![TOOL_READ_ATTACHMENT_FILE.to_string()],
    })
}

fn collect_allowed_files(attachments: &[SavedChatAttachment]) -> Vec<AllowedAttachment> {
    let mut out = Vec::new();
    for att in attachments {
        if att.is_image {
            continue;
        }
        if let Ok(entry) = validate_allowed_file(&att.path)
            && !out
                .iter()
                .any(|existing: &AllowedAttachment| existing.canonical_path == entry.canonical_path)
        {
            out.push(entry);
        }
    }
    out
}

fn validate_allowed_file(path: &Path) -> Result<AllowedAttachment, String> {
    if !path.is_absolute() {
        return Err("attachment path must be absolute".to_string());
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|_| "attachment file cannot be inspected".to_string())?;
    if !meta.file_type().is_file() {
        return Err("attachment path must be a regular file".to_string());
    }
    let canonical_path =
        fs::canonicalize(path).map_err(|_| "attachment file cannot be resolved".to_string())?;
    let canonical_meta = fs::symlink_metadata(&canonical_path)
        .map_err(|_| "attachment target cannot be inspected".to_string())?;
    if !canonical_meta.file_type().is_file() {
        return Err("attachment target must be a regular file".to_string());
    }
    let canonical_parent = canonical_path
        .parent()
        .ok_or_else(|| "attachment file has no parent directory".to_string())?
        .to_path_buf();
    let file_name = canonical_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "attachment filename must be valid UTF-8".to_string())?
        .to_string();
    Ok(AllowedAttachment {
        canonical_path,
        canonical_parent,
        file_name,
    })
}

fn parse_allow_file_args(args: &[String]) -> Result<Vec<AllowedAttachment>, String> {
    let mut allowed = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] != ALLOW_FILE_FLAG {
            return Err(format!("unknown argument: {}", args[i]));
        }
        i += 1;
        let raw = args
            .get(i)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("missing value for {ALLOW_FILE_FLAG}"))?;
        let entry = validate_allowed_file(Path::new(raw))?;
        if !allowed
            .iter()
            .any(|existing: &AllowedAttachment| existing.canonical_path == entry.canonical_path)
        {
            allowed.push(entry);
        }
        i += 1;
    }
    if allowed.is_empty() {
        return Err(format!("at least one {ALLOW_FILE_FLAG} is required"));
    }
    Ok(allowed)
}

fn read_allowed_attachment(
    allowed: &[AllowedAttachment],
    requested: &str,
) -> Result<AttachmentReadOutput, String> {
    let trimmed = requested.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("invalid attachment path".to_string());
    }
    let req_path = Path::new(trimmed);
    if req_path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err("path outside allowed attachments is rejected".to_string());
    }

    let matched = if req_path.is_absolute() {
        let leaf_meta = fs::symlink_metadata(req_path)
            .map_err(|_| "requested file is not an allowed attachment".to_string())?;
        if !leaf_meta.file_type().is_file() {
            return Err("requested path must be a regular attached file".to_string());
        }
        let canonical_req = fs::canonicalize(req_path)
            .map_err(|_| "requested file is not an allowed attachment".to_string())?;
        allowed
            .iter()
            .find(|entry| entry.canonical_path == canonical_req)
            .ok_or_else(|| "path outside allowed attachments is rejected".to_string())?
    } else {
        let mut components = req_path.components();
        let single_normal = matches!(
            (components.next(), components.next()),
            (Some(Component::Normal(_)), None)
        );
        if !single_normal || trimmed.contains('/') || trimmed.contains('\\') {
            return Err("path outside allowed attachments is rejected".to_string());
        }
        let matches: Vec<&AllowedAttachment> = allowed
            .iter()
            .filter(|entry| entry.file_name == trimmed)
            .collect();
        match matches.as_slice() {
            [only] => *only,
            [] => return Err("requested attachment was not found".to_string()),
            _ => return Err("attachment filename is ambiguous; pass the full path".to_string()),
        }
    };

    let current_meta = fs::symlink_metadata(&matched.canonical_path)
        .map_err(|_| "attachment file is no longer accessible".to_string())?;
    if !current_meta.file_type().is_file() {
        return Err("attachment target is no longer a regular file".to_string());
    }
    let current_canonical = fs::canonicalize(&matched.canonical_path)
        .map_err(|_| "attachment file is no longer accessible".to_string())?;
    if current_canonical != matched.canonical_path
        || !current_canonical.starts_with(&matched.canonical_parent)
    {
        return Err("attachment path boundary check failed".to_string());
    }

    let file =
        File::open(&current_canonical).map_err(|_| "failed to open attachment file".to_string())?;
    let mut bytes = Vec::new();
    let max_bytes = MAX_SINGLE_ATTACHMENT_BYTES as u64;
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "failed to read attachment file".to_string())?;
    if bytes.len() as u64 > max_bytes {
        return Err("attachment exceeds maximum readable size".to_string());
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "attachment is not valid UTF-8 text".to_string())?;
    let mut end_byte = text.len();
    let mut truncated = false;
    for (count, (idx, _)) in text.char_indices().enumerate() {
        if count == MAX_RESPONSE_CHARS {
            end_byte = idx;
            truncated = true;
            break;
        }
    }
    Ok(AttachmentReadOutput {
        path: matched.canonical_path.display().to_string(),
        content: text[..end_byte].to_string(),
        byte_len: bytes.len(),
        truncated,
    })
}

fn tool_descriptor() -> Value {
    json!({
        "name": TOOL_READ_ATTACHMENT_FILE,
        "description": "Read the contents of a non-image file attached to the current turn. Only exact files listed under [Attached files] are readable; parent traversal, symlinks, and other files are denied.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Exact path or filename of an attached file from [Attached files]"
                }
            },
            "required": ["path"],
            "additionalProperties": false
        },
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

fn dispatch(allowed: &[AllowedAttachment], request: &Value) -> Option<Value> {
    let id = request.get("id")?;
    let params = &request["params"];
    let result = match request["method"].as_str() {
        Some("initialize") => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(LATEST_PROTOCOL_VERSION);
            json!({
                "protocolVersion": version,
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": { "tools": {} }
            })
        }
        Some("ping") => json!({}),
        Some("tools/list") => json!({ "tools": [tool_descriptor()] }),
        Some("tools/call") => {
            let name = params["name"].as_str().unwrap_or_default();
            if name != TOOL_READ_ATTACHMENT_FILE {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32602, "message": "Unknown attachment tool" }
                }));
            }
            let tool = tool_descriptor();
            let empty = json!({});
            let args = params.get("arguments").unwrap_or(&empty);
            let outcome =
                match validate_value_against_schema(&tool["inputSchema"], args, "arguments") {
                    Ok(()) => {
                        let requested = args["path"].as_str().unwrap_or_default();
                        read_allowed_attachment(allowed, requested)
                    }
                    Err(_) => Err("invalid tool arguments".to_string()),
                };
            match outcome {
                Ok(out) => ok_tool_call_result(
                    name,
                    json!({
                        "path": out.path,
                        "content": out.content,
                        "byteLen": out.byte_len,
                        "truncated": out.truncated,
                    }),
                ),
                Err(msg) => err_tool_call_result(name, "ATTACHMENT_BOUNDARY_DENIED", &msg),
            }
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": "Method not found" }
            }));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn run_stdio_from_args(args: &[String]) -> Result<(), String> {
    let allowed = parse_allow_file_args(args)?;
    serve_stdio(&allowed).map_err(|err| err.to_string())
}

fn serve_stdio(allowed: &[AllowedAttachment]) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = (&mut input)
            .take(MAX_REQUEST_LINE_BYTES)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(());
        }
        if line.last() != Some(&b'\n') {
            return Err(io::Error::other("invalid attachment MCP request frame"));
        }
        let reply = match serde_json::from_slice(&line) {
            Ok(request) => dispatch(allowed, &request),
            Err(_) => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": "Invalid JSON" }
            })),
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut output, &reply)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!("af-att-mcp-{label}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).expect("mkdir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn allows_exact_attached_file_and_blocks_outside_parent_sibling_and_symlink() {
        let dir = TempDir::new("boundary");
        let attach_dir = dir.0.join("attach");
        let secret_dir = dir.0.join("secret");
        fs::create_dir_all(&attach_dir).expect("mkdir attach");
        fs::create_dir_all(&secret_dir).expect("mkdir secret");

        let attached = attach_dir.join("doc.txt");
        let sibling = attach_dir.join("other.txt");
        let secret = secret_dir.join("key.txt");
        let link_to_secret = attach_dir.join("escape.txt");
        fs::write(&attached, "hello attachment").expect("write attached");
        fs::write(&sibling, "sibling private").expect("write sibling");
        fs::write(&secret, "top secret value").expect("write secret");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, &link_to_secret).expect("symlink");

        let allowed =
            parse_allow_file_args(&[ALLOW_FILE_FLAG.to_string(), attached.display().to_string()])
                .expect("parse allowed");

        let by_path = read_allowed_attachment(&allowed, &attached.display().to_string())
            .expect("read attached by path");
        assert_eq!(by_path.content, "hello attachment");
        assert!(!by_path.truncated);

        let by_name = read_allowed_attachment(&allowed, "doc.txt").expect("read attached by name");
        assert_eq!(by_name.content, "hello attachment");

        let err_secret = read_allowed_attachment(&allowed, &secret.display().to_string())
            .expect_err("secret must be rejected");
        assert!(err_secret.contains("rejected"));

        let err_sibling = read_allowed_attachment(&allowed, &sibling.display().to_string())
            .expect_err("sibling must be rejected");
        assert!(err_sibling.contains("rejected"));

        let traversal = format!("{}/../secret/key.txt", attach_dir.display());
        let err_traversal =
            read_allowed_attachment(&allowed, &traversal).expect_err("parent traversal rejected");
        assert!(err_traversal.contains("rejected"));

        let err_rel_traversal =
            read_allowed_attachment(&allowed, "../secret/key.txt").expect_err("rel traversal");
        assert!(err_rel_traversal.contains("rejected"));

        #[cfg(unix)]
        {
            let err_link = read_allowed_attachment(&allowed, &link_to_secret.display().to_string())
                .expect_err("symlink escape rejected");
            assert!(err_link.contains("regular") || err_link.contains("rejected"));
            assert!(
                parse_allow_file_args(&[
                    ALLOW_FILE_FLAG.to_string(),
                    link_to_secret.display().to_string(),
                ])
                .is_err()
            );
        }

        let reply = dispatch(
            &allowed,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": TOOL_READ_ATTACHMENT_FILE,
                    "arguments": { "path": secret.display().to_string() }
                }
            }),
        )
        .expect("reply");
        assert_eq!(reply["result"]["isError"], Value::Bool(true));
        let reply_text = reply.to_string();
        assert!(!reply_text.contains("top secret value"));
    }
}
