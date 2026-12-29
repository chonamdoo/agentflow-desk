use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, Instant, SystemTime};

pub const HTML_PREVIEW_SCHEMA: &str = "afdesk.html-preview/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlResultPreview {
    pub schema: String,
    pub supported: bool,
    pub nodes: Vec<HtmlPreviewNode>,
    pub stripped_count: usize,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub unsupported_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HtmlPreviewNode {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
    },
    Quote {
        text: String,
    },
    Code {
        text: String,
    },
    List {
        ordered: bool,
        items: Vec<String>,
    },
    Table {
        #[serde(default)]
        caption: Option<String>,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Divider,
}

#[derive(Clone, Debug)]
pub enum PageView {
    Library(Vec<(String, String)>),
    Preview(PagePreview),
    Expired,
    Failed(Option<u16>),
}

#[derive(Clone, Debug)]
pub struct PagePreview {
    pub title: String,
    pub version: u64,
    pub source_kind: String,
    pub content: String,
    pub raw_content: String,
    pub html_preview: Option<HtmlResultPreview>,
    pub cards: Vec<PageCard>,
    request: RequestTime,
    lifetime: Option<Duration>,
}

#[derive(Clone, Debug)]
pub struct PageCard {
    pub kind: String,
    pub title: String,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Copy, Debug)]
struct RequestTime {
    wall: SystemTime,
    mono: Instant,
}

impl RequestTime {
    fn now() -> Self {
        Self {
            wall: SystemTime::now(),
            mono: Instant::now(),
        }
    }
}

impl PagePreview {
    pub fn remaining(&self) -> Option<Duration> {
        self.remaining_at(RequestTime::now())
    }

    fn remaining_at(&self, now: RequestTime) -> Option<Duration> {
        let wall = now
            .wall
            .duration_since(self.request.wall)
            .unwrap_or_default();
        let mono = now.mono.saturating_duration_since(self.request.mono);
        self.lifetime
            .map(|limit| limit.saturating_sub(wall.max(mono)))
    }
}

fn safe_id(s: &str) -> bool {
    s.len() <= 128
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

impl DeskClient {
    pub async fn read_bot_pages(&self, bot_id: &str, page_id: Option<&str>) -> PageView {
        match self.request_bot_pages(bot_id, page_id).await {
            Ok(result) => result,
            Err(DeskError::HttpStatus { status, .. }) => PageView::Failed(Some(status)),
            Err(_) => PageView::Failed(None),
        }
    }

    async fn request_bot_pages(
        &self,
        bot_id: &str,
        page_id: Option<&str>,
    ) -> Result<PageView, DeskError> {
        let invalid = || DeskError::Protocol("Invalid page".to_owned());
        if !safe_id(bot_id) || page_id.is_some_and(|id| !safe_id(id)) {
            return Err(invalid());
        }
        let tail = page_id
            .map(|id| format!("pages/{id}/bundle"))
            .unwrap_or_else(|| "pages".to_owned());
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let start = RequestTime::now();
        let response = self
            .authorized_request(Method::GET, url)?
            .header("Cache-Control", "no-store")
            .send()
            .await
            .map_err(|e| DeskError::Transport(e.to_string()))?;
        let date = response
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|d| d.to_str().ok())
            .and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok())
            .map(|d| d.timestamp_millis());
        let raw: Value = decode_json_response(response).await?;
        if let Some(id) = page_id {
            let preview = parse_bundle(raw, bot_id, id, date, start).ok_or_else(invalid)?;
            return Ok(PageView::Preview(preview));
        }
        if raw["botId"] != bot_id {
            return Err(invalid());
        }
        let pages = raw["pages"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .filter_map(|p| {
                let id = p["pageId"].as_str()?;
                if p["botId"] != bot_id || !safe_id(id) {
                    return None;
                }
                let label = if p.get("revokedAt") != Some(&Value::Null) {
                    "철회된 자료".to_owned()
                } else if p.get("expiresAt") != Some(&Value::Null) {
                    format!("기간 제한 자료 · {id}")
                } else {
                    p["title"].as_str()?.to_owned()
                };
                Some((id.to_owned(), label))
            })
            .collect();
        Ok(PageView::Library(pages))
    }

    pub async fn revoke_bot_page(&self, bot_id: &str, page_id: &str) -> Result<Value, DeskError> {
        if !safe_id(bot_id) || !safe_id(page_id) {
            return Err(DeskError::InvalidConfig("invalid page target".to_owned()));
        }
        let tail = format!("pages/{page_id}/revoke");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let response = self
            .authorized_request(Method::POST, url)?
            .header("Cache-Control", "no-store")
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| DeskError::Transport(e.to_string()))?;
        let raw: Value = decode_json_response(response).await?;
        if raw["ok"] != true || raw["revoked"] != true {
            return Err(DeskError::Protocol("invalid_revoke_receipt".to_owned()));
        }
        Ok(raw)
    }
}

