use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    AgentConfigDiffResponse, AgentConfigFileContent, AgentConfigFileDescriptor, AgentHookItem,
    AgentMcpServerItem, AgentSkillItem, DeskClient, LoadedSessionAgentConfig,
    WriteAgentConfigFileRequest,
};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled,
    TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba,
    size,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::composer::{ComposerBuffer, CursorBlink, floor_char_boundary};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, card_surface, danger_pill_colors,
    is_primary_shortcut_modifier, neutral_chip, primary_action_style, radius, status_pill,
    well_surface,
};
use crate::ui_components::render_block_scroll_viewport;

actions!(desk_agent_config, [AgentConfigPaste, AgentConfigCopy]);

const NEW_FILE_ROOTS: [&str; 3] = ["claude", "codex", "project"];
const EDITOR_GUTTER_WIDTH_PX: f32 = 34.0;
const EDITOR_TEXT_PAD_X_PX: f32 = 10.0;
const EDITOR_TOP_PAD_PX: f32 = 10.0;
const EDITOR_LINE_HEIGHT_PX: f32 = 19.0;

/// Callback triggered when returning from `AgentConfigPane` to Settings.
pub type BackToSettingsCallback = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

/// Bundle of fetched agent configuration data applied into `AgentConfigPane`.
#[derive(Debug, Clone, Default)]
pub struct AgentConfigSnapshotData {
    pub files: Vec<AgentConfigFileDescriptor>,
    pub loaded_file: Option<AgentConfigFileContent>,
    pub mcp_servers: Vec<AgentMcpServerItem>,
    pub hooks: Vec<AgentHookItem>,
    pub skills: Vec<AgentSkillItem>,
    pub loaded_session: Option<LoadedSessionAgentConfig>,
}

struct SmallInputSpec {
    id: &'static str,
    key: AgentFieldKey,
    label: &'static str,
    placeholder: &'static str,
}

/// Primary navigation tabs inside `AgentConfigPane`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentConfigTab {
    #[default]
    Files,
    Mcp,
    Loaded,
    Hooks,
    Skills,
}

impl AgentConfigTab {
    pub const ALL: [Self; 5] = [
        Self::Files,
        Self::Mcp,
        Self::Loaded,
        Self::Hooks,
        Self::Skills,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Files => "메모리 · 파일",
            Self::Mcp => "MCP 서버",
            Self::Loaded => "세션 로드 구성",
            Self::Hooks => "훅",
            Self::Skills => "스킬",
        }
    }
}

/// Lightweight project reference passed from `DeskApp` snapshot state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentConfigProjectRef {
    pub id: String,
    pub name: String,
}

/// Lightweight session reference passed from `DeskApp` snapshot state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentConfigSessionRef {
    pub id: String,
    pub title: String,
    pub provider: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AgentFieldKey {
    FileEditor,
    NewFilePath,
    McpName,
    McpTarget,
    McpArgs,
    LoadedSessionId,
}

#[derive(Debug, Clone)]
struct EditorLineMetrics {
    byte_start: usize,
    clean_len: usize,
    shaped: gpui::ShapedLine,
}

struct EditorPrepaint {
    lines: Vec<gpui::ShapedLine>,
    line_numbers: Vec<gpui::ShapedLine>,
    caret_pos: Option<Point<Pixels>>,
}

/// Builds a `PUT /api/agent-config/mcp` JSON payload inserting or updating one server entry.
pub fn build_mcp_upsert_payload(
    existing: &BTreeMap<String, Value>,
    name: &str,
    transport: &str,
    target: &str,
    args_text: &str,
    enabled: bool,
) -> Result<Value, String> {
    let clean_name = name.trim();
    let clean_target = target.trim();
    if clean_name.is_empty() {
        return Err("MCP 서버 이름을 입력해 주세요.".to_string());
    }
    if clean_target.is_empty() {
        return Err(if transport == "http" {
            "MCP 서버 URL을 입력해 주세요.".to_string()
        } else {
            "MCP 실행 명령어를 입력해 주세요.".to_string()
        });
    }
    let mut map = existing.clone();
    let spec = if transport == "http" {
        json!({
            "type": "http",
            "url": clean_target,
            "enabled": enabled,
        })
    } else {
        let args: Vec<String> = args_text
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        json!({
            "type": "stdio",
            "command": clean_target,
            "args": args,
            "enabled": enabled,
        })
    };
    map.insert(clean_name.to_string(), spec);
    Ok(json!({ "servers": map }))
}

/// Builds a `PUT /api/agent-config/mcp` payload with a server entry removed.
pub fn build_mcp_remove_payload(existing: &BTreeMap<String, Value>, name: &str) -> Value {
    let mut map = existing.clone();
    map.remove(name);
    json!({ "servers": map })
}

/// Computes `(row, col_bytes)` inside newline-delimited `text` for a byte cursor offset.
pub fn line_col_for_offset(text: &str, offset: usize) -> (usize, usize) {
    let clamped = floor_char_boundary(text, offset);
    let prefix = &text[..clamped];
    let row = prefix.bytes().filter(|b| *b == b'\n').count();
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    (row, clamped - line_start)
}

/// Moves a byte cursor vertically by `delta` (`-1` or `1`) across newline-delimited text.
pub fn move_cursor_vertical(text: &str, offset: usize, delta: isize) -> usize {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.is_empty() {
        return 0;
    }
    let (row, col_bytes) = line_col_for_offset(text, offset);
    let target_row = (row as isize + delta).clamp(0, lines.len().saturating_sub(1) as isize) as usize;
    let mut start = 0usize;
    for line in &lines[..target_row] {
        start += line.len() + 1;
    }
    let clean_col = floor_char_boundary(lines[target_row], col_bytes);
    start + clean_col
}

/// Native GPUI pane for Agent Configuration (`CLAUDE.md`, `.mcp.json`, loaded session config, hooks, skills).
pub struct AgentConfigPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub active_tab: AgentConfigTab,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    runtime: Option<Arc<Runtime>>,
    on_back_to_settings: Option<BackToSettingsCallback>,
    projects: Vec<AgentConfigProjectRef>,
    sessions: Vec<AgentConfigSessionRef>,
    selected_project_id: Option<String>,
    files: Vec<AgentConfigFileDescriptor>,
    auto_memory_dir: Option<String>,
    selected_file: Option<(String, String)>,
    loaded_file: Option<AgentConfigFileContent>,
    file_draft: ComposerBuffer,
    file_diff: Option<AgentConfigDiffResponse>,
    new_file_open: bool,
    new_file_root_idx: usize,
    new_file_path: ComposerBuffer,
    confirm_delete_file: bool,
    mcp_servers: Vec<AgentMcpServerItem>,
    mcp_map: BTreeMap<String, Value>,
    mcp_form_open: bool,
    mcp_transport_http: bool,
    mcp_enabled: bool,
    mcp_name: ComposerBuffer,
    mcp_target: ComposerBuffer,
    mcp_args: ComposerBuffer,
    loaded_session_id: ComposerBuffer,
    loaded_session_config: Option<LoadedSessionAgentConfig>,
    hooks: Vec<AgentHookItem>,
    skills: Vec<AgentSkillItem>,
    loading: bool,
    busy: bool,
    error_message: Option<String>,
    status_banner: Option<String>,
    scroll: ScrollHandle,
    active_field: Option<AgentFieldKey>,
    cursor_blink: CursorBlink,
    caret_visible: bool,
    field_geometry: HashMap<AgentFieldKey, (Bounds<Pixels>, Pixels)>,
    editor_bounds: Option<Bounds<Pixels>>,
    editor_caret_pos: Option<Point<Pixels>>,
    editor_lines: Vec<EditorLineMetrics>,
    request_generation: u64,
}

