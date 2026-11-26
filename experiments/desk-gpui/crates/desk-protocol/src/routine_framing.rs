use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum number of numbered/bulleted steps treated as a multi-part routine checklist.
pub const MOST_PARTS: usize = 10;

const PART_SHOWN: usize = 80;

/// Three-line firing frame prepended to scheduled routine instructions sent to the model.
pub const FIRING_FRAME: [&str; 3] = [
    "One of your routines is firing right now, on its schedule, and this is that firing.",
    "Carry out the instruction below in this turn: do the work now, then say what happened.",
    "Do not create, list or change any routine unless the instruction itself asks you to.",
];

const FIRING_PREFIX: &str = "One of your routines is firing right now, on its schedule, and this is that firing.\nCarry out the instruction below in this turn: do the work now, then say what happened.\nDo not create, list or change any routine unless the instruction itself asks you to.\n\n";

/// Allowlisted image MIME types permitted in serialized user-attachment data URLs.
pub const ALLOWED_IMAGE_MIMES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

const SLACK_FALLBACK_PERSON: &str = "@someone";
const SLACK_FALLBACK_CHANNEL: &str = "a Slack channel";
const SLACK_FALLBACK_GROUP: &str = "@a group";

/// Unclosed step from a multi-part routine checklist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPart {
    pub number: usize,
    pub text: String,
}

/// Sanitized user-attachment content block ready for model prompt serialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SanitizedAttachmentPart {
    Text { text: String },
    ImageDataUrl { url: String, mime_type: String },
}

/// Wraps a stored routine instruction with [`FIRING_FRAME`] so the model runs it instead of managing routines.
pub fn frame_firing(instruction: &str) -> String {
    if instruction.starts_with(FIRING_PREFIX) {
        return instruction.to_string();
    }
    format!("{FIRING_PREFIX}{instruction}")
}

/// Extracts the clean original routine instruction from a framed firing message, or `None` for normal user text.
pub fn read_firing(text: &str) -> Option<&str> {
    text.strip_prefix(FIRING_PREFIX)
}

/// Extracts outermost checklist items (`2..=MOST_PARTS`) from a routine instruction, or empty when not multi-part.
pub fn routine_parts(instruction: &str) -> Vec<String> {
    let mut items: Vec<(usize, String)> = Vec::new();
    for line in instruction.lines() {
        if let Some(parsed) = parse_list_item(line) {
            items.push(parsed);
        }
    }
    if items.is_empty() {
        return inline_steps(instruction);
    }

    let outer = items.iter().map(|(indent, _)| *indent).min().unwrap_or(0);
    let parts: Vec<String> = items
        .into_iter()
        .filter(|(indent, text)| *indent == outer && !text.is_empty())
        .map(|(_, text)| shorten_part(&text))
        .collect();

    if (2..=MOST_PARTS).contains(&parts.len()) {
        parts
    } else {
        Vec::new()
    }
}

/// Returns checklist parts not yet marked `Done`, `Blocked`, or `Skipped` in `said`.
pub fn open_parts(parts: &[String], said: &str) -> Vec<OpenPart> {
    let mut closed = HashSet::new();
    for raw in said.lines() {
        if !contains_status_word(raw) {
            continue;
        }
        let stripped = raw.trim_start_matches(|ch: char| !ch.is_alphanumeric());
        if let Some(num) = parse_closed_part_number(stripped) {
            closed.insert(num);
            continue;
        }
        let words = normalize_words(stripped);
        for (index, part) in parts.iter().enumerate() {
            let start: String = normalize_words(part).chars().take(30).collect();
            if start.chars().count() >= 8 && words.contains(&start) {
                closed.insert(index + 1);
            }
        }
    }

    parts
        .iter()
        .enumerate()
        .filter_map(|(index, text)| {
            let number = index + 1;
            (!closed.contains(&number)).then(|| OpenPart {
                number,
                text: text.clone(),
            })
        })
        .collect()
}

