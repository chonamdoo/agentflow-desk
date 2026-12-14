#![forbid(unsafe_code)]

#[path = "../src/test_server_bin.rs"]
mod test_server_bin;

use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig};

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

fn spawn_real_server() -> TempServer {
    let bin = test_server_bin::af_desk_server_bin();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let home = std::env::temp_dir().join(format!(
        "af-1193-gpui-journey-{}-{nanos}",
        std::process::id()
    ));
    let lock_dir = home.join("lock");
    let data_dir = home.join("data");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    let migrations_dir = test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let token = format!("af-1193-gpui-token-{nanos}");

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
fn real_server_phase_a_project_home_read_paths_create_zero_sessions() {
    let srv = spawn_real_server();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let config = DeskConfig::new(srv.url.clone(), srv.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");

    let initial = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot from real af-desk-server");
    assert_eq!(initial.sessions.len(), 0);

    let project_dir = srv.home.join("neutral-workspace");
    std::fs::create_dir_all(&project_dir).expect("create project_dir");
    let project_path = project_dir.to_str().expect("project path utf8");
    let create_body = serde_json::json!({
        "name": "중립 프로젝트",
        "source": {
            "type": "local",
            "path": project_path
        }
    })
    .to_string();
    let create_out = Command::new("curl")
        .arg("-fsS")
        .arg("-X")
        .arg("POST")
        .arg("-H")
        .arg(format!("Authorization: Bearer {}", srv.token))
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-d")
        .arg(&create_body)
        .arg(format!("{}/api/projects", srv.url))
        .output()
        .expect("POST /api/projects via curl");
    assert!(
        create_out.status.success(),
        "POST /api/projects failed: {}",
        String::from_utf8_lossy(&create_out.stderr)
    );
    let created: serde_json::Value =
        serde_json::from_slice(&create_out.stdout).expect("parse created project JSON");
    let added_id = created
        .get("project")
        .and_then(|p| p.get("id"))
        .or_else(|| created.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    assert!(added_id.is_some());

    let bots = rt
        .block_on(client.list_bots())
        .expect("GET /api/bots from real af-desk-server");
    let rooms = rt
        .block_on(client.list_rooms(None))
        .expect("GET /api/bots/rooms from real af-desk-server");
    let after = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot after neutral project/bot/room inspection");

    assert!(
        after
            .projects
            .iter()
            .any(|p| Some(p.id.as_str()) == added_id.as_deref())
    );
    assert_eq!(after.sessions.len(), 0);
    assert!(bots.len() <= 100);
    assert!(rooms.len() <= 100);
}
