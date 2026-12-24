use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::pm_mcp::{PmPlanSlice, PmStatusRow, PmToolError};
use crate::features::af_cli::cli::{FactoryStageOverrideParams, apply_factory_stage_overrides};
use crate::features::af_cli::cli_capabilities::AfCliCapabilityProbe;
use crate::features::af_cli::compositions;

const ROW_KIND: &str = "workflow";
const CHANGED: &str = "this workflow was changed or removed after the plan was made; choose it again before approval, or ask the PM for a new plan";
const CHANGED_AFTER_APPROVAL: &str = "the workflow of this approved change was changed or removed, so it was not started; restore the file and retry, or to use the changed workflow: with two or more changes to redo the PM makes a new plan and the person approves it, and with one the person asks the PM again and the PM starts it with `start_session`";
const NOT_SHOWN: &str = "이 화면이 계획에 든 작업 흐름을 보여 주지 못해 승인하지 않았습니다. 화면을 새로고침하거나 앱을 업데이트한 뒤 다시 승인해 주세요.";
const NEEDS_MANAGED: &str = "this workflow splits its work and runs only as a managed run (`--managed`, Linux); a PM start does not use managed runs";
const KIT_TOO_OLD: &str = "this project's Agent Flow kit cannot run workflows made in the project (it needs `afdesk/5`); update the project engine in the start dialog first, or pick a built-in workflow";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanComposition {
    pub selector: String,
    pub label: String,
    pub disposition: Option<String>,
    pub sha256: String,
}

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

async fn find(data_dir: &Path, root: &Path, selector: &str) -> Result<Option<Value>, PmToolError> {
    compositions::find_item(data_dir, root, selector)
        .await
        .map_err(|(_, message)| invalid(message))
}

async fn check_item(
    data_dir: &Path,
    (project_id, root): &(String, PathBuf),
    item: &Value,
    selector: &str,
    worker_provider: &str,
) -> Result<(), PmToolError> {
    let kit_runs_custom = compositions::supports_custom_workflows(data_dir, project_id, root);
    match usable(item, kit_runs_custom) {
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

pub(super) async fn check(
    data_dir: &Path,
    project: &(String, PathBuf),
    selector: &str,
    worker_provider: &str,
) -> Result<PlanComposition, PmToolError> {
    let item = find(data_dir, &project.1, selector).await?.ok_or_else(|| {
        PmToolError::new(
            "composition_not_found",
            "this project has no such workflow; read the list with `get_project_status` and filter `workflow`",
        )
    })?;
    check_item(data_dir, project, &item, selector, worker_provider).await?;
    let text = |key: &str| item[key].as_str().map(ToString::to_string);
    let Some(sha256) = text("sha256") else {
        return Err(invalid("the workflow file could not be read".to_string()));
    };
    Ok(PlanComposition {
        selector: selector.to_string(),
        label: text("label").unwrap_or_else(|| selector.to_string()),
        disposition: text("disposition"),
        sha256,
    })
}

pub(super) async fn confirm_unchanged(
    data_dir: &Path,
    project: &(String, PathBuf),
    planned: &PlanComposition,
    worker_provider: &str,
) -> Result<(), PmToolError> {
    let item = find(data_dir, &project.1, &planned.selector)
        .await?
        .filter(|item| item["sha256"] == planned.sha256.as_str())
        .ok_or_else(|| PmToolError::new("composition_changed", CHANGED))?;
    check_item(data_dir, project, &item, &planned.selector, worker_provider).await
}

pub(super) fn without_checks(slice_ref: &str) -> String {
    format!(
        "slice `{slice_ref}` takes no `composition`: without checks it has no `af` run and is done in a work session, so a workflow cannot be used; remove `composition` from it"
    )
}

pub(super) fn after_approval(error: PmToolError) -> PmToolError {
    if error.code == "composition_changed" {
        PmToolError::new(error.code, CHANGED_AFTER_APPROVAL)
    } else {
        error
    }
}

pub(super) fn require_shown(slices: &[PmPlanSlice], shown: bool) -> Result<(), PmToolError> {
    if shown || slices.iter().all(|slice| slice.composition.is_none()) {
        return Ok(());
    }
    Err(PmToolError::new("composition_not_shown", NOT_SHOWN))
}

pub(super) fn add_to_plan(mut stored: Vec<Value>, slices: &[PmPlanSlice]) -> Vec<Value> {
    for (value, slice) in stored.iter_mut().zip(slices) {
        if let (Some(map), Some(composition)) = (value.as_object_mut(), &slice.composition) {
            map.insert("composition".to_string(), json!(composition));
        }
    }
    stored
}

pub(crate) fn sent_choice<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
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

#[cfg(test)]
mod tests {
    use std::fs;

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
    fn start_body_changes_only_when_a_workflow_is_chosen() {
        let before = json!({"provider": "claude", "task": "t"});
        let mut body = before.clone();
        add_to_start_body(&mut body, None);
        assert_eq!(body.to_string(), before.to_string());
        add_to_start_body(&mut body, Some("bugfix"));
        assert_eq!(body["composition"], "bugfix");
    }
}
