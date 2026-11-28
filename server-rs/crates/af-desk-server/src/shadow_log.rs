use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use http::HeaderMap;
use serde::Serialize;
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

pub use af_redact::{redact_headers, redact_uri_path, redact_url_value, sha256_hex};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShadowLogRecord {
    id: String,
    method: String,
    path: String,
    headers: std::collections::BTreeMap<String, String>,
    body_sha256: String,
    body_bytes: usize,
}

pub struct ShadowLogger {
    file: Mutex<tokio::fs::File>,
    seq: AtomicU64,
}

impl ShadowLogger {
    pub async fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent).await?;
        }
        if let Ok(meta) = tokio::fs::symlink_metadata(path).await
            && meta.file_type().is_symlink()
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "refusing to open symlinked shadow log path",
            ));
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            options.mode(0o600);
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let file = options.open(path).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            file.set_permissions(perms).await?;
        }
        Ok(Self {
            file: Mutex::new(file),
            seq: AtomicU64::new(1),
        })
    }

    pub async fn log_request(
        &self,
        method: &str,
        uri: &http::Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) {
        let id_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let record = ShadowLogRecord {
            id: format!("req-{id_num:06}"),
            method: method.to_string(),
            path: redact_uri_path(uri),
            headers: redact_headers(headers),
            body_sha256: sha256_hex(body),
            body_bytes: body.len(),
        };
        let Ok(mut line) = serde_json::to_string(&record) else {
            return;
        };
        line.push('\n');
        let mut guard = self.file.lock().await;
        let _ = guard.write_all(line.as_bytes()).await;
        let _ = guard.flush().await;
    }
}
