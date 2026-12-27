use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH, VARY};
use http::{HeaderMap, HeaderValue, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use sha2::{Digest, Sha256};

use crate::http1::{BoxBody, boxed_response, empty_body};

#[derive(Clone)]
struct ReadEtag {
    weak: bool,
    volatile: Vec<String>,
    scope_salt: Option<String>,
    precomputed_opaque: Option<String>,
}

pub(crate) fn mark<B>(response: &mut Response<B>, weak: bool, volatile: Vec<String>) {
    response.extensions_mut().insert(ReadEtag {
        weak,
        volatile,
        scope_salt: None,
        precomputed_opaque: None,
    });
}

pub(crate) fn mark_scoped<B>(
    response: &mut Response<B>,
    weak: bool,
    volatile: Vec<String>,
    scope_salt: String,
) {
    response.extensions_mut().insert(ReadEtag {
        weak,
        volatile,
        scope_salt: Some(scope_salt),
        precomputed_opaque: None,
    });
}

pub(crate) fn mark_precomputed<B>(response: &mut Response<B>, weak: bool, opaque: String) {
    response.extensions_mut().insert(ReadEtag {
        weak,
        volatile: Vec::new(),
        scope_salt: None,
        precomputed_opaque: Some(opaque),
    });
}

pub(crate) fn presented(headers: &HeaderMap) -> Vec<HeaderValue> {
    headers.get_all(IF_NONE_MATCH).iter().cloned().collect()
}

pub(crate) async fn revalidate(
    presented: &[HeaderValue],
    mut response: Response<BoxBody>,
) -> Result<Response<BoxBody>, std::io::Error> {
    let Some(marked) = response.extensions_mut().remove::<ReadEtag>() else {
        return Ok(response);
    };
    if response.status() != StatusCode::OK {
        return Ok(response);
    }
    if has_no_store(response.headers()) {
        return Ok(response);
    }
    let (mut parts, body) = response.into_parts();
    let bytes = body
        .collect()
        .await
        .map_err(std::io::Error::other)?
        .to_bytes();
    let opaque = match marked.precomputed_opaque {
        Some(tag) => tag,
        None => opaque_tag_with_salt(&bytes, &marked.volatile, marked.scope_salt.as_deref()),
    };
    let weak = if marked.weak { "W/" } else { "" };
    let tag =
        HeaderValue::from_str(&format!("{weak}\"{opaque}\"")).map_err(std::io::Error::other)?;
    parts.headers.insert(ETAG, tag);
    ensure_cache_headers(&mut parts.headers);
    if if_none_match_hits(presented, opaque.as_bytes()) {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(CONTENT_TYPE);
        parts.headers.remove(CONTENT_LENGTH);
        return Ok(Response::from_parts(parts, empty_body()));
    }
    Ok(boxed_response(Response::from_parts(
        parts,
        Full::<Bytes>::new(bytes),
    )))
}

fn has_no_store(headers: &HeaderMap) -> bool {
    headers
        .get_all(CACHE_CONTROL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .any(|tok| tok.trim().eq_ignore_ascii_case("no-store"))
}

pub(crate) fn ensure_cache_headers(headers: &mut HeaderMap) {
    if !headers.contains_key(CACHE_CONTROL) {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    let mut existing = Vec::new();
    let mut has_auth = false;
    let mut has_cookie = false;
    for value in headers.get_all(VARY) {
        if let Ok(text) = value.to_str() {
            for token in text.split(',') {
                let trimmed = token.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed == "*" {
                    return;
                }
                if trimmed.eq_ignore_ascii_case("authorization") {
                    has_auth = true;
                }
                if trimmed.eq_ignore_ascii_case("cookie") {
                    has_cookie = true;
                }
                existing.push(trimmed.to_string());
            }
        }
    }
    if has_auth && has_cookie {
        return;
    }
    if !has_auth {
        existing.push("Authorization".to_string());
    }
    if !has_cookie {
        existing.push("Cookie".to_string());
    }
    if let Ok(val) = HeaderValue::from_str(&existing.join(", ")) {
        headers.insert(VARY, val);
    }
}

pub(crate) fn opaque_tag(body: &[u8], volatile: &[String]) -> String {
    opaque_tag_with_salt(body, volatile, None)
}

fn opaque_tag_with_salt(body: &[u8], volatile: &[String], scope_salt: Option<&str>) -> String {
    let mut skipped: Vec<std::ops::Range<usize>> = volatile
        .iter()
        .filter(|part| !part.is_empty())
        .filter_map(|part| {
            let needle = part.as_bytes();
            body.windows(needle.len())
                .position(|window| window == needle)
                .map(|at| at..at + needle.len())
        })
        .collect();
    skipped.sort_unstable_by_key(|range| range.start);
    let mut hash = Sha256::new();
    if let Some(salt) = scope_salt {
        hash.update((salt.len() as u64).to_le_bytes());
        hash.update(salt.as_bytes());
        hash.update([0xff]);
    }
    let mut cursor = 0usize;
    for range in skipped {
        if range.start < cursor {
            cursor = cursor.max(range.end);
            continue;
        }
        hash.update(&body[cursor..range.start]);
        hash.update([0]);
        cursor = range.end;
    }
    hash.update(&body[cursor..]);
    format!("{:x}", hash.finalize())
}

pub(crate) fn if_none_match_hits(presented: &[HeaderValue], current: &[u8]) -> bool {
    if let [only] = presented
        && only.as_bytes().trim_ascii() == b"*"
    {
        return true;
    }
    let mut hit = false;
    for line in presented {
        let Some(found) = list_names(line.as_bytes(), current) else {
            return false;
        };
        hit |= found;
    }
    hit
}

fn list_names(mut rest: &[u8], current: &[u8]) -> Option<bool> {
    let mut found = false;
    loop {
        rest = rest.trim_ascii_start();
        if let Some(after) = rest.strip_prefix(b",") {
            rest = after;
            continue;
        }
        if rest.is_empty() {
            return Some(found);
        }
        let quoted = rest
            .strip_prefix(b"W/")
            .unwrap_or(rest)
            .strip_prefix(b"\"")?;
        let end = quoted.iter().position(|byte| *byte == b'"')?;
        let opaque = &quoted[..end];
        if opaque.iter().any(|byte| *byte <= b' ' || *byte == 0x7f) {
            return None;
        }
        found |= opaque == current;
        rest = quoted[end + 1..].trim_ascii_start();
        if !rest.is_empty() && !rest.starts_with(b",") {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn if_none_match_follows_weak_list_comparison() {
        let cases: &[(&[&str], bool)] = &[
            (&[], false),
            (&[""], false),
            (&["\"abc\""], true),
            (&["W/\"abc\""], true),
            (&["w/\"abc\""], false),
            (&["W/ \"abc\""], false),
            (&["\"x\", W/\"abc\""], true),
            (&["\"a,b\" , \"abc\""], true),
            (&[" , \"abc\" ,"], true),
            (&["\"x\"", "\"abc\""], true),
            (&[" * "], true),
            (&["\"x\""], false),
            (&["abc"], false),
            (&["\"abc"], false),
            (&["\"abc\" \"x\""], false),
            (&["\"a b\", \"abc\""], false),
            (&["\"abc\"", "nonsense"], false),
            (&["*", "\"x\""], false),
        ];
        for &(lines, hit) in cases {
            let presented: Vec<HeaderValue> = lines
                .iter()
                .map(|line| HeaderValue::from_str(line).expect("header"))
                .collect();
            assert_eq!(if_none_match_hits(&presented, b"abc"), hit, "{lines:?}");
        }
    }

    #[tokio::test]
    async fn revalidate_sets_cache_vary_headers_skips_no_store_and_strips_304_body() {
        let mut resp = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_LENGTH, "11")
            .header(VARY, "Origin")
            .body(Full::new(Bytes::from_static(b"{\"ok\":true}")))
            .expect("response");
        mark(&mut resp, false, Vec::new());

        let first = revalidate(&[], boxed_response(resp))
            .await
            .expect("revalidate ok");
        assert_eq!(first.status(), StatusCode::OK);
        let etag = first.headers()[ETAG].to_str().expect("etag").to_string();
        assert!(!etag.starts_with("W/"));
        assert_eq!(first.headers()[CACHE_CONTROL], "no-cache");
        assert_eq!(first.headers()[VARY], "Origin, Authorization, Cookie");
        let body = first.into_body().collect().await.expect("body").to_bytes();
        assert_eq!(body.as_ref(), b"{\"ok\":true}");

        let mut second_resp = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_LENGTH, "11")
            .header(VARY, "Origin")
            .body(Full::new(Bytes::from_static(b"{\"ok\":true}")))
            .expect("response");
        mark(&mut second_resp, false, Vec::new());
        let weak_inm = HeaderValue::from_str(&format!("W/{etag}")).expect("weak inm");
        let hit = revalidate(&[weak_inm], boxed_response(second_resp))
            .await
            .expect("revalidate 304");
        assert_eq!(hit.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(hit.headers()[ETAG], etag.as_str());
        assert_eq!(hit.headers()[CACHE_CONTROL], "no-cache");
        assert_eq!(hit.headers()[VARY], "Origin, Authorization, Cookie");
        assert!(!hit.headers().contains_key(CONTENT_TYPE));
        assert!(!hit.headers().contains_key(CONTENT_LENGTH));
        let empty = hit.into_body().collect().await.expect("empty").to_bytes();
        assert!(empty.is_empty());

        let mut no_store_resp = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(CACHE_CONTROL, "no-store")
            .body(Full::new(Bytes::from_static(b"{\"secret\":1}")))
            .expect("no-store response");
        mark(&mut no_store_resp, false, Vec::new());
        let skipped = revalidate(
            &[HeaderValue::from_static("*")],
            boxed_response(no_store_resp),
        )
        .await
        .expect("revalidate no-store");
        assert_eq!(skipped.status(), StatusCode::OK);
        assert_eq!(skipped.headers()[CACHE_CONTROL], "no-store");
        assert!(!skipped.headers().contains_key(ETAG));
    }

    #[test]
    fn opaque_tag_ignores_only_volatile_slices() {
        let a = br#"{"generatedAt":"2026-12-26T00:00:01Z","providers":["a"]}"#;
        let b = br#"{"generatedAt":"2026-12-26T00:00:02Z","providers":["a"]}"#;
        let c = br#"{"generatedAt":"2026-12-26T00:00:02Z","providers":["b"]}"#;
        let tag_a = opaque_tag(a, &["\"generatedAt\":\"2026-12-26T00:00:01Z\"".to_string()]);
        let tag_b = opaque_tag(b, &["\"generatedAt\":\"2026-12-26T00:00:02Z\"".to_string()]);
        let tag_c = opaque_tag(c, &["\"generatedAt\":\"2026-12-26T00:00:02Z\"".to_string()]);
        assert_eq!(tag_a, tag_b);
        assert_ne!(tag_b, tag_c);
    }
}
