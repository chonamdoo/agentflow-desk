use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::chat_attachments::SavedChatAttachment;
use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
use crate::providers::claude::transport_with_claude_accept_edits_fallback;
use crate::providers::drivers::{LaunchGateFuture, ProviderCli, TurnHandles, run_turn};
use crate::providers::{
    AccountRuntimeEnv, IsolationScope, ProviderError, ResolvedPermission, SupportedProvider,
    TurnInstructions, TurnRequest, TurnTransport,
};

const REFERENCE: &str = "chat-text-marker-7f3a";

const TEXTS: &[&str] = &[
    "안녕하세요. 오늘 할 일을 정리해 주세요.",
    "  앞뒤에 빈칸이 있는 글  ",
    "첫 줄\n둘째 줄\n\n넷째 줄\n",
    "\t탭으로 시작하는 글",
    "- 첫 항목\n- 둘째 항목",
    "--help",
    "-x value",
    "--",
    "-",
    "\"quoted\" 'single' $HOME `cmd` \\n \\",
    "/help",
    "/review 123 main",
    "/plan\n첫 줄\n둘째 줄\n",
    "  /status  \n",
];

const ANSWERING_CLI: &str = r#"#!/bin/sh
here=$(dirname "$0")
: > "$here/args"
for item in "$@"; do printf '%s\0' "$item" >> "$here/args"; done
case " $* " in
  *" --input-format "*) IFS= read -r frame; printf '%s' "$frame" > "$here/input" ;;
  *) cat > "$here/input" ;;
esac
case " $* " in
  *" exec "*)
    printf '%s\n' '{"type":"thread.started","thread_id":"t-1"}'
    printf '%s\n' '{"type":"item.completed","item":{"id":"i-1","type":"agent_message","text":"ok"}}'
    printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
    ;;
  *)
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
    ;;
esac
"#;

struct Case {
    name: &'static str,
    isolation: IsolationScope,
    permission: ResolvedPermission,
    resume: Option<&'static str>,
    handoff: Option<&'static str>,
    with_attachments: bool,
}

fn case(name: &'static str, isolation: IsolationScope, permission: ResolvedPermission) -> Case {
    Case {
        name,
        isolation,
        permission,
        resume: None,
        handoff: None,
        with_attachments: false,
    }
}

fn session(
    profile: ToolProfile,
    policy: TurnPermissionPolicy,
    unattended: bool,
) -> ResolvedPermission {
    ResolvedPermission::from_parts(profile, policy, unattended)
}

fn cases() -> Vec<Case> {
    use IsolationScope::{AfWorker, Bot, Session};
    use ToolProfile::{NoTools, ReadOnlyExplorer, WriteWorker};
    use TurnPermissionPolicy::{FullBypass, ReadOnly, Supervised, WorkspaceAutoEdit};

    let write = |policy| session(WriteWorker, policy, false);
    vec![
        case("session supervised", Session, write(Supervised)),
        case("session auto edit", Session, write(WorkspaceAutoEdit)),
        Case {
            resume: Some("tok-1"),
            ..case("session full resume", Session, write(FullBypass))
        },
        Case {
            handoff: Some("[Session Handoff]\n이전 대화 요약"),
            ..case(
                "session read only handoff",
                Session,
                session(ReadOnlyExplorer, ReadOnly, false),
            )
        },
        case(
            "session unattended",
            Session,
            session(WriteWorker, Supervised, true),
        ),
        Case {
            with_attachments: true,
            ..case("session attachments", Session, write(WorkspaceAutoEdit))
        },
        case("bot", Bot, ResolvedPermission::for_bot(NoTools)),
        Case {
            resume: Some("tok-2"),
            ..case(
                "bot read only resume",
                Bot,
                ResolvedPermission::for_bot(ReadOnlyExplorer),
            )
        },
        Case {
            with_attachments: true,
            ..case("bot attachments", Bot, ResolvedPermission::for_bot(NoTools))
        },
        case("worker", AfWorker, write(Supervised)),
    ]
}

struct Workspace {
    dir: PathBuf,
}

impl Workspace {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("af-chat-text-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("workspace");
        Self { dir }
    }

    fn attachments(&self) -> Vec<SavedChatAttachment> {
        [
            ("notes.txt", "text/plain", false),
            ("shot.png", "image/png", true),
        ]
        .into_iter()
        .map(|(name, mime, is_image)| {
            let path = self.dir.join(name);
            std::fs::write(&path, b"data").expect("attachment");
            SavedChatAttachment {
                id: name.to_string(),
                name: name.to_string(),
                mime_type: mime.to_string(),
                size_bytes: 4,
                path,
                is_image,
                image_number: is_image.then_some(1),
            }
        })
        .collect()
    }