/// Returns canonical lowercase MIME if allowlisted for inline image data URLs.
pub fn allowed_image_mime(mime_type: &str) -> Option<&'static str> {
    if mime_type.contains('\r') || mime_type.contains('\n') {
        return None;
    }
    let normalized = mime_type.trim().to_ascii_lowercase();
    ALLOWED_IMAGE_MIMES
        .iter()
        .copied()
        .find(|allowed| *allowed == normalized)
}

/// Sanitizes an attachment against the image MIME allowlist and base64 rules, degrading others to `[type]`.
pub fn sanitize_attachment_mime(
    part_type: &str,
    mime_type: Option<&str>,
    base64_data: Option<&str>,
) -> SanitizedAttachmentPart {
    let kind = part_type.trim();
    if kind == "image"
        && let (Some(mime), Some(raw_data)) = (mime_type, base64_data)
        && let Some(canonical_mime) = allowed_image_mime(mime)
        && is_valid_base64_payload(raw_data)
    {
        let cleaned: String = raw_data
            .chars()
            .filter(|ch| !ch.is_ascii_whitespace())
            .collect();
        return SanitizedAttachmentPart::ImageDataUrl {
            url: format!("data:{canonical_mime};base64,{cleaned}"),
            mime_type: canonical_mime.to_string(),
        };
    }

    let label = if kind.is_empty() { "unknown" } else { kind };
    SanitizedAttachmentPart::Text {
        text: format!("[{label}]"),
    }
}

