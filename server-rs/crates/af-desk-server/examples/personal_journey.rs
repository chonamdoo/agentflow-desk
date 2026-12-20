#![forbid(unsafe_code)]

#[path = "../tests/common/gmail.rs"]
pub mod gmail;
#[path = "../tests/common/personal_host.rs"]
pub mod personal;

use af_desk_server::vault::InMemoryKeyStore;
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
    let _provider = gmail::provider(&s).await;
    let url = format!("http://127.0.0.1:{}", s.port());
    println!(
        "PERSONAL_READY {}",
        serde_json::json!({"url":url,"token":token})
    );
    tokio::task::spawn_blocking(|| io::stdin().read_line(&mut String::new()))
        .await
        .unwrap()
        .unwrap();
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
