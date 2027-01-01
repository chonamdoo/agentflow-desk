use af_redact::scan_secret_spans;
use serde_json::Value;

use super::live_progress::NormalizedItemStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileChangeKind {
    Add,
    Modify,
    Delete,
    Rename,
}

impl FileChangeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Modify => "modify",
            Self::Delete => "delete",
            Self::Rename => "rename",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub change: FileChangeKind,
    pub previous_path: Option<String>,
    pub diff: Option<String>,
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
}

impl FileChange {
    pub(super) fn new(path: String, change: FileChangeKind) -> Self {
        Self {
            path,
            change,
            previous_path: None,
            diff: None,
            additions: None,
            deletions: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolAction {
    Command {
        command: String,
        cwd: Option<String>,
        exit_code: Option<i64>,
    },
    FileEdit {
        changes: Vec<FileChange>,
    },
    FileRead {
        path: String,
        start_line: Option<u64>,
        end_line: Option<u64>,
    },
    Search {
        query: String,
        path: Option<String>,
    },
    Web {
        url: Option<String>,
        query: Option<String>,
    },
    Mcp {
        server: String,
        tool: String,
    },
    Browser {
        action: String,
        url: Option<String>,
    },
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedToolCall {
    pub call_id: String,
    pub parent_child_id: Option<String>,
    pub status: NormalizedItemStatus,
    pub tool_name: String,
    pub title: String,
    pub input: Option<Value>,
    pub output: Option<String>,
    pub error: Option<String>,
    pub duration_ms: Option<u64>,
    pub action: ToolAction,
}

impl NormalizedToolCall {
    pub(super) fn new(call_id: String, tool_name: &str, title: String, action: ToolAction) -> Self {
        Self {
            call_id,
            parent_child_id: None,
            status: NormalizedItemStatus::InProgress,
            tool_name: tool_name.to_string(),
            title,
            input: None,
            output: None,
            error: None,
            duration_ms: None,
            action,
        }
    }

    pub(super) fn end_with(&mut self, status: NormalizedItemStatus) {
        let exit_code = match &self.action {
            ToolAction::Command { exit_code, .. } => *exit_code,
            ToolAction::FileEdit { .. }
            | ToolAction::FileRead { .. }
            | ToolAction::Search { .. }
            | ToolAction::Web { .. }
            | ToolAction::Mcp { .. }
            | ToolAction::Browser { .. }
            | ToolAction::Other => None,
        };
        self.status = if status == NormalizedItemStatus::Completed
            && exit_code.is_some_and(|code| code != 0)
        {
            NormalizedItemStatus::Failed
        } else {
            status
        };
    }

    pub fn only_adds_output_to(&self, earlier: &Self) -> bool {
        self.status == NormalizedItemStatus::InProgress
            && self.status == earlier.status
            && self.tool_name == earlier.tool_name
            && self.title == earlier.title
            && self.input == earlier.input
            && self.error == earlier.error
            && self.action == earlier.action
    }
}

pub(super) fn is_shown_as_another_item(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "Agent"
            | "Task"
            | "TodoWrite"
            | "TaskCreate"
            | "TaskUpdate"
            | "TaskGet"
            | "TaskList"
            | "AskUserQuestion"
            | "ExitPlanMode"
    )
}

pub(super) fn text_at(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|key| value.get(*key).and_then(Value::as_str))
        .find(|text| !text.trim().is_empty())
        .map(str::to_string)
}

pub(super) fn number_at(value: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_i64))
}

pub(super) fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
}

pub(super) fn run_title(command: &str, tool_name: &str) -> String {
    if command.trim().is_empty() {
        tool_name.to_string()
    } else {
        format!("Run {}", command.trim_start())
    }
}

pub(super) fn edit_title(changes: &[FileChange]) -> String {
    match changes {
        [only] => format!("Edit {}", file_name(&only.path)),
        many => format!("Edit {} files", many.len()),
    }
}

pub(super) fn text_blocks(content: &Value) -> Option<String> {
    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => join_blocks(
            blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .filter(|text| !text.is_empty()),
        ),
        Value::Object(_) => content
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        Value::Null | Value::Bool(_) | Value::Number(_) => String::new(),
    };
    (!text.is_empty()).then_some(text)
}

pub(super) fn join_blocks<'a>(blocks: impl IntoIterator<Item = &'a str>) -> String {
    let mut joined = String::new();
    for block in blocks {
        if !joined.is_empty() && !splits_a_secret(&joined, block) {
            joined.push('\n');
        }
        joined.push_str(block);
    }
    joined
}

