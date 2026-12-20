use super::{ReadError, identifier};
use crate::routes_batch3::{Batch3Context, connectors_runtime as rt, personal_oauth};
use af_desk_db::{
    DbError,
    personal_connections::{ReadContext, ReadPermit, ReadPrincipal},
};
use chrono::{DateTime, FixedOffset, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use url::Url;
use uuid::Uuid;

type Outcome<T> = Result<T, ReadError>;
const MAX_ITEMS: usize = 20;
const MAX_PAGES: usize = 10;
const TTL: Duration = Duration::from_secs(120);

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    connector_id: String,
    request_id: String,
    operation: String,
    args: Value,
}

#[derive(Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Search {
    start: DateTime<FixedOffset>,
    end: DateTime<FixedOffset>,
    time_zone: String,
    mailbox: String,
    limit: usize,
    #[serde(default)]
    search: String,
    cursor: Option<String>,
}

pub(crate) fn valid_workflow_search(args: &Value) -> bool {
    serde_json::from_value::<Search>(args.clone())
        .is_ok_and(|s| s.cursor.is_none() && s.validate().is_ok())
}

impl Search {
    fn validate(&self) -> Outcome<()> {
        let offset = match self.time_zone.as_str() {
            "UTC" => 0,
            "Asia/Seoul" => 32400,
            _ => return Err(ReadError::Invalid),
        };
        if self.mailbox != "INBOX"
            || !(1..=MAX_ITEMS).contains(&self.limit)
            || self.end <= self.start
            || self.end - self.start > chrono::Duration::days(31)
            || [self.start, self.end].iter().any(|t| {
                t.timestamp() < 946684800
                    || t.timestamp_subsec_nanos() != 0
                    || t.offset().local_minus_utc() != offset
            })
            || self.search.len() > 200
            || self.search.trim() != self.search
            || !self
                .search
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '@' | '_'))
        {
            return Err(ReadError::Invalid);
        }
        Ok(())
    }
    fn query(&self) -> String {
        let mut q = format!(
            "after:{} before:{}",
            self.start.timestamp() - 1,
            self.end.timestamp()
        );
        if !self.search.is_empty() {
            q.push_str(&format!(" \"{}\"", self.search));
        }
        q
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Selection {
    source: String,
    message_ref: String,
}

#[derive(Default, Clone)]
struct History {
    seen: HashSet<String>,
    tokens: HashSet<String>,
}

pub struct Run<'a> {
    id: Uuid,
    cache: &'a Cache,
}

impl<'a> Run<'a> {
    pub fn new(state: &'a crate::routes_batch3::Batch3State) -> Self {
        Self {
            id: Uuid::new_v4(),
            cache: &state.personal_reads.gmail,
        }
    }
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        self.cache
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, r| r.run != self.id);
    }
}

struct Lease {
    used: Arc<AtomicBool>,
    committed: bool,
    created: Instant,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if !self.committed {
            self.used.store(false, Ordering::Release);
        }
    }
}

struct Reference {
    used: Arc<AtomicBool>,
    run: Uuid,
    who: ReadPrincipal,
    permit: ReadPermit,
    created: Instant,
    search: Search,
    messages: HashMap<String, String>,
    next: Option<(String, String, History)>,
}

#[derive(Default)]
pub(super) struct Cache(Mutex<HashMap<String, Reference>>);

impl Cache {
    pub(super) fn clear(&self, remove: impl Fn(&ReadPermit) -> bool) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, r| !remove(&r.permit));
    }

    fn reserve(
        &self,
        access: &Access<'_>,
        search: &mut Search,
    ) -> Outcome<(Option<String>, History, Option<Lease>)> {
        let Some(cursor) = search.cursor.take() else {
            return Ok((None, History::default(), None));
        };
        let cache = self.0.lock().map_err(|_| ReadError::Unavailable)?;
        let r = cache
            .values()
            .find(|r| r.next.as_ref().is_some_and(|n| n.0 == cursor))
            .ok_or(ReadError::Changed)?;
        if !r.matches(access) || r.search != *search {
            return Err(ReadError::Changed);
        }
        let (_, token, history) = r.next.as_ref().ok_or(ReadError::Changed)?;
        if r.used.swap(true, Ordering::AcqRel) {
            return Err(ReadError::Changed);
        }
        Ok((
            Some(token.clone()),
            history.clone(),
            Some(Lease {
                used: r.used.clone(),
                committed: false,
                created: r.created,
            }),
        ))
    }

    fn selected(&self, access: &Access<'_>, selection: &Selection) -> Outcome<(String, Search)> {
        let cache = self.0.lock().map_err(|_| ReadError::Unavailable)?;
        let r = cache
            .get(&selection.source)
            .filter(|r| r.matches(access))
            .ok_or(ReadError::Changed)?;
        let message = r
            .messages
            .get(&selection.message_ref)
            .ok_or(ReadError::Changed)?;
        Ok((message.clone(), r.search.clone()))
    }
}