impl Focusable for AgentConfigPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn seeded_buf(initial: &str) -> ComposerBuffer {
    let mut b = ComposerBuffer::new();
    b.replace_text_in_range(None, initial);
    b
}

impl AgentConfigPane {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            active_tab: AgentConfigTab::Files,
            client_slot: None,
            runtime: None,
            on_back_to_settings: None,
            projects: Vec::new(),
            sessions: Vec::new(),
            selected_project_id: None,
            files: Vec::new(),
            auto_memory_dir: None,
            selected_file: None,
            loaded_file: None,
            file_draft: ComposerBuffer::new(),
            file_diff: None,
            new_file_open: false,
            new_file_root_idx: 0,
            new_file_path: seeded_buf("rules/coding.md"),
            confirm_delete_file: false,
            mcp_servers: Vec::new(),
            mcp_map: BTreeMap::new(),
            mcp_form_open: false,
            mcp_transport_http: false,
            mcp_enabled: true,
            mcp_name: ComposerBuffer::new(),
            mcp_target: ComposerBuffer::new(),
            mcp_args: ComposerBuffer::new(),
            loaded_session_id: ComposerBuffer::new(),
            loaded_session_config: None,
            hooks: Vec::new(),
            skills: Vec::new(),
            loading: false,
            busy: false,
            error_message: None,
            status_banner: None,
            scroll: ScrollHandle::new(),
            active_field: None,
            cursor_blink: CursorBlink::default(),
            caret_visible: false,
            field_geometry: HashMap::new(),
            editor_bounds: None,
            editor_caret_pos: None,
            editor_lines: Vec::new(),
            request_generation: 0,
        }
    }

    pub fn set_on_back_to_settings(&mut self, cb: BackToSettingsCallback) {
        self.on_back_to_settings = Some(cb);
    }

    pub fn set_snapshot_data(&mut self, data: AgentConfigSnapshotData, cx: &mut Context<Self>) {
        self.files = data.files;
        if let Some(content) = data.loaded_file {
            self.selected_file = Some((content.root.clone(), content.path.clone()));
            self.file_draft = seeded_buf(&content.content);
            self.loaded_file = Some(content);
        }
        self.mcp_servers = data.mcp_servers;
        self.hooks = data.hooks;
        self.skills = data.skills;
        self.loaded_session_config = data.loaded_session;
        cx.notify();
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<Runtime>,
        cx: &mut Context<Self>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
        self.reload_all(cx);
    }

    pub fn sync_workspace_context(
        &mut self,
        projects: Vec<AgentConfigProjectRef>,
        sessions: Vec<AgentConfigSessionRef>,
        active_session_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.projects = projects;
        self.sessions = sessions;
        if self.loaded_session_id.text().trim().is_empty()
            && let Some(sid) = active_session_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| self.sessions.first().map(|s| s.id.as_str()))
        {
            self.loaded_session_id.replace_text_in_range(None, sid);
        }
        cx.notify();
    }

    fn current_client(&self) -> Result<DeskClient, String> {
        let slot = self
            .client_slot
            .as_ref()
            .ok_or_else(|| "서버 연결이 아직 초기화되지 않았습니다.".to_string())?;
        let guard = slot.lock().map_err(|_| "클라이언트 잠금 오류".to_string())?;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "실행 중인 AgentFlow 서버에 연결되어 있지 않습니다.".to_string())
    }

    fn spawn_backend_task<T, F, A>(
        &mut self,
        cx: &mut Context<Self>,
        work: F,
        apply: A,
    ) where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, String>> + Send + 'static,
        A: FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    {
        let Some(runtime) = self.runtime.clone() else {
            self.error_message = Some("백엔드 런타임이 준비되지 않았습니다.".to_string());
            cx.notify();
            return;
        };
        let (tx, rx) = async_channel::bounded::<Result<T, String>>(1);
        runtime.spawn(async move {
            let outcome = work.await;
            let _ = tx.send(outcome).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    apply(view, result, cx);
                });
            }
        })
        .detach();
    }

    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        let session_id = self.loaded_session_id.text().trim().to_string();
        self.loading = true;
        self.error_message = None;
        self.request_generation = self.request_generation.wrapping_add(1);
        let req_gen = self.request_generation;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                let pid_ref = project_id.as_deref();
                let (files_res, mcp_res, hooks_res, skills_res) = tokio::join!(
                    client.list_agent_config_files(pid_ref),
                    client.get_agent_config_mcp(pid_ref),
                    client.get_agent_config_hooks(pid_ref),
                    client.get_agent_config_skills(pid_ref),
                );
                let files = files_res.map_err(|e| e.to_string())?;
                let mcp = mcp_res.map_err(|e| e.to_string())?;
                let hooks = hooks_res.map_err(|e| e.to_string())?;
                let skills = skills_res.map_err(|e| e.to_string())?;
                let loaded_session = if session_id.is_empty() {
                    None
                } else {
                    client.get_session_loaded_agent_config(&session_id).await.ok()
                };
                Ok((files, mcp, hooks, skills, loaded_session))
            },
            move |view, result, cx| {
                if view.request_generation != req_gen {
                    return;
                }
                view.loading = false;
                match result {
                    Ok((files_resp, mcp_resp, hooks_resp, skills_resp, loaded_session)) => {
                        let servers = mcp_resp.normalized_servers();
                        let mcp_map = mcp_resp.as_server_map();
                        view.set_snapshot_data(
                            AgentConfigSnapshotData {
                                files: files_resp.files,
                                loaded_file: None,
                                mcp_servers: servers,
                                hooks: hooks_resp.all_hooks(),
                                skills: skills_resp.all_skills(),
                                loaded_session,
                            },
                            cx,
                        );
                        view.auto_memory_dir = files_resp.auto_memory_dir;
                        view.mcp_map = mcp_map;
                        if view.selected_file.is_none()
                            && let Some(first) = view
                                .files
                                .iter()
                                .find(|f| f.exists)
                                .or_else(|| view.files.first())
                        {
                            let root = first.root.clone();
                            let path = first.path.clone();
                            view.open_file(root, path, cx);
                        }
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn open_file(&mut self, root: String, path: String, cx: &mut Context<Self>) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.selected_file = Some((root.clone(), path.clone()));
        self.confirm_delete_file = false;
        self.file_diff = None;
        self.error_message = None;
        let project_id = self.selected_project_id.clone();
        let req_root = root.clone();
        let req_path = path.clone();
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .get_agent_config_file(&root, &path, project_id.as_deref())
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                if view.selected_file.as_ref() != Some(&(req_root, req_path)) {
                    return;
                }
                match result {
                    Ok(content) => {
                        view.file_draft = seeded_buf(&content.content);
                        view.loaded_file = Some(content);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn save_current_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((root, path)) = self.selected_file.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let req = WriteAgentConfigFileRequest {
            root: root.clone(),
            path: path.clone(),
            content: self.file_draft.text().to_string(),
            project_id: self.selected_project_id.clone(),
            expected_sha256: self.loaded_file.as_ref().map(|f| f.sha256.clone()),
        };
        self.busy = true;
        self.error_message = None;
        self.status_banner = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .put_agent_config_file(&req)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.file_diff = None;
                        view.status_banner =
                            Some(format!("{path} 저장 완료 (sha256: {})", &resp.sha256.chars().take(8).collect::<String>()));
                        view.open_file(root, path, cx);
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn preview_current_file_diff(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((root, path)) = self.selected_file.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        let body = json!({
            "root": root,
            "path": path,
            "content": self.file_draft.text(),
            "projectId": project_id,
        });
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                let post_res = client
                    .post_agent_config_diff(project_id.as_deref(), &body)
                    .await;
                match post_res {
                    Ok(d) => Ok(d),
                    Err(_) => client
                        .get_agent_config_diff(project_id.as_deref())
                        .await
                        .map_err(|e| e.to_string()),
                }
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(diff_resp) => {
                        view.file_diff = Some(diff_resp);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn create_new_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let root = NEW_FILE_ROOTS[self.new_file_root_idx % NEW_FILE_ROOTS.len()].to_string();
        let path = self.new_file_path.text().trim().to_string();
        if path.is_empty() {
            self.error_message = Some("새 구성 파일 경로를 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        if root == "project" && self.selected_project_id.is_none() {
            self.error_message =
                Some("project 루트에 파일을 만들려면 상단에서 프로젝트를 선택해 주세요.".to_string());
            cx.notify();
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let req = WriteAgentConfigFileRequest {
            root: root.clone(),
            path: path.clone(),
            content: format!("# {path}\n\n"),
            project_id: self.selected_project_id.clone(),
            expected_sha256: None,
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .post_agent_config_file(&req)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(_) => {
                        view.new_file_open = false;
                        view.status_banner = Some(format!("새 파일 생성 완료: {root}/{path}"));
                        view.open_file(root, path, cx);
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn delete_current_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((root, path)) = self.selected_file.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        let path_req = path.clone();
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .delete_agent_config_file(&root, &path_req, project_id.as_deref())
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.busy = false;
                view.confirm_delete_file = false;
                match result {
                    Ok(_) => {
                        view.status_banner = Some(format!("{path} 파일을 삭제했습니다."));
                        view.selected_file = None;
                        view.loaded_file = None;
                        view.file_draft.clear();
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn save_mcp_server(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let transport = if self.mcp_transport_http {
            "http"
        } else {
            "stdio"
        };
        let body = match build_mcp_upsert_payload(
            &self.mcp_map,
            self.mcp_name.text(),
            transport,
            self.mcp_target.text(),
            self.mcp_args.text(),
            self.mcp_enabled,
        ) {
            Ok(v) => v,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .put_agent_config_mcp(project_id.as_deref(), &body)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.mcp_servers = resp.normalized_servers();
                        view.mcp_map = resp.as_server_map();
                        view.mcp_form_open = false;
                        view.mcp_name.clear();
                        view.mcp_target.clear();
                        view.mcp_args.clear();
                        view.status_banner = Some("MCP 서버 구성을 저장했습니다.".to_string());
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn delete_mcp_server(&mut self, name: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let body = build_mcp_remove_payload(&self.mcp_map, &name);
        let project_id = self.selected_project_id.clone();
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .put_agent_config_mcp(project_id.as_deref(), &body)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.mcp_servers = resp.normalized_servers();
                        view.mcp_map = resp.as_server_map();
                        view.status_banner = Some(format!("MCP 서버 {name}을(를) 제거했습니다."));
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn reset_all_mcp(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .delete_agent_config_mcp(project_id.as_deref())
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(_) => {
                        view.mcp_servers.clear();
                        view.mcp_map.clear();
                        view.status_banner = Some("MCP 구성 파일을 초기화했습니다.".to_string());
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn load_session_config(&mut self, session_id: String, cx: &mut Context<Self>) {
        let sid = session_id.trim().to_string();
        if sid.is_empty() {
            self.error_message = Some("조회할 세션 ID를 입력하거나 선택해 주세요.".to_string());
            cx.notify();
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.loaded_session_id = seeded_buf(&sid);
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .get_session_loaded_agent_config(&sid)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(cfg) => {
                        view.loaded_session_config = Some(cfg);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn active_composer(&self) -> Option<&ComposerBuffer> {
        match self.active_field? {
            AgentFieldKey::FileEditor => Some(&self.file_draft),
            AgentFieldKey::NewFilePath => Some(&self.new_file_path),
            AgentFieldKey::McpName => Some(&self.mcp_name),
            AgentFieldKey::McpTarget => Some(&self.mcp_target),
            AgentFieldKey::McpArgs => Some(&self.mcp_args),
            AgentFieldKey::LoadedSessionId => Some(&self.loaded_session_id),
        }
    }

    fn active_composer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        match self.active_field? {
            AgentFieldKey::FileEditor => Some(&mut self.file_draft),
            AgentFieldKey::NewFilePath => Some(&mut self.new_file_path),
            AgentFieldKey::McpName => Some(&mut self.mcp_name),
            AgentFieldKey::McpTarget => Some(&mut self.mcp_target),
            AgentFieldKey::McpArgs => Some(&mut self.mcp_args),
            AgentFieldKey::LoadedSessionId => Some(&mut self.loaded_session_id),
        }
    }

    fn focus_field(
        &mut self,
        key: AgentFieldKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_field = Some(key);
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn on_paste(
        &mut self,
        _: &AgentConfigPaste,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let is_multiline = self.active_field == Some(AgentFieldKey::FileEditor);
        let clean = if is_multiline {
            text.replace("\r\n", "\n")
        } else {
            text.replace(['\r', '\n'], " ")
        };
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_text_in_range(None, &clean);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_copy(
        &mut self,
        _: &AgentConfigCopy,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(buf) = self.active_composer() else {
            return;
        };
        let sel = buf.selected_range();
        let text = if sel.is_empty() {
            buf.text().to_string()
        } else {
            buf.text()[sel].to_string()
        };
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_field else {
            return;
        };
        if is_primary_shortcut_modifier(&event.keystroke.modifiers) {
            match event.keystroke.key.as_str() {
                "s" | "S" if active == AgentFieldKey::FileEditor => {
                    self.save_current_file(cx);
                    cx.stop_propagation();
                    return;
                }
                "a" | "A" => {
                    if let Some(buf) = self.active_composer_mut() {
                        buf.select_all();
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                "v" | "V" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let clean = if active == AgentFieldKey::FileEditor {
                            text.replace("\r\n", "\n")
                        } else {
                            text.replace(['\r', '\n'], " ")
                        };
                        if let Some(buf) = self.active_composer_mut() {
                            buf.replace_text_in_range(None, &clean);
                            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                "c" | "C" => {
                    if let Some(buf) = self.active_composer() {
                        let sel = buf.selected_range();
                        let copied = if sel.is_empty() {
                            buf.text().to_string()
                        } else {
                            buf.text()[sel].to_string()
                        };
                        if !copied.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied));
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        let handled = match event.keystroke.key.as_str() {
            "enter" if active == AgentFieldKey::FileEditor => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.insert_newline();
                    true
                } else {
                    false
                }
            }
            "up" if active == AgentFieldKey::FileEditor => {
                if let Some(buf) = self.active_composer_mut() {
                    let next = move_cursor_vertical(buf.text(), buf.selected_range().end, -1);
                    buf.set_cursor_utf8(next);
                    true
                } else {
                    false
                }
            }
            "down" if active == AgentFieldKey::FileEditor => {
                if let Some(buf) = self.active_composer_mut() {
                    let next = move_cursor_vertical(buf.text(), buf.selected_range().end, 1);
                    buf.set_cursor_utf8(next);
                    true
                } else {
                    false
                }
            }
            "backspace" => self
                .active_composer_mut()
                .is_some_and(ComposerBuffer::backspace),
            "delete" => self
                .active_composer_mut()
                .is_some_and(ComposerBuffer::delete),
            "left" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_left();
                    true
                } else {
                    false
                }
            }
            "right" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_right();
                    true
                } else {
                    false
                }
            }
            "home" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_home();
                    true
                } else {
                    false
                }
            }
            "end" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_end();
                    true
                } else {
                    false
                }
            }
            "escape" => {
                self.active_field = None;
                true
            }
            _ => false,
        };
        if handled {
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn render_small_input(
        &self,
        spec: SmallInputSpec,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let SmallInputSpec {
            id,
            key,
            label,
            placeholder,
        } = spec;
        let is_active = self.active_field == Some(key);
        let is_focused = self.focus_handle.is_focused(window);
        let buf = match key {
            AgentFieldKey::FileEditor => &self.file_draft,
            AgentFieldKey::NewFilePath => &self.new_file_path,
            AgentFieldKey::McpName => &self.mcp_name,
            AgentFieldKey::McpTarget => &self.mcp_target,
            AgentFieldKey::McpArgs => &self.mcp_args,
            AgentFieldKey::LoadedSessionId => &self.loaded_session_id,
        };
        div()
            .flex_1()
            .min_w(px(180.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg3))
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .w_full()
                    .min_w_0()
                    .h(px(34.0))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(if is_active {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.focus_field(key, window, cx);
                        }),
                    )
                    .child(AgentSingleLineInputHook {
                        view: cx.entity(),
                        key,
                        palette,
                        placeholder,
                        text: buf.text().to_string(),
                        selected: buf.selected_range(),
                        marked: buf.marked_range(),
                        is_active,
                        focused: is_focused && self.caret_visible,
                    }),
            )
    }

    fn render_files_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let dirty = self
            .loaded_file
            .as_ref()
            .is_some_and(|f| f.content != self.file_draft.text());
        let exists = self.loaded_file.as_ref().is_some_and(|f| f.exists);
        let new_root = NEW_FILE_ROOTS[self.new_file_root_idx % NEW_FILE_ROOTS.len()];

        let mut root = div().w_full().max_w(px(920.0)).flex().flex_col().gap(px(12.0));

        if self.new_file_open {
            root = root.child(
                card_surface(palette)
                    .w_full()
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("새 에이전트 구성 파일 만들기"),
                            )
                            .child(render_action_chip(
                                "agent-new-file-root",
                                &format!("루트: {new_root}"),
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.new_file_root_idx =
                                        (this.new_file_root_idx + 1) % NEW_FILE_ROOTS.len();
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .gap(px(10.0))
                            .child(self.render_small_input(
                                SmallInputSpec {
                                    id: "agent-new-file-path",
                                    key: AgentFieldKey::NewFilePath,
                                    label: "상대 경로 (예: rules/coding.md, CLAUDE.md, AGENTS.md)",
                                    placeholder: "rules/coding.md",
                                },
                                palette,
                                window,
                                cx,
                            ))
                            .child(render_action_chip(
                                "agent-new-file-cancel",
                                "취소",
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.new_file_open = false;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("agent-new-file-submit")
                                    .px(px(12.0))
                                    .py(px(7.0))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.create_new_file(cx);
                                            },
                                        ))
                                    })
                                    .child("생성"),
                            ),
                    ),
            );
        }

        let mut list_col = div()
            .w(px(230.0))
            .min_w(px(210.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg2))
                            .child(format!("구성 파일 ({})", self.files.len())),
                    )
                    .child(render_action_chip(
                        "agent-open-new-file",
                        "+ 새 파일",
                        !self.busy,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.new_file_open = !this.new_file_open;
                            cx.notify();
                        }),
                    )),
            );

        if self.files.is_empty() {
            list_col = list_col.child(
                well_surface(palette)
                    .w_full()
                    .p(px(10.0))
                    .text_size(px(11.5))
                    .text_color(rgb(palette.fg3))
                    .child("감지된 구성 파일이 없습니다."),
            );
        } else {
            for (ix, file) in self.files.iter().enumerate() {
                let selected = self
                    .selected_file
                    .as_ref()
                    .is_some_and(|(r, p)| r == &file.root && p == &file.path);
                let r = file.root.clone();
                let p = file.path.clone();
                list_col = list_col.child(
                    div()
                        .id(("agent-file-row", ix))
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(radius::MD))
                        .bg(if selected {
                            rgb(palette.s2)
                        } else {
                            rgb(palette.sunk)
                        })
                        .border_1()
                        .border_color(if selected {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_file(r.clone(), p.clone(), cx);
                        }))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if file.exists {
                                            rgb(palette.fg)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .child(file.display_title().to_string()),
                                )
                                .child(status_pill(
                                    palette,
                                    if file.exists { "✓" } else { "+" },
                                    if file.exists { "있음" } else { "미생성" },
                                    if file.exists {
                                        StatusTone::Done
                                    } else {
                                        StatusTone::Idle
                                    },
                                )),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(10.5))
                                .text_color(rgb(palette.fg4))
                                .child(format!(
                                    "{} · {}",
                                    file.resolved_provider(),
                                    file.resolved_scope()
                                )),
                        ),
                );
            }
        }

        if let Some(dir) = self.auto_memory_dir.as_deref() {
            list_col = list_col.child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(10.5))
                    .text_color(rgb(palette.fg4))
                    .child(format!("자동 메모리: {dir}")),
            );
        }

        let mut editor_col = card_surface(palette)
            .flex_1()
            .min_w(px(310.0))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(10.0));

        if let Some((sel_root, sel_path)) = &self.selected_file {
            let header_label = format!("~/.{sel_root}/{sel_path}");
            let mut toolbar = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(header_label),
                        )
                        .when(!exists, |row| row.child(neutral_chip(palette, "새 파일")))
                        .when(dirty, |row| {
                            row.child(status_pill(palette, "●", "수정됨", StatusTone::Needs))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(render_action_chip(
                            "agent-file-revert",
                            "되돌리기",
                            dirty && !self.busy,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                if let Some(loaded) = &this.loaded_file {
                                    this.file_draft = seeded_buf(&loaded.content);
                                    this.file_diff = None;
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(render_action_chip(
                            "agent-file-diff",
                            "변경 비교",
                            !self.busy,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.preview_current_file_diff(cx);
                            }),
                        ))
                        .when(exists, |row| {
                            row.child(
                                div()
                                    .id("agent-file-delete")
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .rounded(px(radius::MD))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(danger_fg)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                if this.confirm_delete_file {
                                                    this.delete_current_file(cx);
                                                } else {
                                                    this.confirm_delete_file = true;
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                    })
                                    .child(if self.confirm_delete_file {
                                        "삭제 확인"
                                    } else {
                                        "삭제"
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id("agent-file-save")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .when(!self.busy, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        this.save_current_file(cx);
                                    }))
                                })
                                .child("저장"),
                        ),
                );
            if self.confirm_delete_file {
                toolbar = toolbar.child(render_action_chip(
                    "agent-file-delete-cancel",
                    "삭제 취소",
                    true,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.confirm_delete_file = false;
                        cx.notify();
                    }),
                ));
            }
            editor_col = editor_col.child(toolbar);

            let editor_active = self.active_field == Some(AgentFieldKey::FileEditor);
            let editor_focused = self.focus_handle.is_focused(window);
            let line_count = self.file_draft.text().split('\n').count().max(1);
            let editor_height = (line_count as f32 * EDITOR_LINE_HEIGHT_PX + EDITOR_TOP_PAD_PX * 2.0)
                .clamp(240.0, 420.0);

            editor_col = editor_col.child(
                div()
                    .id("agent-markdown-editor")
                    .w_full()
                    .min_w_0()
                    .h(px(editor_height))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(if editor_active {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.focus_field(AgentFieldKey::FileEditor, window, cx);
                        }),
                    )
                    .child(AgentMultilineEditorHook {
                        view: cx.entity(),
                        palette,
                        text: self.file_draft.text().to_string(),
                        selected: self.file_draft.selected_range(),
                        marked: self.file_draft.marked_range(),
                        is_active: editor_active,
                        focused: editor_focused && self.caret_visible,
                        height_px: editor_height,
                    }),
            );

            if let Some(diff_resp) = &self.file_diff {
                let diff_text = if !diff_resp.diff.trim().is_empty() {
                    diff_resp.diff.clone()
                } else {
                    "변경 diff 미리보기가 비어 있거나 서버가 최소 응답을 반환했습니다.".to_string()
                };
                editor_col = editor_col.child(
                    well_surface(palette)
                        .w_full()
                        .p(px(10.0))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg2))
                        .child(diff_text),
                );
            }
        } else {
            editor_col = editor_col.child(
                well_surface(palette)
                    .w_full()
                    .p(px(18.0))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child("왼쪽에서 구성 파일을 선택하면 Markdown 내용을 조회하고 편집할 수 있습니다."),
            );
        }

        root.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(px(12.0))
                .child(list_col)
                .child(editor_col),
        )
    }

    fn render_mcp_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut root = div().w_full().max_w(px(920.0)).flex().flex_col().gap(px(12.0));
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        root = root.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child("MCP 서버 구성 (.mcp.json / agent-config-mcp.json)"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.fg3))
                                .child("에이전트가 사용할 MCP 서버를 직접 추가·수정·제거합니다."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .child(render_action_chip(
                            "agent-mcp-reset",
                            "전체 초기화",
                            !self.busy,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.reset_all_mcp(cx);
                            }),
                        ))
                        .child(
                            div()
                                .id("agent-mcp-add-toggle")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .when(!self.busy, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        this.mcp_form_open = !this.mcp_form_open;
                                        cx.notify();
                                    }))
                                })
                                .child("+ MCP 서버 추가"),
                        ),
                ),
        );

        if self.mcp_form_open {
            root = root.child(
                card_surface(palette)
                    .w_full()
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("MCP 서버 추가 / 수정"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(render_action_chip(
                                        "mcp-transport-toggle",
                                        if self.mcp_transport_http {
                                            "전송: http"
                                        } else {
                                            "전송: stdio"
                                        },
                                        !self.busy,
                                        palette,
                                        cx.listener(|this, _, _, cx| {
                                            this.mcp_transport_http = !this.mcp_transport_http;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(render_action_chip(
                                        "mcp-enabled-toggle",
                                        if self.mcp_enabled {
                                            "상태: 활성"
                                        } else {
                                            "상태: 비활성"
                                        },
                                        !self.busy,
                                        palette,
                                        cx.listener(|this, _, _, cx| {
                                            this.mcp_enabled = !this.mcp_enabled;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(self.render_small_input(
                                SmallInputSpec {
                                    id: "mcp-name-input",
                                    key: AgentFieldKey::McpName,
                                    label: "서버 이름",
                                    placeholder: "filesystem",
                                },
                                palette,
                                window,
                                cx,
                            ))
                            .child(self.render_small_input(
                                SmallInputSpec {
                                    id: "mcp-target-input",
                                    key: AgentFieldKey::McpTarget,
                                    label: if self.mcp_transport_http {
                                        "URL"
                                    } else {
                                        "실행 명령어"
                                    },
                                    placeholder: if self.mcp_transport_http {
                                        "https://mcp.example.com/sse"
                                    } else {
                                        "npx"
                                    },
                                },
                                palette,
                                window,
                                cx,
                            ))
                            .when(!self.mcp_transport_http, |row| {
                                row.child(self.render_small_input(
                                    SmallInputSpec {
                                        id: "mcp-args-input",
                                        key: AgentFieldKey::McpArgs,
                                        label: "인자 (공백 구분)",
                                        placeholder: "-y @modelcontextprotocol/server-filesystem /tmp",
                                    },
                                    palette,
                                    window,
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_end()
                            .gap(px(8.0))
                            .child(render_action_chip(
                                "mcp-form-cancel",
                                "취소",
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.mcp_form_open = false;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("mcp-form-save")
                                    .px(px(12.0))
                                    .py(px(6.5))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.save_mcp_server(cx);
                                            },
                                        ))
                                    })
                                    .child("저장"),
                            ),
                    ),
            );
        }

        if self.mcp_servers.is_empty() {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(16.0))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 MCP 서버가 없습니다. 상단 '+ MCP 서버 추가'를 눌러 새 서버를 등록하세요."),
            );
        } else {
            for (ix, srv) in self.mcp_servers.iter().enumerate() {
                let summary = if srv.transport == "http" || !srv.url.is_empty() {
                    srv.url.clone()
                } else if srv.args.is_empty() {
                    srv.command.clone()
                } else {
                    format!("{} {}", srv.command, srv.args.join(" "))
                };
                let srv_edit = srv.clone();
                let srv_del_name = srv.name.clone();
                root = root.child(
                    card_surface(palette)
                        .w_full()
                        .p(px(14.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(220.0))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(srv.name.clone()),
                                        )
                                        .child(neutral_chip(palette, srv.transport.clone()))
                                        .child(neutral_chip(palette, srv.scope.clone()))
                                        .child(status_pill(
                                            palette,
                                            if srv.enabled { "✓" } else { "⏸" },
                                            if srv.enabled { "활성" } else { "비활성" },
                                            if srv.enabled {
                                                StatusTone::Done
                                            } else {
                                                StatusTone::Idle
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg2))
                                        .child(summary),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(palette.fg4))
                                        .child(format!("출처: {} · {}", srv.provider, srv.file)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .child(render_action_chip(
                                    ("mcp-edit", ix),
                                    "수정",
                                    !self.busy,
                                    palette,
                                    cx.listener(move |this, _, _, cx| {
                                        this.mcp_form_open = true;
                                        this.mcp_name = seeded_buf(&srv_edit.name);
                                        this.mcp_transport_http = srv_edit.transport == "http";
                                        this.mcp_target = seeded_buf(if this.mcp_transport_http {
                                            &srv_edit.url
                                        } else {
                                            &srv_edit.command
                                        });
                                        this.mcp_args = seeded_buf(&srv_edit.args.join(" "));
                                        this.mcp_enabled = srv_edit.enabled;
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    div()
                                        .id(("mcp-del-btn", ix))
                                        .px(px(9.0))
                                        .py(px(5.0))
                                        .rounded(px(radius::MD))
                                        .bg(danger_bg)
                                        .border_1()
                                        .border_color(danger_border)
                                        .text_size(px(11.5))
                                        .text_color(danger_fg)
                                        .whitespace_nowrap()
                                        .when(!self.busy, |d| {
                                            d.cursor_pointer().on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    this.delete_mcp_server(
                                                        srv_del_name.clone(),
                                                        cx,
                                                    );
                                                },
                                            ))
                                        })
                                        .child("삭제"),
                                ),
                        ),
                );
            }
        }
        root
    }

    fn render_loaded_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut root = div().w_full().max_w(px(920.0)).flex().flex_col().gap(px(12.0));
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);

        let mut session_pills = div().w_full().flex().flex_wrap().items_center().gap(px(6.0));
        for (ix, sess) in self.sessions.iter().take(6).enumerate() {
            let sid = sess.id.clone();
            let active = self.loaded_session_id.text().trim() == sid;
            session_pills = session_pills.child(
                div()
                    .id(("loaded-sess-pill", ix))
                    .px(px(9.0))
                    .py(px(4.5))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        palette.tint_bg(palette.ember)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.tint_border(palette.ember)
                    } else {
                        rgba(palette.line2)
                    })
                    .text_size(px(11.0))
                    .text_color(if active {
                        rgb(palette.ember)
                    } else {
                        rgb(palette.fg2)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_session_config(sid.clone(), cx);
                    }))
                    .child(format!("{} ({})", sess.title, sess.provider)),
            );
        }

        root = root.child(
            card_surface(palette)
                .w_full()
                .p(px(14.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child("세션에 로드된 에이전트 구성 검사"),
                )
                .when(!self.sessions.is_empty(), |card| card.child(session_pills))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(px(10.0))
                        .child(self.render_small_input(
                            SmallInputSpec {
                                id: "loaded-session-id-input",
                                key: AgentFieldKey::LoadedSessionId,
                                label: "세션 ID",
                                placeholder: "세션 ID를 입력하거나 위에서 선택하세요",
                            },
                            palette,
                            window,
                            cx,
                        ))
                        .child(
                            div()
                                .id("loaded-session-fetch-btn")
                                .px(px(13.0))
                                .py(px(7.0))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .when(!self.busy, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        let sid = this.loaded_session_id.text().to_string();
                                        this.load_session_config(sid, cx);
                                    }))
                                })
                                .child("로드된 구성 조회"),
                        ),
                ),
        );

        if let Some(loaded) = &self.loaded_session_config {
            let mcp_json = serde_json::to_string_pretty(&loaded.mcp_servers).unwrap_or_default();
            root = root.child(
                card_surface(palette)
                    .w_full()
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("세션: {}", loaded.session_id)),
                            )
                            .child(neutral_chip(palette, loaded.provider.clone()))
                            .child(neutral_chip(
                                palette,
                                format!("파일 {} · 훅 {} · 스킬 {}", loaded.files.len(), loaded.hooks.len(), loaded.skills.len()),
                            )),
                    )
                    .child(
                        well_surface(palette)
                            .w_full()
                            .p(px(10.0))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg2))
                            .child(format!("mcpServers:\n{mcp_json}")),
                    ),
            );
        } else {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(16.0))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child("세션을 선택하고 '로드된 구성 조회'를 누르면 해당 세션의 프로바이더와 MCP 서버 구성을 확인합니다."),
            );
        }
        root
    }

    fn render_hooks_tab(&self, palette: &'static ThemePalette) -> gpui::Div {
        let mut root = div().w_full().max_w(px(920.0)).flex().flex_col().gap(px(12.0));
        root = root.child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child(format!("에이전트 라이프사이클 훅 ({})", self.hooks.len())),
        );
        if self.hooks.is_empty() {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(16.0))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 훅이 없습니다. 설정 파일의 hooks 항목이 구성되면 이곳에 표시됩니다."),
            );
        } else {
            for hook in &self.hooks {
                let enabled = hook.enabled.unwrap_or(true);
                root = root.child(
                    card_surface(palette)
                        .w_full()
                        .p(px(14.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.0))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(hook.event.clone()),
                                        )
                                        .when_some(hook.matcher.clone(), |row, m| {
                                            row.child(neutral_chip(palette, m))
                                        })
                                        .child(neutral_chip(palette, hook.provider.clone())),
                                )
                                .when_some(hook.command.clone(), |col, cmd| {
                                    col.child(
                                        div()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(11.0))
                                            .text_color(rgb(palette.fg2))
                                            .child(cmd),
                                    )
                                }),
                        )
                        .child(status_pill(
                            palette,
                            if enabled { "✓" } else { "⏸" },
                            if enabled { "활성" } else { "비활성" },
                            if enabled {
                                StatusTone::Done
                            } else {
                                StatusTone::Idle
                            },
                        )),
                );
            }
        }
        root
    }

    fn render_skills_tab(&self, palette: &'static ThemePalette) -> gpui::Div {
        let mut root = div().w_full().max_w(px(920.0)).flex().flex_col().gap(px(12.0));
        root = root.child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child(format!("에이전트 스킬 ({})", self.skills.len())),
        );
        if self.skills.is_empty() {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(16.0))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 스킬이 없습니다. '메모리 · 파일' 탭에서 skills/ 경로로 새 스킬을 추가할 수 있습니다."),
            );
        } else {
            for skill in &self.skills {
                let enabled = skill.enabled.unwrap_or(true);
                root = root.child(
                    card_surface(palette)
                        .w_full()
                        .p(px(14.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.0))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(skill.name.clone()),
                                        )
                                        .child(neutral_chip(palette, skill.provider.clone()))
                                        .when_some(skill.visibility.clone(), |row, vis| {
                                            row.child(neutral_chip(palette, vis))
                                        }),
                                )
                                .when_some(skill.path.clone(), |col, p| {
                                    col.child(
                                        div()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(10.5))
                                            .text_color(rgb(palette.fg4))
                                            .child(p),
                                    )
                                }),
                        )
                        .child(status_pill(
                            palette,
                            if enabled { "✓" } else { "○" },
                            if enabled { "켜짐" } else { "꺼짐" },
                            if enabled {
                                StatusTone::Done
                            } else {
                                StatusTone::Idle
                            },
                        )),
                );
            }
        }

        root.child(
            well_surface(palette)
                .w_full()
                .p(px(12.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("스킬 공개 단계:"),
                )
                .child(neutral_chip(palette, "끔 · 에이전트/메뉴 숨김"))
                .child(neutral_chip(palette, "이름만 · 설명 생략"))
                .child(neutral_chip(palette, "사용자 전용 · /명령만 허용"))
                .child(neutral_chip(palette, "켜짐 · 에이전트 전체 노출")),
        )
    }

    /// Renders the complete pane tree inside an arbitrary window/test width without requiring live HTTP.
    pub fn render_body_for_palette(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let on_back = self.on_back_to_settings.clone();
        let active_tab = self.active_tab;
        let scope_label = self
            .selected_project_id
            .as_deref()
            .and_then(|pid| self.projects.iter().find(|p| p.id == pid))
            .map(|p| format!("프로젝트: {}", p.name))
            .unwrap_or_else(|| "범위: 전체 (글로벌)".to_string());

        let header = div()
            .w_full()
            .max_w(px(920.0))
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(240.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon_svg(
                                IconName::Settings,
                                16.0,
                                Hsla::from(rgb(palette.fg2)),
                            ))
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("에이전트 구성"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(palette.fg3))
                            .child("CLAUDE.md · AGENTS.md · MCP 서버 · 세션 로드 구성 · 훅 · 스킬을 직접 편집합니다."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .flex_shrink_0()
                    .when_some(on_back, |row, cb| {
                        row.child(render_action_chip(
                            "agent-cfg-back",
                            "← 설정",
                            true,
                            palette,
                            move |_, window, cx| cb(window, cx),
                        ))
                    })
                    .child(render_action_chip(
                        "agent-cfg-scope",
                        &scope_label,
                        !self.busy,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            if this.projects.is_empty() {
                                this.selected_project_id = None;
                            } else {
                                this.selected_project_id = match this.selected_project_id.as_deref()
                                {
                                    None => Some(this.projects[0].id.clone()),
                                    Some(cur) => {
                                        let idx = this
                                            .projects
                                            .iter()
                                            .position(|p| p.id == cur)
                                            .unwrap_or(0);
                                        if idx + 1 < this.projects.len() {
                                            Some(this.projects[idx + 1].id.clone())
                                        } else {
                                            None
                                        }
                                    }
                                };
                            }
                            this.selected_file = None;
                            this.loaded_file = None;
                            this.reload_all(cx);
                        }),
                    ))
                    .child(render_action_chip(
                        "agent-cfg-refresh",
                        "새로고침",
                        !self.loading,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.reload_all(cx);
                        }),
                    )),
            );

        let mut tab_strip = div()
            .w_full()
            .max_w(px(920.0))
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .border_b_1()
            .border_color(rgba(palette.line));
        for (ix, tab) in AgentConfigTab::ALL.iter().enumerate() {
            let selected = active_tab == *tab;
            let tab_val = *tab;
            tab_strip = tab_strip.child(
                div()
                    .id(("agent-cfg-tab", ix))
                    .px(px(12.0))
                    .py(px(8.0))
                    .border_b_2()
                    .border_color(if selected {
                        Hsla::from(rgb(palette.ember))
                    } else {
                        Hsla::transparent_black()
                    })
                    .text_size(px(12.5))
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if selected {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_tab = tab_val;
                        this.error_message = None;
                        cx.notify();
                    }))
                    .child(tab.label()),
            );
        }

        let mut body_col = div()
            .w_full()
            .px(px(24.0))
            .py(px(22.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(16.0))
            .child(header)
            .child(tab_strip);

        if let Some(err) = self.error_message.as_deref() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            body_col = body_col.child(
                div()
                    .w_full()
                    .max_w(px(920.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(radius::LG))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(12.0))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        if let Some(msg) = self.status_banner.as_deref() {
            body_col = body_col.child(
                div()
                    .w_full()
                    .max_w(px(920.0))
                    .px(px(14.0))
                    .py(px(9.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.active_border())
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg))
                    .child(msg.to_string()),
            );
        }

        let tab_body = match active_tab {
            AgentConfigTab::Files => self.render_files_tab(palette, window, cx),
            AgentConfigTab::Mcp => self.render_mcp_tab(palette, window, cx),
            AgentConfigTab::Loaded => self.render_loaded_tab(palette, window, cx),
            AgentConfigTab::Hooks => self.render_hooks_tab(palette),
            AgentConfigTab::Skills => self.render_skills_tab(palette),
        };
        body_col = body_col.child(tab_body);
        body_col
    }
}

