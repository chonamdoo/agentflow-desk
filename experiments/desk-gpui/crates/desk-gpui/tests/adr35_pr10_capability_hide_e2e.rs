#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    DeskClient, DeskConfig, is_capability_available, resolve_capability_state,
};

struct TempServer {
    child: Child,
    home: PathBuf,
    url: String,
    token: String,
}

impl Drop for TempServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn find_server_bin() -> PathBuf {
    if let Ok(p) = std::env::var("AF_DESK_SERVER_BIN") {
        return PathBuf::from(p);
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .join("..")
        .join("..")
        .join("..")
        .join("..")
        .join("server-rs")
        .join("target")
        .join("debug")
        .join("af-desk-server")
}

fn spawn_real_server() -> TempServer {
    let bin = find_server_bin();
    assert!(
        bin.is_file(),
        "af-desk-server binary missing at {}",
        bin.display()
    );
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let home = std::env::temp_dir().join(format!("af-pr10-e2e-{}-{nanos}", std::process::id()));
    let lock_dir = home.join("lock");
    let data_dir = home.join("data");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let token = format!("pr10-e2e-token-{nanos}");

    let mut child = Command::new(&bin)
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .env("AFDESK_TOKEN", &token)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("server stdout");
    let mut reader = std::io::BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(serde_json::Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    TempServer {
        child,
        home,
        url,
        token,
    }
}

#[test]
fn real_server_snapshot_disables_all_adr35_section5_gpui_capabilities_by_default() {
    let srv = spawn_real_server();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let config = DeskConfig::new(srv.url.clone(), srv.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");
    let snapshot = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot from real af-desk-server");

    let caps = snapshot
        .capabilities
        .as_ref()
        .expect("snapshot must carry schema=1 capabilities");
    assert_eq!(caps.schema, CAPABILITIES_SCHEMA);

    let gpui_hidden_ids = [
        CapabilityId::BotsWorkflowHandoffSteps,
        CapabilityId::BotsWorkflowTriggersSkills,
        CapabilityId::AfStageModels,
        CapabilityId::AfParallelReview,
        CapabilityId::AfEffortMax,
        CapabilityId::AfUnverifiedStartModels,
        CapabilityId::SessionsPrFeedback,
        CapabilityId::SettingsUtilityModel,
    ];

    for id in gpui_hidden_ids {
        assert_eq!(
            resolve_capability_state(Some(caps), id),
            Some(CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            }),
            "server default must disable {}",
            id.id()
        );
        assert!(
            !is_capability_available(Some(caps), id),
            "fail-closed helper must hide {}",
            id.id()
        );
        assert!(
            !is_capability_available(None, id),
            "missing capabilities must fail closed for {}",
            id.id()
        );
    }

    let enabled = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: gpui_hidden_ids
            .iter()
            .map(|id| (id.id().to_string(), CapabilityState::Available))
            .collect::<BTreeMap<_, _>>(),
    };
    for id in gpui_hidden_ids {
        assert!(
            is_capability_available(Some(&enabled), id),
            "enabled capability must open {}",
            id.id()
        );
    }
}