fn parse_bundle(
    raw: Value,
    bot: &str,
    id: &str,
    date: Option<i64>,
    request: RequestTime,
) -> Option<PagePreview> {
    let page = &raw["page"];
    let data = &raw["bundle"];
    if page["botId"] != bot
        || page["pageId"] != id
        || page.get("revokedAt") != Some(&Value::Null)
        || page["compilerVersion"] != "v1"
        || data["pageId"] != id
        || data["title"] != page["title"]
        || data["sourceKind"] != page["sourceKind"]
        || data["cspHeader"] != "default-src 'none'; sandbox"
    {
        return None;
    }
    let lifetime = match page.get("expiresAt")? {
        Value::Null => None,
        expires => {
            let ms = expires.as_i64()?.checked_sub(date?)?.checked_sub(999)?;
            if ms <= 0 {
                return None;
            }
            Some(Duration::from_millis(ms as u64))
        }
    };
    let blocks = data["blocks"].as_array()?;
    if blocks.len() > 32 {
        return None;
    }
    let source_kind = data["sourceKind"].as_str()?;
    let text = match data.get("content")? {
        Value::Null => "",
        s => s.as_str()?,
    };
    let html_preview = if source_kind == "html_subset" {
        parse_html_preview(raw.get("htmlPreview"))
    } else {
        None
    };
    let content = match source_kind {
        "html_subset" if blocks.is_empty() => {
            if html_preview.as_ref().is_some_and(|p| p.supported) {
                String::new()
            } else {
                plain_text(text)
            }
        }
        "page_blocks_v1" => text.to_owned(),
        _ => return None,
    };
    let cards = blocks
        .iter()
        .map(|b| parse_card(b, &data["dataSnapshot"]))
        .collect::<Option<Vec<_>>>()?;
    Some(PagePreview {
        title: page["title"].as_str()?.to_owned(),
        version: page["currentVersion"].as_u64()?,
        source_kind: source_kind.to_owned(),
        content,
        raw_content: text.to_owned(),
        html_preview,
        cards,
        request,
        lifetime,
    })
}

fn parse_html_preview(raw: Option<&Value>) -> Option<HtmlResultPreview> {
    let val = raw?.clone();
    let parsed: HtmlResultPreview = serde_json::from_value(val).ok()?;
    if parsed.schema != HTML_PREVIEW_SCHEMA {
        return None;
    }
    Some(parsed)
}

