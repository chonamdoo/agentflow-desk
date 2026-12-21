use std::collections::HashSet;

use af_desk_db::{AutomationRecord, DbError};
use af_redact::{crc32, encode_base64, is_sensitive_json_key, redact_sensitive_text_untruncated};
use serde_json::{Value, json};

use super::{
    MAX_IMPORT_FILE_CHARS, MAX_IMPORT_FILES, MAX_IMPORT_ZIP_BYTES, bad_db, jstr,
    normalize_action_for_contract, normalize_trigger_for_contract, parse_markdown_automation_item,
    parse_yaml_scalar, slugify,
};

fn scrub(text: &str, token: &str) -> String {
    if token.is_empty() {
        redact_sensitive_text_untruncated(text)
    } else {
        redact_sensitive_text_untruncated(&text.replace(token, "[REDACTED]"))
    }
}

fn scrub_template(text: &str, token: &str) -> String {
    if !text.contains("{{") {
        return scrub(text, token);
    }
    let variables = [
        "{{project.name}}",
        "{{date}}",
        "{{time}}",
        "{{issue.number}}",
        "{{issue.title}}",
        "{{issue.url}}",
        "{{issue.author}}",
        "{{issue.labels}}",
        "{{issue.body}}",
        "{{comment.author}}",
        "{{comment.body}}",
        "{{comment.url}}",
        "{{pr.number}}",
        "{{pr.title}}",
        "{{pr.url}}",
        "{{pr.branch}}",
        "{{pr.base}}",
        "{{pr.failedChecks}}",
        "{{pr.reviewers}}",
        "{{session.id}}",
        "{{session.purpose}}",
        "{{session.workKey}}",
        "{{session.summary}}",
        "{{session.outcome}}",
    ];
    let mut safe = if token.is_empty() {
        text.to_owned()
    } else {
        text.replace(token, "REDACTED")
    };
    let mut marker = "AFPLACEHOLDER".to_owned();
    while safe.contains(&marker) {
        marker.push('X');
    }
    let mut restored = Vec::new();
    for (i, variable) in variables.into_iter().enumerate() {
        if safe.contains(variable) {
            let tag = format!("{marker}{i}END");
            safe = safe.replace(variable, &tag);
            restored.push((tag, variable));
        }
    }
    safe = scrub(&safe, token);
    for (tag, variable) in restored {
        safe = safe.replace(&tag, variable);
    }
    safe
}

fn fields(source: &Value, keys: &[&str], token: &str) -> Value {
    let mut out = json!({});
    for &key in keys {
        let Some(value) = source.get(key) else {
            continue;
        };
        if is_sensitive_json_key(key) {
            continue;
        }
        out[key] = match value {
            Value::String(s) => Value::String(scrub(s, token)),
            Value::Object(_) if key == "quietHours" => {
                fields(value, &["start", "end", "timezone"], token)
            }
            Value::Object(_) if key == "labels" => fields(
                value,
                &["ready", "needs_info", "unsafe", "out_of_scope", "duplicate"],
                token,
            ),
            Value::Object(_) => continue,
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| Value::String(scrub(s, token)))
                    .collect(),
            ),
            other => other.clone(),
        };
    }
    out
}

fn scalar(text: &str) -> String {
    if text.starts_with(char::is_alphanumeric)
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.' | '/' | '*'))
        && !matches!(
            text.to_ascii_lowercase().as_str(),
            "yes" | "no" | "on" | "off" | "true" | "false" | "null"
        )
        && parse_yaml_scalar(text).as_str() == Some(text)
    {
        text.to_owned()
    } else {
        Value::String(text.to_owned()).to_string()
    }
}