/// Sanitizes raw JSON user-content parts into text and allowlisted image parts.
pub fn sanitize_user_content_parts(parts: &[Value]) -> Vec<SanitizedAttachmentPart> {
    parts
        .iter()
        .map(|part| {
            let part_type = part.get("type").and_then(Value::as_str).unwrap_or("");
            if part_type == "text"
                && let Some(text) = part.get("text").and_then(Value::as_str)
            {
                return SanitizedAttachmentPart::Text {
                    text: text.to_string(),
                };
            }
            let source = part.get("source");
            let source_type = source
                .and_then(|s| s.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if part_type == "image" && source_type == "data" {
                let mime = source
                    .and_then(|s| s.get("mimeType"))
                    .and_then(Value::as_str);
                let data = source.and_then(|s| s.get("value")).and_then(Value::as_str);
                return sanitize_attachment_mime(part_type, mime, data);
            }
            sanitize_attachment_mime(part_type, None, None)
        })
        .collect()
}

/// Annotates unlabeled Slack mentions (`<@U…>`, `<#C…>`, `<!subteam^S…>`) outside fenced code blocks.
pub fn label_slack_mentions(text: &str, names: &HashMap<String, String>) -> String {
    if names.is_empty() || !text.contains('<') {
        return text.to_string();
    }
    transform_outside_fences(text, |prose| rewrite_slack_mentions(prose, names, true))
}

/// Replaces Slack mentions with human-readable names (`@Alice`, `#general`, `@someone`) outside fenced code blocks.
pub fn slack_mentions_as_names(text: &str, names: &HashMap<String, String>) -> String {
    if !text.contains('<') {
        return text.to_string();
    }
    transform_outside_fences(text, |prose| rewrite_slack_mentions(prose, names, false))
}

fn parse_list_item(line: &str) -> Option<(usize, String)> {
    let mut indent = 0usize;
    let mut rest_start = 0usize;
    for (idx, ch) in line.char_indices() {
        if ch == '\t' {
            indent += 4;
            rest_start = idx + 1;
        } else if ch == ' ' {
            indent += 1;
            rest_start = idx + 1;
        } else {
            break;
        }
    }

    let after_indent = &line[rest_start..];
    let after_marker = strip_list_marker(after_indent)?;
    let mut chars = after_marker.chars();
    let first_ws = chars.next()?;
    if !first_ws.is_whitespace() {
        return None;
    }
    let body = after_marker.trim_start();
    if body.is_empty() {
        return None;
    }
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    Some((indent, collapsed))
}

fn strip_list_marker(text: &str) -> Option<&str> {
    let mut chars = text.char_indices();
    let (_, first) = chars.next()?;
    if matches!(first, '-' | '*' | '•' | '+') {
        return Some(&text[first.len_utf8()..]);
    }
    if first.is_ascii_digit() {
        let after_digits = text.trim_start_matches(|c: char| c.is_ascii_digit());
        let digit_len = text.len() - after_digits.len();
        if (1..=2).contains(&digit_len) && after_digits.starts_with(['.', ')']) {
            return Some(&after_digits[1..]);
        }
        return None;
    }
    if first.is_ascii_alphabetic() {
        let rest = &text[1..];
        if rest.starts_with(['.', ')']) {
            return Some(&rest[1..]);
        }
    }
    None
}

fn inline_steps(instruction: &str) -> Vec<String> {
    let collapsed = instruction.split_whitespace().collect::<Vec<_>>().join(" ");
    let bytes = collapsed.as_bytes();
    let mut steps: Vec<(usize, usize)> = Vec::new();

    let mut idx = 0usize;
    while idx < bytes.len() {
        let at_boundary = idx == 0 || bytes[idx - 1] == b' ';
        if at_boundary && bytes[idx].is_ascii_digit() {
            let mut end_digits = idx + 1;
            while end_digits < bytes.len()
                && end_digits - idx < 2
                && bytes[end_digits].is_ascii_digit()
            {
                end_digits += 1;
            }
            if end_digits < bytes.len()
                && matches!(bytes[end_digits], b'.' | b')')
                && end_digits + 1 < bytes.len()
                && bytes[end_digits + 1] == b' '
                && let Ok(num) = collapsed[idx..end_digits].parse::<usize>()
                && num == steps.len() + 1
            {
                let mut content_start = end_digits + 2;
                while content_start < bytes.len() && bytes[content_start] == b' ' {
                    content_start += 1;
                }
                steps.push((idx, content_start));
                idx = content_start;
                continue;
            }
        }
        idx += 1;
    }

    if !(2..=MOST_PARTS).contains(&steps.len()) {
        return Vec::new();
    }

    steps
        .iter()
        .enumerate()
        .map(|(i, &(_, from))| {
            let to = steps.get(i + 1).map_or(collapsed.len(), |&(at, _)| at);
            shorten_part(collapsed[from..to].trim())
        })
        .collect()
}

fn shorten_part(text: &str) -> String {
    let count = text.chars().count();
    if count <= PART_SHOWN {
        text.to_string()
    } else {
        let prefix: String = text.chars().take(PART_SHOWN - 1).collect();
        format!("{prefix}…")
    }
}

fn contains_status_word(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| matches!(word, "done" | "blocked" | "skipped"))
}

fn parse_closed_part_number(line: &str) -> Option<usize> {
    let lower = line.to_ascii_lowercase();
    let mut rest = line;
    for prefix in ["part", "item", "step"] {
        if lower.starts_with(prefix) {
            let after = &line[prefix.len()..];
            if after.is_empty() || after.starts_with(|c: char| c.is_whitespace() || c == '#') {
                rest = after;
                break;
            }
        }
    }
    rest = rest.trim_start();
    if let Some(after_hash) = rest.strip_prefix('#') {
        rest = after_hash;
    }

    let digits: String = rest
        .chars()
        .take(2)
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    let after_digits = &rest[digits.len()..];
    if after_digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let after_ws = after_digits.trim_start();
    let has_delimiter = after_ws.starts_with(['.', ')', ':', '|', ']', '–', '—', '-']);
    let followed_by_status = !after_digits.is_empty()
        && after_digits.starts_with(char::is_whitespace)
        && starts_with_status_word(after_ws);

    if has_delimiter || followed_by_status {
        digits.parse::<usize>().ok()
    } else {
        None
    }
}

fn starts_with_status_word(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    for word in ["done", "blocked", "skipped"] {
        if let Some(after) = lower.strip_prefix(word)
            && after
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric())
        {
            return true;
        }
    }
    false
}

