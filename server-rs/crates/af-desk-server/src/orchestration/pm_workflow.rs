use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::pm_mcp::{INVALID_PARAMS_CODE, PmStatusRow, PmToolError};
use crate::features::af_cli::cli::{FactoryStageOverrideParams, apply_factory_stage_overrides};
use crate::features::af_cli::cli_capabilities::AfCliCapabilityProbe;
use crate::features::af_cli::compositions;
use crate::features::af_cli::start_model::requested_start_model;
use crate::policy_shadow::extract_explicit_worker_model;

const ROW_KIND: &str = "workflow";
const PLAN_REFUSAL: &str = "`composition` is not supported in `plan_slices` yet: the approval card cannot show it. Omit it, or start one worker with `start_session`";
const NEEDS_MANAGED: &str = "this workflow splits its work and runs only as a managed run (`--managed`, Linux); a PM start does not use managed runs";
const KIT_TOO_OLD: &str = "this project's Agent Flow kit cannot run workflows made in the project (it needs `afdesk/5`); update the project engine in the start dialog first, or pick a built-in workflow";

#[derive(Debug, PartialEq, Eq)]
enum Usable {
    Ready,
    NeedsManaged,
    Invalid(String),
}

fn usable(item: &Value, kit_runs_custom: bool) -> Usable {
    if item["valid"] != true {
        return Usable::Invalid(
            item["errors"][0]["message"]
                .as_str()
                .unwrap_or("the workflow did not pass validation")
                .to_string(),
        );
    }
    let fans_out = item["nodes"]
        .as_array()
        .is_some_and(|nodes| nodes.iter().any(|node| node["kind"] == "fan_out"));
    if fans_out {
        Usable::NeedsManaged
    } else if item["source"] != "builtin" && !kit_runs_custom {
        Usable::Invalid(KIT_TOO_OLD.to_string())
    } else {
        Usable::Ready
    }
}

fn row(item: &Value, kit_runs_custom: bool) -> PmStatusRow {
    let text = |key: &str| item[key].as_str().unwrap_or("-");
    let (state, detail) = match usable(item, kit_runs_custom) {
        Usable::Ready => ("ready", text("summary").to_string()),
        Usable::NeedsManaged => ("needs_managed", NEEDS_MANAGED.to_string()),
        Usable::Invalid(reason) => ("invalid", reason),
    };
    PmStatusRow {
        id: text("selector").to_string(),
        kind: ROW_KIND.to_string(),
        state: state.to_string(),
        summary: format!("{} | {} | {detail}", text("label"), text("disposition")),
    }
}

fn invalid(message: String) -> PmToolError {
    PmToolError::new("composition_invalid", message)
}

pub(super) fn is_list_filter(filter: Option<&str>) -> bool {
    filter.is_some_and(|filter| filter.eq_ignore_ascii_case(ROW_KIND))
}

pub(super) async fn rows(
    data_dir: &Path,
    (project_id, root): &(String, PathBuf),
    only: Option<&str>,
) -> Result<Vec<PmStatusRow>, PmToolError> {
    let kit_runs_custom = compositions::supports_custom_workflows(data_dir, project_id, root);
    let (builtins, customs) = compositions::list_items(data_dir, root, false)
        .await
        .map_err(|(_, message)| invalid(message))?;
    Ok(builtins
        .iter()
        .chain(&customs)
        .map(|item| row(item, kit_runs_custom))
        .filter(|row| only.is_none_or(|id| row.id == id))
        .collect())
}

pub(super) async fn check(
    data_dir: &Path,
    (project_id, root): &(String, PathBuf),
    selector: &str,
    worker_provider: &str,
) -> Result<(), PmToolError> {
    let item = compositions::find_item(data_dir, root, selector)
        .await
        .map_err(|(_, message)| invalid(message))?
        .ok_or_else(|| {
            PmToolError::new(
                "composition_not_found",
                "this project has no such workflow; read the list with `get_project_status` and filter `workflow`",
            )
        })?;
    let kit_runs_custom = compositions::supports_custom_workflows(data_dir, project_id, root);
    match usable(&item, kit_runs_custom) {
        Usable::Ready => {}
        Usable::NeedsManaged => {
            return Err(PmToolError::new("composition_needs_managed", NEEDS_MANAGED));
        }
        Usable::Invalid(reason) => return Err(invalid(reason)),
    }
    with_step_models(data_dir, root, Some(selector), worker_provider, Vec::new())
        .await
        .map(|_| ())
}

