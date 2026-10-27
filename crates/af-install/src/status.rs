//! `af status` — read-only report of the installation and the runs
//! (design §6 `status`: no writes, no observation facts; packaging r1 §4.2:
//! it also runs from the origin when the installation is missing or
//! damaged, reading only the runtime root).
//!
//! The run projection of the start PR (claims, bindings, `next_command`)
//! extends this report; this stage reports the install state, the state
//! root judgement and each run's ledger Decision.

use std::path::Path;

use serde_json::{Value, json};

use crate::kitjson::{Installed, Layout};
use crate::{active, kitjson, launcher, state_root, target};

pub fn report(cwd: &Path, env: &state_root::Env) -> Result<Value, String> {
    let location = af_git::locate(cwd).map_err(|e| e.to_string())?;
    let common = location.common;
    let leader = target::leader_of(&common)
        .ok_or_else(|| format!("{}: unsupported repository layout", common.display()))?;
    let layout = Layout::new(&leader, &common);
    let (install, invocation) = match kitjson::read(&layout) {
        Installed::Missing => (json!({"state": "missing"}), "origin"),
        Installed::Damaged(detail) => (json!({"state": "damaged", "detail": detail}), "origin"),
        Installed::Present(record) => {
            let binary = match launcher::verify_binary(&record) {
                Ok(_) => "verified",
                Err(_) if !record.binary_path().exists() => "missing",
                Err(_) => "mismatch",
            };
            let journal = crate::install::read_journal(&layout);
            let pending = match &journal {
                Ok(Some(j)) => j.get("state").and_then(Value::as_str) != Some("committed"),
                Ok(None) => false,
                Err(_) => true,
            };
            let mut body = json!({
                "state": if pending { "recovery_pending" } else { "installed" },
                "generation": record.generation(),
                "version": record.version(),
                "binary": binary,
            });
            if pending && let Ok(Some(j)) = &journal {
                body["pending_generation"] = j.get("generation").cloned().unwrap_or(Value::Null);
            }
            let invocation = if launcher::running_installed(&record) {
                "installed"
            } else {
                "origin"
            };
            (body, invocation)
        }
    };
    let state = match state_root::state_root(env) {
        Ok(path) => json!({"path": path.to_string_lossy()}),
        Err(error) => json!({"error": error}),
    };
    let runs: Vec<Value> = active::runs(&leader, &layout.runtime())
        .map_err(|e| format!("cannot read runs: {e}"))?
        .into_iter()
        .map(|r| {
            json!({
                "run": r.run,
                "active": r.active(),
                "claim": r.claim,
                "stale_claim": r.stale_claim(),
                "tail": r.tail,
                "decision": r.decision.map(|d| serde_json::to_value(d).expect("Decision serialises")),
            })
        })
        .collect();
    Ok(json!({
        "root": {"leader": leader.to_string_lossy(), "common_dir": common.to_string_lossy()},
        "install": install,
        "invocation": invocation,
        "state_root": state,
        "runs": runs,
    }))
}