fn normalize_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = true;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn is_valid_base64_payload(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let compact: String = trimmed
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace())
        .collect();
    if compact.is_empty() {
        return false;
    }
    let eq_count = compact.chars().rev().take_while(|&c| c == '=').count();
    if eq_count > 2 {
        return false;
    }
    let body = &compact[..compact.len() - eq_count];
    body.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
}

fn transform_outside_fences<F>(text: &str, mut transform: F) -> String
where
    F: FnMut(&str) -> String,
{
    let mut out = String::with_capacity(text.len());
    let mut prose_buf = String::new();
    let mut fence_marker: Option<&str> = None;

    for chunk in text.split_inclusive('\n') {
        let line_no_nl = chunk.strip_suffix('\n').unwrap_or(chunk);
        if let Some(marker) = fence_marker {
            out.push_str(chunk);
            if line_no_nl.starts_with(marker) {
                fence_marker = None;
            }
            continue;
        }
        let detected = if line_no_nl.starts_with("```") {
            Some("```")
        } else if line_no_nl.starts_with("~~~") {
            Some("~~~")
        } else {
            None
        };
        if let Some(marker) = detected {
            if !prose_buf.is_empty() {
                out.push_str(&transform(&prose_buf));
                prose_buf.clear();
            }
            out.push_str(chunk);
            fence_marker = Some(marker);
        } else {
            prose_buf.push_str(chunk);
        }
    }

    if !prose_buf.is_empty() {
        out.push_str(&transform(&prose_buf));
    }
    out
}

fn rewrite_slack_mentions(
    text: &str,
    names: &HashMap<String, String>,
    preserve_markup: bool,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after_lt = &rest[lt + 1..];
        if let Some((consumed, replacement)) =
            try_parse_slack_mention(after_lt, names, preserve_markup)
        {
            out.push_str(&replacement);
            rest = &after_lt[consumed..];
        } else {
            out.push('<');
            rest = after_lt;
        }
    }
    out.push_str(rest);
    out
}

fn try_parse_slack_mention(
    after_lt: &str,
    names: &HashMap<String, String>,
    preserve_markup: bool,
) -> Option<(usize, String)> {
    let gt = after_lt.find('>')?;
    let inside = &after_lt[..gt];
    if inside.contains('\n') || inside.contains('<') {
        return None;
    }

    let (target, existing_label) = match inside.split_once('|') {
        Some((t, l)) => (t, Some(l)),
        None => (inside, None),
    };

    let mention_kind = parse_mention_target(target)?;
    let consumed = gt + 1;

    if preserve_markup {
        if existing_label.is_some_and(|l| !l.trim().is_empty()) {
            return Some((consumed, format!("<{inside}>")));
        }
        let Some(id) = mention_kind.lookup_id() else {
            return Some((consumed, format!("<{inside}>")));
        };
        let Some(raw_name) = names.get(id) else {
            return Some((consumed, format!("<{inside}>")));
        };
        let clean_name = sanitize_mention_label(raw_name);
        if clean_name.is_empty() {
            return Some((consumed, format!("<{inside}>")));
        }
        let formatted_label = if matches!(mention_kind, MentionTarget::Group(_)) {
            format!("@{}", clean_name.trim_start_matches('@'))
        } else {
            clean_name
        };
        return Some((consumed, format!("<{target}|{formatted_label}>")));
    }

    let rendered = match mention_kind {
        MentionTarget::User(id) => prefixed_label("@", names.get(id).map(String::as_str))
            .or_else(|| prefixed_label("@", existing_label))
            .unwrap_or_else(|| SLACK_FALLBACK_PERSON.to_string()),
        MentionTarget::Channel(id) => prefixed_label("#", existing_label)
            .or_else(|| prefixed_label("#", names.get(id).map(String::as_str)))
            .unwrap_or_else(|| SLACK_FALLBACK_CHANNEL.to_string()),
        MentionTarget::Group(id) => prefixed_label("@", existing_label)
            .or_else(|| prefixed_label("@", names.get(id).map(String::as_str)))
            .unwrap_or_else(|| SLACK_FALLBACK_GROUP.to_string()),
        MentionTarget::Broadcast(kind) => format!("@{kind}"),
    };
    Some((consumed, rendered))
}

