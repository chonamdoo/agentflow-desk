use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use af_desk_server::git_env::command_std_without_git_env;
use af_desk_server::providers::SupportedProvider;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use crate::ChildSandbox;
use crate::common::fake_provider::{FakeCliSpec, write_executable};
use crate::common::sandbox_env::SANDBOX_TOKEN;

const CREATE: &str = "/api/projects/empty";
const ADD: &str = "/api/af/project-add";
const ACP_MCP_SUPPORT: &str = r#""mcpCapabilities":{"http":true}"#;
const OWNER_GIT_FILES: [&str; 2] = [".gitconfig", ".config/git"];
const BLOCKING_HOOKS: [&str; 5] = [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "reference-transaction",
];
const ADDS: &str = r#"[ ! -f "$ROOT/rows" ] || printf ',' >> "$ROOT/rows"
    printf '{"id":"%s","path":"%s","board":{"cards":[],"runs":[]}}' "$name" "$3" >> "$ROOT/rows"
    printf '{"project":{"id":"%s","path":"%s"}}\n' "$name" "$3""#;
const MACOS_GIT_STUB: &str = "echo 'xcrun: error: invalid active developer path (/Library/Developer/CommandLineTools)' >&2; exit 1";
const MACOS_GIT_STUB_ASKING_TO_INSTALL: &str =
    "echo 'xcode-select: note: No developer tools were found, requesting install.' >&2; exit 1";
#[cfg(target_os = "macos")]
const SANDBOXED_AGY: &str = r#"#!/bin/sh
file=$(cat "__FILE__" 2>/dev/null || echo closed)
secret=closed
if cat "__SECRET__" >/dev/null 2>&1; then secret=open; fi
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  [ -n "$id" ] || continue
  result='{}'
  case "$line" in
    *'"method":"initialize"'*) result='{"protocolVersion":1,"agentCapabilities":{}}' ;;
    *'"method":"session/new"'*) result='{"sessionId":"agy-s-1","modes":{"currentModeId":"plan","availableModes":[{"id":"plan","name":"Plan"}]}}' ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agy-s-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"file: %s, secret: %s"}}}}\n' "$file" "$secret"
      result='{"stopReason":"end_turn"}' ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;
const REFUSES: &str = "echo 'af: refused' >&2; exit 2";
const REFUSES_AFTER_RECORDING: &str = r#"mkdir "$3/.git/agent-flow"
    echo '{}' > "$3/.git/agent-flow/project-pending.json"
    exit 1"#;

fn install_af(root: &Path, on_add: &str) {
    let script = r#"#!/bin/sh
set -eu
ROOT="__ROOT__"
case "$1" in
  host) echo 11111111-1111-4111-8111-111111111111 ;;
  state-root) printf '{"resolved":"%s/state"}\n' "$ROOT" ;;
  status)
    rows=""
    [ ! -f "$ROOT/rows" ] || rows=$(cat "$ROOT/rows")
    printf '{"schema":"af-board/1","state_root":"%s/state","projects":[%s]}\n' "$ROOT" "$rows" ;;
  project)
    [ "$2" = add ] || exit 0
    echo "$3" >> "$ROOT/added"
    name=$(basename "$3")
    __ON_ADD__ ;;
  *) echo '{"ok":true}' ;;
esac
"#
    .replace("__ROOT__", &root.display().to_string())
    .replace("__ON_ADD__", on_add);
    let af = root.join("bin/af");
    write_executable(&af, &script);
    fs::create_dir_all(root.join("state")).expect("state root");
    fs::write(
        root.join("data/tools.lock.json"),
        json!({ "schema": 1, "af": { "path": af } }).to_string(),
    )
    .expect("tools lock");
}

fn real_git() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .expect("git")
}

fn install_git(root: &Path, before: &str) {
    write_executable(
        &root.join("bin/git"),
        &format!(
            "#!/bin/sh\n{before}\nexec \"{}\" \"$@\"\n",
            real_git().display()
        ),
    );
}

