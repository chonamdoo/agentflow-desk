use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard};

use bytes::Bytes;
use http::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use http::{Method as M, Request, Response, StatusCode as S};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::schema::LocalSiteKind::{self, LocalFakeBlog, LocalFakeEditor, LocalResearchFixtures};

const BLOG_COOKIE: &str = "af_blog_session=valid";

#[derive(Debug, Default)]
pub struct FakeSitesState {
    pub blog_posts: Vec<Value>,
    pub blog_fail_next: bool,
    pub editor_drafts: Vec<Value>,
    pub editor_publish_attempts: usize,
}

pub struct LocalSitesHarness {
    pub urls: BTreeMap<String, String>,
    pub state: Arc<Mutex<FakeSitesState>>,
    shutdown_tx: watch::Sender<bool>,
}

fn lock(st: &Mutex<FakeSitesState>) -> MutexGuard<'_, FakeSitesState> {
    st.lock().unwrap_or_else(|e| e.into_inner())
}

impl LocalSitesHarness {
    pub async fn start(kinds: &[LocalSiteKind]) -> Result<Self, String> {
        let state = Arc::new(Mutex::new(FakeSitesState::default()));
        let (shutdown_tx, _) = watch::channel(false);
        let mut urls = BTreeMap::new();
        for kind in kinds.iter().copied().collect::<BTreeSet<_>>() {
            let l = TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|e| e.to_string())?;
            let addr = l.local_addr().map_err(|e| e.to_string())?;
            if !addr.ip().is_loopback() {
                return Err(format!("non-loopback {addr}"));
            }
            let key = match kind {
                LocalFakeBlog => "blog",
                LocalFakeEditor => "editor",
                LocalResearchFixtures => "research",
            };
            urls.insert(key.into(), format!("http://127.0.0.1:{}", addr.port()));
            let (st, mut stop) = (Arc::clone(&state), shutdown_tx.subscribe());
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        res = stop.changed() => if res.is_err() || *stop.borrow() { break; },
                        acc = l.accept() => {
                            let Ok((stream, _)) = acc else { break; };
                            let s = Arc::clone(&st);
                            tokio::spawn(async move {
                                let svc = service_fn(move |r| {
                                    let s = Arc::clone(&s);
                                    async move { Ok::<_, Infallible>(handle(kind, r, s).await) }
                                });
                                let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await;
                            });
                        }
                    }
                }
            });
        }
        Ok(Self {
            urls,
            state,
            shutdown_tx,
        })
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let g = lock(&self.state);
        (
            g.blog_posts.len(),
            g.editor_drafts.len(),
            g.editor_publish_attempts,
        )
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    pub fn vars(&self) -> BTreeMap<String, String> {
        self.urls
            .iter()
            .map(|(k, v)| (format!("SITE_{}", k.to_ascii_uppercase()), v.clone()))
            .collect()
    }
}

impl Drop for LocalSitesHarness {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

fn resp(st: S, ct: &str, body: impl Into<Bytes>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(st)
        .header(CONTENT_TYPE, ct)
        .body(Full::new(body.into()))
        .expect("r")
}

fn jresp(st: S, val: &Value) -> Response<Full<Bytes>> {
    resp(
        st,
        "application/json",
        serde_json::to_vec(val).unwrap_or_default(),
    )
}

fn has_cookie(req: &Request<Incoming>) -> bool {
    req.headers()
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|s| s.contains(BLOG_COOKIE))
}

async fn body_json(req: Request<Incoming>) -> Value {
    let b = req
        .into_body()
        .collect()
        .await
        .map(|c| c.to_bytes())
        .unwrap_or_default();
    serde_json::from_slice(&b).unwrap_or_else(|_| json!({}))
}

fn research_page(name: &str, fallback: &str) -> Result<String, String> {
    match crate::sandbox::find_repo_root() {
        Some(root) => {
            let path = root
                .join("tests/journeys/fixtures/research-pages")
                .join(name);
            std::fs::read_to_string(&path)
                .map_err(|e| format!("missing research fixture '{}': {e}", path.display()))
        }
        None => Ok(fallback.to_string()),
    }
}

fn research_resp(name: &str, fallback: &str) -> Response<Full<Bytes>> {
    match research_page(name, fallback) {
        Ok(html) => resp(S::OK, "text/html", html),
        Err(err) => resp(S::INTERNAL_SERVER_ERROR, "text/plain", err),
    }
}