impl Reference {
    fn matches(&self, a: &Access<'_>) -> bool {
        self.run == a.run
            && self.created.elapsed() < TTL
            && self.who == *a.who
            && self.permit == a.permit
    }
}

struct Access<'a> {
    run: Uuid,
    ctx: &'a Batch3Context<'a>,
    who: &'a ReadPrincipal,
    permit: ReadPermit,
    operation: &'static str,
    enabled: &'a (dyn Fn() -> bool + Sync),
}

impl Access<'_> {
    fn check<T>(&self, f: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
        self.ctx
            .db
            .with_personal_read(
                &self.permit.connection,
                self.who,
                self.operation,
                Some(&self.permit),
                |_| {
                    if !(self.enabled)() {
                        return Err(ReadError::Disabled);
                    }
                    f()
                },
            )
            .map_err(|_| ReadError::Changed)?
    }
    fn cache(&self) -> &Cache {
        &self.ctx.state.personal_reads.gmail
    }

    async fn get(&self, url: Url) -> Outcome<Value> {
        let token = self.check(|| personal_oauth::google_access(self.ctx, &self.permit))?;
        let mut denied = None;
        let mut headers = [(
            "Authorization".to_owned(),
            format!("Bearer {}", token.as_str()),
        )];
        let result =
            rt::guarded_connector_request("GET", url.as_str(), &headers, None, self.ctx, |cmd| {
                self.check(|| cmd.spawn().map_err(|_| ReadError::Unavailable))
                    .map_err(|error| {
                        denied = Some(error);
                        rt::ConnectorHttpFailure {
                            status: http::StatusCode::FORBIDDEN,
                            code: "read_not_sent",
                            message: "Read not sent".into(),
                        }
                    })
            })
            .await;
        af_vault::Zeroize::zeroize(&mut headers[0].1);
        let response = result.map_err(|_| denied.unwrap_or(ReadError::Unavailable))?;
        self.check(|| Ok(()))?;
        match response.status {
            200 => serde_json::from_slice(&response.body).map_err(|_| ReadError::Unavailable),
            401 => Err(ReadError::Reauthenticate),
            403 if serde_json::from_slice::<Value>(&response.body)
                .ok()
                .is_some_and(|v| {
                    v["error"]["errors"].as_array().is_some_and(|e| {
                        e.iter().any(|item| {
                            matches!(
                                item["reason"].as_str(),
                                Some(
                                    "rateLimitExceeded"
                                        | "userRateLimitExceeded"
                                        | "dailyLimitExceeded"
                                )
                            )
                        })
                    })
                }) =>
            {
                Err(ReadError::Unavailable)
            }
            403 => Err(ReadError::Denied),
            _ => Err(ReadError::Unavailable),
        }
    }
    fn url(&self, id: Option<&str>) -> Outcome<Url> {
        let base = personal_oauth::endpoint(self.ctx, rt::default_api_base("gmail"));
        let mut url = Url::parse(&base).map_err(|_| ReadError::Unavailable)?;
        url.set_path("/gmail/v1/users/me/messages");
        if let Some(id) = id {
            if !identifier(id) {
                return Err(ReadError::Unavailable);
            }
            url.path_segments_mut()
                .map_err(|_| ReadError::Unavailable)?
                .push(id);
        }
        Ok(url)
    }

    async fn list(&self, mut search: Search) -> Outcome<Output> {
        search.validate()?;
        let (position, mut history, lease) =
            self.check(|| self.cache().reserve(self, &mut search))?;
        let mut url = self.url(None)?;
        url.query_pairs_mut()
            .append_pair("maxResults", &search.limit.to_string())
            .append_pair("q", &search.query())
            .append_pair("labelIds", &search.mailbox)
            .append_pair("fields", "messages(id),nextPageToken,resultSizeEstimate");
        if let Some(token) = position {
            url.query_pairs_mut().append_pair("pageToken", &token);
        }
        let raw = self.get(url).await?;
        let ids = match raw.get("messages") {
            Some(Value::Array(ids)) if ids.len() <= search.limit => ids.as_slice(),
            None if raw["resultSizeEstimate"] == 0 => &[],
            _ => return Err(ReadError::Unavailable),
        };
        let mut missing = 0;
        let mut items = Vec::new();
        let mut messages = HashMap::new();
        for row in ids {
            let Some(id) = row["id"].as_str().filter(|s| identifier(s)) else {
                missing += 1;
                continue;
            };
            if !history.seen.insert(id.into()) {
                continue;
            }
            let mut url = self.url(Some(id))?;
            url.query_pairs_mut()
                .append_pair("format", "metadata")
                .append_pair("metadataHeaders", "Subject")
                .append_pair("metadataHeaders", "From")
                .append_pair("fields", "id,internalDate,labelIds,payload(headers)");
            let raw = match self.get(url).await {
                Ok(v) => v,
                Err(ReadError::Unavailable) => {
                    missing += 1;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let Some(when) = within(&raw, id, &search) else {
                missing += 1;
                continue;
            };
            let Some(sender) = header(&raw["payload"], "From", 320) else {
                missing += 1;
                continue;
            };
            let subject = header(&raw["payload"], "Subject", 512).unwrap_or_else(|| {
                if raw["payload"]["headers"].as_array().is_some_and(|headers| {
                    headers.iter().any(|h| {
                        h["name"]
                            .as_str()
                            .is_some_and(|v| v.eq_ignore_ascii_case("Subject"))
                    })
                }) {
                    missing += 1;
                }
                ""
            });
            let key = Uuid::new_v4().to_string();
            items.push(
                json!({"sender":sender,"subject":subject,"receivedAt":when,"messageRef":key}),
            );
            messages.insert(key, id.to_owned());
        }
        let mut next = None;
        if let Some(token) = raw.get("nextPageToken") {
            let token = token
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 2048 && !s.chars().any(char::is_control))
                .ok_or(ReadError::Unavailable)?;
            if history.tokens.len() + 1 >= MAX_PAGES || !history.tokens.insert(token.to_owned()) {
                missing += 1;
            } else {
                next = Some((Uuid::new_v4().to_string(), token.to_owned(), history));
            }
        }
        let source = Uuid::new_v4().to_string();
        let value = json!({"items":items,"source":source,"observedAt":Utc::now(),"timeZone":search.time_zone,"nextCursor":next.as_ref().map(|n|&n.0),
            "status":if missing>0{"partial"}else{"ok"},"missing":missing,"untrusted":true});
        Ok(Output {
            lease,
            value,
            reference: Some((
                source,
                Reference {
                    used: Arc::new(AtomicBool::new(false)),
                    run: self.run,
                    who: self.who.clone(),
                    permit: self.permit.clone(),
                    created: Instant::now(),
                    search,
                    messages,
                    next,
                },
            )),
        })
    }
    async fn read(&self, selection: Selection) -> Outcome<Output> {
        let (id, search) = self.check(|| self.cache().selected(self, &selection))?;
        let mut url = self.url(Some(&id))?;
        url.query_pairs_mut()
            .append_pair("format", "full")
            .append_pair("fields", "id,internalDate,labelIds,payload");
        let raw = self.get(url).await?;
        within(&raw, &id, &search).ok_or(ReadError::Changed)?;
        let text = plain(&raw["payload"], 0);
        let missing = usize::from(text.is_none());
        let items: Vec<_> = text
            .into_iter()
            .map(|text| {
                json!({
                    "messageRef":selection.message_ref,
                    "text":text.chars().take(4096).collect::<String>(),
                    "truncated":text.chars().nth(4096).is_some(),
                    "format":"text/plain"
                })
            })
            .collect();
        let source = Uuid::new_v4().to_string();
        let value = json!({"items":items,"source":source,"observedAt":Utc::now(),"timeZone":search.time_zone,
            "untrusted":true,"nextCursor":null,"missing":missing,"status":if missing==0{"ok"}else{"partial"}});
        Ok(Output {
            lease: None,
            value,
            reference: Some((
                source,
                Reference {
                    used: Arc::new(AtomicBool::new(false)),
                    run: self.run,
                    who: self.who.clone(),
                    permit: self.permit.clone(),
                    created: Instant::now(),
                    search,
                    messages: HashMap::new(),
                    next: None,
                },
            )),
        })
    }
}

