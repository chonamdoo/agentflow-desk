use bytes::Bytes;
use http::header::{CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use http::{HeaderMap, HeaderValue, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use sha2::{Digest, Sha256};

use crate::http1::{BoxBody, boxed_response, empty_body};

#[derive(Clone)]
struct ReadEtag {
    weak: bool,
    volatile: Vec<String>,
}

pub(crate) fn mark<B>(response: &mut Response<B>, weak: bool, volatile: Vec<String>) {
    response
        .extensions_mut()
        .insert(ReadEtag { weak, volatile });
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
    let (mut parts, body) = response.into_parts();
    let bytes = body
        .collect()
        .await
        .map_err(std::io::Error::other)?
        .to_bytes();
    let opaque = opaque_tag(&bytes, &marked.volatile);
    let weak = if marked.weak { "W/" } else { "" };
    let tag =
        HeaderValue::from_str(&format!("{weak}\"{opaque}\"")).map_err(std::io::Error::other)?;
    parts.headers.insert(ETAG, tag);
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

fn opaque_tag(body: &[u8], volatile: &[String]) -> String {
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

fn if_none_match_hits(presented: &[HeaderValue], current: &[u8]) -> bool {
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
}
