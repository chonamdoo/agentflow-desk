use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use http::{HeaderName, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;

use crate::auth::with_csp_header;
use crate::config::HostMode;
use crate::routes_wave0::json_response_opts;

const NOT_BUILT_HTML: &str = "<!doctype html><title>AgentFlow</title><p>The web UI is not built. Run <code>pnpm dev</code> or <code>pnpm build</code>.</p>";

#[derive(Clone)]
struct CachedIndex {
    path: PathBuf,
    mtime_nanos: u128,
    size: u64,
    bytes: Bytes,
}

static INDEX_CACHE: OnceLock<Mutex<Option<CachedIndex>>> = OnceLock::new();

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EnvironmentInfo<'a> {
    ok: bool,
    mode: &'static str,
    host_mode: HostMode,
    version: &'a str,
    instance_id: &'a str,
}

pub fn try_handle_well_known(
    method: &Method,
    decoded_path: &str,
    host_mode: HostMode,
    version: &str,
    instance_id: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Option<Response<Full<Bytes>>> {
    if !matches!(*method, Method::GET | Method::HEAD)
        || decoded_path != "/.well-known/afdesk/environment"
    {
        return None;
    }
    let body = EnvironmentInfo {
        ok: true,
        mode: "loopback",
        host_mode,
        version,
        instance_id,
    };
    Some(json_response_opts(
        StatusCode::OK,
        &body,
        csp_host,
        skip_csp,
    ))
}

pub fn try_handle_static_web(
    method: &Method,
    decoded_path: &str,
    web_dir: Option<&Path>,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Option<Response<Full<Bytes>>> {
    if !matches!(*method, Method::GET | Method::HEAD) {
        return None;
    }
    if decoded_path == "/api"
        || decoded_path.starts_with("/api/")
        || decoded_path == "/ws"
        || decoded_path.starts_with("/ws/")
        || decoded_path == "/mcp"
        || decoded_path.starts_with("/mcp/")
        || decoded_path == "/runner"
        || decoded_path.starts_with("/runner/")
    {
        return None;
    }

    let Some(root) = web_dir else {
        if decoded_path == "/" {
            return Some(html_response(
                Bytes::from_static(NOT_BUILT_HTML.as_bytes()),
                csp_host,
                skip_csp,
            ));
        }
        return None;
    };

    let Ok(canon_root) = fs::canonicalize(root) else {
        if decoded_path == "/" {
            return Some(html_response(
                Bytes::from_static(NOT_BUILT_HTML.as_bytes()),
                csp_host,
                skip_csp,
            ));
        }
        return None;
    };

    if decoded_path == "/" {
        return Some(serve_index_or_not_built(&canon_root, csp_host, skip_csp));
    }

    let rel = decoded_path.trim_start_matches('/');
    let mut candidate = canon_root.clone();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => candidate.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Some(text_404(csp_host, skip_csp));
            }
        }
    }

    if let Ok(canon_file) = fs::canonicalize(&candidate) {
        if !canon_file.starts_with(&canon_root) {
            return Some(text_404(csp_host, skip_csp));
        }
        if canon_file.is_file()
            && let Ok(bytes) = fs::read(&canon_file)
        {
            let mime = mime_for_path(&canon_file);
            let immutable = decoded_path.starts_with("/assets/");
            return Some(asset_response(
                Bytes::from(bytes),
                &mime,
                immutable,
                csp_host,
                skip_csp,
            ));
        }
    }

    if rel.contains('.') && !rel.ends_with(".html") {
        return Some(text_404(csp_host, skip_csp));
    }

    Some(serve_index_or_not_built(&canon_root, csp_host, skip_csp))
}

fn serve_index_or_not_built(
    canon_root: &Path,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let index_path = canon_root.join("index.html");
    if let Some(bytes) = read_cached_index(&index_path) {
        html_response(bytes, csp_host, skip_csp)
    } else {
        html_response(
            Bytes::from_static(NOT_BUILT_HTML.as_bytes()),
            csp_host,
            skip_csp,
        )
    }
}

fn read_cached_index(path: &Path) -> Option<Bytes> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let size = meta.len();

    let lock = INDEX_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = lock.lock()
        && let Some(cached) = guard.as_ref()
        && cached.path == path
        && cached.mtime_nanos == mtime_nanos
        && cached.size == size
    {
        return Some(cached.bytes.clone());
    }

    let raw = fs::read(path).ok()?;
    let bytes = Bytes::from(raw);
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(CachedIndex {
            path: path.to_path_buf(),
            mtime_nanos,
            size,
            bytes: bytes.clone(),
        });
    }
    Some(bytes)
}

fn mime_for_path(path: &Path) -> String {
    match path.extension().and_then(|s| s.to_str()) {
        Some("html") => "text/html; charset=utf-8".to_string(),
        Some("webmanifest") => "application/manifest+json; charset=utf-8".to_string(),
        _ => {
            let guessed = mime_guess::from_path(path).first_or_octet_stream();
            guessed.essence_str().to_string()
        }
    }
}

fn html_response(bytes: Bytes, csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
    asset_response(bytes, "text/html; charset=utf-8", false, csp_host, skip_csp)
}

fn asset_response(
    bytes: Bytes,
    content_type: &str,
    immutable: bool,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .header(CONTENT_LENGTH, bytes.len().to_string())
        .header(HeaderName::from_static("x-content-type-options"), "nosniff");
    if immutable {
        builder = builder.header(CACHE_CONTROL, "public, max-age=31536000, immutable");
    } else {
        builder = builder.header(CACHE_CONTROL, "no-cache");
    }
    let resp = builder
        .body(Full::new(bytes))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    if skip_csp {
        resp
    } else {
        with_csp_header(resp, csp_host)
    }
}

fn text_404(csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
    let body = Bytes::from_static(b"Not found");
    let resp = Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(CONTENT_LENGTH, body.len().to_string())
        .body(Full::new(body))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    if skip_csp {
        resp
    } else {
        with_csp_header(resp, csp_host)
    }
}
