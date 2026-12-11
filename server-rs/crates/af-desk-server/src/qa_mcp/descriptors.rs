use crate::mcp_contract::{ToolAnnotations, envelope_output_schema};
use serde_json::{Value, json};

pub(super) const NAMES: [&str; 7] = [
    "qa_snapshot",
    "qa_logs",
    "qa_act",
    "qa_assert",
    "qa_record_start",
    "qa_record_stop",
    "qa_replay",
];

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

pub(super) fn descriptor(name: &str) -> Option<Value> {
    let text = json!({"type":"string"});
    let int = json!({"type":"integer"});
    let session = json!({"type":"string","minLength":36,"maxLength":36});
    let flag = json!({"type":"boolean"});
    let node = object(
        json!({"surface":{"type":"string","enum":["web","gpui","android","ios"]},
        "kind":text,"testId":text,"label":text,"placeholder":text,"text":text,"value":text,
        "focused":flag,"disabled":flag,"secure":flag,"selected":flag,"checked":{"type":["boolean","null"]},
        "container":{"type":["string","null"]},"bounds":{"type":["array","null"],"items":int,"minItems":4,"maxItems":4}}),
        &["surface", "kind"],
    );
    let nodes = json!({"type":"array","items":node,"maxItems":5000});
    let snapshot = object(
        json!({"snapshot":text,"nodeCount":int,"foldedCount":int}),
        &["snapshot", "nodeCount", "foldedCount"],
    );
    let empty = object(json!({}), &[]);
    let read = ToolAnnotations::read_only();
    let write = ToolAnnotations::local_write(false);
    let (description, input, output, annotations) = match name {
        "qa_record_start" => (
            "Record the configured live browser session. Supply nodes or dom_json to import a snapshot for offline authoring. repo_root checks target selectors against the desk feature map.",
            object(
                json!({"lease_id":text,"commit_sha":text,"nodes":nodes,"dom_json":text,"logs":text,"repo_root":text,"session_id":session}),
                &["lease_id", "commit_sha"],
            ),
            snapshot,
            write,
        ),
        "qa_snapshot" => (
            "Read the compact snapshot. Set a zero-based offset to expand up to 30 nodes. Actions use references on that page until the next snapshot. Omit offset to restore the compact view.",
            object(json!({"offset":{"type":"integer","minimum":0}}), &[]),
            snapshot,
            read,
        ),
        "qa_logs" => (
            "Read redacted recording log lines after a sequence number.",
            object(
                json!({"since":{"type":"integer","minimum":0},"filter":text,"max_lines":{"type":"integer","minimum":1,"maximum":5000}}),
                &[],
            ),
            object(
                json!({"lines":{"type":"array","items":object(json!({"seq":int,"text":text}), &["seq","text"])},"cursor":int,"more":flag,"dropped":int}),
                &["lines", "cursor", "more", "dropped"],
            ),
            read,
        ),
        "qa_act" => (
            "Apply an action to a snapshot reference and record its resulting anchors.",
            object(
                json!({"reference":text,"action":{"type":"string","enum":["tap","fill","select","press"]},"value":text}),
                &["reference", "action"],
            ),
            snapshot,
            ToolAnnotations {
                destructive_hint: true,
                ..write
            },
        ),
        "qa_assert" => (
            "Check and record that a reference exists or has the expected text.",
            object(
                json!({"reference":text,"expected_text":text}),
                &["reference"],
            ),
            object(json!({"matched":flag}), &["matched"]),
            write,
        ),
        "qa_record_stop" => (
            "Finish the recording. Save bundle_json verbatim as .e2e/cache/<cache_sha256>.json for strict replay.",
            empty,
            object(
                json!({"bundle_json":text,"cache_sha256":text}),
                &["bundle_json", "cache_sha256"],
            ),
            write,
        ),
        "qa_replay" => (
            "Compare the bundle to the supplied digest, lease and commit, then replay actions and assertions on the configured live browser session.",
            object(
                json!({"lease_id":text,"commit_sha":text,"cache_sha256":text,"bundle_json":text,"session_id":session}),
                &["lease_id", "commit_sha", "cache_sha256", "bundle_json"],
            ),
            object(json!({"operations":int}), &["operations"]),
            ToolAnnotations {
                destructive_hint: true,
                ..write
            },
        ),
        _ => return None,
    };
    Some(
        json!({"name":name,"description":description,"inputSchema":input,"outputSchema":envelope_output_schema(name,output),"annotations":annotations.to_json()}),
    )
}
