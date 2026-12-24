use super::{CONTRACT_REVISION, MANIFEST_SCHEMA};
use serde_json::{Value, json};

pub(crate) fn synthetic_manifest(deployment: &str) -> Value {
    let app = json!({
        "version": "1.2.3",
        "commit": "a".repeat(40),
        "contractRevision": CONTRACT_REVISION,
        "result": "passed",
        "evidenceSha256": "b".repeat(64),
    });
    json!({
        "schema": MANIFEST_SCHEMA,
        "release": {
            "deploymentId": deployment,
            "deploymentRevision": 1,
            "implementation": {
                "issue1748": "c".repeat(40),
                "issue1749": "d".repeat(40),
                "issue1750": "e".repeat(40),
            },
            "apps": {"web": app, "mac": app, "android": app, "ios": app},
        },
    })
}
