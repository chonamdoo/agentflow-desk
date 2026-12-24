use crate::attribute::is_class_b_disabled_from_env;
use crate::metrics::EvalScore;
use crate::sha256_hex;
use af_protocol::review_outcomes::ProjectReviewOutcomes;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn now() -> Result<i64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64)
}

pub fn load(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub fn full(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|v| v.is_ascii_hexdigit())
}

pub fn current(out: &Path, project: &str) -> Result<Value> {
    let report = load(&out.join("latest.json"))?;
    let state = load(&out.join("status.json"))?;
    let age = now()?.saturating_sub(report["at"].as_i64().ok_or("Missing timestamp")?);
    if report["project"] != project
        || report["schema"] != "outer-loop/1"
        || state["state"] != "ok"
        || state["at"] != report["at"]
        || state["head"] != report["head"]
        || !(0..=36 * 3600).contains(&age)
    {
        return Err("No fresh project report".into());
    }
    Ok(report)
}

pub fn tool_view(out: &Path, project: &str, params: &Value) -> Result<Value> {
    let r = current(out, project)?;
    let mut view = json!({"at":r["at"],"head":r["head"],"stats":r["stats"],"feedback":r["feedback"],
                            "model_scores":scores(out,project)?,"review_score":r["review_score"],"needs_case":r["needs_case"],"links_checked":r["case_links"].as_object().map_or(0,|m|m.len())});
    if params["name"] == "review_candidates" {
        view["candidates"] = json!(
            r["candidates"]
                .as_array()
                .ok_or("Invalid report")?
                .iter()
                .take(10)
                .collect::<Vec<_>>()
        );
    }
    let typed: ProjectReviewOutcomes<EvalScore> = serde_json::from_value(view)?;
    if !full(&typed.head)
        || typed
            .candidates
            .iter()
            .flatten()
            .any(|c| !full(&c.origin) || !full(&c.fix) || c.days < 0.0)
    {
        return Err("Invalid review candidate or head".into());
    }
    if let Some(models) = &typed.model_scores {
        for entry in models.models.values() {
            if entry.provider.trim().is_empty()
                || entry.model.trim().is_empty()
                || entry.run.len() != 64
                || !entry.run.bytes().all(|b| b.is_ascii_hexdigit())
                || entry.at > 8_640_000_000_000
            {
                return Err("Invalid model result".into());
            }
            validate_score(&entry.score)?;
        }
    }
    if let Some(score) = &typed.review_score {
        validate_score(score)?;
    }
    Ok(serde_json::to_value(typed)?)
}

fn validate_score(score: &EvalScore) -> Result<()> {
    for metric in [
        &score.recall,
        &score.spot_recall,
        &score.clean_false_alarm_n3,
        &score.format_compliance,
    ] {
        let valid = match (metric.denominator, metric.ratio) {
            (0, None) => metric.numerator == 0,
            (n, Some(v)) if n > 0 => {
                metric.numerator <= n
                    && (0.0..=1.0).contains(&v)
                    && (metric.numerator as f64 / n as f64 - v).abs() < 1e-9
            }
            _ => false,
        };
        if !valid {
            return Err("Invalid score ratio".into());
        }
    }
    Ok(())
}

pub fn active(out: &Path, project: &str) -> Result<Option<Value>> {
    let path = out.join("active-set.json");
    if !path.exists() {
        return Ok(None);
    }
    let set = load(&path)?;
    if set["project"] != project
        || !set["seal"]
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        || !set["head"].as_str().is_some_and(full)
    {
        return Err("Invalid evaluation set".into());
    }
    if !out.join("cases.json").exists()
        || set["source"] != sha256_hex(&fs::read(out.join("cases.json"))?)
    {
        return Ok(None);
    }
    Ok(Some(set))
}

pub fn scores(out: &Path, project: &str) -> Result<Value> {
    let Some(set) = active(out, project)? else {
        return Ok(Value::Null);
    };
    let path = out
        .join("sets")
        .join(set["seal"].as_str().ok_or("Missing seal")?)
        .join("scores.json");
    if !path.exists() {
        return Ok(Value::Null);
    }
    let scores = load(&path)?;
    if scores["seal"] != set["seal"] || scores["project"] != project {
        return Err("Evaluation set mismatch".into());
    }
    Ok(scores)
}

pub fn read_project(root: &Path, base: &Path) -> Result<Option<Value>> {
    if is_class_b_disabled_from_env() {
        return Ok(None);
    }
    let root = match fs::canonicalize(root) {
        Ok(root) if root.is_dir() => root,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let project = sha256_hex(root.to_str().ok_or("Invalid path")?.as_bytes());
    let out = base.join(&project[..16]).join("results");
    let marker = out.join("project");
    if !marker.try_exists()? {
        return Ok(None);
    }
    if fs::read_to_string(marker)? != project {
        return Err("Project mismatch".into());
    }
    tool_view(&out, &project, &json!({"name":"review_candidates"})).map(Some)
}
