use std::time::Duration;

use tokio::sync::oneshot;

use super::drivers::TurnHandles;
use super::{SupportedProvider, TurnExecutionEvidenceSink, TurnTransport};
use crate::cli_turn_types::{CliTurnError, ProviderCliOutput};

pub const DISPLAY_TEXT_TOOL_REQUESTED_CODE: &str = "display_text_tool_requested";

const TOOL_REQUEST_POLL: Duration = Duration::from_millis(20);
const STOP_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayOnlyText {
    pub effort: &'static str,
}

pub fn one_shot_text_effort(provider: SupportedProvider) -> Option<&'static str> {
    provider
        .descriptor()
        .capabilities
        .display_only_text
        .map(|display| display.effort)
        .or_else(|| provider.text_only_one_shot_effort())
}

pub struct OneShotTextWatch(Option<ToolRequestStop>);

struct ToolRequestStop {
    evidence: TurnExecutionEvidenceSink,
    stop_tx: oneshot::Sender<()>,
    caller_cancel: Option<oneshot::Receiver<()>>,
}

impl OneShotTextWatch {
    pub fn attach(
        provider: SupportedProvider,
        transport: &mut TurnTransport,
        handles: &mut TurnHandles<'_>,
    ) -> Self {
        if provider
            .descriptor()
            .capabilities
            .display_only_text
            .is_none()
        {
            return Self(None);
        }
        if let TurnTransport::AcpSession { plan, .. } = transport {
            plan.private_store = true;
        }
        let (stop_tx, stop_rx) = oneshot::channel();
        Self(Some(ToolRequestStop {
            evidence: TurnExecutionEvidenceSink::default(),
            stop_tx,
            caller_cancel: handles.cancel_rx.replace(stop_rx),
        }))
    }

    pub fn evidence(&self) -> Option<TurnExecutionEvidenceSink> {
        self.0.as_ref().map(|stop| stop.evidence.clone())
    }

    pub async fn run(
        self,
        turn: impl Future<Output = Result<ProviderCliOutput, CliTurnError>>,
    ) -> Result<ProviderCliOutput, CliTurnError> {
        let Some(ToolRequestStop {
            evidence,
            stop_tx,
            caller_cancel,
        }) = self.0
        else {
            return turn.await;
        };
        let mut turn = std::pin::pin!(turn);
        tokio::select! {
            biased;
            () = wait_tool_request(&evidence) => {}
            () = wait_caller_cancel(caller_cancel) => {
                let _ = stop_tx.send(());
                return turn.await;
            }
            result = &mut turn => {
                return if has_tool_request(&evidence) {
                    Err(tool_requested_error())
                } else {
                    result
                };
            }
        }
        let _ = stop_tx.send(());
        let _ = tokio::time::timeout(STOP_GRACE, &mut turn).await;
        Err(tool_requested_error())
    }
}

fn has_tool_request(evidence: &TurnExecutionEvidenceSink) -> bool {
    let seen = evidence.lock().unwrap_or_else(|err| err.into_inner());
    seen.tool_use_count > 0 || seen.permission_requests > 0
}

async fn wait_tool_request(evidence: &TurnExecutionEvidenceSink) {
    while !has_tool_request(evidence) {
        tokio::time::sleep(TOOL_REQUEST_POLL).await;
    }
}

async fn wait_caller_cancel(cancel: Option<oneshot::Receiver<()>>) {
    match cancel {
        Some(cancel) => {
            let _ = cancel.await;
        }
        None => std::future::pending().await,
    }
}