enum MentionTarget<'a> {
    User(&'a str),
    Channel(&'a str),
    Group(&'a str),
    Broadcast(&'a str),
}

impl<'a> MentionTarget<'a> {
    fn lookup_id(&self) -> Option<&'a str> {
        match self {
            Self::User(id) | Self::Channel(id) | Self::Group(id) => Some(id),
            Self::Broadcast(_) => None,
        }
    }
}

fn parse_mention_target(target: &str) -> Option<MentionTarget<'_>> {
    if let Some(id) = target.strip_prefix('@')
        && is_slack_id(id, &['U', 'W'])
    {
        return Some(MentionTarget::User(id));
    }
    if let Some(id) = target.strip_prefix('#')
        && is_slack_id(id, &['C', 'G'])
    {
        return Some(MentionTarget::Channel(id));
    }
    if let Some(rest) = target.strip_prefix('!') {
        if let Some(id) = rest.strip_prefix("subteam^")
            && is_slack_id(id, &['S'])
        {
            return Some(MentionTarget::Group(id));
        }
        if matches!(rest, "here" | "channel" | "everyone") {
            return Some(MentionTarget::Broadcast(rest));
        }
    }
    None
}

fn is_slack_id(id: &str, prefixes: &[char]) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !prefixes.contains(&first) {
        return false;
    }
    let rest: Vec<char> = chars.collect();
    rest.len() >= 2
        && rest
            .iter()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
}