fn splits_a_secret(before: &str, after: &str) -> bool {
    let last_line = before.rsplit('\n').next().unwrap_or_default();
    let first_line = after.split('\n').next().unwrap_or_default();
    scan_secret_spans(&format!("{last_line}{first_line}"))
        .spans
        .iter()
        .any(|span| span.start < last_line.len() && span.end > last_line.len())
}

pub(super) fn server_tool(server: &str, tool: &str, input: &Value) -> (String, ToolAction) {
    let lower = server.to_ascii_lowercase();
    let drives_browser = ["browser", "playwright", "chrome", "puppeteer"]
        .iter()
        .any(|name| lower.contains(name));
    let action = if drives_browser {
        ToolAction::Browser {
            action: tool.to_string(),
            url: text_at(input, &["url"]),
        }
    } else {
        ToolAction::Mcp {
            server: server.to_string(),
            tool: tool.to_string(),
        }
    };
    (format!("{server}: {tool}"), action)
}

pub(super) fn split_server_tool(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("mcp__")?
        .split_once("__")
        .filter(|(server, tool)| !server.is_empty() && !tool.is_empty())
}

pub(super) fn describe_named_tool(name: &str, input: &Value) -> (String, ToolAction) {
    match name {
        "Bash" | "PowerShell" => {
            let command = text_at(input, &["command"]).unwrap_or_default();
            let title =
                text_at(input, &["description"]).unwrap_or_else(|| run_title(&command, name));
            (
                title,
                ToolAction::Command {
                    command,
                    cwd: None,
                    exit_code: None,
                },
            )
        }
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
            let changes: Vec<FileChange> = text_at(input, &["file_path", "notebook_path", "path"])
                .map(|path| FileChange::new(path, FileChangeKind::Modify))
                .into_iter()
                .collect();
            let title = match (changes.first(), name) {
                (None, _) => name.to_string(),
                (Some(change), "Write") => format!("Write {}", file_name(&change.path)),
                (Some(_), _) => edit_title(&changes),
            };
            (title, ToolAction::FileEdit { changes })
        }
        "Read" => {
            let path = text_at(input, &["file_path", "path"]).unwrap_or_default();
            let line = |key: &str| {
                input
                    .get(key)
                    .and_then(Value::as_u64)
                    .filter(|line| *line > 0)
            };
            let start_line = line("offset");
            let end_line = start_line
                .zip(line("limit"))
                .map(|(start, count)| start.saturating_add(count - 1));
            (
                format!("Read {}", file_name(&path)),
                ToolAction::FileRead {
                    path,
                    start_line,
                    end_line,
                },
            )
        }
        "Grep" | "Glob" => {
            let query = text_at(input, &["pattern"]).unwrap_or_default();
            (
                format!("{name} {query}"),
                ToolAction::Search {
                    query,
                    path: text_at(input, &["path"]),
                },
            )
        }
        "WebFetch" => {
            let url = text_at(input, &["url"]);
            (
                url.as_ref()
                    .map_or_else(|| name.to_string(), |url| format!("Fetch {url}")),
                ToolAction::Web { url, query: None },
            )
        }
        "WebSearch" => {
            let query = text_at(input, &["query"]);
            (
                query
                    .as_ref()
                    .map_or_else(|| name.to_string(), |query| format!("Search {query}")),
                ToolAction::Web { url: None, query },
            )
        }
        _ => match split_server_tool(name) {
            Some((server, tool)) => server_tool(server, tool, input),
            None => (name.to_string(), ToolAction::Other),
        },
    }
}

pub(super) fn named_tool_approval_kind(name: &str, input: &Value) -> &'static str {
    match describe_named_tool(name, input).1 {
        ToolAction::Command { .. } => "execute",
        ToolAction::FileEdit { .. } => "edit",
        ToolAction::FileRead { .. } => "read",
        ToolAction::Search { .. } => "search",
        ToolAction::Web { .. } => "fetch",
        ToolAction::Mcp { .. } | ToolAction::Browser { .. } | ToolAction::Other => "other",
    }
}

