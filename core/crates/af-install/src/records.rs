//! Strict readers of the install receipt (`kit-assets.json`) and the
//! write-ahead journal (`install.journal.json`) — packaging r1 §4.4·§5.1,
//! design §14.1·§32.6 (v2.10.4). Any unknown key, unsupported version or
//! malformed entry is damage; damage is never read as an empty record.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

pub fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn exact_keys(
    map: &Map<String, Value>,
    required: &[&str],
    optional: &[&str],
) -> Result<(), String> {
    for key in map.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err(format!("unknown key `{key}`"));
        }
    }
    for key in required {
        if !map.contains_key(*key) {
            return Err(format!("missing key `{key}`"));
        }
    }
    Ok(())
}

fn generation(map: &Map<String, Value>) -> Result<u64, String> {
    map.get("generation")
        .and_then(Value::as_u64)
        .filter(|g| *g >= 1)
        .ok_or_else(|| "`generation` is not a positive integer".to_owned())
}

fn digest_map(value: &Value, key: &str) -> Result<BTreeMap<String, String>, String> {
    let map = value
        .as_object()
        .ok_or_else(|| format!("`{key}` is not an object"))?;
    let mut out = BTreeMap::new();
    for (path, digest) in map {
        match digest.as_str() {
            Some(d) if is_digest(d) && !path.is_empty() => {
                out.insert(path.clone(), d.to_owned());
            }
            _ => return Err(format!("`{key}.{path}` is not a sha256 digest")),
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Receipt {
    pub generation: u64,
    pub files: BTreeMap<String, String>,
    /// User edits already reported (path → the edited digest), #157 "1회 알림".
    pub notified: BTreeMap<String, String>,
}

impl Receipt {
    pub fn parse(bytes: &[u8]) -> Result<Receipt, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
        let map = value.as_object().ok_or("not a JSON object")?;
        exact_keys(map, &["version", "generation", "files"], &["notified"])?;
        if map["version"].as_u64() != Some(1) {
            return Err(format!("unsupported version {}", map["version"]));
        }
        Ok(Receipt {
            generation: generation(map)?,
            files: digest_map(&map["files"], "files")?,
            notified: match map.get("notified") {
                Some(v) => digest_map(v, "notified")?,
                None => BTreeMap::new(),
            },
        })
    }

    pub fn to_value(&self) -> Value {
        json!({
            "version": 1,
            "generation": self.generation,
            "files": self.files,
            "notified": self.notified,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub path: String,
    pub old_digest: Option<String>,
    pub new_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journal {
    pub generation: u64,
    pub committed: bool,
    pub started: String,
    pub steps: Vec<Step>,
    /// `kind: "uninstall"` (§32.x feat/1b-uninstall-v1): the intent of an
    /// uninstall; absent = an install.
    pub uninstall: bool,
}

impl Journal {
    pub fn parse(bytes: &[u8]) -> Result<Journal, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
        let map = value.as_object().ok_or("not a JSON object")?;
        exact_keys(map, &["generation", "state", "started", "steps"], &["kind"])?;
        let uninstall = match map.get("kind").map(Value::as_str) {
            None => false,
            Some(Some("uninstall")) => true,
            Some(_) => return Err("`kind` is not uninstall".to_owned()),
        };
        let committed = match map["state"].as_str() {
            Some("committed") => true,
            Some("started") => false,
            _ => return Err("`state` is not started|committed".to_owned()),
        };
        let started = map["started"]
            .as_str()
            .ok_or("`started` is not a string")?
            .to_owned();
        let mut steps = Vec::new();
        for (i, step) in map["steps"]
            .as_array()
            .ok_or("`steps` is not an array")?
            .iter()
            .enumerate()
        {
            let s = step
                .as_object()
                .ok_or_else(|| format!("steps[{i}] is not an object"))?;
            exact_keys(s, &["path", "old_digest", "new_digest"], &[])
                .map_err(|e| format!("steps[{i}]: {e}"))?;
            let path = s["path"]
                .as_str()
                .filter(|p| !p.is_empty())
                .ok_or_else(|| format!("steps[{i}].path is not a path"))?;
            let old_digest = match &s["old_digest"] {
                Value::Null => None,
                Value::String(d) if is_digest(d) => Some(d.clone()),
                _ => return Err(format!("steps[{i}].old_digest is not a digest or null")),
            };
            let new_digest = s["new_digest"]
                .as_str()
                .filter(|d| is_digest(d))
                .ok_or_else(|| format!("steps[{i}].new_digest is not a digest"))?;
            steps.push(Step {
                path: path.to_owned(),
                old_digest,
                new_digest: new_digest.to_owned(),
            });
        }
        Ok(Journal {
            generation: generation(map)?,
            committed,
            started,
            steps,
            uninstall,
        })
    }

    pub fn to_value(&self) -> Value {
        let steps: Vec<Value> = self
            .steps
            .iter()
            .map(
                |s| json!({"path": s.path, "old_digest": s.old_digest, "new_digest": s.new_digest}),
            )
            .collect();
        let mut value = json!({
            "generation": self.generation,
            "state": if self.committed { "committed" } else { "started" },
            "started": self.started,
            "steps": steps,
        });
        if self.uninstall {
            value["kind"] = json!("uninstall");
        }
        value
    }

    /// The digests a resumed install accepts for `path` as its own: the
    /// state before and after the recorded intent.
    pub fn accepted(&self, path: &str) -> Vec<Option<String>> {
        let mut out = Vec::new();
        for step in self.steps.iter().filter(|s| s.path == path) {
            out.push(step.old_digest.clone());
            out.push(Some(step.new_digest.clone()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_rejects_unknown_versions_keys_and_bad_digests() {
        let ok = format!(
            r#"{{"version":1,"generation":2,"files":{{"a":"{}"}}}}"#,
            "a".repeat(64)
        );
        assert_eq!(Receipt::parse(ok.as_bytes()).unwrap().generation, 2);
        for bad in [
            r#"{"version":999,"generation":1,"files":{}}"#,
            r#"{"version":1,"generation":1,"files":{"a":5}}"#,
            r#"{"version":1,"generation":0,"files":{}}"#,
            r#"{"version":1,"generation":1,"files":{},"extra":1}"#,
            r#"{"version":1,"generation":1}"#,
        ] {
            assert!(Receipt::parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn journal_rejects_malformed_steps() {
        let d = "b".repeat(64);
        let ok = format!(
            r#"{{"generation":1,"state":"started","started":"t","steps":[{{"path":"p","old_digest":null,"new_digest":"{d}"}}]}}"#
        );
        let journal = Journal::parse(ok.as_bytes()).unwrap();
        assert_eq!(journal.accepted("p"), vec![None, Some(d.clone())]);
        assert!(!journal.uninstall);
        let uninstall = Journal::parse(
            br#"{"generation":2,"state":"started","started":"t","steps":[],"kind":"uninstall"}"#,
        )
        .unwrap();
        assert!(uninstall.uninstall);
        assert_eq!(
            Journal::parse(&serde_json::to_vec(&uninstall.to_value()).unwrap()).unwrap(),
            uninstall
        );
        for bad in [
            r#"{"generation":1,"state":"started","started":"t","steps":[{"path":"p"}]}"#.to_owned(),
            r#"{"generation":1,"state":"maybe","started":"t","steps":[]}"#.to_owned(),
            r#"{"generation":1,"state":"started","started":"t","steps":[],"kind":"install"}"#
                .to_owned(),
            format!(
                r#"{{"generation":1,"state":"started","started":"t","steps":[{{"path":"p","old_digest":7,"new_digest":"{d}"}}]}}"#
            ),
        ] {
            assert!(Journal::parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }
}