fn document(auto: &AutomationRecord, token: &str) -> Result<(String, String), DbError> {
    let name = scrub_template(&auto.name, token);
    let mut stem = slugify(&name);
    stem.truncate(stem.floor_char_boundary(180));
    let mut lines = vec!["---".to_owned(), format!("name: {}", scalar(&name))];
    if let Some(description) = &auto.description {
        lines.push(format!(
            "description: {}",
            scalar(&scrub_template(description, token))
        ));
    }
    let trigger = normalize_trigger_for_contract(&auto.trigger);
    lines.push("trigger:".to_owned());
    for key in ["type", "expression", "timezone", "event"] {
        if let Some(s) = jstr(&trigger, key) {
            lines.push(format!("  {key}: {}", scalar(&scrub_template(s, token))));
        }
    }
    if let Some(filter) = trigger.get("filter") {
        lines.push(format!(
            "  filter: {}",
            fields(filter, &["labels", "branches", "authors"], token)
        ));
    }
    let action = normalize_action_for_contract(&auto.action, &auto.name);
    let kind = jstr(&action, "type").unwrap_or("start_session");
    lines.push(format!("action: {kind}"));
    for key in ["title", "provider", "model", "effort", "autonomy"] {
        if let Some(s) = jstr(&action, key) {
            lines.push(format!("{key}: {}", scalar(&scrub_template(s, token))));
        }
    }
    if let Some(policy) = action.get("policy") {
        lines.push(format!(
            "policy: {}",
            fields(
                policy,
                &[
                    "labels",
                    "comment",
                    "closeRejected",
                    "autoStart",
                    "provider",
                    "model",
                    "autonomy"
                ],
                token
            )
        ));
    }
    let guards = fields(
        &auto.guards,
        &[
            "overlapPolicy",
            "maxConcurrent",
            "maxPerDay",
            "quietHours",
            "catchUpMissed",
        ],
        token,
    );
    lines.push(format!("guards: {guards}"));
    lines.push("---".to_owned());
    let key = match kind {
        "message_pm" => "message",
        "triage" => "instructions",
        _ => "prompt",
    };
    lines.push(scrub_template(
        jstr(&action, key).unwrap_or_default(),
        token,
    ));
    lines.push(String::new());
    let markdown = lines.join("\n");
    if markdown.len() > MAX_IMPORT_FILE_CHARS {
        return Err(bad_db(
            "invalid_request",
            "Export exceeds 128 KB file limit",
        ));
    }
    if !parse_markdown_automation_item(&format!("{stem}.md"), &markdown)["error"].is_null() {
        return Err(bad_db(
            "invalid_request",
            "Automation cannot be imported from Markdown",
        ));
    }
    Ok((stem, markdown))
}

pub(crate) fn export_one(auto: &AutomationRecord, token: &str) -> Result<Value, DbError> {
    let (stem, markdown) = document(auto, token)?;
    Ok(json!({"fileName": format!("{stem}.md"), "markdown": markdown}))
}

fn add_stored_entry(zip: &mut Vec<u8>, directory: &mut Vec<u8>, name: &str, content: &[u8]) {
    let offset = zip.len() as u32;
    let mut header = Vec::with_capacity(26);
    for field in [20u16, 0, 0, 0, 0x21] {
        header.extend_from_slice(&field.to_le_bytes());
    }
    let size = content.len() as u32;
    for field in [crc32(content), size, size] {
        header.extend_from_slice(&field.to_le_bytes());
    }
    header.extend_from_slice(&(name.len() as u16).to_le_bytes());
    header.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(b"PK\x03\x04");
    zip.extend_from_slice(&header);
    zip.extend_from_slice(name.as_bytes());
    zip.extend_from_slice(content);
    directory.extend_from_slice(b"PK\x01\x02");
    directory.extend_from_slice(&20u16.to_le_bytes());
    directory.extend_from_slice(&header);
    directory.extend_from_slice(&[0; 10]);
    directory.extend_from_slice(&offset.to_le_bytes());
    directory.extend_from_slice(name.as_bytes());
}

pub(crate) fn export_all(list: &[AutomationRecord], token: &str) -> Result<Value, DbError> {
    let mut skipped = Vec::new();
    let mut included = 0u16;
    let mut names = HashSet::new();
    let mut zip = Vec::new();
    let mut directory = Vec::new();
    for auto in list {
        let skip = |reason: &str| json!({"name": scrub_template(&auto.name,token).chars().take(120).collect::<String>(), "reason":reason});
        if usize::from(included) >= MAX_IMPORT_FILES {
            skipped.push(skip("50 file limit"));
            continue;
        }
        let Ok((stem, markdown)) = document(auto, token) else {
            skipped.push(skip("Invalid or larger than 128 KB"));
            continue;
        };
        let mut name = format!("{stem}.md");
        let mut n = 1;
        while !names.insert(name.clone()) {
            n += 1;
            name = format!("{stem}-{n}.md");
        }
        let original = (zip.len(), directory.len());
        add_stored_entry(&mut zip, &mut directory, &name, markdown.as_bytes());
        if zip.len() + directory.len() + 22 > MAX_IMPORT_ZIP_BYTES {
            zip.truncate(original.0);
            directory.truncate(original.1);
            names.remove(&name);
            skipped.push(skip("1 MB ZIP limit"));
            continue;
        }
        included += 1;
    }
    let offset = zip.len() as u32;
    let count = included;
    zip.extend_from_slice(&directory);
    zip.extend_from_slice(b"PK\x05\x06");
    zip.extend_from_slice(&[0; 4]);
    zip.extend_from_slice(&count.to_le_bytes());
    zip.extend_from_slice(&count.to_le_bytes());
    zip.extend_from_slice(&(directory.len() as u32).to_le_bytes());
    zip.extend_from_slice(&offset.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    Ok(
        json!({"fileName": "agentflow-automations.zip", "count": count, "skipped": skipped, "zipBase64": encode_base64(&zip)}),
    )
}
