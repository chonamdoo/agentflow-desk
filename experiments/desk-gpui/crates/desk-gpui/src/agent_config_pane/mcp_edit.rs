use desk_protocol::{AgentConfigMcpResponse, AgentMcpServerItem, DeskClient, DeskError};
use gpui::{Context, Div, ParentElement, StatefulInteractiveElement, Styled, px, rgb};
use serde_json::{Value, json};

use super::{AgentConfigPane, seeded_buf};
use crate::composer::ComposerBuffer;
use crate::theme::{ThemePalette, space, type_scale};
use crate::ui_components::{render_segmented_toggle_group, render_segmented_toggle_item};

type Scope = (&'static str, &'static str);

const USER: Scope = ("user", "User");
const SCOPES: [Scope; 3] = [
    USER,
    ("local", "Local (this project, private)"),
    ("project", "Project (.mcp.json)"),
];
const NEEDS_PROJECT: &str = "이 범위를 쓰려면 위에서 프로젝트를 골라 주세요.";
const NEEDS_PROVIDER: &str = "프로바이더 목록을 불러온 뒤 다시 시도해 주세요.";

fn reason(err: &DeskError, provider: &str) -> String {
    if matches!(
        err,
        DeskError::HttpStatus { message, .. } if message.contains("Unsupported MCP provider")
    ) {
        return format!(
            "연결된 AgentFlow 서버가 {provider}의 MCP 서버를 아직 다루지 못해 바꾸지 않았습니다. 서버를 업데이트한 뒤 다시 해 주세요."
        );
    }
    if let Some(reason) = err.refusal_message() {
        return reason;
    }
    if err.is_read_only_device() {
        return "보기 전용으로 연결돼 있어서 MCP 서버를 바꿀 수 없습니다.".to_string();
    }
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, .. } => {
            format!("MCP 서버 요청을 처리하지 못했습니다 (HTTP {status}).")
        }
        _ => "MCP 서버 요청을 처리하지 못했습니다.".to_string(),
    }
}