impl EntityInputHandler for AgentConfigPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.active_composer_mut()?
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.active_composer()?.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.active_composer()?.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(buf) = self.active_composer_mut() {
            buf.unmark_text();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_field else {
            return;
        };
        let clean = if active == AgentFieldKey::FileEditor {
            text.replace("\r\n", "\n")
        } else {
            text.replace(['\r', '\n'], " ")
        };
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_text_in_range(range_utf16, &clean);
            self.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_field else {
            return;
        };
        let clean = if active == AgentFieldKey::FileEditor {
            new_text.replace("\r\n", "\n")
        } else {
            new_text.replace(['\r', '\n'], " ")
        };
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_and_mark_text_in_range(range_utf16, &clean, new_selected_range);
            self.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.active_field == Some(AgentFieldKey::FileEditor) {
            let pos = self.editor_caret_pos.unwrap_or(element_bounds.origin);
            return Some(Bounds::new(pos, size(px(10.0), px(18.0))));
        }
        let (bounds, caret_x) = self
            .active_field
            .and_then(|k| self.field_geometry.get(&k).copied())
            .unwrap_or((element_bounds, element_bounds.left() + px(10.0)));
        Some(Bounds::new(
            gpui::point(caret_x, bounds.top() + px(8.0)),
            size(px(10.0), px(18.0)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.active_field != Some(AgentFieldKey::FileEditor) {
            return None;
        }
        let bounds = self.editor_bounds?;
        let rel_y = ((point.y - bounds.top() - px(EDITOR_TOP_PAD_PX)) / px(EDITOR_LINE_HEIGHT_PX))
            .floor()
            .max(0.0) as usize;
        let line = self.editor_lines.get(rel_y)?;
        let rel_x = (point.x - bounds.left() - px(EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX))
            .max(px(0.0));
        let col = line
            .shaped
            .closest_index_for_x(rel_x)
            .min(line.clean_len);
        Some(line.byte_start + col)
    }
}

impl Render for AgentConfigPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let should_blink =
            is_focused && self.active_field.is_some() && !self.busy && window.is_window_active();
        self.caret_visible = CursorBlink::sync(self, |v| &mut v.cursor_blink, should_blink, cx);

        let body_col = self.render_body_for_palette(palette, window, cx);
        let scroll = render_block_scroll_viewport("agent-config-scroll", &self.scroll, body_col);

        div()
            .id("agent-config-pane-root")
            .key_context("AgentConfigPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_copy))
            .on_key_down(cx.listener(Self::on_key_down))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(palette.bg))
            .child(scroll)
    }
}