struct Output {
    lease: Option<Lease>,
    value: Value,
    reference: Option<(String, Reference)>,
}

fn within(raw: &Value, id: &str, search: &Search) -> Option<DateTime<Utc>> {
    if raw["id"] != id
        || !raw["labelIds"]
            .as_array()?
            .iter()
            .any(|label| label == &search.mailbox)
    {
        return None;
    }
    let time = DateTime::<Utc>::from_timestamp_millis(raw["internalDate"].as_str()?.parse().ok()?)?;
    (time >= search.start && time < search.end).then_some(time)
}

fn header<'a>(part: &'a Value, key: &str, limit: usize) -> Option<&'a str> {
    let mut values = part["headers"].as_array()?.iter().filter(|h| {
        h["name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(key))
    });
    let text = values.next()?["value"].as_str()?;
    (values.next().is_none() && text.len() <= limit && !text.chars().any(char::is_control))
        .then_some(text)
}

fn plain(part: &Value, depth: usize) -> Option<String> {
    if depth > 8
        || part.get("filename").is_some_and(|s| s != "")
        || part["body"].get("attachmentId").is_some()
    {
        return None;
    }
    if let Some(headers) = part.get("headers") {
        for h in headers.as_array()? {
            if h["name"]
                .as_str()?
                .eq_ignore_ascii_case("Content-Disposition")
                && !h["value"].as_str()?.eq_ignore_ascii_case("inline")
            {
                return None;
            }
        }
    }
    match part["mimeType"].as_str()? {
        "multipart/alternative" | "multipart/mixed" | "multipart/related" => {
            return part["parts"]
                .as_array()?
                .iter()
                .find_map(|p| plain(p, depth + 1));
        }
        "text/plain" => {}
        _ => return None,
    }
    if part["body"]["size"] == 0 && part["body"].get("data").is_none_or(|v| v == "") {
        return Some(String::new());
    }
    let data = part["body"]["data"].as_str()?;
    if data.len() > 256 * 1024
        || !data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'='))
    {
        return None;
    }
    let mut encoded = data.replace('-', "+").replace('_', "/");
    while !encoded.len().is_multiple_of(4) {
        encoded.push('=');
    }
    let bytes = crate::chat_attachments::decode_base64_relaxed(&encoded)?;
    let text = String::from_utf8(bytes).ok()?;
    Some(
        text.chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect(),
    )
}

