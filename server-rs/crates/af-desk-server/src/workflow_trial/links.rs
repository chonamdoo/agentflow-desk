use af_desk_db::bot_workflows::MAX_HANDED_INPUT_BYTES;
use serde_json::{Map, Value, json};
use url::Url;

use crate::capability::{Capability, ProbeCtx, State, capability_state};

pub(crate) fn bounded_repair_enabled() -> bool {
    capability_state(Capability::BotsWorkflowBoundedRepair, &ProbeCtx::default())
        == State::Available
}

use crate::workflow_link_target::validate_url;
pub(crate) use crate::workflow_link_target::{BLOCKED, ERROR};
const INVARIANT: &str = "invariant_violation";

struct Document<'a> {
    outside: Vec<&'a str>,
    links: Vec<&'a str>,
}

fn document(body: &str) -> Result<Document<'_>, &'static str> {
    if body.len() > MAX_HANDED_INPUT_BYTES || body.contains('\0') {
        return Err(ERROR);
    }
    let lower = body.to_ascii_lowercase();
    let mut links = Vec::new();
    let mut outside = Vec::new();
    let (mut last, mut i) = (0, 0);
    while i < body.len() {
        let tail = &lower[i..];
        let trim = |start: usize| {
            body.len()
                - body[start..]
                    .trim_start_matches(|c: char| c.is_ascii_whitespace())
                    .len()
        };
        let (start, end, next) = if tail.starts_with("href")
            && (i == 0
                || lower.as_bytes()[i - 1].is_ascii_whitespace()
                || lower.as_bytes()[i - 1] == b'/')
            && lower[trim(i + 4)..].starts_with('=')
        {
            let pos = trim(trim(i + 4) + 1);
            let quote = body.as_bytes().get(pos).copied().ok_or(ERROR)?;
            if !matches!(quote, b'\'' | b'"') {
                return Err(ERROR);
            }
            let start = pos + 1;
            let end = start + body[start..].find(quote as char).ok_or(ERROR)?;
            (start, end, end + 1)
        } else if tail.starts_with("](") {
            let start = trim(i + 2);
            let close = start + body[start..].find(')').ok_or(ERROR)?;
            let end = body[..close].trim_end().len();
            if end <= start || body[start..end].contains('(') {
                return Err(ERROR);
            }
            (start, end, close + 1)
        } else if tail.starts_with("http://") || tail.starts_with("https://") {
            let host = i + if tail.starts_with("http://") { 7 } else { 8 };
            let after_literal = if lower[host..].starts_with('[') {
                host + lower[host..].find(']').ok_or(BLOCKED)? + 1
            } else {
                host
            };
            let end = after_literal
                + lower[after_literal..]
                    .find(|c: char| c.is_whitespace() || "<>\"'()[]".contains(c))
                    .unwrap_or(body.len() - after_literal);
            let end = body[..end]
                .trim_end_matches(['.', ',', '!', ';', ':'])
                .len();
            (i, end, end)
        } else {
            if tail.starts_with("://")
                || tail.starts_with("javascript:")
                || ["file:", "ftp:", "data:", "mailto:", "tel:"]
                    .iter()
                    .any(|s| {
                        tail.strip_prefix(s)
                            .is_some_and(|rest| rest.starts_with(|c: char| !c.is_whitespace()))
                    })
                    && (i == 0 || !lower.as_bytes()[i - 1].is_ascii_alphanumeric())
            {
                return Err(BLOCKED);
            }
            i += tail.chars().next().ok_or(ERROR)?.len_utf8();
            continue;
        };
        if links.len() >= 16 || end <= start || end - start > 2048 {
            return Err(ERROR);
        }
        let raw = &body[start..end];
        if raw.contains(|c: char| c.is_whitespace() || c.is_control() || "<>\\\"'".contains(c))
            || raw.contains("&#")
        {
            return Err(BLOCKED);
        }
        if !lower[start..end].starts_with("https://") && !lower[start..end].starts_with("http://") {
            return Err(BLOCKED);
        }
        let url = Url::parse(&raw.replace("&amp;", "&")).map_err(|_| BLOCKED)?;
        validate_url(&url)?;
        links.push(raw);
        outside.push(&body[last..start]);
        last = end;
        i = next;
    }
    outside.push(&body[last..]);
    Ok(Document { links, outside })
}

