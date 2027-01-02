mod document;
mod office;

use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;

use serde_json::{Value, json};

use crate::chat_attachments::{
    MAX_SINGLE_ATTACHMENT_BYTES, SavedChatAttachment, open_regular_file_openat,
};
use crate::mcp_contract::{
    err_tool_call_result, ok_tool_call_result, validate_value_against_schema,
};
use crate::mcp_http::{LATEST_PROTOCOL_VERSION, PROTOCOL_VERSIONS};

pub const SUBCOMMAND: &str = "attachment-mcp";
pub const SERVER_NAME: &str = "afdesk_attachments";
pub const TOOL_READ_ATTACHMENT_FILE: &str = "read_attachment_file";
const REGISTERED_PATH_FLAG: &str = "--registered-path";
const ALLOW_FILE_FLAG: &str = "--allow-file";
const BOUNDARY_DENIED_MSG: &str = "path outside allowed attachments is rejected";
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
    registered_path: PathBuf,
    file_name: String,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentReadOutput {
    pub path: String,
    pub content: String,
    pub byte_len: usize,
    pub total_chars: usize,
    pub offset: usize,
    pub returned_chars: usize,
    pub truncated: bool,
    pub next_offset: Option<usize>,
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

pub(crate) fn stdio_host_path() -> Option<PathBuf> {
    STDIO_HOST
        .get()
        .cloned()
        .or_else(|| std::env::current_exe().ok())
}

pub fn codex_mcp_spec(attachments: &[SavedChatAttachment]) -> Option<AttachmentMcpSpec> {
    let allowed = collect_allowed_files(attachments);
    if allowed.is_empty() {
        return None;
    }
    let command = stdio_host_path()?;
    let mut args = Vec::with_capacity(1 + allowed.len() * 2);
    args.push(SUBCOMMAND.to_string());
    for entry in allowed {
        args.push(ALLOW_FILE_FLAG.to_string());
        args.push(entry.canonical_path.display().to_string());
        if entry.registered_path != entry.canonical_path {
            args.push(REGISTERED_PATH_FLAG.to_string());
            args.push(entry.registered_path.display().to_string());
        }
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
    let file = open_regular_file_openat(&canonical_path)
        .ok_or_else(|| "attachment file cannot be opened safely".to_string())?;
    let opened_meta = file
        .metadata()
        .map_err(|_| "attachment target cannot be inspected".to_string())?;
    if !opened_meta.file_type().is_file() {
        return Err("attachment target must be a regular file".to_string());
    }
    let file_name = canonical_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "attachment filename must be valid UTF-8".to_string())?
        .to_string();
    #[cfg(unix)]
    let (dev, ino) = {
        use std::os::unix::fs::MetadataExt;
        (opened_meta.dev(), opened_meta.ino())
    };
    Ok(AllowedAttachment {
        canonical_path,
        registered_path: path.to_path_buf(),
        file_name,
        #[cfg(unix)]
        dev,
        #[cfg(unix)]
        ino,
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
        let mut entry = validate_allowed_file(Path::new(raw))?;
        if args
            .get(i + 1)
            .is_some_and(|arg| arg == REGISTERED_PATH_FLAG)
        {
            i += 2;
            let path = args
                .get(i)
                .ok_or_else(|| format!("missing value for {REGISTERED_PATH_FLAG}"))?;
            let registered = validate_allowed_file(Path::new(path))?;
            if registered.canonical_path != entry.canonical_path {
                return Err(BOUNDARY_DENIED_MSG.to_string());
            }
            entry.registered_path = registered.registered_path;
        }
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

#[derive(Debug, PartialEq, Eq)]
enum ReadError {
    Boundary,
    Invalid,
    Unsupported,
    TooLarge,
    Limit,
    Parse,
}

impl ReadError {
    fn result(self, name: &str) -> Value {
        let (code, message) = match self {
            Self::Boundary => ("ATTACHMENT_BOUNDARY_DENIED", BOUNDARY_DENIED_MSG),
            Self::Invalid => ("ATTACHMENT_INVALID_ARGUMENTS", "invalid tool arguments"),
            Self::Unsupported => (
                "ATTACHMENT_UNSUPPORTED_FORMAT",
                "attachment format or decoder is unavailable",
            ),
            Self::TooLarge => (
                "ATTACHMENT_TOO_LARGE",
                "attachment exceeds maximum readable size",
            ),
            Self::Limit => (
                "ATTACHMENT_LIMIT_EXCEEDED",
                "attachment extraction exceeded a resource limit",
            ),
            Self::Parse => ("ATTACHMENT_PARSE_FAILED", "attachment could not be decoded"),
        };
        err_tool_call_result(name, code, message)
    }
}

fn decode(entry: &AllowedAttachment, bytes: Vec<u8>) -> Result<String, ReadError> {
    let ext = entry
        .canonical_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf"
            if !bytes[..bytes.len().min(1024)]
                .windows(5)
                .any(|window| window == b"%PDF-") =>
        {
            Err(ReadError::Parse)
        }
        "pdf" => document::extract(&bytes),
        "docx" | "xlsx" | "pptx" => office::extract(&ext, &bytes),
        _ if !ext.is_empty()
            && ext != "rtf"
            && crate::chat_attachments::infer_text_ext_from_name(&entry.file_name).is_none() =>
        {
            Err(ReadError::Unsupported)
        }
        _ if bytes.contains(&0) => Err(ReadError::Parse),
        _ => String::from_utf8(bytes).map_err(|_| ReadError::Parse),
    }
}

fn read_allowed_attachment(
    allowed: &[AllowedAttachment],
    requested: &str,
    offset: usize,
    limit: usize,
) -> Result<AttachmentReadOutput, ReadError> {
    let trimmed = requested.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(ReadError::Invalid);
    }
    let req_path = Path::new(trimmed);
    if req_path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(ReadError::Boundary);
    }

    let matched = if req_path.is_absolute() {
        allowed
            .iter()
            .find(|entry| entry.canonical_path == req_path || entry.registered_path == req_path)
            .ok_or(ReadError::Boundary)?
    } else {
        let mut components = req_path.components();
        let single_normal = matches!(
            (components.next(), components.next()),
            (Some(Component::Normal(_)), None)
        );
        if !single_normal || trimmed.contains('/') || trimmed.contains('\\') {
            return Err(ReadError::Boundary);
        }
        let matches: Vec<&AllowedAttachment> = allowed
            .iter()
            .filter(|entry| entry.file_name == trimmed)
            .collect();
        match matches.as_slice() {
            [only] => *only,
            [] => return Err(ReadError::Boundary),
            _ => return Err(ReadError::Invalid),
        }
    };

    if !fs::symlink_metadata(&matched.registered_path).is_ok_and(|meta| meta.is_file())
        || fs::canonicalize(&matched.registered_path).as_ref().ok() != Some(&matched.canonical_path)
    {
        return Err(ReadError::Boundary);
    }
    let file = open_regular_file_openat(&matched.canonical_path).ok_or(ReadError::Boundary)?;
    let opened_meta = file.metadata().map_err(|_| ReadError::Boundary)?;
    if !opened_meta.file_type().is_file() {
        return Err(ReadError::Boundary);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if opened_meta.dev() != matched.dev || opened_meta.ino() != matched.ino {
            return Err(ReadError::Boundary);
        }
    }
    let max_bytes = MAX_SINGLE_ATTACHMENT_BYTES as u64;
    if opened_meta.len() > max_bytes {
        return Err(ReadError::TooLarge);
    }

    let mut bytes = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ReadError::Parse)?;
    if bytes.len() as u64 > max_bytes {
        return Err(ReadError::TooLarge);
    }
    let byte_len = bytes.len();
    let text = decode(matched, bytes)?;
    let effective_limit = limit.clamp(1, MAX_RESPONSE_CHARS);
    let total_chars = text.chars().count();
    let clamped_offset = offset.min(total_chars);
    let end_char = clamped_offset
        .saturating_add(effective_limit)
        .min(total_chars);

    let mut byte_start = text.len();
    let mut byte_end = text.len();
    for (idx, (byte_pos, _)) in text.char_indices().enumerate() {
        if idx == clamped_offset {
            byte_start = byte_pos;
        }
        if idx == end_char {
            byte_end = byte_pos;
            break;
        }
    }
    if clamped_offset == total_chars {
        byte_start = text.len();
        byte_end = text.len();
    }
    let returned_chars = end_char - clamped_offset;
    let truncated = end_char < total_chars;
    let next_offset = truncated.then_some(end_char);

    Ok(AttachmentReadOutput {
        path: matched.canonical_path.display().to_string(),
        content: text[byte_start..byte_end].to_string(),
        byte_len,
        total_chars,
        offset: clamped_offset,
        returned_chars,
        truncated,
        next_offset,
    })
}