pub async fn execute<T>(
    run: &Run<'_>,
    ctx: &Batch3Context<'_>,
    who: &ReadPrincipal,
    enabled: impl Fn() -> bool + Sync,
    publish: impl FnOnce(Value) -> T,
) -> Outcome<T> {
    if !enabled() {
        return Err(ReadError::Disabled);
    }
    if !std::ptr::eq(run.cache, &ctx.state.personal_reads.gmail)
        || !matches!(ctx.ingress_mode, crate::auth::IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return Err(ReadError::Denied);
    }
    if ctx.body.len() > 4096 {
        return Err(ReadError::Invalid);
    }
    let request: Request = serde_json::from_slice(ctx.body).map_err(|_| ReadError::Invalid)?;
    if !identifier(&request.connector_id) || !identifier(&request.request_id) {
        return Err(ReadError::Invalid);
    }
    let operation = match request.operation.as_str() {
        "mail.list" => "mail.list",
        "mail.read" => "mail.read",
        _ => return Err(ReadError::Invalid),
    };
    let permit = ctx
        .db
        .with_personal_read(&request.connector_id, who, operation, None, |p| p)
        .map_err(|e| match e {
            DbError::NotFound { .. } => ReadError::NotFound,
            DbError::Forbidden { .. } => ReadError::Denied,
            DbError::Conflict { .. } if matches!(who.context, ReadContext::Chat(_)) => {
                ReadError::Changed
            }
            _ => ReadError::Unavailable,
        })?;
    if permit.kind != "gmail" {
        return Err(ReadError::Denied);
    }
    let owner = ctx.db.oauth_owner(false).map_err(|_| ReadError::Denied)?;
    let link = ctx
        .db
        .oauth_link(&owner, &permit.connector, &permit.connection)
        .map_err(|_| ReadError::Reauthenticate)?;
    if owner.account != who.owner || link.subject != permit.account {
        return Err(ReadError::Changed);
    }
    let access = Access {
        run: run.id,
        ctx,
        who,
        permit,
        operation,
        enabled: &enabled,
    };
    let output = tokio::time::timeout(Duration::from_secs(15), async {
        match operation {
            "mail.list" => {
                access
                    .list(serde_json::from_value(request.args).map_err(|_| ReadError::Invalid)?)
                    .await
            }
            _ => {
                access
                    .read(serde_json::from_value(request.args).map_err(|_| ReadError::Invalid)?)
                    .await
            }
        }
    })
    .await
    .map_err(|_| ReadError::Unavailable)??;
    access.check(|| {
        if serde_json::to_vec(&output.value)
            .map_err(|_| ReadError::Unavailable)?
            .len()
            > super::MAX_BODY
        {
            return Err(ReadError::Unavailable);
        }
        if let Some((key, r)) = output.reference {
            let mut cache = access
                .cache()
                .0
                .lock()
                .map_err(|_| ReadError::Unavailable)?;
            cache.retain(|_, r| r.created.elapsed() < TTL);
            if cache.len() >= 256 {
                return Err(ReadError::Unavailable);
            }
            if let Some(mut lease) = output.lease {
                if lease.created.elapsed() >= TTL {
                    return Err(ReadError::Changed);
                }
                lease.committed = true;
            }
            cache.insert(key, r);
        }
        Ok(publish(output.value))
    })
}