pub(crate) struct Check<'a> {
    original: Document<'a>,
    healthy: Vec<Option<String>>,
    pub body: &'a str,
    limit: Option<usize>,
    calls: usize,
}

impl<'a> Check<'a> {
    pub fn new(step: &Value, state: &'a Map<String, Value>) -> Result<Self, &'static str> {
        let limit = if step["kind"] == "bounded_repair" {
            if !bounded_repair_enabled() {
                return Err("capability_unavailable");
            }
            Some(
                step["maxAttempts"]
                    .as_u64()
                    .filter(|x| (1..=3).contains(x))
                    .ok_or(INVARIANT)? as usize,
            )
        } else if step["kind"] == "code" && step["command"] == "links.check" {
            None
        } else {
            return Err(BLOCKED);
        };
        let body = state
            .get(step["sourceStateKey"].as_str().unwrap_or("input"))
            .and_then(Value::as_str)
            .ok_or(ERROR)?;
        let original = document(body)?;
        Ok(Self {
            healthy: vec![None; original.links.len()],
            original,
            body,
            limit,
            calls: 0,
        })
    }

    pub fn targets<'b>(&self, body: &'b str) -> Result<Vec<&'b str>, &'static str> {
        if body.len() > MAX_HANDED_INPUT_BYTES {
            return Err(ERROR);
        }
        let doc = document(body).map_err(|_| INVARIANT)?;
        if doc.links.len() != self.original.links.len()
            || doc.outside != self.original.outside
            || self
                .healthy
                .iter()
                .zip(&doc.links)
                .any(|(prior, &next)| prior.as_deref().is_some_and(|raw| raw != next))
        {
            return Err(INVARIANT);
        }
        Ok(doc.links)
    }

    pub fn record_status(
        &mut self,
        index: usize,
        raw: &str,
        status: u16,
    ) -> Result<bool, &'static str> {
        let broken = match status {
            200..=299 => false,
            404 | 410 => true,
            _ => return Err(ERROR),
        };
        self.healthy[index] = (!broken).then(|| raw.to_owned());
        Ok(broken)
    }

    pub fn result(&mut self, body: &str, broken: &[&str]) -> Result<Option<Value>, &'static str> {
        let Some(limit) = self.limit else {
            let result = json!({"status":if broken.is_empty(){"clean"}else{"found"},"broken":broken,"checked":self.original.links.len()});
            if result.to_string().len() > MAX_HANDED_INPUT_BYTES {
                return Err(ERROR);
            }
            return Ok(Some(result));
        };
        if !bounded_repair_enabled() {
            return Err("capability_unavailable");
        }
        if broken.is_empty() {
            return Ok(Some(json!(body)));
        }
        if self.calls >= limit {
            return Err("attempt_limit");
        }
        self.calls += 1;
        Ok(None)
    }
}

pub(super) fn simulate(
    step: &Value,
    state: &Map<String, Value>,
    stub: &Value,
) -> Result<Value, &'static str> {
    let mut check = Check::new(step, state)?;
    let mut body = check.body;
    loop {
        let mut bad = Vec::new();
        for (index, raw) in check.targets(body)?.into_iter().enumerate() {
            let status = stub["statuses"][raw]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or(ERROR)?;
            if check.record_status(index, raw, status)? {
                bad.push(raw);
            }
        }
        if let Some(out) = check.result(body, &bad)? {
            return Ok(out);
        }
        body = stub["attempts"][check.calls - 1].as_str().ok_or(ERROR)?;
    }
}
