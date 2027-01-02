use std::net::Ipv4Addr;
use std::sync::Arc;

use http::{Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::{
    ProcessSpec, ResolvedPermission, SessionWorkItemsMcpAttachment, SupportedProvider,
    TurnTransport,
};
use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
use crate::mcp_http::{self, McpResponse};
use crate::tool_approvals::{ToolApprovalVerdict, TurnToolApprovalContext};

const TOOL: &str = "request_user_question";
const SERVER: &str = "afdesk_question";

#[derive(Clone, Copy)]
pub enum Channel {
    Acp,
    Cli(fn(&mut ProcessSpec, &SessionWorkItemsMcpAttachment)),
}

pub fn available(id: &str) -> bool {
    !crate::mcp_schema_compat::is_class_b_disabled()
        || SupportedProvider::from_id(id).is_ok_and(|p| p.question_mcp().is_none())
}

pub fn enabled(provider: SupportedProvider, permission: ResolvedPermission) -> bool {
    provider.descriptor().capabilities.interactive_question
        && provider.question_mcp().is_some()
        && !crate::mcp_schema_compat::is_class_b_disabled()
        && permission.profile() != ToolProfile::NoTools
        && !permission.rejects_interactive_prompts()
        && matches!(
            permission.policy(),
            TurnPermissionPolicy::Supervised
                | TurnPermissionPolicy::WorkspaceAutoEdit
                | TurnPermissionPolicy::FullBypass
                | TurnPermissionPolicy::ReadOnly
        )
}

fn attachment(port: u16) -> SessionWorkItemsMcpAttachment {
    SessionWorkItemsMcpAttachment {
        server_name: SERVER.into(),
        url: format!("http://127.0.0.1:{port}/mcp"),
        token: Uuid::new_v4().simple().to_string(),
        token_env_var: "AFDESK_QUESTION_TOKEN".into(),
        allowed_tool_names: vec![TOOL.into()],
        mcp_config_path: None,
    }
}

impl Channel {
    fn attach(self, transport: &mut TurnTransport, mcp: &SessionWorkItemsMcpAttachment) -> bool {
        match (self, transport) {
            (
                Self::Cli(install),
                TurnTransport::OneShotCli {
                    spawn,
                    interactive_control: None,
                    ..
                },
            ) => {
                install(spawn, mcp);
                true
            }
            (Self::Acp, TurnTransport::AcpSession { plan, .. })
                if !plan.dialect.allows_interactive_questions()
                    && plan.tool_profile != ToolProfile::NoTools
                    && !matches!(
                        plan.permission_policy,
                        TurnPermissionPolicy::UnattendedReject
                            | TurnPermissionPolicy::BotWorkspaceWrite
                    ) =>
            {
                plan.question_mcp = Some(Box::new(mcp.clone()));
                true
            }
            _ => false,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn wired(self, mut transport: TurnTransport) -> bool {
        let mcp = attachment(9);
        self.attach(&mut transport, &mcp)
            && match transport {
                TurnTransport::OneShotCli { spawn, .. } => {
                    spawn.env.get(&mcp.token_env_var) == Some(&mcp.token)
                        && spawn.args.iter().any(|arg| arg.contains(TOOL))
                        && spawn.args.iter().any(|arg| arg.contains(&mcp.url))
                        && !spawn.args.iter().any(|arg| arg.contains(&mcp.token))
                }
                TurnTransport::AcpSession { plan, .. } => {
                    plan.question_mcp.as_deref() == Some(&mcp)
                }
            }
    }
}

pub struct Pending {
    listener: TcpListener,
    port: u16,
    token: String,
    pub transport: TurnTransport,
}

pub async fn prepare(provider: SupportedProvider, transport: &TurnTransport) -> Option<Pending> {
    let channel = provider.question_mcp()?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let mcp = attachment(port);
    let mut transport = transport.clone();
    channel.attach(&mut transport, &mcp).then_some(Pending {
        listener,
        port,
        token: mcp.token,
        transport,
    })
}

pub struct Server(JoinHandle<()>);

impl Drop for Server {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Pending {
    pub fn start(self, ctx: TurnToolApprovalContext) -> (TurnTransport, Server) {
        let state = Arc::new((self.port, self.token, ctx));
        let task = tokio::spawn(mcp_http::accept_connections(
            self.listener,
            state,
            |request, state| async move {
                let (port, token, ctx) = state.as_ref();
                mcp_http::handle_mcp_request(request, *port, token, |body| async move {
                    respond(ctx, &body).await
                })
                .await
            },
        ));
        (self.transport, Server(task))
    }
}

fn rpc(value: Value) -> McpResponse {
    Response::builder()
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(Full::from(value.to_string()))
        .expect("static response header")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Question {
    question: String,
    options: Vec<String>,
}

struct CancelOnDrop(watch::Sender<bool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

async fn ask(ctx: &TurnToolApprovalContext, args: Value) -> Option<String> {
    let Question { question, options } = serde_json::from_value(args).ok()?;
    if options.len() < 2 {
        return None;
    }
    let options: Vec<_> = options
        .into_iter()
        .map(|label| json!({"label":label}))
        .collect();
    let input = json!({"questions":[{"question":question,"options":options,"allowFreeText":false,"multiSelect":false}]});
    let (_, input) = (ctx.redact_for_record)(TOOL, &input);
    let question = input.pointer("/questions/0/question")?.as_str()?;
    let request_id = Uuid::new_v4().to_string();
    let (cancel, rx) = watch::channel(false);
    let _cancel = CancelOnDrop(cancel);
    let limit = SupportedProvider::from_id(&ctx.provider)
        .ok()?
        .mcp_call_deadline()
        .silent_wait_budget();
    let wait = tokio::spawn({
        let ctx = ctx.clone();
        let input = input.clone();
        async move {
            ctx.request_user_question(&request_id, &input, Some(rx))
                .await
        }
    });
    let (answer, verdict) = tokio::time::timeout(limit, wait).await.ok()?.ok()?;
    if !matches!(verdict, ToolApprovalVerdict::Allow) || ctx.attempt.is_closed() {
        return None;
    }
    answer["answers"][question].as_str().map(str::to_owned)
}

async fn respond(ctx: &TurnToolApprovalContext, body: &[u8]) -> McpResponse {
    if ctx.attempt.is_closed() || crate::mcp_schema_compat::is_class_b_disabled() {
        return mcp_http::status_response(StatusCode::FORBIDDEN);
    }
    let Ok(mut request) = serde_json::from_slice::<Value>(body) else {
        return mcp_http::status_response(StatusCode::BAD_REQUEST);
    };
    let id = request["id"].clone();
    if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
        return mcp_http::status_response(StatusCode::BAD_REQUEST);
    }
    if request.get("id").is_none() {
        return mcp_http::status_response(StatusCode::ACCEPTED);
    }
    if !id.is_string() && !id.is_number() {
        return mcp_http::status_response(StatusCode::BAD_REQUEST);
    }
    let result = match request["method"].as_str() {
        Some("initialize") => {
            let version = request
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .filter(|v| mcp_http::PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(mcp_http::LATEST_PROTOCOL_VERSION);
            json!({"protocolVersion": version, "serverInfo":{"name":SERVER,"version":"1"},"capabilities":{"tools":{}}})
        }
        Some("ping") => json!({}),
        Some("tools/list") => json!({"tools":[{
            "name":TOOL,
            "description":"Ask the user to choose one option in a question card and wait for their answer. Never request credentials or tool approval.",
            "inputSchema":{"type":"object","additionalProperties":false,"required":["question","options"],
                "properties":{"question":{"type":"string"},"options":{"type":"array","minItems":2,"maxItems":24,"items":{"type":"string"}}}}
        }]}),
        Some("tools/call")
            if request.pointer("/params/name").and_then(Value::as_str) == Some(TOOL) =>
        {
            match ask(ctx, request["params"]["arguments"].take()).await {
                Some(text) => json!({"content":[{"type":"text","text":text}],"isError":false}),
                None => {
                    json!({"content":[{"type":"text","text":"Question rejected, cancelled or expired"}],"isError":true})
                }
            }
        }
        _ => {
            return rpc(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unknown method or tool"}}),
            );
        }
    };
    rpc(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