    fn cli(&self, body: &str) -> ProviderCli {
        let binary = self.dir.join("provider-cli");
        if !binary.exists() {
            std::fs::write(&binary, body).expect("script");
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }
        ProviderCli {
            binary,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: self.dir.clone(),
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: false,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: None,
        }
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn launch(
        &self,
        provider: SupportedProvider,
        text: &str,
        case: &Case,
    ) -> Option<TurnTransport> {
        let instructions = TurnInstructions::empty();
        let mut account_env = AccountRuntimeEnv::default();
        account_env
            .env
            .insert("ANTHROPIC_API_KEY".to_string(), "test".to_string());
        let attachments = if case.with_attachments {
            self.attachments()
        } else {
            Vec::new()
        };
        let launched = provider.try_launch(&TurnRequest {
            prompt: text,
            resume_token: case.resume,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: case.handoff,
            permission: case.permission,
            isolation: case.isolation,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &attachments,
            extra_readable_dirs: &[],
            cwd: Some(&self.dir),
        });
        match launched {
            Ok(transport) => Some(transport),
            Err(ProviderError::CapabilityUnavailable { .. }) => None,
            Err(error) => panic!("{}: {error}", case.name),
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn handles<'a>(cancel_rx: Option<tokio::sync::oneshot::Receiver<()>>) -> TurnHandles<'a> {
    TurnHandles {
        provider_label: "provider",
        disabled_providers: &[],
        heartbeat_interval: Duration::from_secs(1),
        usage_sink: None,
        file_sink: None,
        activity_sink: None,
        launch_gate: None,
        cancel_rx,
    }
}

struct Delivery {
    args: Vec<String>,
    text: String,
}

async fn deliver(workspace: &Workspace, transport: &TurnTransport) -> Delivery {
    match transport {
        TurnTransport::AcpSession { spawn, plan } => Delivery {
            args: spawn.args.clone(),
            text: plan.prompt.clone(),
        },
        TurnTransport::OneShotCli { .. } => {
            let cli = workspace.cli(ANSWERING_CLI);
            let _ = std::fs::remove_file(workspace.dir.join("args"));
            let _ = std::fs::remove_file(workspace.dir.join("input"));
            run_turn(&cli, transport, handles(None), |_| {})
                .await
                .expect("turn");
            let args: Vec<String> = workspace
                .read("args")
                .split_terminator('\0')
                .map(str::to_string)
                .collect();
            let input = workspace.read("input");
            let text = if args.iter().any(|arg| arg == "--input-format") {
                serde_json::from_str::<Value>(&input)
                    .ok()
                    .and_then(|frame| frame["message"]["content"].as_str().map(str::to_string))
                    .unwrap_or_default()
            } else {
                input
            };
            Delivery { args, text }
        }
    }
}

#[tokio::test]
async fn every_provider_receives_chat_text_as_written() {
    for provider in SupportedProvider::ALL {
        let mut checked = 0;
        for case in cases() {
            let workspace = Workspace::new();
            let Some(transport) = workspace.launch(provider, REFERENCE, &case) else {
                continue;
            };
            let reference = deliver(&workspace, &transport).await;
            assert!(
                reference.text.contains(REFERENCE),
                "{} / {}: text",
                provider.id(),
                case.name
            );
            for (index, text) in TEXTS.iter().enumerate() {
                let label = format!("{} / {} / text {index}", provider.id(), case.name);
                let transport = workspace.launch(provider, text, &case).expect("launch");
                let seen = deliver(&workspace, &transport).await;
                assert_eq!(seen.args, reference.args, "{label}: arguments");
                assert_eq!(
                    seen.text,
                    reference.text.replace(REFERENCE, text),
                    "{label}: text"
                );
            }
            checked += 1;
        }
        assert!(checked > 0, "{}: no case ran", provider.id());
    }
}

#[tokio::test]
async fn accept_edits_retry_keeps_chat_text() {
    let workspace = Workspace::new();
    let case = case(
        "session auto edit",
        IsolationScope::Session,
        session(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        ),
    );
    for (index, text) in TEXTS.iter().enumerate() {
        let first = workspace
            .launch(SupportedProvider::Claude, text, &case)
            .expect("launch");
        let retry = transport_with_claude_accept_edits_fallback(&first).expect("retry transport");
        let seen = deliver(&workspace, &retry).await;
        assert_eq!(seen.text, *text, "text {index}");
    }
}

fn long_text() -> String {
    "긴 글 한 줄\n".repeat(30_000)
}

fn one_shot_case() -> Case {
    case(
        "bot",
        IsolationScope::Bot,
        ResolvedPermission::for_bot(ToolProfile::NoTools),
    )
}

fn one_shot(
    workspace: &Workspace,
    provider: SupportedProvider,
    text: &str,
) -> Option<TurnTransport> {
    workspace
        .launch(provider, text, &one_shot_case())
        .filter(|transport| matches!(transport, TurnTransport::OneShotCli { .. }))
}

#[tokio::test]
async fn long_chat_text_flows_while_output_streams() {
    let script = r#"#!/bin/sh
here=$(dirname "$0")
i=0
while [ "$i" -lt 2000 ]; do
  printf '{"type":"noise","pad":"%0200d"}\n' "$i"
  i=$((i + 1))
done
cat > "$here/input"
case " $* " in
  *" exec "*)
    printf '%s\n' '{"type":"item.completed","item":{"id":"i-1","type":"agent_message","text":"ok"}}'
    printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
    ;;
  *)
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
    ;;
esac
"#;
    let text = long_text();
    for provider in SupportedProvider::ALL {
        let workspace = Workspace::new();
        let Some(transport) = one_shot(&workspace, provider, &text) else {
            continue;
        };
        let cli = workspace.cli(script);
        tokio::time::timeout(
            Duration::from_secs(30),
            run_turn(&cli, &transport, handles(None), |_| {}),
        )
        .await
        .expect("no stall")
        .expect("turn");
        assert!(workspace.read("input") == text, "{}", provider.id());
    }
}

#[tokio::test]
async fn chat_text_arrives_while_the_launch_step_is_still_running() {
    for provider in SupportedProvider::ALL {
        let workspace = Workspace::new();
        let Some(transport) = one_shot(&workspace, provider, REFERENCE) else {
            continue;
        };
        let cli = workspace.cli(ANSWERING_CLI);
        let input = workspace.dir.join("input");
        let input = &input;
        let gate = move |mut cmd: tokio::process::Command| -> LaunchGateFuture<'_> {
            Box::pin(async move {
                let child = cmd.spawn().expect("spawn");
                drop(cmd);
                tokio::time::timeout(Duration::from_secs(10), async {
                    while std::fs::read_to_string(input)
                        .unwrap_or_default()
                        .is_empty()
                    {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .expect("text arrives");
                Ok(child)
            })
        };
        let handles = TurnHandles {
            launch_gate: Some(&gate),
            ..handles(None)
        };
        run_turn(&cli, &transport, handles, |_| {})
            .await
            .expect("turn");
    }
}

#[tokio::test]
async fn early_exit_reports_the_same_error_for_long_text() {
    let unread = "#!/bin/sh\nprintf '%s\\n' 'stopped early' >&2\nexit 3\n";
    let partly_read =
        "#!/bin/sh\nhead -c 8 >/dev/null\nprintf '%s\\n' 'stopped early' >&2\nexit 3\n";
    for provider in SupportedProvider::ALL {
        for script in [unread, partly_read] {
            let workspace = Workspace::new();
            let cli = workspace.cli(script);
            let mut errors = Vec::new();
            for text in [REFERENCE.to_string(), long_text()] {
                let Some(transport) = one_shot(&workspace, provider, &text) else {
                    continue;
                };
                let outcome = run_turn(&cli, &transport, handles(None), |_| {}).await;
                let Err(error) = outcome else {
                    panic!("turn fails");
                };
                errors.push((error.code, error.message));
            }
            assert!(
                errors.windows(2).all(|pair| pair[0] == pair[1]),
                "{}: {errors:?}",
                provider.id()
            );
        }
    }
}

#[tokio::test]
async fn cancel_ends_a_turn_that_stops_reading_its_input() {
    let unread = "#!/bin/sh\n: > \"$(dirname \"$0\")/ready\"\nexec sleep 60\n";
    let partly_read =
        "#!/bin/sh\nhead -c 8 >/dev/null\n: > \"$(dirname \"$0\")/ready\"\nexec sleep 60\n";
    for provider in SupportedProvider::ALL {
        for script in [unread, partly_read] {
            let workspace = Workspace::new();
            let Some(transport) = one_shot(&workspace, provider, &long_text()) else {
                continue;
            };
            let cli = workspace.cli(script);
            let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
            let ready = workspace.dir.join("ready");
            let canceller = tokio::spawn(async move {
                while !ready.exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                let _ = cancel_tx.send(());
            });
            let outcome = tokio::time::timeout(
                Duration::from_secs(30),
                run_turn(&cli, &transport, handles(Some(cancel_rx)), |_| {}),
            )
            .await
            .expect("cancel returns");
            let Err(error) = outcome else {
                panic!("cancelled");
            };
            canceller.abort();
            assert_eq!(error.code, "turn_cancelled", "{}", provider.id());
        }
    }
}

#[test]
fn inactivity_limit_ends_a_turn_that_stops_reading_its_input() {
    const CHILD: &str = "AF_CHAT_TEXT_INACTIVITY_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let (_, module) = module_path!().split_once("::").expect("module");
        let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .arg(format!(
                "{module}::inactivity_limit_ends_a_turn_that_stops_reading_its_input"
            ))
            .args(["--exact", "--test-threads=1"])
            .env(CHILD, "1")
            .env("AFDESK_INACTIVITY_TIMEOUT_SECS", "1")
            .output()
            .expect("child test");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let script = "#!/bin/sh\nhead -c 8 >/dev/null\nexec sleep 60\n";
            for provider in SupportedProvider::ALL {
                let workspace = Workspace::new();
                let Some(transport) = one_shot(&workspace, provider, &long_text()) else {
                    continue;
                };
                let cli = workspace.cli(script);
                let outcome = tokio::time::timeout(
                    Duration::from_secs(30),
                    run_turn(&cli, &transport, handles(None), |_| {}),
                )
                .await
                .expect("limit applies");
                let Err(error) = outcome else {
                    panic!("times out");
                };
                assert_eq!(error.code, "turn_timeout", "{}", provider.id());
            }
        });
}

#[tokio::test]
async fn no_input_writer_outlives_the_turn() {
    let script = r#"#!/bin/sh
here=$(dirname "$0")
exec 3<&0
/usr/bin/perl -e '
use POSIX qw(setsid);
setsid();
alarm 30;
open(my $held, ">", "$ARGV[0]/held") or die;
close $held;
select(undef, undef, undef, 0.05) until -e "$ARGV[0]/go";
my $total = 0;
while (my $read = sysread(STDIN, my $buffer, 65536)) { $total += $read }
open(my $out, ">", "$ARGV[0]/count.tmp") or die;
print $out $total;
close $out;
rename("$ARGV[0]/count.tmp", "$ARGV[0]/count");
' "$here" <&3 >/dev/null 2>&1 &
while [ ! -e "$here/held" ]; do sleep 0.05; done
exit 3
"#;
    let text = long_text();
    for provider in SupportedProvider::ALL {
        let workspace = Workspace::new();
        let Some(transport) = one_shot(&workspace, provider, &text) else {
            continue;
        };
        let cli = workspace.cli(script);
        let outcome = tokio::time::timeout(
            Duration::from_secs(30),
            run_turn(&cli, &transport, handles(None), |_| {}),
        )
        .await
        .expect("turn returns");
        assert!(outcome.is_err(), "{}", provider.id());
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::fs::write(workspace.dir.join("go"), "").expect("go");
        let count = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Ok(count) = std::fs::read_to_string(workspace.dir.join("count")) {
                    break count;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("holder reports");
        let read: usize = count.trim().parse().expect("count");
        assert!(read < text.len(), "{}: {read}", provider.id());
    }
}

#[tokio::test]
async fn codex_orders_numbered_images_before_converted_images() {
    let workspace = Workspace::new();
    let conv_path = workspace.dir.join("converted.jpg");
    let first_path = workspace.dir.join("first.png");
    let second_path = workspace.dir.join("second.png");
    let txt_path = workspace.dir.join("notes.txt");
    std::fs::write(&conv_path, b"jpg").expect("conv");
    std::fs::write(&first_path, b"png1").expect("first");
    std::fs::write(&second_path, b"png2").expect("second");
    std::fs::write(&txt_path, b"note").expect("txt");
    let attachments = vec![
        SavedChatAttachment {
            id: "conv".to_string(),
            name: "scan.tiff".to_string(),
            mime_type: "image/jpeg".to_string(),
            size_bytes: 3,
            path: conv_path.clone(),
            is_image: true,
            image_number: None,
        },
        SavedChatAttachment {
            id: "img2".to_string(),
            name: "second.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 4,
            path: second_path.clone(),
            is_image: true,
            image_number: Some(2),
        },
        SavedChatAttachment {
            id: "txt".to_string(),
            name: "notes.txt".to_string(),
            mime_type: "text/plain".to_string(),
            size_bytes: 4,
            path: txt_path,
            is_image: false,
            image_number: None,
        },
        SavedChatAttachment {
            id: "img1".to_string(),
            name: "first.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 4,
            path: first_path.clone(),
            is_image: true,
            image_number: Some(1),
        },
    ];
    let instructions = TurnInstructions::empty();
    let account_env = AccountRuntimeEnv::default();
    let launched = SupportedProvider::Codex
        .try_launch(&TurnRequest {
            prompt: "compare images",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                false,
            ),
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &attachments,
            extra_readable_dirs: &[],
            cwd: Some(&workspace.dir),
        })
        .expect("codex launch");
    let delivery = deliver(&workspace, &launched).await;
    let image_args: Vec<&str> = delivery
        .args
        .windows(2)
        .filter_map(|w| (w[0] == "-i").then_some(w[1].as_str()))
        .collect();
    assert_eq!(
        image_args,
        vec![
            first_path.to_string_lossy().as_ref(),
            second_path.to_string_lossy().as_ref(),
            conv_path.to_string_lossy().as_ref(),
        ]
    );
}