fn plain_text(html: &str) -> String {
    use ego_tree::iter::Edge;
    use scraper::{Html, Node};

    let fragment = Html::parse_fragment(html);
    let mut output = String::new();
    let mut skip_until = None;
    let mut pre_depth = 0usize;
    let mut pending = None;
    for edge in fragment.tree.root().traverse() {
        let (node, opening) = match edge {
            Edge::Open(node) => (node, true),
            Edge::Close(node) => (node, false),
        };
        if let Some(id) = skip_until {
            if !opening && id == node.id() {
                skip_until = None;
            }
            continue;
        }
        match node.value() {
            Node::Text(text) if opening => {
                for ch in text.chars() {
                    if pre_depth == 0 && ch.is_ascii_whitespace() {
                        if !output.is_empty() && !output.ends_with('\n') {
                            pending.get_or_insert(' ');
                        }
                        continue;
                    }
                    if let Some(separator) = pending.take() {
                        output.push(separator);
                    }
                    output.push(ch);
                }
            }
            Node::Element(element) => match element.name() {
                "html" | "span" | "strong" | "em" | "b" | "i" | "small" | "code" | "a" => {}
                "article" | "section" | "header" | "footer" | "main" | "aside" | "div" | "p"
                | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" | "ul" | "ol"
                | "li" | "dl" | "dt" | "dd" | "table" | "caption" | "thead" | "tbody" | "tfoot"
                | "tr" | "th" | "td" | "hr" | "br" => {
                    if element.name() == "pre" {
                        if opening {
                            pre_depth += 1;
                        } else {
                            pre_depth = pre_depth.saturating_sub(1);
                        }
                    }
                    if !output.is_empty() && !output.ends_with('\n') {
                        pending = Some('\n');
                    }
                }
                _ if opening => skip_until = Some(node.id()),
                _ => {}
            },
            _ => {}
        }
    }
    output
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn parse_card(block: &Value, snapshot: &Value) -> Option<PageCard> {
    let kind = block["kind"].as_str()?;
    let title = block["title"].as_str().unwrap_or_default().to_owned();
    let entries = |key: &str, max: usize| {
        let items = block[key].as_array()?;
        (1..=max).contains(&items.len()).then_some(items)
    };
    let mut rows = vec![];
    match kind {
        "Callout" => rows.push(vec![block["body"].as_str()?.to_owned()]),
        "KpiGrid" | "SvgChart" => {
            let items = if kind == "KpiGrid" {
                entries("items", 16)?
            } else {
                entries("points", 60)?
            };
            for item in items {
                if kind == "SvgChart" {
                    let v = item["value"].as_f64()?;
                    if !v.is_finite() {
                        return None;
                    }
                    rows.push(vec![item["label"].as_str()?.to_owned(), v.to_string()]);
                    continue;
                }
                rows.push(vec![
                    item["label"].as_str()?.to_owned(),
                    format!(
                        "{}{}",
                        scalar(&item["value"])?,
                        item["unit"].as_str().unwrap_or_default()
                    ),
                ]);
            }
        }
        "SlideDeck" => {
            for s in entries("slides", 20)? {
                rows.push(vec![
                    s["heading"].as_str()?.to_owned(),
                    s["body"].as_str()?.to_owned(),
                    s["caption"].as_str().unwrap_or_default().to_owned(),
                ]);
            }
        }
        "TabsCssOnly" => {
            for t in entries("tabs", 8)? {
                rows.push(vec![
                    t["label"].as_str()?.to_owned(),
                    t["body"].as_str()?.to_owned(),
                ]);
            }
        }
        "DataTable" => {
            let columns = entries("columns", 24)?;
            rows.push(
                columns
                    .iter()
                    .map(|c| Some(c["label"].as_str()?.to_owned()))
                    .collect::<Option<Vec<_>>>()?,
            );
            if let Some(records) = snapshot["rows"].as_array() {
                let count = block["maxPreviewRows"].as_u64().unwrap_or(50).min(200) as usize;
                for record in records.iter().take(count) {
                    rows.push(
                        columns
                            .iter()
                            .map(|c| Some(scalar(&record[c["key"].as_str()?]).unwrap_or_default()))
                            .collect::<Option<Vec<_>>>()?,
                    );
                }
            }
        }
        _ => return None,
    }
    Some(PageCard {
        kind: kind.to_owned(),
        title,
        rows,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn slide_selection_rejects_empty_decks_before_rendering() {
        assert!(parse_card(&json!({"kind":"SlideDeck","slides":[]}), &Value::Null).is_none());
    }

    #[test]
    fn renders_all_supported_card_types_and_limits_table_preview() {
        let snapshot = json!({"rows":[{"a":3},{"a":4}]});
        let card = parse_card(
            &json!({"kind":"DataTable","columns":[{"key":"a","label":"합계"}],"maxPreviewRows":1}),
            &snapshot,
        )
        .unwrap();
        assert_eq!(card.rows, [["합계"], ["3"]]);
        for b in [
            json!({"kind":"Callout","body":"예시"}),
            json!({"kind":"SlideDeck","slides":[{"heading":"개요","body":"예시"}]}),
            json!({"kind":"TabsCssOnly","tabs":[{"label":"개요","body":"예시"}]}),
            json!({"kind":"KpiGrid","items":[{"label":"통과율","value":92,"unit":"%"}]}),
            json!({"kind":"SvgChart","points":[{"label":"월","value":42}]}),
        ] {
            assert_eq!(parse_card(&b, &snapshot).unwrap().rows.len(), 1);
        }
        assert!(
            parse_card(
                &json!({"kind":"SvgChart","points":[{"label":"월","value":"NaN"}]}),
                &snapshot
            )
            .is_none()
        );
    }

    fn example() -> Value {
        json!({"page":{"botId":"b","pageId":"p","title":"제목","sourceKind":"page_blocks_v1","revokedAt":null,"compilerVersion":"v1","currentVersion":2,"expiresAt":3000},
            "bundle":{"pageId":"p","title":"제목","sourceKind":"page_blocks_v1","cspHeader":"default-src 'none'; sandbox","blocks":[{"kind":"Callout","tone":"info","title":"메모","body":"내용"}],"content":null}})
    }

    #[test]
    fn expires_on_either_clock_and_refuses_missing_server_time() {
        let now = RequestTime::now();
        let preview = parse_bundle(example(), "b", "p", Some(1000), now).unwrap();
        assert!(preview.remaining_at(now).unwrap() > Duration::ZERO);
        for later in [
            RequestTime {
                wall: now.wall + Duration::from_secs(2),
                ..now
            },
            RequestTime {
                mono: now.mono + Duration::from_secs(2),
                ..now
            },
        ] {
            assert_eq!(preview.remaining_at(later), Some(Duration::ZERO));
        }
        assert!(parse_bundle(example(), "b", "p", None, now).is_none());
        assert!(parse_bundle(example(), "b", "p", Some(2001), now).is_none());
    }

    #[test]
    fn rejects_wrong_binding_revocation_and_unknown_blocks() {
        for (pointer, value) in [
            ("/page/botId", json!("other")),
            ("/page/revokedAt", json!(55)),
            ("/bundle/pageId", json!("different")),
            ("/bundle/blocks/0/kind", json!("unexpected")),
            ("/bundle/cspHeader", json!("")),
            ("/page/expiresAt", json!("invalid")),
        ] {
            let mut raw = example();
            *raw.pointer_mut(pointer).unwrap() = value;
            assert!(
                parse_bundle(raw, "b", "p", Some(1000), RequestTime::now()).is_none(),
                "{pointer}"
            );
        }
    }

    #[test]
    fn html_collapses_formatting_whitespace_but_preserves_pre_and_nonbreaking_spaces() {
        assert_eq!(
            plain_text(
                "<ul>\n  <li>a</li>\n  <li>b</li>\n</ul>\n <p>  가  <strong>나</strong>  다  </p>"
            ),
            "a\nb\n가 나 다"
        );
        assert_eq!(
            plain_text("<div>\n  <p>A</p>\n  <p>B</p>\n</div><pre>  x\n  y  </pre>"),
            "A\nB\n  x\n  y  "
        );
        assert_eq!(plain_text("&nbsp;A&nbsp;"), "\u{a0}A\u{a0}");
        assert!(plain_text("<div> \n </div>").is_empty());
    }

    #[test]
    fn html_view_is_plain_text_and_empty_after_disallowed_elements() {
        assert_eq!(
            plain_text("<article><b>글</b><a href='url'>보기</a><script>숨김</script></article>"),
            "글보기"
        );
        assert_eq!(
            plain_text(
                "<!DOCTYPE html><P>가<b>나</b>다<br>봄&nbsp;& 여름<hr><span class=title>&copy;</span>"
            ),
            "가나다\n봄\u{a0}& 여름\n©"
        );
        assert_eq!(plain_text("<p>하나<p>둘<style>숨김</style>"), "하나\n둘");
        assert!(plain_text("<script>foo</script><iframe>bar</iframe>").is_empty());
    }

    #[test]
    fn parses_server_html_preview_and_rejects_wrong_schema() {
        let mut raw = json!({
            "page": {
                "botId": "b",
                "pageId": "p",
                "title": "search.html",
                "sourceKind": "html_subset",
                "revokedAt": null,
                "compilerVersion": "v1",
                "currentVersion": 1,
                "expiresAt": null
            },
            "bundle": {
                "pageId": "p",
                "title": "search.html",
                "sourceKind": "html_subset",
                "cspHeader": "default-src 'none'; sandbox",
                "blocks": [],
                "content": "<section><h2>속도</h2><script>alert(1)</script></section>"
            },
            "htmlPreview": {
                "schema": HTML_PREVIEW_SCHEMA,
                "supported": true,
                "strippedCount": 1,
                "truncated": true,
                "nodes": [
                    { "kind": "heading", "level": 2, "text": "속도" }
                ]
            }
        });
        let preview = parse_bundle(raw.clone(), "b", "p", None, RequestTime::now()).unwrap();
        assert_eq!(preview.source_kind, "html_subset");
        assert_eq!(
            preview.raw_content,
            "<section><h2>속도</h2><script>alert(1)</script></section>"
        );
        let hp = preview.html_preview.expect("html preview parsed");
        assert!(hp.supported);
        assert_eq!(hp.stripped_count, 1);
        assert!(hp.truncated);
        assert_eq!(hp.nodes.len(), 1);

        raw["htmlPreview"]["schema"] = json!("afdesk.inline-report/1");
        let rejected = parse_bundle(raw, "b", "p", None, RequestTime::now()).unwrap();
        assert!(rejected.html_preview.is_none());
    }
}
