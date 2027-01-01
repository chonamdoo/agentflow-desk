use std::path::Path;

use serde_json::Value;

use crate::parse::Verdict;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructuredSeverity {
    Blocker,
    Major,
    Minor,
    Nit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructuredFinding {
    pub severity: StructuredSeverity,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub spec_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructuredReviewVerdict {
    pub schema: u64,
    pub declared_verdict: Verdict,
    pub effective_verdict: Verdict,
    pub contradiction_overridden: bool,
    pub findings: Vec<StructuredFinding>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaViolation {
    pub path: String,
    pub message: String,
}

impl SchemaViolation {
    fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

fn is_safe_rel_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\0') || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    Path::new(path)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
}

pub fn validate_review_verdict_json(
    bytes: &[u8],
) -> Result<StructuredReviewVerdict, SchemaViolation> {
    let text = core::str::from_utf8(bytes)
        .map_err(|_| SchemaViolation::new("$", "output is not valid UTF-8"))?;
    if text.contains('\0') {
        return Err(SchemaViolation::new("$", "output contains NUL byte"));
    }
    let root: Value = serde_json::from_str(text)
        .map_err(|e| SchemaViolation::new("$", format!("invalid JSON: {e}")))?;
    let obj = root
        .as_object()
        .ok_or_else(|| SchemaViolation::new("$", "top-level value must be a JSON object"))?;

    for key in obj.keys() {
        if !matches!(key.as_str(), "schema" | "verdict" | "findings") {
            return Err(SchemaViolation::new(
                format!("$.{key}"),
                "unknown top-level property",
            ));
        }
    }

    let schema = obj
        .get("schema")
        .and_then(Value::as_u64)
        .filter(|&v| v == 1)
        .ok_or_else(|| SchemaViolation::new("$.schema", "must be integer 1"))?;

    let verdict_str = obj
        .get("verdict")
        .and_then(Value::as_str)
        .ok_or_else(|| SchemaViolation::new("$.verdict", "must be a string"))?;
    let declared_verdict = match verdict_str {
        "approve" => Verdict::Approve,
        "request_changes" => Verdict::RequestChanges,
        _ => {
            return Err(SchemaViolation::new(
                "$.verdict",
                "must be `approve` or `request_changes`",
            ));
        }
    };

    let raw_findings = obj
        .get("findings")
        .and_then(Value::as_array)
        .ok_or_else(|| SchemaViolation::new("$.findings", "must be an array"))?;

    let mut findings = Vec::with_capacity(raw_findings.len());
    for (idx, item) in raw_findings.iter().enumerate() {
        let base = format!("$.findings[{idx}]");
        let fobj = item
            .as_object()
            .ok_or_else(|| SchemaViolation::new(&base, "finding must be a JSON object"))?;
        for key in fobj.keys() {
            if !matches!(
                key.as_str(),
                "severity" | "path" | "line" | "spec_id" | "message"
            ) {
                return Err(SchemaViolation::new(
                    format!("{base}.{key}"),
                    "unknown finding property",
                ));
            }
        }
        let sev_str = fobj
            .get("severity")
            .and_then(Value::as_str)
            .ok_or_else(|| SchemaViolation::new(format!("{base}.severity"), "must be a string"))?;
        let severity = match sev_str {
            "blocker" => StructuredSeverity::Blocker,
            "major" => StructuredSeverity::Major,
            "minor" => StructuredSeverity::Minor,
            "nit" => StructuredSeverity::Nit,
            _ => {
                return Err(SchemaViolation::new(
                    format!("{base}.severity"),
                    "must be blocker, major, minor, or nit",
                ));
            }
        };
        let path = match fobj.get("path") {
            None => None,
            Some(v) => {
                let s = v.as_str().ok_or_else(|| {
                    SchemaViolation::new(format!("{base}.path"), "must be a string")
                })?;
                if s.chars().count() > 512 || !is_safe_rel_path(s) {
                    return Err(SchemaViolation::new(
                        format!("{base}.path"),
                        "must be a safe relative path <= 512 chars",
                    ));
                }
                Some(s.to_owned())
            }
        };
        let line = match fobj.get("line") {
            None => None,
            Some(v) => {
                let n = v.as_u64().filter(|&n| n >= 1).ok_or_else(|| {
                    SchemaViolation::new(format!("{base}.line"), "must be integer >= 1")
                })?;
                Some(n)
            }
        };
        let spec_id = match fobj.get("spec_id") {
            None => None,
            Some(v) => {
                let s = v.as_str().ok_or_else(|| {
                    SchemaViolation::new(format!("{base}.spec_id"), "must be a string")
                })?;
                if s.is_empty() || s.chars().count() > 64 {
                    return Err(SchemaViolation::new(
                        format!("{base}.spec_id"),
                        "must be 1..=64 chars",
                    ));
                }
                Some(s.to_owned())
            }
        };
        let message = fobj
            .get("message")
            .and_then(Value::as_str)
            .ok_or_else(|| SchemaViolation::new(format!("{base}.message"), "must be a string"))?;
        let msg_len = message.chars().count();
        if msg_len == 0 || msg_len > 2000 {
            return Err(SchemaViolation::new(
                format!("{base}.message"),
                "must be 1..=2000 chars",
            ));
        }
        findings.push(StructuredFinding {
            severity,
            path,
            line,
            spec_id,
            message: message.to_owned(),
        });
    }

    let has_blocker = findings
        .iter()
        .any(|f| f.severity == StructuredSeverity::Blocker);
    let contradiction_overridden = declared_verdict == Verdict::Approve && has_blocker;
    let effective_verdict = if contradiction_overridden {
        Verdict::RequestChanges
    } else {
        declared_verdict
    };

    Ok(StructuredReviewVerdict {
        schema,
        declared_verdict,
        effective_verdict,
        contradiction_overridden,
        findings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_structured_review_verdict_and_blocker_contradiction_gate() {
        let ok = br#"{"schema":1,"verdict":"approve","findings":[{"severity":"nit","path":"src/lib.rs","line":4,"spec_id":"S1","message":"minor style"}]}"#;
        let parsed = validate_review_verdict_json(ok).expect("valid");
        assert_eq!(parsed.declared_verdict, Verdict::Approve);
        assert_eq!(parsed.effective_verdict, Verdict::Approve);
        assert!(!parsed.contradiction_overridden);
        assert_eq!(parsed.findings.len(), 1);

        let contra = br#"{"schema":1,"verdict":"approve","findings":[{"severity":"blocker","path":"src/auth.rs","line":12,"message":"missing auth check"}]}"#;
        let overridden = validate_review_verdict_json(contra).expect("valid json");
        assert_eq!(overridden.declared_verdict, Verdict::Approve);
        assert_eq!(overridden.effective_verdict, Verdict::RequestChanges);
        assert!(overridden.contradiction_overridden);
    }

    #[test]
    fn schema_validator_rejects_unknown_keys_bad_types_and_unsafe_paths() {
        for bad in [
            &b"not json"[..],
            br#"{"schema":2,"verdict":"approve","findings":[]}"#,
            br#"{"schema":1,"verdict":"approved","findings":[]}"#,
            br#"{"schema":1,"verdict":"approve","findings":[],"extra":1}"#,
            br#"{"schema":1,"verdict":"approve","findings":[{"severity":"critical","message":"x"}]}"#,
            br#"{"schema":1,"verdict":"approve","findings":[{"severity":"minor","message":"x","extra":true}]}"#,
            br#"{"schema":1,"verdict":"approve","findings":[{"severity":"minor","line":0,"message":"x"}]}"#,
            br#"{"schema":1,"verdict":"approve","findings":[{"severity":"minor","path":"../etc/passwd","message":"x"}]}"#,
            br#"{"schema":1,"verdict":"approve","findings":[{"severity":"minor","message":""}]}"#,
        ] {
            assert!(
                validate_review_verdict_json(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }

        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/schemas/review-verdict.schema.json");
        let schema_doc: Value =
            serde_json::from_str(&std::fs::read_to_string(schema_path).unwrap()).unwrap();
        assert_eq!(schema_doc["properties"]["schema"]["const"], 1);
        assert_eq!(schema_doc["additionalProperties"], false);
    }
}