fn typed(field: &ComposerBuffer, shown: Option<&str>) -> String {
    match shown {
        Some(shown) if seeded_buf(shown).text() == field.text() => shown.to_string(),
        _ => field.text().trim().to_string(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct McpPlace {
    provider: String,
    scope: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
struct McpForm {
    name: String,
    remote: bool,
    target: String,
    args: String,
    enabled: bool,
}

#[derive(Clone)]
pub(super) struct McpEditing {
    project: Option<String>,
    item: AgentMcpServerItem,
}

enum McpEditOutcome {
    Saved(AgentConfigMcpResponse),
    Clash {
        current: Box<AgentMcpServerItem>,
        labels: Vec<&'static str>,
    },
}

impl McpForm {
    fn of(item: &AgentMcpServerItem) -> Self {
        let remote = item.transport != "stdio";
        Self {
            name: item.name.clone(),
            remote,
            target: if remote {
                item.url.clone()
            } else {
                item.command.clone()
            },
            args: item.args.join(" "),
            enabled: item.enabled,
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.name.is_empty() {
            return Err("MCP 서버 이름을 입력해 주세요.".to_string());
        }
        if self.target.is_empty() {
            return Err(if self.remote {
                "MCP 서버 URL을 입력해 주세요.".to_string()
            } else {
                "MCP 실행 명령어를 입력해 주세요.".to_string()
            });
        }
        Ok(())
    }

    fn address(&self) -> (bool, &str) {
        (self.remote, &self.target)
    }

    fn changed_elsewhere(&self, shown: &Self, current: &Self) -> Vec<&'static str> {
        fn clash<T: PartialEq>(mine: T, shown: T, current: T) -> bool {
            mine != shown && current != shown && current != mine
        }
        [
            (
                clash(self.address(), shown.address(), current.address()),
                if self.remote {
                    "URL"
                } else {
                    "실행 명령어"
                },
            ),
            (clash(&self.args, &shown.args, &current.args), "인자"),
            (clash(self.enabled, shown.enabled, current.enabled), "상태"),
        ]
        .into_iter()
        .filter_map(|(clash, label)| clash.then_some(label))
        .collect()
    }

    fn on_top_of(&self, shown: &Self, current: &Self) -> Self {
        let address = if self.address() == shown.address() {
            current
        } else {
            self
        };
        Self {
            name: self.name.clone(),
            remote: address.remote,
            target: address.target.clone(),
            args: if self.args == shown.args {
                current.args.clone()
            } else {
                self.args.clone()
            },
            enabled: if self.enabled == shown.enabled {
                current.enabled
            } else {
                self.enabled
            },
        }
    }

    fn new_spec(&self) -> Value {
        let mut spec = json!({
            "type": if self.remote { "http" } else { "stdio" },
            "enabled": self.enabled,
        });
        if self.remote {
            spec["url"] = json!(self.target);
        } else {
            spec["command"] = json!(self.target);
            spec["args"] = self.args.split_whitespace().collect();
        }
        spec
    }

    fn spec(&self, shown: &Self, latest: &Value) -> Value {
        let mut spec = latest.as_object().cloned().unwrap_or_default();
        let moved = self.remote != shown.remote;
        if moved {
            for field in ["transport", "url", "command", "args"] {
                spec.remove(field);
            }
            spec.insert(
                "type".to_string(),
                json!(if self.remote { "http" } else { "stdio" }),
            );
        }
        if moved || self.target != shown.target {
            let field = if self.remote { "url" } else { "command" };
            spec.insert(field.to_string(), json!(self.target));
        }
        if !self.remote && (moved || self.args != shown.args) {
            spec.insert("args".to_string(), self.args.split_whitespace().collect());
        }
        if self.enabled != shown.enabled {
            spec.insert("enabled".to_string(), json!(self.enabled));
        }
        Value::Object(spec)
    }
}

async fn listed(
    client: &DeskClient,
    project: Option<&str>,
    provider: &str,
    scope: &str,
    name: &str,
) -> Result<Option<AgentMcpServerItem>, String> {
    Ok(client
        .get_agent_config_mcp(project)
        .await
        .map_err(|err| reason(&err, provider))?
        .normalized_servers()
        .into_iter()
        .find(|item| item.provider == provider && item.scope == scope && item.name == name))
}

async fn put(
    client: &DeskClient,
    project: Option<&str>,
    provider: &str,
    scope: &str,
    name: &str,
    spec: Value,
) -> Result<McpEditOutcome, String> {
    let mut body = json!({"provider": provider, "scope": scope, "name": name, "spec": spec});
    if scope != "user" {
        body["projectId"] = json!(project);
    }
    client
        .put_agent_config_mcp(project, &body)
        .await
        .map(McpEditOutcome::Saved)
        .map_err(|err| reason(&err, provider))
}

fn already_there(name: &str) -> String {
    format!("{name} 서버가 이미 있어 저장하지 않았습니다. 목록에서 그 서버의 수정을 눌러 주세요.")
}

async fn save_new(
    client: DeskClient,
    project: Option<String>,
    place: McpPlace,
    form: McpForm,
) -> Result<McpEditOutcome, String> {
    let project = project.as_deref();
    let McpPlace { provider, scope } = place;
    if listed(&client, project, &provider, scope, &form.name)
        .await?
        .is_some()
    {
        return Err(already_there(&form.name));
    }
    put(
        &client,
        project,
        &provider,
        scope,
        &form.name,
        form.new_spec(),
    )
    .await
}

async fn save_edit(
    client: DeskClient,
    editing: McpEditing,
    form: McpForm,
) -> Result<McpEditOutcome, String> {
    let McpEditing { project, item } = editing;
    let project = project.as_deref();
    let shown = McpForm::of(&item);
    let servers = client
        .get_agent_config_mcp(project)
        .await
        .map_err(|err| reason(&err, &item.provider))?
        .normalized_servers();
    let find = |name: &str| {
        servers
            .iter()
            .find(|entry| {
                entry.provider == item.provider && entry.scope == item.scope && entry.name == name
            })
            .cloned()
    };
    let latest = if form.name == item.name {
        match find(&item.name) {
            Some(current) => {
                let labels = form.changed_elsewhere(&shown, &McpForm::of(&current));
                if !labels.is_empty() {
                    return Ok(McpEditOutcome::Clash {
                        current: Box::new(current),
                        labels,
                    });
                }
                current.raw
            }
            None => {
                return Err(format!(
                    "{} 서버가 다른 곳에서 삭제되어 저장하지 않았습니다.",
                    item.name
                ));
            }
        }
    } else {
        if find(&form.name).is_some() {
            return Err(already_there(&form.name));
        }
        match find(&item.name) {
            Some(orig) => {
                let labels = form.changed_elsewhere(&shown, &McpForm::of(&orig));
                if !labels.is_empty() {
                    return Ok(McpEditOutcome::Clash {
                        current: Box::new(orig),
                        labels,
                    });
                }
                orig.raw
            }
            None => {
                return Err(format!(
                    "{} 서버가 다른 곳에서 삭제되어 이름을 바꿀 수 없습니다.",
                    item.name
                ));
            }
        }
    };
    let spec = form.spec(&shown, &latest);
    put(
        &client,
        project,
        &item.provider,
        &item.scope,
        &form.name,
        spec,
    )
    .await
}

impl AgentConfigPane {
    fn typed_mcp_form(&self) -> McpForm {
        let shown = self
            .mcp_editing
            .as_ref()
            .map(|editing| McpForm::of(&editing.item));
        let shown = shown.as_ref();
        McpForm {
            name: typed(&self.mcp_name, shown.map(|form| form.name.as_str())),
            remote: self.mcp_transport_http,
            target: typed(&self.mcp_target, shown.map(|form| form.target.as_str())),
            args: typed(&self.mcp_args, shown.map(|form| form.args.as_str())),
            enabled: self.mcp_enabled,
        }
    }

    fn show_mcp_form(&mut self, form: &McpForm) {
        self.mcp_name = seeded_buf(&form.name);
        self.mcp_transport_http = form.remote;
        self.mcp_target = seeded_buf(&form.target);
        self.mcp_args = seeded_buf(&form.args);
        self.mcp_enabled = form.enabled;
    }

    pub(super) fn can_mutate_mcp_servers(&self) -> bool {
        !self.busy
            && !self.loading
            && self.mcp_servers_loaded
            && self.mcp_servers_project_id == self.selected_project_id
    }

    pub(crate) fn edit_mcp_server(&mut self, item: &AgentMcpServerItem, cx: &mut Context<Self>) {
        if !self.can_mutate_mcp_servers() {
            return;
        }
        self.mcp_form_open = true;
        self.show_mcp_form(&McpForm::of(item));
        self.mcp_editing = Some(McpEditing {
            project: self.selected_project_id.clone(),
            item: item.clone(),
        });
        cx.notify();
    }

    fn mcp_providers(&self) -> Vec<(String, String)> {
        self.registry
            .ids()
            .into_iter()
            .map(|id| (id.to_string(), self.registry.display_name(id)))
            .collect()
    }

    fn new_mcp_place(&self) -> Option<McpPlace> {
        let providers = self.mcp_providers();
        let listed = |provider: &str| providers.iter().any(|(id, _)| id == provider);
        if let Some(place) = self
            .mcp_place
            .clone()
            .filter(|place| providers.is_empty() || listed(&place.provider))
        {
            return Some(place);
        }
        providers.first().map(|(provider, _)| McpPlace {
            provider: provider.clone(),
            scope: USER.0,
        })
    }

    pub(crate) fn choose_mcp_place(
        &mut self,
        provider: &str,
        scope: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.mcp_place = Some(McpPlace {
            provider: provider.to_string(),
            scope,
        });
        cx.notify();
    }

    fn mcp_place_needs_project(&self, place: &McpPlace) -> bool {
        place.scope != USER.0 && self.selected_project_id.is_none()
    }

    pub(super) fn render_mcp_place(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let provider_list = self.mcp_providers();
        let Some(place) = self.new_mcp_place() else {
            return gpui::div()
                .w_full()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(NEEDS_PROVIDER);
        };
        let mut row = gpui::div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U));
        if !provider_list.is_empty() {
            let mut providers = render_segmented_toggle_group(palette);
            for (ix, (provider, label)) in provider_list.into_iter().enumerate() {
                let scope = place.scope;
                providers = providers.child(
                    render_segmented_toggle_item(
                        ("mcp-provider", ix),
                        label,
                        provider == place.provider,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_mcp_place(&provider, scope, cx);
                    })),
                );
            }
            row = row.child(providers);
        }
        let mut choices = render_segmented_toggle_group(palette);
        for (ix, (scope, label)) in SCOPES.iter().enumerate() {
            let provider = place.provider.clone();
            choices = choices.child(
                render_segmented_toggle_item(
                    ("mcp-scope", ix),
                    *label,
                    *scope == place.scope,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.choose_mcp_place(&provider, scope, cx);
                })),
            );
        }
        row = row.child(choices);
        if self.mcp_place_needs_project(&place) {
            row.child(
                gpui::div()
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.needs))
                    .child(NEEDS_PROJECT),
            )
        } else {
            row
        }
    }

    pub(crate) fn save_mcp_server(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        let form = self.typed_mcp_form();
        let editing = self.mcp_editing.clone();
        if let Some(editing) = &editing
            && editing.project != self.selected_project_id
        {
            self.error_message = Some(
                "프로젝트가 바뀌어 이전 MCP 편집 내용을 저장할 수 없습니다. 다시 열어 주세요."
                    .to_string(),
            );
            self.close_mcp_form();
            cx.notify();
            return;
        }
        let place = if editing.is_none() {
            self.new_mcp_place()
        } else {
            None
        };
        let started = form.check().and_then(|()| {
            if editing.is_none() {
                let Some(place) = place.as_ref() else {
                    return Err(NEEDS_PROVIDER.to_string());
                };
                if self.mcp_place_needs_project(place) {
                    return Err(NEEDS_PROJECT.to_string());
                }
            }
            self.current_client()
        });
        let client = match started {
            Ok(client) => client,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();
        let project = editing
            .as_ref()
            .map_or(&self.selected_project_id, |editing| &editing.project)
            .clone();
        let saved_for = project.clone();
        let shown = editing.as_ref().map(|editing| McpForm::of(&editing.item));
        let sent = form.clone();
        self.spawn_backend_task(
            cx,
            async move {
                match (editing, place) {
                    (Some(editing), _) => save_edit(client, editing, form).await,
                    (None, Some(place)) => save_new(client, project, place, form).await,
                    (None, None) => Err(NEEDS_PROVIDER.to_string()),
                }
            },
            move |view, result, cx| {
                view.busy = false;
                view.notify_mcp_changed();
                match result {
                    Ok(McpEditOutcome::Saved(saved)) => {
                        view.close_mcp_form();
                        view.show_mcp_servers(saved_for, saved, cx);
                        view.status_banner = Some("MCP 서버 구성을 저장했습니다.".to_string());
                    }
                    Ok(McpEditOutcome::Clash { current, labels }) => {
                        view.error_message = Some(format!(
                            "편집하는 동안 다른 곳에서 {} 값을 바꿨습니다. 아직 저장하지 않았습니다. 내용을 확인하고 다시 저장하면 이 화면의 값으로 바뀝니다.",
                            labels.join(", ")
                        ));
                        let current_form = McpForm::of(&current);
                        let shown = shown.as_ref().unwrap_or(&current_form);
                        view.show_mcp_form(&sent.on_top_of(shown, &current_form));
                        view.mcp_editing = Some(McpEditing {
                            project: saved_for,
                            item: *current,
                        });
                    }
                    Err(err) => view.error_message = Some(err),
                }
                cx.notify();
            },
        );
    }

    pub(super) fn close_mcp_form(&mut self) {
        self.mcp_form_open = false;
        self.mcp_editing = None;
        self.mcp_place = None;
        self.mcp_name.clear();
        self.mcp_target.clear();
        self.mcp_args.clear();
    }

    fn show_mcp_servers(
        &mut self,
        project: Option<String>,
        saved: AgentConfigMcpResponse,
        cx: &mut Context<Self>,
    ) {
        if project == self.selected_project_id {
            self.mcp_servers = saved.normalized_servers();
            self.mcp_servers_project_id = project;
            self.mcp_servers_loaded = true;
        } else {
            self.reload_all(cx);
        }
    }

    pub(crate) fn delete_mcp_server(&mut self, item: AgentMcpServerItem, cx: &mut Context<Self>) {
        if !self.can_mutate_mcp_servers() {
            return;
        }
        let client = match self.current_client() {
            Ok(client) => client,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project = self.selected_project_id.clone();
        let shown_for = project.clone();
        let name = item.name.clone();
        self.busy = true;
        self.error_message = None;
        cx.notify();
        self.spawn_backend_task(
            cx,
            async move {
                client
                    .delete_agent_config_mcp_server(project.as_deref(), &item)
                    .await
                    .map_err(|err| reason(&err, &item.provider))
            },
            move |view, result, cx| {
                view.busy = false;
                view.notify_mcp_changed();
                match result {
                    Ok(left) => {
                        view.show_mcp_servers(shown_for, left, cx);
                        view.status_banner = Some(format!("MCP 서버 {name}을(를) 제거했습니다."));
                    }
                    Err(err) => view.error_message = Some(err),
                }
                cx.notify();
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(spec: Value) -> AgentMcpServerItem {
        AgentConfigMcpResponse {
            servers: json!([{
                "provider": "a-new-provider", "scope": "user", "name": "files", "spec": spec
            }]),
        }
        .normalized_servers()
        .remove(0)
    }

    #[test]
    fn only_the_typed_fields_change_and_unknown_ones_stay() {
        let saved = json!({
            "type": "stdio", "command": "old", "args": ["--root", "/My Folder"],
            "env": {"TOKEN": "kept"}, "futureSpecField": 1
        });
        let shown = McpForm::of(&item(saved.clone()));
        assert_eq!(shown.spec(&shown, &saved), saved);

        let mut form = shown.clone();
        form.target = "new".to_string();
        let mut expected = saved.clone();
        expected["command"] = json!("new");
        assert_eq!(form.spec(&shown, &saved), expected);

        form.args = "-y pkg".to_string();
        form.enabled = false;
        expected["args"] = json!(["-y", "pkg"]);
        expected["enabled"] = json!(false);
        assert_eq!(form.spec(&shown, &saved), expected);
    }

    #[test]
    fn a_field_nobody_typed_in_keeps_its_exact_value() {
        for args in [
            json!(["--token", ""]),
            json!(["-c", "cd /x && node s.js\n"]),
        ] {
            let saved = json!({"command": " spaced ", "args": args});
            let shown = McpForm::of(&item(saved.clone()));
            let mut form = McpForm {
                target: typed(&seeded_buf(&shown.target), Some(&shown.target)),
                args: typed(&seeded_buf(&shown.args), Some(&shown.args)),
                ..shown.clone()
            };
            assert_eq!(form.spec(&shown, &saved), saved);
            form.target = typed(&seeded_buf(" other "), Some(&shown.target));
            assert_eq!(
                form.spec(&shown, &saved),
                json!({"command": "other", "args": args})
            );
        }
        assert_eq!(typed(&seeded_buf(" new "), None), "new");
    }

    #[test]
    fn a_provider_the_server_does_not_know_is_named_in_the_reason() {
        let refused = |message: &str| DeskError::HttpStatus {
            status: 400,
            message: message.to_string(),
        };
        let told = reason(
            &refused("Unsupported MCP provider `a-new-provider`"),
            "a-new-provider",
        );
        assert!(told.contains("a-new-provider") && !told.contains("Unsupported"));
        let other = refused("Field `name` must be non-empty");
        assert_eq!(
            reason(&other, "a-new-provider"),
            "MCP 서버 요청을 처리하지 못했습니다 (HTTP 400)."
        );
    }

    #[test]
    fn a_new_server_is_written_as_before_and_any_provider_can_be_chosen() {
        let form = McpForm {
            name: "fs".to_string(),
            remote: false,
            target: "npx".to_string(),
            args: "-y pkg".to_string(),
            enabled: true,
        };
        assert_eq!(
            form.new_spec(),
            json!({"type": "stdio", "command": "npx", "args": ["-y", "pkg"], "enabled": true})
        );
        let remote = McpForm {
            remote: true,
            target: "https://mcp.example".to_string(),
            ..form
        };
        assert_eq!(
            remote.new_spec(),
            json!({"type": "http", "url": "https://mcp.example", "enabled": true})
        );
        assert_eq!(SCOPES.map(|(scope, _)| scope), ["user", "local", "project"]);
    }

    #[test]
    fn a_remote_server_keeps_its_own_type_until_the_type_is_switched() {
        let saved = json!({
            "type": "sse", "url": "https://old.example", "headers": {"X-Key": "kept"}
        });
        let shown = McpForm::of(&item(saved.clone()));
        let mut form = shown.clone();
        form.target = "https://new.example".to_string();
        assert_eq!(
            form.spec(&shown, &saved),
            json!({"type": "sse", "url": "https://new.example", "headers": {"X-Key": "kept"}})
        );
        form.remote = false;
        form.target = "npx".to_string();
        assert_eq!(
            form.spec(&shown, &saved),
            json!({"type": "stdio", "command": "npx", "args": [], "headers": {"X-Key": "kept"}})
        );
    }

    #[test]
    fn a_change_made_elsewhere_is_shown_before_it_is_replaced() {
        let shown = McpForm::of(&item(json!({"command": "old", "args": ["a"]})));
        let current = McpForm::of(&item(json!({"command": "theirs", "args": ["b"]})));
        let mut form = shown.clone();
        assert!(form.changed_elsewhere(&shown, &current).is_empty());
        form.target = "mine".to_string();
        assert_eq!(form.changed_elsewhere(&shown, &current), ["실행 명령어"]);
        let next = form.on_top_of(&shown, &current);
        assert_eq!((next.target.as_str(), next.args.as_str()), ("mine", "b"));
        assert!(next.changed_elsewhere(&current, &current).is_empty());
    }

    #[test]
    fn renaming_an_mcp_server_preserves_latest_server_raw_fields() {
        let orig_raw = json!({
            "type": "http",
            "url": "https://secret.example",
            "headers": {"Authorization": "Bearer old-secret"},
            "env": {"API_KEY": "old-key"},
            "futureField": 7
        });
        let latest_raw = json!({
            "type": "http",
            "url": "https://secret.example",
            "headers": {"Authorization": "Bearer latest-secret", "X-Trace": "new"},
            "env": {"API_KEY": "latest-key", "EXTRA": "kept"},
            "futureField": 99
        });
        let shown = McpForm::of(&item(orig_raw));
        let renamed = McpForm {
            name: "files-renamed".to_string(),
            ..shown.clone()
        };
        let spec = renamed.spec(&shown, &latest_raw);
        assert_eq!(spec, latest_raw);
    }
}
