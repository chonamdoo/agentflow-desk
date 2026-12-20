#![forbid(unsafe_code)]

#[path = "../tests/common/gmail.rs"]
pub mod gmail;
#[path = "../tests/common/personal_host.rs"]
pub mod personal;

use af_desk_server::vault::InMemoryKeyStore;
use std::io::BufRead;
use std::{fs, io, path::Path, sync::Arc};

#[tokio::main]
async fn main() {
    let root = personal::temp_root("personal-client");
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/web/dist");
    let token = uuid::Uuid::new_v4().to_string();
    let (s, _, _) = personal::spawn_test_app(
        &root,
        Arc::new(InMemoryKeyStore::new()),
        Some(web),
        token.clone(),
    )
    .await;
    let provider = gmail::provider(&s).await;
    let entered_provider = Arc::clone(&provider);
    let pause_task = tokio::spawn(async move {
        loop {
            entered_provider.entered.notified().await;
            println!("PERSONAL_PAUSED");
        }
    });
    let url = format!("http://127.0.0.1:{}", s.port());
    println!(
        "PERSONAL_READY {}",
        serde_json::json!({"url":url,"token":token})
    );
    let resume_provider = Arc::clone(&provider);
    tokio::task::spawn_blocking(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(cmd) if cmd.trim() == "resume" => resume_provider.resume.notify_one(),
                Ok(cmd) if cmd.trim().is_empty() => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
    })
    .await
    .unwrap();
    pause_task.abort();
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