fn render_action_chip(
    id: impl Into<ElementId>,
    label: &str,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_1()
        .border_color(rgba(palette.line2))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg2))
        .whitespace_nowrap()
        .flex_shrink_0()
        .when(enabled, |d| d.cursor_pointer().on_click(on_click))
        .when(!enabled, |d| d.opacity(0.45))
        .child(label.to_string())
}

struct AgentSingleLineInputHook {
    view: Entity<AgentConfigPane>,
    key: AgentFieldKey,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    focused: bool,
}

impl IntoElement for AgentSingleLineInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for AgentSingleLineInputHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(34.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let clean = self.text.replace('\n', " ");
        let display: SharedString = if clean.is_empty() {
            self.placeholder.into()
        } else {
            clean.clone().into()
        };
        let color = if clean.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !clean.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = floor_char_boundary(&display, marked.start);
            let m_end = floor_char_boundary(&display, marked.end);
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(2.0),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(12.0), &runs, None);
        let cursor_utf8 = if clean.is_empty() {
            0
        } else {
            floor_char_boundary(&clean, self.selected.end)
        };
        let caret_x = bounds.left() + px(10.0) + shaped.x_for_index(cursor_utf8);
        let key = self.key;
        self.view.update(cx, |view, _| {
            view.field_geometry.insert(key, (bounds, caret_x));
        });
        Some(shaped)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active {
            let focus_handle = self.view.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let origin = gpui::point(bounds.left() + px(10.0), bounds.top() + px(8.0));
                let _ = line.paint(origin, px(18.0), window, cx);
                if self.is_active && self.focused {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(line.len())
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(gpui::point(cx_pos, origin.y), size(px(2.0), px(16.0))),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

struct AgentMultilineEditorHook {
    view: Entity<AgentConfigPane>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    focused: bool,
    height_px: f32,
}

impl IntoElement for AgentMultilineEditorHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for AgentMultilineEditorHook {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(self.height_px).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let font = gpui::font(MONO_FONT_FAMILY);
        let color: Hsla = rgb(self.palette.fg).into();
        let cursor_utf8 = floor_char_boundary(&self.text, self.selected.end);
        let mut shaped_lines = Vec::new();
        let mut shaped_numbers = Vec::new();
        let mut line_metrics = Vec::new();
        let mut caret_pos = None;
        let mut offset = 0usize;

        for (line_idx, raw_line) in self.text.split('\n').enumerate() {
            let line_start = offset;
            let line_end = line_start + raw_line.len();
            let clean_line = raw_line.trim_end_matches('\r').replace('\r', " ");
            let display: SharedString = if clean_line.is_empty() {
                " ".into()
            } else {
                clean_line.clone().into()
            };
            let local_marked = if clean_line.is_empty() {
                None
            } else {
                self.marked.as_ref().and_then(|m| {
                    let s = m.start.max(line_start);
                    let e = m.end.min(line_start + clean_line.len());
                    (e > s).then_some((s - line_start)..(e - line_start))
                })
            };
            let runs = if !clean_line.is_empty()
                && let Some(m) = local_marked
            {
                let ms = floor_char_boundary(&display, m.start);
                let me = floor_char_boundary(&display, m.end);
                let mut r = Vec::new();
                if ms > 0 {
                    r.push(TextRun {
                        len: ms,
                        font: font.clone(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
                if me > ms {
                    r.push(TextRun {
                        len: me - ms,
                        font: font.clone(),
                        color,
                        background_color: Some(rgba(self.palette.ime_bg).into()),
                        underline: Some(UnderlineStyle {
                            color: Some(rgb(self.palette.term_cursor).into()),
                            thickness: px(2.0),
                            wavy: false,
                        }),
                        strikethrough: None,
                    });
                }
                if display.len() > me {
                    r.push(TextRun {
                        len: display.len() - me,
                        font: font.clone(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
                r
            } else {
                vec![TextRun {
                    len: display.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }]
            };
            let shaped = window
                .text_system()
                .shape_line(display, px(11.5), &runs, None);
            let num_text: SharedString = format!("{:02}", line_idx + 1).into();
            let num_runs = [TextRun {
                len: num_text.len(),
                font: font.clone(),
                color: rgb(self.palette.fg4).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let num_shaped = window
                .text_system()
                .shape_line(num_text, px(10.5), &num_runs, None);
            if caret_pos.is_none() && cursor_utf8 >= line_start && cursor_utf8 <= line_end {
                let raw_col = (cursor_utf8 - line_start).min(clean_line.len());
                let col = floor_char_boundary(&clean_line, raw_col);
                let x = bounds.left()
                    + px(EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX)
                    + shaped.x_for_index(col);
                let y = bounds.top()
                    + px(EDITOR_TOP_PAD_PX)
                    + px(line_idx as f32 * EDITOR_LINE_HEIGHT_PX);
                caret_pos = Some(gpui::point(x, y));
            }
            line_metrics.push(EditorLineMetrics {
                byte_start: line_start,
                clean_len: clean_line.len(),
                shaped: shaped.clone(),
            });
            shaped_lines.push(shaped);
            shaped_numbers.push(num_shaped);
            offset = line_end + 1;
        }

        self.view.update(cx, |v, _| {
            v.editor_bounds = Some(bounds);
            v.editor_caret_pos = caret_pos;
            v.editor_lines = line_metrics;
        });

        EditorPrepaint {
            lines: shaped_lines,
            line_numbers: shaped_numbers,
            caret_pos,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active {
            let focus_handle = self.view.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(gpui::fill(
                Bounds::new(bounds.origin, size(px(EDITOR_GUTTER_WIDTH_PX), bounds.size.height)),
                rgb(self.palette.s1),
            ));
            for (idx, (line, num)) in prepaint
                .lines
                .iter()
                .zip(prepaint.line_numbers.iter())
                .enumerate()
            {
                let y = bounds.top()
                    + px(EDITOR_TOP_PAD_PX)
                    + px(idx as f32 * EDITOR_LINE_HEIGHT_PX);
                if y + px(EDITOR_LINE_HEIGHT_PX) < bounds.top() || y > bounds.bottom() {
                    continue;
                }
                let _ = num.paint(
                    gpui::point(bounds.left() + px(8.0), y + px(1.0)),
                    px(EDITOR_LINE_HEIGHT_PX),
                    window,
                    cx,
                );
                let _ = line.paint(
                    gpui::point(
                        bounds.left() + px(EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX),
                        y,
                    ),
                    px(EDITOR_LINE_HEIGHT_PX),
                    window,
                    cx,
                );
            }
            if self.is_active
                && self.focused
                && let Some(pos) = prepaint.caret_pos
            {
                window.paint_quad(gpui::fill(
                    Bounds::new(pos, size(px(2.0), px(16.0))),
                    rgb(self.palette.term_cursor),
                ));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_payload_builders_upsert_and_remove_cleanly() {
        let existing = BTreeMap::new();
        assert!(build_mcp_upsert_payload(&existing, "", "stdio", "npx", "", true).is_err());
        assert!(build_mcp_upsert_payload(&existing, "fs", "stdio", "", "", true).is_err());

        let added =
            build_mcp_upsert_payload(&existing, "fs", "stdio", "npx", "-y pkg", true).unwrap();
        assert_eq!(added["servers"]["fs"]["type"], "stdio");
        assert_eq!(added["servers"]["fs"]["command"], "npx");

        let mut map = BTreeMap::new();
        map.insert("fs".to_string(), added["servers"]["fs"].clone());
        let removed = build_mcp_remove_payload(&map, "fs");
        assert!(removed["servers"]["fs"].is_null());
    }

    #[test]
    fn vertical_cursor_movement_respects_utf8_boundaries() {
        let text = "첫줄입니다\n둘째줄";
        let pos = move_cursor_vertical(text, 6, 1);
        assert!(text.is_char_boundary(pos));
        let back = move_cursor_vertical(text, pos, -1);
        assert!(text.is_char_boundary(back));
    }

    #[test]
    fn agent_config_pane_source_has_no_raw_hex_or_forbidden_brands() {
        let prod_source = include_str!("agent_config_pane.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let forbidden = [
            concat!("or", "ca"),
            concat!("open", "bot"),
            concat!("code", "den"),
            concat!("open", "design"),
        ];
        for token in forbidden {
            assert!(!prod_source.contains(token), "forbidden token: {token}");
        }
        assert!(!prod_source.contains(concat!("rgb", "(0x")));
        assert!(!prod_source.contains(concat!("rgba", "(0x")));
    }
}