fn git(folder: &Path, args: &[&str]) -> String {
    let mut command: Command = command_std_without_git_env(real_git());
    let out = command
        .arg("-C")
        .arg(folder)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn added(root: &Path) -> Vec<String> {
    fs::read_to_string(root.join("added"))
        .unwrap_or_default()
        .lines()
        .map(ToString::to_string)
        .collect()
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("read folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

async fn call(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let payload = body.map_or_else(Vec::new, |body| body.to_string().into_bytes());
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("request");
    let response = sender.send_request(request).await.expect("send");
    let status = response.status();
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn create(port: u16, body: Value) -> (StatusCode, Value) {
    call(port, SANDBOX_TOKEN, Method::POST, CREATE, Some(body)).await
}

async fn wait_until_listed(port: u16, id: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (status, projects) =
            call(port, SANDBOX_TOKEN, Method::GET, "/api/projects", None).await;
        assert_eq!(status, StatusCode::OK, "{projects}");
        if projects
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["id"] == id))
        {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{id} is not listed: {projects}"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

fn refusal(response: &(StatusCode, Value)) -> (StatusCode, &str) {
    let error = &response.1["error"];
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "{}",
        response.1
    );
    (response.0, error["code"].as_str().unwrap_or_default())
}

fn assert_created(response: &(StatusCode, Value), folder: &Path) {
    assert_eq!(response.0, StatusCode::OK, "{}", response.1);
    assert_eq!(response.1["code"], 0, "{}", response.1);
    assert_eq!(
        response.1["registration"]["project"]["path"],
        folder.display().to_string(),
        "{}",
        response.1
    );
    assert_eq!(git(folder, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(git(folder, &["status", "--porcelain"]), "");
}

fn default_place(server: &ChildSandbox) -> PathBuf {
    server.root.join("home/AgentFlow")
}

fn install_provider_without_mcp(server: &ChildSandbox, provider: SupportedProvider) {
    server.install_fake_provider(provider, &FakeCliSpec::default());
    let binary = server.bin_dir.join(provider.descriptor().binary_name);
    let script = fs::read_to_string(&binary).expect("fake CLI");
    assert!(script.contains(ACP_MCP_SUPPORT));
    write_executable(&binary, &script.replace(ACP_MCP_SUPPORT, ""));
}

#[tokio::test]
async fn every_provider_answers_the_first_message_in_a_project_made_from_a_name() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let server = ChildSandbox::start(&format!("empty-{}", provider.id()), &[]);
                install_af(&server.root, ADDS);
                install_git(&server.root, "");
                install_provider_without_mcp(&server, provider);
                let folder = default_place(&server).join("새 프로젝트");

                let made = create(server.port, json!({ "name": " 새 프로젝트 " })).await;
                assert_created(&made, &folder);
                assert_eq!(
                    added(&server.root),
                    [folder.display().to_string()],
                    "{}",
                    provider.id()
                );
                let id = made.1["registration"]["project"]["id"]
                    .as_str()
                    .expect("project id");
                wait_until_listed(server.port, id).await;

                let (status, session) = server
                    .request(
                        Method::POST,
                        "/api/sessions",
                        Some(json!({
                            "provider": provider.id(),
                            "role": "worker",
                            "autonomy": "full",
                            "projectId": id,
                            "text": "hello",
                        })),
                    )
                    .await;
                assert_eq!(status, StatusCode::CREATED, "{}: {session}", provider.id());
                let snap = server
                    .wait_for_session_terminal(session["sessionId"].as_str().expect("session id"))
                    .await;
                assert_eq!(
                    snap["session"]["projectId"],
                    id,
                    "{}: {snap}",
                    provider.id()
                );
                assert_eq!(
                    snap["turns"][0]["status"],
                    "completed",
                    "{}: {snap}",
                    provider.id()
                );
                assert!(
                    snap["items"].as_array().is_some_and(|items| items
                        .iter()
                        .any(|row| row["item"]["text"] == "conformance ok")),
                    "{}: {snap}",
                    provider.id()
                );
            }),
    )
    .await;
}

#[tokio::test]
async fn a_home_without_git_settings_gets_a_first_commit_and_stays_without_them() {
    let server = ChildSandbox::start("empty-no-identity", &[]);
    install_af(&server.root, ADDS);
    install_git(&server.root, "");
    let folder = server.root.join("made/here/first");

    let made = create(
        server.port,
        json!({ "name": "first", "parentDir": server.root.join("made/here") }),
    )
    .await;
    assert_created(&made, &folder);
    wait_until_listed(server.port, "first").await;
    for file in OWNER_GIT_FILES {
        assert!(!server.root.join("home").join(file).exists(), "{file}");
    }
}

#[tokio::test]
async fn owner_hooks_templates_and_signing_do_not_stop_the_first_commit() {
    let server = ChildSandbox::start("empty-owner-git", &[]);
    install_af(&server.root, ADDS);
    install_git(&server.root, "");
    let home = server.root.join("home");
    for hook in BLOCKING_HOOKS {
        for hooks in ["hooks", "template/hooks"] {
            write_executable(&home.join(hooks).join(hook), "#!/bin/sh\nexit 1\n");
        }
    }
    let settings = format!(
        "[user]\n\tuseConfigOnly = true\n[commit]\n\tgpgSign = true\n[gpg]\n\tprogram = /missing\n[init]\n\ttemplateDir = {0}/template\n[core]\n\thooksPath = {0}/hooks\n",
        home.display()
    );
    fs::write(home.join(".gitconfig"), &settings).expect("git settings");

    let made = create(server.port, json!({ "name": "first" })).await;
    let folder = default_place(&server).join("first");
    assert_created(&made, &folder);
    assert!(!folder.join(".git/hooks").exists());
    assert_eq!(
        fs::read_to_string(home.join(".gitconfig")).expect("git settings"),
        settings
    );
}

#[tokio::test]
async fn bad_names_and_unusable_places_are_refused_before_anything_is_made() {
    let server = ChildSandbox::start("empty-refused", &[]);
    install_af(&server.root, ADDS);
    install_git(&server.root, "");
    let place = server.root.join("place");
    fs::create_dir(&place).expect("place");
    let mut names: Vec<Value> = [
        "", "   ", "a/b", "/a", "a\\b", ".", "..", "../a", "a..b", ".git", "a\nb", "a\n",
        "a\u{0}b", "a\u{7f}",
    ]
    .into_iter()
    .map(Value::from)
    .collect();
    names.extend([json!("a".repeat(256)), json!(7), Value::Null]);
    for name in names {
        let refused = create(server.port, json!({ "name": name, "parentDir": place })).await;
        assert_eq!(
            refusal(&refused),
            (StatusCode::BAD_REQUEST, "invalid_project_name")
        );
    }
    let refused = create(server.port, json!({ "parentDir": place })).await;
    assert_eq!(
        refusal(&refused),
        (StatusCode::BAD_REQUEST, "invalid_project_name")
    );
    for name in ["../a", ".git"] {
        let refused = create(server.port, json!({ "name": name })).await;
        assert_eq!(
            refusal(&refused),
            (StatusCode::BAD_REQUEST, "invalid_project_name")
        );
    }
    for parent in [json!("relative"), json!("-x"), json!(7)] {
        let refused = create(server.port, json!({ "name": "a", "parentDir": parent })).await;
        assert_eq!(
            refusal(&refused),
            (StatusCode::BAD_REQUEST, "invalid_request")
        );
    }
    let file = server.root.join("file");
    fs::write(&file, "mine").expect("file");
    let refused = create(server.port, json!({ "name": "a", "parentDir": file })).await;
    assert_eq!(
        refusal(&refused),
        (StatusCode::BAD_REQUEST, "project_folder_unavailable")
    );

    assert_eq!(fs::read_to_string(&file).expect("file"), "mine");
    assert_eq!(names_in(&place), Vec::<String>::new());
    assert!(!default_place(&server).exists());
    assert_eq!(added(&server.root), Vec::<String>::new());
}

#[tokio::test]
async fn a_taken_name_is_refused_and_two_requests_make_one_project() {
    let server = ChildSandbox::start("empty-taken", &[]);
    install_af(&server.root, ADDS);
    install_git(&server.root, "");
    let place = server.root.join("place");
    fs::create_dir_all(place.join("mine")).expect("owner folder");
    fs::write(place.join("mine/note"), "keep").expect("owner file");
    fs::write(place.join("file"), "keep").expect("owner file");

    for name in ["mine", "file"] {
        let refused = create(server.port, json!({ "name": name, "parentDir": place })).await;
        assert_eq!(
            refusal(&refused),
            (StatusCode::CONFLICT, "project_folder_exists")
        );
    }
    assert_eq!(names_in(&place.join("mine")), ["note"]);
    assert_eq!(
        fs::read_to_string(place.join("file")).expect("owner file"),
        "keep"
    );

    let body = json!({ "name": "both", "parentDir": place });
    let (one, two) = tokio::join!(
        create(server.port, body.clone()),
        create(server.port, body.clone())
    );
    let (made, refused) = if one.0 == StatusCode::OK {
        (one, two)
    } else {
        (two, one)
    };
    assert_created(&made, &place.join("both"));
    assert_eq!(
        refusal(&refused),
        (StatusCode::CONFLICT, "project_folder_exists")
    );
    assert_eq!(added(&server.root).len(), 1);
}

#[tokio::test]
async fn a_failure_removes_only_the_folder_this_request_made() {
    let server = ChildSandbox::start("empty-cleanup", &[]);
    let place = server.root.join("place");
    fs::create_dir_all(place.join("next")).expect("next folder");
    fs::write(place.join("next/note"), "keep").expect("next file");
    let body = json!({ "name": "new", "parentDir": place });
    let assert_only_the_neighbor_is_left = || {
        assert_eq!(names_in(&place), ["next"]);
        assert_eq!(names_in(&place.join("next")), ["note"]);
    };

    install_af(&server.root, ADDS);
    for git in ["", MACOS_GIT_STUB, MACOS_GIT_STUB_ASKING_TO_INSTALL] {
        if !git.is_empty() {
            install_git(&server.root, git);
        }
        let failed = create(server.port, body.clone()).await;
        assert_eq!(
            refusal(&failed),
            (StatusCode::SERVICE_UNAVAILABLE, "git_not_found"),
            "{git}"
        );
        assert_only_the_neighbor_is_left();
    }

    install_git(
        &server.root,
        "case \" $* \" in *\" commit \"*) echo 'disk is full' >&2; exit 1 ;; esac",
    );
    let failed = create(server.port, body.clone()).await;
    assert_eq!(
        refusal(&failed),
        (StatusCode::BAD_GATEWAY, "git_init_failed")
    );
    assert!(
        failed.1["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("disk is full")),
        "{}",
        failed.1
    );
    assert_only_the_neighbor_is_left();
    assert_eq!(added(&server.root), Vec::<String>::new());

    install_git(&server.root, "");
    install_af(&server.root, REFUSES);
    let failed = create(server.port, body.clone()).await;
    assert_eq!(failed.1["code"], 2, "{}", failed.1);
    assert_only_the_neighbor_is_left();

    install_af(&server.root, REFUSES_AFTER_RECORDING);
    let failed = create(server.port, body).await;
    assert_eq!(failed.1["code"], 1, "{}", failed.1);
    assert_eq!(names_in(&place), ["new", "next"]);
}

#[tokio::test]
async fn the_default_place_must_be_a_folder_and_keeps_what_was_in_it() {
    let server = ChildSandbox::start("empty-default-place", &[]);
    install_git(&server.root, "");
    let place = default_place(&server);
    let elsewhere = server.root.join("elsewhere");
    let missing = server.root.join("missing");
    fs::create_dir(&elsewhere).expect("elsewhere");
    let body = json!({ "name": "first" });

    install_af(&server.root, ADDS);
    fs::write(&place, "mine").expect("file in the way");
    let refused = create(server.port, body.clone()).await;
    assert_eq!(
        refusal(&refused),
        (StatusCode::BAD_REQUEST, "project_folder_unavailable")
    );
    assert_eq!(
        refused.1["error"]["message"],
        format!(
            "{}가 폴더가 아니라 파일이나 링크예요. 이름을 바꾸거나 이미 있는 폴더를 등록해 주세요.",
            place.display()
        )
    );
    assert_eq!(fs::read_to_string(&place).expect("owner file"), "mine");
    fs::remove_file(&place).expect("remove file");
    for target in [&elsewhere, &missing] {
        symlink(target, &place).expect("link in the way");
        let refused = create(server.port, body.clone()).await;
        assert_eq!(
            refusal(&refused),
            (StatusCode::BAD_REQUEST, "project_folder_unavailable"),
            "{}",
            target.display()
        );
        assert_eq!(
            refused.1["error"]["message"],
            format!(
                "{}가 폴더가 아니라 파일이나 링크예요. 이름을 바꾸거나 이미 있는 폴더를 등록해 주세요.",
                place.display()
            )
        );
        assert_eq!(&fs::read_link(&place).expect("owner link"), target);
        fs::remove_file(&place).expect("remove link");
    }
    assert_eq!(names_in(&elsewhere), Vec::<String>::new());
    assert!(!missing.exists());
    assert_eq!(added(&server.root), Vec::<String>::new());

    install_af(&server.root, REFUSES);
    let failed = create(server.port, body.clone()).await;
    assert_eq!(failed.1["code"], 2, "{}", failed.1);
    assert_eq!(names_in(&place), Vec::<String>::new());

    fs::write(place.join("note"), "keep").expect("owner file");
    symlink(&elsewhere, place.join("linked")).expect("owner link");
    let failed = create(server.port, body.clone()).await;
    assert_eq!(failed.1["code"], 2, "{}", failed.1);
    assert_eq!(names_in(&place), ["linked", "note"]);

    install_af(&server.root, ADDS);
    let refused = create(server.port, json!({ "name": "linked" })).await;
    assert_eq!(
        refusal(&refused),
        (StatusCode::CONFLICT, "project_folder_exists")
    );
    assert_eq!(names_in(&elsewhere), Vec::<String>::new());
    let made = create(server.port, body).await;
    assert_created(&made, &place.join("first"));
    assert_eq!(names_in(&place), ["first", "linked", "note"]);
    assert_eq!(
        fs::read_to_string(place.join("note")).expect("owner file"),
        "keep"
    );
}

#[tokio::test]
async fn without_a_home_folder_the_error_names_real_actions() {
    let server = ChildSandbox::start("empty-no-home", &[("HOME", "")]);
    install_af(&server.root, ADDS);
    install_git(&server.root, "");
    let refused = create(server.port, json!({ "name": "first" })).await;
    assert_eq!(
        refusal(&refused),
        (StatusCode::BAD_REQUEST, "project_folder_unavailable")
    );
    assert_eq!(
        refused.1["error"]["message"],
        "이 컴퓨터의 홈 폴더를 찾지 못했어요. 이미 있는 폴더를 등록하거나 Git에서 복제해 주세요."
    );
    assert_eq!(added(&server.root), Vec::<String>::new());
}

#[tokio::test]
async fn instructions_and_materials_work_in_a_project_made_from_a_name() {
    let server = ChildSandbox::start("empty-instructions", &[]);
    install_af(&server.root, ADDS);
    install_git(&server.root, "");
    let made = create(server.port, json!({ "name": "writing" })).await;
    let folder = default_place(&server).join("writing");
    assert_created(&made, &folder);
    wait_until_listed(server.port, "writing").await;

    for (root, path, on_disk) in [
        ("project", "CLAUDE.md", "CLAUDE.md"),
        ("project", "AGENTS.md", "AGENTS.md"),
        (
            "agentflow",
            "INSTRUCTIONS.md",
            ".agent-flow/INSTRUCTIONS.md",
        ),
    ] {
        for text in ["first rule", "second rule"] {
            let saved = write_instructions(server.port, "writing", root, path, text).await;
            assert_eq!(saved.0, StatusCode::OK, "{path}: {}", saved.1);
            let query = format!("/api/agent-config/file?root={root}&path={path}&projectId=writing");
            let (status, read) = call(server.port, SANDBOX_TOKEN, Method::GET, &query, None).await;
            assert_eq!(status, StatusCode::OK, "{path}: {read}");
            assert_eq!(read["content"], text, "{path}: {read}");
            assert_eq!(
                fs::read_to_string(folder.join(on_disk)).expect("instructions"),
                text
            );
        }
    }
    let secret = write_instructions(server.port, "writing", "project", ".env", "A=1").await;
    assert_eq!(refusal(&secret), (StatusCode::FORBIDDEN, "forbidden_file"));
    assert!(!folder.join(".env").exists());

    fs::write(folder.join("draft.md"), "# Draft\n").expect("material");
    let (status, materials) = call(
        server.port,
        SANDBOX_TOKEN,
        Method::GET,
        "/api/projects/writing/materials",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{materials}");
    assert!(
        materials["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["relPath"] == "draft.md")),
        "{materials}"
    );

    let hidden = create(
        server.port,
        json!({ "name": "hidden", "parentDir": server.data_dir }),
    )
    .await;
    assert_created(&hidden, &server.data_dir.join("hidden"));
    wait_until_listed(server.port, "hidden").await;
    let refused = write_instructions(server.port, "hidden", "project", "CLAUDE.md", "rule").await;
    assert_eq!(refusal(&refused), (StatusCode::FORBIDDEN, "forbidden_file"));
}

async fn write_instructions(
    port: u16,
    project: &str,
    root: &str,
    path: &str,
    content: &str,
) -> (StatusCode, Value) {
    call(
        port,
        SANDBOX_TOKEN,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({ "root": root, "projectId": project, "path": path, "content": content })),
    )
    .await
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_sandboxed_read_only_agy_reads_a_project_made_from_a_name() {
    let server = ChildSandbox::start("empty-sandbox", &[("AFDESK_AGY_PM_SANDBOX", "1")]);
    install_af(&server.root, ADDS);
    install_git(&server.root, "");
    let made = create(server.port, json!({ "name": "writing" })).await;
    let folder = default_place(&server).join("writing");
    assert_created(&made, &folder);
    wait_until_listed(server.port, "writing").await;
    fs::write(folder.join("draft.md"), "a fox on the hill").expect("project file");
    let script = SANDBOXED_AGY
        .replace("__FILE__", &folder.join("draft.md").display().to_string())
        .replace(
            "__SECRET__",
            &server
                .data_dir
                .join("tools.lock.json")
                .display()
                .to_string(),
        );
    write_executable(
        &server
            .bin_dir
            .join(SupportedProvider::Agy.descriptor().binary_name),
        &script,
    );

    let (status, session) = server
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": SupportedProvider::Agy.id(),
                "role": "worker",
                "autonomy": "read_only",
                "projectId": "writing",
                "text": "read the draft",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let snap = server
        .wait_for_session_terminal(session["sessionId"].as_str().expect("session id"))
        .await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert!(
        snap["items"].as_array().is_some_and(|items| items
            .iter()
            .any(|row| row["item"]["text"] == "file: a fox on the hill, secret: closed")),
        "{snap}"
    );
}

async fn phone(port: u16, scope: &str, projects: &[&str]) -> String {
    let (status, pair) = call(
        port,
        SANDBOX_TOKEN,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": scope, "projectIds": projects })),
    )
    .await;
    assert!(status.is_success(), "{pair}");
    let (status, device) = call(
        port,
        SANDBOX_TOKEN,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({
            "code": pair["code"],
            "env": pair["environmentId"],
            "deviceId": format!("phone-{scope}-{}", projects.join("-")),
            "deviceName": "Phone",
            "platform": "ios",
        })),
    )
    .await;
    assert!(status.is_success(), "{device}");
    device["sessionToken"].as_str().expect("token").to_string()
}

#[tokio::test]
async fn owners_and_phones_get_the_same_answer_as_project_add() {
    let server = ChildSandbox::start("empty-permission", &[]);
    install_af(&server.root, ADDS);
    install_git(&server.root, "");
    let port = server.port;
    let first = create(port, json!({ "name": "first" })).await;
    assert_created(&first, &default_place(&server).join("first"));
    wait_until_listed(port, "first").await;

    for (name, token, refused) in [
        ("owner", SANDBOX_TOKEN.to_string(), None),
        ("standard", phone(port, "mobile:standard", &[]).await, None),
        (
            "restricted",
            phone(port, "mobile:standard", &["first"]).await,
            Some("project_add_restricted"),
        ),
        (
            "readonly",
            phone(port, "mobile:readonly", &[]).await,
            Some("forbidden"),
        ),
    ] {
        let existing = server.root.join(format!("existing-{name}"));
        fs::create_dir(&existing).expect("existing folder");
        let by_path = call(
            port,
            &token,
            Method::POST,
            ADD,
            Some(json!({ "path": existing })),
        )
        .await;
        let before = added(&server.root);
        let by_name = call(
            port,
            &token,
            Method::POST,
            CREATE,
            Some(json!({ "name": name })),
        )
        .await;
        let folder = default_place(&server).join(name);
        assert_eq!(by_name.0, by_path.0, "{name}: {} {}", by_name.1, by_path.1);
        assert_eq!(by_name.1["error"], by_path.1["error"], "{name}");
        match refused {
            Some(code) => {
                assert_eq!(refusal(&by_name), (StatusCode::FORBIDDEN, code));
                assert!(!folder.exists(), "{name}");
                assert_eq!(added(&server.root), before, "{name}");
            }
            None => assert_created(&by_name, &folder),
        }
    }
}