fn tool_requested_error() -> CliTurnError {
    CliTurnError::new(
        DISPLAY_TEXT_TOOL_REQUESTED_CODE,
        "화면에 보일 짧은 글을 만드는 중에 도구 호출이 있어 멈췄습니다.",
    )
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::*;
    use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
    use crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext;
    use crate::providers::drivers::{ProviderCli, run_turn_with_evidence};
    use crate::providers::{
        AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ResolvedPermission,
        TurnInstructions, TurnRequest,
    };

    const FAKE_ACP: &str = r#"#!/bin/sh
store=
while [ "$#" -gt 0 ]; do
  [ "$1" = "--gemini-dir" ] && store=$2
  shift
done
mkdir -p "$store/review" && : > "$store/review/conversation" || exit 60
level=high
update() {
  printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":%s}}\n' "$1"
}
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) result='{"protocolVersion":1}' ;;
    *'"method":"session/new"'*'"mcpServers":[]'*)
      result='{"sessionId":"s1","modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]},"configOptions":[{"id":"thought_level","type":"select","currentValue":"high","options":[{"value":"low"},{"value":"high"}]}]}' ;;
    *'"method":"session/set_config_option"'*'"low"'*) level=low; result='{"configOptions":[]}' ;;
    *'"method":"session/set_mode"'*) result='{"modeId":"plan"}' ;;
    *'"method":"session/prompt"'*CALL_TOOL*)
      update '{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Read","kind":"read"}'
      prompt=$id
      continue ;;
    *'"method":"session/prompt"'*ASK_FIRST*)
      printf '{"jsonrpc":"2.0","id":900,"method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"toolCallId":"t2","title":"Write","kind":"edit"},"options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}}\n'
      prompt=$id
      continue ;;
    *'"method":"session/cancel"'*) id=$prompt; result='{"stopReason":"cancelled"}' ;;
    *'"method":"session/prompt"'*)
      update "{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"$level $store\"}}"
      result='{"stopReason":"end_turn"}' ;;
    *'"method"'*) result='{}' ;;
    *) continue ;;
  esac
  [ -n "$id" ] && printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

    async fn run_fake(root: &Path, prompt: &str) -> Result<ProviderCliOutput, CliTurnError> {
        let data_dir = root.join("data");
        let cli = ProviderCli {
            binary: root.join("agy"),
            path: "/usr/bin:/bin".to_string(),
            cwd: root.join("cwd"),
            sandbox_host: AgyPmSandboxHostContext {
                data_dir: Some(data_dir.clone()),
                ..AgyPmSandboxHostContext::default()
            },
            clear_inherited_env: false,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: None,
        };
        let provider = SupportedProvider::Agy;
        let instructions = TurnInstructions::with_bot_identity(
            "title".to_string(),
            EffectiveInstructions::empty_for_compat(),
        );
        let mut transport = provider
            .try_launch_in(
                Some(&data_dir),
                &TurnRequest {
                    prompt,
                    resume_token: None,
                    model: None,
                    effort: provider
                        .descriptor()
                        .capabilities
                        .display_only_text
                        .map(|display| display.effort),
                    service_tier: None,
                    instructions: &instructions,
                    handoff_context: None,
                    permission: ResolvedPermission::from_parts(
                        ToolProfile::NoTools,
                        TurnPermissionPolicy::UnattendedReject,
                        true,
                    ),
                    isolation: IsolationScope::Bot,
                    account_env: &AccountRuntimeEnv::default(),
                    routing: None,
                    readonly_mcp: None,
                    session_work_items_mcp: None,
                    lsp_bridge_mcp: None,
                    inline_report_mcp: None,
                    fallback_todo_mcp: None,
                    secret_request_mcp: None,
                    skill_mcp: None,
                    external_mcp: None,
                    attachments: &[],
                    extra_readable_dirs: &[],
                    cwd: Some(&cli.cwd),
                },
            )
            .expect("launch");
        let mut handles = TurnHandles {
            provider_label: provider.id(),
            disabled_providers: &[],
            heartbeat_interval: Duration::from_secs(5),
            usage_sink: None,
            file_sink: None,
            activity_sink: None,
            launch_gate: None,
            cancel_rx: None,
        };
        let watch = OneShotTextWatch::attach(provider, &mut transport, &mut handles);
        let evidence = watch.evidence();
        tokio::time::timeout(
            Duration::from_secs(10),
            watch.run(run_turn_with_evidence(
                &cli,
                &transport,
                handles,
                evidence,
                |_| {},
            )),
        )
        .await
        .expect("turn must stop by itself")
    }

    #[tokio::test]
    async fn display_text_turn_keeps_a_private_store_and_stops_at_the_first_tool_request() {
        let root = std::env::temp_dir().join(format!("af-display-text-{}", uuid::Uuid::new_v4()));
        for dir in ["data", "cwd"] {
            std::fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        std::fs::write(
            root.join("data/settings.json"),
            r#"{"providers":{"agyReadOnlySandbox":true}}"#,
        )
        .expect("settings");
        std::fs::write(root.join("agy"), FAKE_ACP).expect("fake cli");
        std::fs::set_permissions(root.join("agy"), std::fs::Permissions::from_mode(0o755))
            .expect("chmod");

        let text = run_fake(&root, "PLAIN").await.expect("text").parsed.text;
        let store = text.strip_prefix("low ").expect("low effort");
        assert!(store.ends_with("agy-gated"), "{store}");
        assert!(!Path::new(store).exists(), "{store}");

        for prompt in ["CALL_TOOL", "ASK_FIRST"] {
            let code = run_fake(&root, prompt).await.err().map(|err| err.code);
            assert_eq!(
                code.as_deref(),
                Some(DISPLAY_TEXT_TOOL_REQUESTED_CODE),
                "{prompt}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