pub(super) fn without_shell_wrapper(command: &str) -> &str {
    let Some((shell, options)) = command.split_once(' ') else {
        return command;
    };
    if !matches!(
        shell.rsplit('/').next(),
        Some("sh" | "bash" | "zsh" | "dash")
    ) {
        return command;
    }
    let Some(script) = options
        .strip_prefix("-lc ")
        .or_else(|| options.strip_prefix("-c "))
        .map(str::trim)
    else {
        return command;
    };
    let quoted = |quote: char| script.strip_prefix(quote)?.strip_suffix(quote);
    if let Some(inner) = quoted('\'') {
        return if inner.contains('\'') { command } else { inner };
    }
    if let Some(inner) = quoted('"') {
        return if inner.contains(['"', '\\']) {
            command
        } else {
            inner
        };
    }
    if script.is_empty() || script.contains(|c: char| c.is_whitespace() || "'\"\\".contains(c)) {
        command
    } else {
        script
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_shell_wrapper_is_removed_only_when_the_script_is_unchanged() {
        for (command, expected) in [
            ("echo hello", "echo hello"),
            ("bash -lc 'echo hello'", "echo hello"),
            ("/bin/zsh -lc \"echo hello\"", "echo hello"),
            ("sh -c ls", "ls"),
            ("bash -lc 'echo '\\''x'\\'''", "bash -lc 'echo '\\''x'\\'''"),
            ("bash -lc \"echo \\\"x\\\"\"", "bash -lc \"echo \\\"x\\\"\""),
            ("bash -lc ls -la", "bash -lc ls -la"),
            ("bash script.sh", "bash script.sh"),
            ("bash", "bash"),
            ("bash -lc '", "bash -lc '"),
        ] {
            assert_eq!(without_shell_wrapper(command), expected);
        }
    }

    #[test]
    fn a_named_tool_gets_the_kind_its_name_and_input_describe() {
        let read = describe_named_tool(
            "Read",
            &json!({ "file_path": "/w/src/lib.rs", "offset": 5, "limit": 3 }),
        );
        assert_eq!(
            read,
            (
                "Read lib.rs".to_string(),
                ToolAction::FileRead {
                    path: "/w/src/lib.rs".to_string(),
                    start_line: Some(5),
                    end_line: Some(7),
                }
            )
        );
        assert_eq!(
            describe_named_tool("mcp__github__list_issues", &json!({})),
            (
                "github: list_issues".to_string(),
                ToolAction::Mcp {
                    server: "github".to_string(),
                    tool: "list_issues".to_string(),
                }
            )
        );
        assert_eq!(
            describe_named_tool(
                "mcp__playwright__navigate",
                &json!({ "url": "http://x.invalid" })
            )
            .1,
            ToolAction::Browser {
                action: "navigate".to_string(),
                url: Some("http://x.invalid".to_string()),
            }
        );
        assert_eq!(
            describe_named_tool("never_seen_before", &json!({ "a": 1 })),
            ("never_seen_before".to_string(), ToolAction::Other)
        );
        assert_eq!(
            describe_named_tool("Write", &json!({ "file_path": "/w/new.txt" })).0,
            "Write new.txt"
        );
        for (name, kind) in [
            ("Write", "edit"),
            ("Bash", "execute"),
            ("mcp__fs__write_file", "other"),
            ("never_seen_before", "other"),
        ] {
            assert_eq!(named_tool_approval_kind(name, &json!({})), kind);
        }
        assert_eq!(describe_named_tool("Edit", &json!({})).0, "Edit");
    }

    #[test]
    fn separate_blocks_keep_their_line_break_unless_it_would_split_a_secret() {
        let secret = ["gh", "p_", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6"].concat();
        let (first, second) = secret.split_at(14);
        assert_eq!(join_blocks(["one", "two\n", "three"]), "one\ntwo\n\nthree");
        assert_eq!(
            join_blocks([
                format!("before {first}").as_str(),
                format!("{second} after").as_str()
            ]),
            format!("before {secret} after")
        );
        assert_eq!(
            text_blocks(&json!([{ "text": "a" }, { "type": "image" }, { "text": "b" }])),
            Some("a\nb".to_string())
        );
    }

    #[test]
    fn a_nonzero_exit_code_turns_success_into_failure() {
        for (exit_code, ended, expected) in [
            (
                Some(0),
                NormalizedItemStatus::Completed,
                NormalizedItemStatus::Completed,
            ),
            (
                None,
                NormalizedItemStatus::Completed,
                NormalizedItemStatus::Completed,
            ),
            (
                Some(3),
                NormalizedItemStatus::Completed,
                NormalizedItemStatus::Failed,
            ),
            (
                Some(3),
                NormalizedItemStatus::Declined,
                NormalizedItemStatus::Declined,
            ),
        ] {
            let mut call = NormalizedToolCall::new(
                "call-1".to_string(),
                "shell",
                "Run x".to_string(),
                ToolAction::Command {
                    command: "x".to_string(),
                    cwd: None,
                    exit_code,
                },
            );
            call.end_with(ended);
            assert_eq!(call.status, expected);
        }
    }
}