fn tool_descriptor() -> Value {
    json!({
        "name": TOOL_READ_ATTACHMENT_FILE,
        "description": "Read UTF-8 text or extract PDF, DOCX, XLSX or PPTX text from an attachment to the current turn. Only exact files listed under [Attached files] are readable; parent traversal, symlinks, and other files are denied. Use offset and limit (characters) to read large files in chunks.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Exact path or filename of an attached file from [Attached files]"
                },
                "offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Optional starting character offset (default 0)"
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_RESPONSE_CHARS,
                    "description": "Optional maximum characters to return (default and cap 200000)"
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

fn parse_paging_arg(args: &Value, key: &str, default: usize) -> Result<usize, ReadError> {
    let Some(val) = args.get(key) else {
        return Ok(default);
    };
    let raw = val.as_u64().ok_or(ReadError::Invalid)?;
    usize::try_from(raw).map_err(|_| ReadError::Invalid)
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
                    Ok(()) => (|| {
                        let requested = args["path"].as_str().unwrap_or_default();
                        let offset = parse_paging_arg(args, "offset", 0)?;
                        let limit = parse_paging_arg(args, "limit", MAX_RESPONSE_CHARS)?;
                        if limit == 0 || limit > MAX_RESPONSE_CHARS {
                            return Err(ReadError::Invalid);
                        }
                        read_allowed_attachment(allowed, requested, offset, limit)
                    })(),
                    Err(_) => Err(ReadError::Invalid),
                };
            match outcome {
                Ok(out) => ok_tool_call_result(
                    name,
                    json!({
                        "path": out.path,
                        "content": out.content,
                        "byteLen": out.byte_len,
                        "totalChars": out.total_chars,
                        "offset": out.offset,
                        "returnedChars": out.returned_chars,
                        "truncated": out.truncated,
                        "nextOffset": out.next_offset,
                    }),
                ),
                Err(err) => err.result(name),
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
        let missing = secret_dir.join("does-not-exist.txt");
        let link_to_secret = attach_dir.join("escape.txt");
        fs::write(&attached, "hello attachment").expect("write attached");
        fs::write(&sibling, "sibling private").expect("write sibling");
        fs::write(&secret, "top secret value").expect("write secret");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, &link_to_secret).expect("symlink");

        let allowed =
            parse_allow_file_args(&[ALLOW_FILE_FLAG.to_string(), attached.display().to_string()])
                .expect("parse allowed");

        let by_path = read_allowed_attachment(
            &allowed,
            &attached.display().to_string(),
            0,
            MAX_RESPONSE_CHARS,
        )
        .expect("read attached by path");
        assert_eq!(by_path.content, "hello attachment");
        assert!(!by_path.truncated);
        assert_eq!(by_path.next_offset, None);

        let by_name = read_allowed_attachment(&allowed, "doc.txt", 0, MAX_RESPONSE_CHARS)
            .expect("read attached by name");
        assert_eq!(by_name.content, "hello attachment");

        for blocked in [
            secret.display().to_string(),
            missing.display().to_string(),
            sibling.display().to_string(),
            format!("{}/../secret/key.txt", attach_dir.display()),
            "../secret/key.txt".to_string(),
            link_to_secret.display().to_string(),
        ] {
            let err = read_allowed_attachment(&allowed, &blocked, 0, MAX_RESPONSE_CHARS)
                .expect_err("must be rejected");
            assert_eq!(err, ReadError::Boundary, "uniform error for {blocked}");
        }

        #[cfg(unix)]
        assert!(
            parse_allow_file_args(&[
                ALLOW_FILE_FLAG.to_string(),
                link_to_secret.display().to_string(),
            ])
            .is_err()
        );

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

    #[cfg(unix)]
    #[test]
    fn rejects_swapped_inode_symlink_replacement_and_fifo_without_blocking() {
        let dir = TempDir::new("toctou");
        let attach_dir = dir.0.join("attach");
        let secret_dir = dir.0.join("secret");
        fs::create_dir_all(&attach_dir).expect("mkdir attach");
        fs::create_dir_all(&secret_dir).expect("mkdir secret");

        let attached = attach_dir.join("doc.txt");
        let secret = secret_dir.join("key.txt");
        fs::write(&attached, "original").expect("write attached");
        fs::write(&secret, "secret").expect("write secret");

        let allowed =
            parse_allow_file_args(&[ALLOW_FILE_FLAG.to_string(), attached.display().to_string()])
                .expect("parse allowed");

        fs::remove_file(&attached).expect("remove original");
        fs::write(&attached, "replaced inode").expect("write new file");
        let err_inode = read_allowed_attachment(&allowed, "doc.txt", 0, MAX_RESPONSE_CHARS)
            .expect_err("replaced inode must be rejected");
        assert_eq!(err_inode, ReadError::Boundary);

        fs::remove_file(&attached).expect("remove replaced");
        std::os::unix::fs::symlink(&secret, &attached).expect("symlink replace");
        let err_link = read_allowed_attachment(&allowed, "doc.txt", 0, MAX_RESPONSE_CHARS)
            .expect_err("symlink replacement must be rejected");
        assert_eq!(err_link, ReadError::Boundary);

        let fifo_path = attach_dir.join("pipe.txt");
        assert!(open_regular_file_openat(&fifo_path).is_none());
        let rc = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("mkfifo");
        assert!(rc.success());
        assert!(
            parse_allow_file_args(&[ALLOW_FILE_FLAG.to_string(), fifo_path.display().to_string(),])
                .is_err()
        );
        let err_fifo = read_allowed_attachment(
            &allowed,
            &fifo_path.display().to_string(),
            0,
            MAX_RESPONSE_CHARS,
        )
        .expect_err("fifo must be rejected without blocking");
        assert_eq!(err_fifo, ReadError::Boundary);
    }

    #[test]
    fn supports_offset_limit_paging_and_rejects_corrupt_documents() {
        let dir = TempDir::new("paging");
        let large_path = dir.0.join("large.txt");
        let large_text = "가".repeat(MAX_RESPONSE_CHARS + 25);
        fs::write(&large_path, &large_text).expect("write large");

        let pdf_path = dir.0.join("spec.pdf");
        fs::write(&pdf_path, b"not a PDF").expect("write pdf");

        let docx_path = dir.0.join("memo.docx");
        fs::write(&docx_path, b"PK\x03\x04\x14\x00\xff\xfe").expect("write docx");

        let allowed = parse_allow_file_args(&[
            ALLOW_FILE_FLAG.to_string(),
            large_path.display().to_string(),
            ALLOW_FILE_FLAG.to_string(),
            pdf_path.display().to_string(),
            ALLOW_FILE_FLAG.to_string(),
            docx_path.display().to_string(),
        ])
        .expect("parse allowed");

        let page1 =
            read_allowed_attachment(&allowed, "large.txt", 0, MAX_RESPONSE_CHARS).expect("page 1");
        assert_eq!(page1.total_chars, MAX_RESPONSE_CHARS + 25);
        assert_eq!(page1.returned_chars, MAX_RESPONSE_CHARS);
        assert!(page1.truncated);
        assert_eq!(page1.next_offset, Some(MAX_RESPONSE_CHARS));

        let page2 = read_allowed_attachment(
            &allowed,
            "large.txt",
            page1.next_offset.expect("next"),
            MAX_RESPONSE_CHARS,
        )
        .expect("page 2");
        assert_eq!(page2.returned_chars, 25);
        assert!(!page2.truncated);
        assert_eq!(page2.next_offset, None);
        assert_eq!(format!("{}{}", page1.content, page2.content), large_text);

        let pdf_err =
            read_allowed_attachment(&allowed, "spec.pdf", 0, 100).expect_err("corrupt pdf");
        assert_eq!(pdf_err, ReadError::Parse);

        let docx_err =
            read_allowed_attachment(&allowed, "memo.docx", 0, 100).expect_err("corrupt docx");
        assert_eq!(docx_err, ReadError::Parse);
    }
}