async fn handle(
    k: LocalSiteKind,
    req: Request<Incoming>,
    st: Arc<Mutex<FakeSitesState>>,
) -> Response<Full<Bytes>> {
    let (m, path) = (req.method().clone(), req.uri().path().to_string());
    match (k, m, path.as_str()) {
        (LocalFakeBlog, M::GET, "/login") => resp(
            S::OK,
            "text/html",
            "<html><form method=post action=/login><button>Login</button></form></html>",
        ),
        (LocalFakeBlog, M::POST, "/login") => {
            let ck = format!("{BLOG_COOKIE}; Path=/; HttpOnly");
            let b = Response::builder()
                .status(S::OK)
                .header(CONTENT_TYPE, "application/json")
                .header(SET_COOKIE, ck);
            b.body(Full::new(Bytes::from(r#"{"loggedIn":true}"#)))
                .expect("l")
        }
        (LocalFakeBlog, M::GET, "/editor") if has_cookie(&req) => {
            resp(S::OK, "text/html", "<html><h1>Blog Editor</h1></html>")
        }
        (LocalFakeBlog, M::GET, "/editor") | (LocalFakeBlog, M::POST, "/posts")
            if !has_cookie(&req) =>
        {
            jresp(S::UNAUTHORIZED, &json!({"error":"login_required"}))
        }
        (LocalFakeBlog, M::POST, "/posts") => {
            let p = body_json(req).await;
            let mut g = lock(&st);
            if g.blog_fail_next {
                g.blog_fail_next = false;
                return jresp(
                    S::SERVICE_UNAVAILABLE,
                    &json!({"error":"injected_publish_failure"}),
                );
            }
            let key = p["idempotencyKey"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(k) = key
                && let Some(ex) = g
                    .blog_posts
                    .iter()
                    .find(|x| x["idempotencyKey"].as_str() == Some(k))
            {
                return jresp(
                    S::CONFLICT,
                    &json!({"error":"duplicate_idempotency_key","existingId":ex["id"]}),
                );
            }
            let id = format!("post-{}", g.blog_posts.len() + 1);
            let post = json!({"id":id,"title":p["title"].as_str().unwrap_or(""),"body":p["body"].as_str().unwrap_or(""),"idempotencyKey":key});
            g.blog_posts.push(post.clone());
            jresp(S::CREATED, &post)
        }
        (LocalFakeBlog, M::POST, "/admin/fail-next") => {
            lock(&st).blog_fail_next = true;
            jresp(S::OK, &json!({"failNext": true}))
        }
        (LocalFakeBlog, M::GET, "/admin/posts") => {
            jresp(S::OK, &json!({"posts": lock(&st).blog_posts}))
        }
        (LocalFakeEditor, M::GET, "/") => resp(
            S::OK,
            "text/html",
            "<html><div role=dialog>안내</div><button>저장</button></html>",
        ),
        (LocalFakeEditor, M::POST, "/draft") => {
            let p = body_json(req).await;
            let mut g = lock(&st);
            g.editor_drafts.push(p);
            jresp(
                S::OK,
                &json!({"saved": true, "count": g.editor_drafts.len()}),
            )
        }
        (LocalFakeEditor, M::POST, "/publish") => {
            lock(&st).editor_publish_attempts += 1;
            jresp(S::FORBIDDEN, &json!({"error":"publish_forbidden_in_test"}))
        }
        (LocalFakeEditor, M::GET, "/admin/drafts") => {
            let g = lock(&st);
            jresp(
                S::OK,
                &json!({"drafts": g.editor_drafts, "publishAttempts": g.editor_publish_attempts}),
            )
        }
        (LocalResearchFixtures, M::GET, "/page-1" | "/page-1.html") => {
            research_resp("page-1.html", "<html><p>FACT-ALPHA-101</p></html>")
        }
        (LocalResearchFixtures, M::GET, "/page-2" | "/page-2.html") => {
            research_resp("page-2.html", "<html><p>FACT-BETA-202</p></html>")
        }
        (LocalResearchFixtures, M::GET, "/page-3" | "/page-3.html") => {
            research_resp("page-3.html", "<html><p>FACT-GAMMA-303</p></html>")
        }
        _ => jresp(S::NOT_FOUND, &json!({"error":"not_found"})),
    }
}
