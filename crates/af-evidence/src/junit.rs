//! The JUnit XML receipt a gate writes to the controller-chosen path
//! (`AF_VERIFY_JUNIT`; pytest gets the same path through
//! `PYTEST_ADDOPTS=--junitxml=…`). Only `<testcase>` elements are read:
//! their `name`/`classname` and whether they hold `<failure>`, `<error>` or
//! `<skipped>`. A document without a `<testsuite>`/`<testsuites>` root is not
//! a receipt (`None`).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseOutcome {
    Passed,
    Failed,
    Error,
    Skipped,
}

impl CaseOutcome {
    pub fn name(self) -> &'static str {
        match self {
            CaseOutcome::Passed => "passed",
            CaseOutcome::Failed => "failed",
            CaseOutcome::Error => "error",
            CaseOutcome::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case {
    pub name: String,
    pub classname: String,
    pub outcome: CaseOutcome,
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The value of attribute `key` inside a start tag's text.
fn attribute(tag: &str, key: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut from = 0;
    while let Some(found) = tag[from..].find(key) {
        let at = from + found;
        let boundary = at == 0 || bytes[at - 1].is_ascii_whitespace();
        let mut i = at + key.len();
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if boundary && bytes.get(i) == Some(&b'=') {
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            }
            let quote = *bytes.get(i)?;
            if quote == b'"' || quote == b'\'' {
                let start = i + 1;
                let len = tag[start..].find(char::from(quote))?;
                return Some(unescape(&tag[start..start + len]));
            }
            return None;
        }
        from = at + key.len();
    }
    None
}

/// Index of the `>` closing the tag that starts at `from` (quotes respected).
fn tag_end(text: &str, from: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in text.as_bytes().iter().enumerate().skip(from) {
        match (quote, *b) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(*b),
            (None, b'>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn is_tag(text: &str, at: usize, name: &str) -> bool {
    let rest = &text[at + 1..];
    rest.starts_with(name)
        && rest[name.len()..]
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_whitespace() || b == b'>' || b == b'/')
}

/// `xml` without comments and CDATA sections (their text is never markup).
fn strip(xml: &str) -> Option<String> {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    loop {
        let comment = rest.find("<!--");
        let cdata = rest.find("<![CDATA[");
        let (at, close) = match (comment, cdata) {
            (Some(a), Some(b)) if b < a => (b, "]]>"),
            (Some(a), _) => (a, "-->"),
            (None, Some(b)) => (b, "]]>"),
            (None, None) => {
                out.push_str(rest);
                return Some(out);
            }
        };
        out.push_str(&rest[..at]);
        let end = rest[at..].find(close)?;
        rest = &rest[at + end + close.len()..];
    }
}

/// Whether `xml` (comments and CDATA stripped) is one balanced element
/// tree with a `testsuite`/`testsuites` root and no text outside it — a
/// truncated or concatenated report is not a receipt (v2.10.13 re-review).
fn well_formed(xml: &str) -> bool {
    let mut stack: Vec<&str> = Vec::new();
    let mut roots = 0;
    let mut i = 0;
    while i < xml.len() {
        let Some(open) = xml[i..].find('<').map(|o| i + o) else {
            return stack.is_empty() && roots == 1 && xml[i..].trim().is_empty();
        };
        if stack.is_empty() && !xml[i..open].trim().is_empty() {
            return false;
        }
        let Some(end) = tag_end(xml, open) else {
            return false;
        };
        let tag = &xml[open + 1..end];
        i = end + 1;
        if tag.starts_with('?') || tag.starts_with('!') {
            // A declaration (`<!DOCTYPE …>`) only before the root.
            if tag.starts_with('!') && (!stack.is_empty() || roots > 0) {
                return false;
            }
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            if stack.pop() != Some(name.trim()) {
                return false;
            }
            continue;
        }
        let name = tag
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        if name.is_empty() {
            return false;
        }
        if stack.is_empty() {
            roots += 1;
            if roots > 1 || !matches!(name, "testsuite" | "testsuites") {
                return false;
            }
        }
        if !tag.trim_end().ends_with('/') {
            stack.push(name);
        }
    }
    stack.is_empty() && roots == 1
}

/// The test cases of a JUnit XML document (`None`: not a JUnit document —
/// no suite root, an unterminated or unbalanced tag, an unterminated
/// comment, more than one root).
pub fn parse(xml: &str) -> Option<Vec<Case>> {
    let stripped = strip(xml)?;
    let xml = stripped.as_str();
    if !xml.contains("<testsuite") || !well_formed(xml) {
        return None;
    }
    let mut cases = Vec::new();
    let mut from = 0;
    while let Some(found) = xml[from..].find("<testcase") {
        let at = from + found;
        if !is_tag(xml, at, "testcase") {
            from = at + 1;
            continue;
        }
        let end = tag_end(xml, at)?;
        let tag = &xml[at + 1..end];
        let self_closing = tag.trim_end().ends_with('/');
        let name = attribute(tag, "name").unwrap_or_default();
        let classname = attribute(tag, "classname").unwrap_or_default();
        let (body, next) = if self_closing {
            ("", end + 1)
        } else {
            let close = xml[end..].find("</testcase").map_or(xml.len(), |c| end + c);
            (&xml[end + 1..close.max(end + 1)], close)
        };
        let outcome = if body.contains("<error") {
            CaseOutcome::Error
        } else if body.contains("<failure") {
            CaseOutcome::Failed
        } else if body.contains("<skipped") {
            CaseOutcome::Skipped
        } else {
            CaseOutcome::Passed
        };
        cases.push(Case {
            name,
            classname,
            outcome,
        });
        from = next.max(at + 1);
    }
    Some(cases)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cases_and_their_outcomes_are_read() {
        let xml = "<?xml version='1.0'?><testsuites><testsuite name='s' tests='4'>\
                   <testcase classname='m.T' name='test_a'/>\
                   <testcase classname=\"m.T\" name=\"test_&lt;b&gt;\"><failure message='x'>boom</failure></testcase>\
                   <testcase name='test_c' classname='m'><error/></testcase>\
                   <testcase name='test_d' classname='m'><skipped/></testcase>\
                   </testsuite></testsuites>";
        let cases = parse(xml).unwrap();
        let got: Vec<(&str, &str, CaseOutcome)> = cases
            .iter()
            .map(|c| (c.classname.as_str(), c.name.as_str(), c.outcome))
            .collect();
        assert_eq!(
            got,
            vec![
                ("m.T", "test_a", CaseOutcome::Passed),
                ("m.T", "test_<b>", CaseOutcome::Failed),
                ("m", "test_c", CaseOutcome::Error),
                ("m", "test_d", CaseOutcome::Skipped),
            ]
        );
    }

    #[test]
    fn commented_and_unterminated_cases_do_not_count() {
        assert_eq!(
            parse("<testsuite><!-- <testcase name='x'/> --></testsuite>"),
            Some(vec![])
        );
        assert_eq!(parse("<testsuite><testcase name='x'"), None);
        assert_eq!(parse("<testsuite><!-- open"), None);
        assert_eq!(parse("<testsuite><testcase name='test_ok'>"), None);
        assert_eq!(
            parse("<testsuite><testcase name='a'/></testsuite><testsuite/>"),
            None
        );
        assert_eq!(
            parse("<testsuite><testcase name='a'></testsuite></testcase>"),
            None
        );
        assert_eq!(parse("<other><testsuite/></other>"), None);
        assert_eq!(
            parse("<?xml version='1.0'?>\n<testsuites><testsuite tests='1'><testcase name='a'/></testsuite></testsuites>\n")
                .map(|c| c.len()),
            Some(1)
        );
    }

    #[test]
    fn a_document_without_a_suite_is_not_a_receipt() {
        assert_eq!(parse("not xml"), None);
        assert_eq!(parse("<testsuite tests='0'></testsuite>"), Some(vec![]));
        assert_eq!(
            parse("<testsuite><testcases/><testcase name='x'/></testsuite>")
                .unwrap()
                .len(),
            1
        );
    }
}