pub(super) fn add_to_start_body(body: &mut Value, composition: Option<&str>) {
    if let (Some(map), Some(selector)) = (body.as_object_mut(), composition) {
        map.insert(
            "composition".to_string(),
            Value::String(selector.to_string()),
        );
    }
}

pub(super) async fn with_step_models(
    data_dir: &Path,
    root: &Path,
    composition: Option<&str>,
    worker_provider: &str,
    argv: Vec<String>,
) -> Result<Vec<String>, PmToolError> {
    if composition.is_none() {
        return Ok(argv);
    }
    let probe = AfCliCapabilityProbe::new(Some(data_dir.to_path_buf()));
    apply_factory_stage_overrides(
        FactoryStageOverrideParams {
            home_dir: data_dir,
            repo_path: root,
            state_root_override: None,
            isolation_active: false,
            probe: &probe,
            composition,
            provider: Some(worker_provider),
        },
        argv,
    )
    .await
    .map_err(|(code, message)| PmToolError::new(code, message))
}

pub(super) fn worker_model(body: &Value, argv: &[String]) -> Option<String> {
    requested_start_model(body).or_else(|| extract_explicit_worker_model(argv))
}

pub(super) fn refuse_in_plan(slice: &Map<String, Value>) -> Result<(), PmToolError> {
    if slice.contains_key("composition") {
        return Err(PmToolError::new(INVALID_PARAMS_CODE, PLAN_REFUSAL));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn every_built_in_workflow_is_ready_unless_its_graph_fans_out() {
        let root = std::env::temp_dir().join(format!("af-pm-workflow-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("root");
        let project = ("p1".to_string(), root.clone());
        let rows = rows(&root, &project, None).await.expect("rows");
        assert!(!rows.is_empty());
        for row in &rows {
            let item = compositions::find_item(&root, &root, &row.id)
                .await
                .expect("item")
                .expect("listed workflow is found by its selector");
            let fans_out = item["yaml"]
                .as_str()
                .is_some_and(|yaml| yaml.contains("kind: fan_out"));
            let state = if fans_out { "needs_managed" } else { "ready" };
            assert_eq!(row.state, state, "{}", row.id);
        }
        assert!(rows.iter().any(|row| row.state == "needs_managed"));
        assert!(rows.iter().any(|row| row.state == "ready"));
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_workflow_that_failed_validation_reports_its_reason() {
        let item = json!({"valid": false, "errors": [{"message": "no done step"}]});
        assert_eq!(
            usable(&item, true),
            Usable::Invalid("no done step".to_string())
        );
        assert_eq!(
            row(&json!({"selector": "x", "valid": false}), true).state,
            "invalid"
        );
    }

    #[test]
    fn an_old_kit_refuses_only_workflows_made_in_the_project() {
        let custom = json!({"source": "custom", "valid": true, "nodes": []});
        let builtin = json!({"source": "builtin", "valid": true, "nodes": []});
        assert_eq!(usable(&custom, true), Usable::Ready);
        assert_eq!(
            usable(&custom, false),
            Usable::Invalid(KIT_TOO_OLD.to_string())
        );
        assert_eq!(usable(&builtin, false), Usable::Ready);
    }

    #[test]
    fn a_step_model_is_not_read_as_the_worker_model() {
        let argv = [
            "start",
            "--model",
            "plan=claude:claude-opus-5-5",
            "--model",
            "worker=claude-sonnet-4-5",
        ]
        .map(String::from);
        let body = json!({"model": "claude-sonnet-4-5"});
        assert_eq!(
            worker_model(&body, &argv).as_deref(),
            Some("claude-sonnet-4-5")
        );
        assert_eq!(
            worker_model(&json!({}), &argv[3..]).as_deref(),
            Some("claude-sonnet-4-5")
        );
    }

    #[test]
    fn start_body_changes_only_when_a_workflow_is_chosen() {
        let before = json!({"provider": "claude", "task": "t"});
        let mut body = before.clone();
        add_to_start_body(&mut body, None);
        assert_eq!(body.to_string(), before.to_string());
        add_to_start_body(&mut body, Some("bugfix"));
        assert_eq!(body["composition"], "bugfix");
    }
}