fn sanitize_mention_label(raw: &str) -> String {
    raw.trim()
        .chars()
        .map(|ch| {
            if matches!(ch, '|' | '>' | '\n' | '\r') {
                ' '
            } else {
                ch
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn prefixed_label(prefix: &str, raw: Option<&str>) -> Option<String> {
    let cleaned = sanitize_mention_label(raw?);
    let text = cleaned.trim_start_matches(['@', '#']).trim();
    if text.is_empty() {
        None
    } else {
        Some(format!("{prefix}{text}"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn frame_and_read_firing_round_trip_and_reject_normal_or_partial_messages() {
        let raw = "  Every 15 minutes, append status to Notion.  ";
        let framed = frame_firing(raw);
        assert_eq!(read_firing(&framed), Some(raw));
        assert_eq!(frame_firing(&framed), framed);

        let empty_framed = frame_firing("");
        assert_eq!(read_firing(&empty_framed), Some(""));

        assert_eq!(read_firing("Every 15 minutes, check Notion."), None);
        assert_eq!(read_firing(FIRING_FRAME[0]), None);
    }

    #[test]
    fn routine_parts_and_open_parts_handle_nested_inline_and_limit() {
        let nested = "1. Pull cycle from Linear\n   - Ignore archived\n2. Match against Notion\n3. Rank remaining tasks";
        let parts = routine_parts(nested);
        assert_eq!(
            parts,
            vec![
                "Pull cycle from Linear",
                "Match against Notion",
                "Rank remaining tasks"
            ]
        );

        let said = "✅ **1.** Done\nPart 2 - Blocked on API key";
        let open = open_parts(&parts, said);
        assert_eq!(
            open,
            vec![OpenPart {
                number: 3,
                text: "Rank remaining tasks".to_string()
            }]
        );

        let inline = "Steps: 1) read cycle v1.2 2) read page 3) rank";
        assert_eq!(
            routine_parts(inline),
            vec!["read cycle v1.2", "read page", "rank"]
        );

        let too_many = (1..=11)
            .map(|i| format!("{i}. item {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(routine_parts(&too_many).is_empty());

        let long_item = format!("1. {}\n2. short", "a".repeat(100));
        let shortened = routine_parts(&long_item);
        assert_eq!(shortened.len(), 2);
        assert!(shortened[0].ends_with('…'));
        assert_eq!(shortened[0].chars().count(), 80);
    }

    #[test]
    fn sanitize_attachment_mime_enforces_allowlist_and_placeholder_degradation() {
        assert_eq!(
            sanitize_attachment_mime("image", Some(" IMAGE/PNG "), Some("iVBORw0KGgo=")),
            SanitizedAttachmentPart::ImageDataUrl {
                url: "data:image/png;base64,iVBORw0KGgo=".to_string(),
                mime_type: "image/png".to_string(),
            }
        );

        assert_eq!(
            sanitize_attachment_mime("image", Some("text/html"), Some("PHNjcmlwdD4=")),
            SanitizedAttachmentPart::Text {
                text: "[image]".to_string()
            }
        );
        assert_eq!(
            sanitize_attachment_mime("image", Some("image/svg+xml"), Some("PHN2Zz4=")),
            SanitizedAttachmentPart::Text {
                text: "[image]".to_string()
            }
        );
        assert_eq!(
            sanitize_attachment_mime("image", Some("image/png\r\n"), Some("AAAA")),
            SanitizedAttachmentPart::Text {
                text: "[image]".to_string()
            }
        );
        assert_eq!(
            sanitize_attachment_mime("image", Some("image/jpeg"), Some("not valid base64!")),
            SanitizedAttachmentPart::Text {
                text: "[image]".to_string()
            }
        );
        assert_eq!(
            sanitize_attachment_mime("audio", None, None),
            SanitizedAttachmentPart::Text {
                text: "[audio]".to_string()
            }
        );
        assert_eq!(
            sanitize_attachment_mime("", None, None),
            SanitizedAttachmentPart::Text {
                text: "[unknown]".to_string()
            }
        );

        let parts = vec![
            json!({ "type": "text", "text": "첨부 확인" }),
            json!({
                "type": "image",
                "source": { "type": "data", "mimeType": "image/webp", "value": "UklGRg==" }
            }),
            json!({ "type": "pdf" }),
        ];
        assert_eq!(
            sanitize_user_content_parts(&parts),
            vec![
                SanitizedAttachmentPart::Text {
                    text: "첨부 확인".to_string()
                },
                SanitizedAttachmentPart::ImageDataUrl {
                    url: "data:image/webp;base64,UklGRg==".to_string(),
                    mime_type: "image/webp".to_string()
                },
                SanitizedAttachmentPart::Text {
                    text: "[pdf]".to_string()
                },
            ]
        );
    }

    #[test]
    fn label_slack_mentions_labels_prose_and_preserves_fences_and_broadcasts() {
        let mut names = HashMap::new();
        names.insert("U0E2EALEX0".to_string(), "Alex|Clarke>\n".to_string());
        names.insert("C0123CHAN".to_string(), "general".to_string());
        names.insert("S099GROUP".to_string(), "devs".to_string());

        let input = concat!(
            "Hi <@U0E2EALEX0> in <#C0123CHAN> and <!subteam^S099GROUP> <!here> <@U01ALREADY|Bob> <@U99UNKNOWN>\n",
            "```\n",
            "raw <@U0E2EALEX0> inside code\n",
            "```\n",
            "Back to <#C0123CHAN>"
        );
        let labeled = label_slack_mentions(input, &names);
        assert_eq!(
            labeled,
            concat!(
                "Hi <@U0E2EALEX0|Alex Clarke> in <#C0123CHAN|general> and <!subteam^S099GROUP|@devs> <!here> <@U01ALREADY|Bob> <@U99UNKNOWN>\n",
                "```\n",
                "raw <@U0E2EALEX0> inside code\n",
                "```\n",
                "Back to <#C0123CHAN|general>"
            )
        );

        let rendered = slack_mentions_as_names(
            "Ping <@U0E2EALEX0> <#C09NONE> <@U99NONE> <!here>\n~~~\n<@U0E2EALEX0>\n~~~",
            &names,
        );
        assert_eq!(
            rendered,
            "Ping @Alex Clarke a Slack channel @someone @here\n~~~\n<@U0E2EALEX0>\n~~~"
        );
    }
}
