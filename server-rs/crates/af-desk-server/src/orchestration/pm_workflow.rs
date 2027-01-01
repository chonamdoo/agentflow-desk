use std::path::{Path, PathBuf};

use af_desk_db::RefusalReach;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::pm_mcp::{PmPlanSlice, PmStatusRow, PmToolError};
use crate::features::af_cli::cli::{FactoryStageOverrideParams, apply_factory_stage_overrides};
use crate::features::af_cli::cli_capabilities::AfCliCapabilityProbe;
use crate::features::af_cli::compositions;
use crate::features::af_cli::team_pin::TeamCompositionPin;

pub const CHECK_UNAVAILABLE: &str = "workflow_check_unavailable";
const ROW_KIND: &str = "workflow";
const READY: &str = "ready";
const CHANGED: &str = "this workflow was changed or removed after the plan was made; choose it again before approval, or ask the PM for a new plan";
const CHANGED_AFTER_APPROVAL: &str = "the workflow of this approved change was changed or removed, so it was not started; restore the file and retry, or to use the changed workflow the PM makes a new plan and the person approves it";
const NOT_SHOWN: &str = "이 화면이 계획에 든 작업 흐름을 보여 주지 못해 승인하지 않았습니다. 화면을 새로고침하거나 앱을 업데이트한 뒤 다시 승인해 주세요.";
const NEEDS_MANAGED: &str = "this workflow splits its work and runs only as a managed run (`--managed`, Linux); a PM start does not use managed runs";
const KIT_TOO_OLD: &str = "this project's Nara kit cannot run workflows made in the project (it needs `afdesk/5`); update the project engine in the start dialog first, or pick a built-in workflow";
const KIT_TOO_OLD_REPORT: &str = "this project's Nara kit cannot run report workflows made in the project (it needs `afdesk/12`); update the project engine in the start dialog first, or pick a built-in workflow";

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
    BlockedByTeamPin(String),
    Invalid(String),
}

fn usable(
    item: &Value,
    kit_support: compositions::CustomWorkflowSupport,
    team_pin: &TeamCompositionPin,
) -> Usable {
    if item["valid"] != true {
        return Usable::Invalid(
            item["errors"][0]["message"]
                .as_str()
                .unwrap_or("the workflow did not pass validation")
                .to_string(),
        );
    }
    if let Some(conflict) = team_pin.check_item(item, compositions::builtin_pin_catalog()) {
        return Usable::BlockedByTeamPin(conflict.message);
    }
    let fans_out = item["nodes"]
        .as_array()
        .is_some_and(|nodes| nodes.iter().any(|node| node["kind"] == "fan_out"));
    if fans_out {
        Usable::NeedsManaged
    } else if item["source"] != "builtin" {
        if item["disposition"] == "report" {
            if !kit_support.report {
                Usable::Invalid(KIT_TOO_OLD_REPORT.to_string())
            } else {
                Usable::Ready
            }
        } else if !kit_support.pr {
            Usable::Invalid(KIT_TOO_OLD.to_string())
        } else {
            Usable::Ready
        }
    } else {
        Usable::Ready
    }
}

fn row(
    item: &Value,
    kit_support: compositions::CustomWorkflowSupport,
    team_pin: &TeamCompositionPin,
) -> PmStatusRow {
    let text = |key: &str| item[key].as_str().unwrap_or("-");
    let (state, detail) = match usable(item, kit_support, team_pin) {
        Usable::Ready => (READY, text("summary").to_string()),
        Usable::NeedsManaged => ("needs_managed", NEEDS_MANAGED.to_string()),
        Usable::BlockedByTeamPin(reason) => ("blocked_by_team_pin", reason),
        Usable::Invalid(reason) => ("invalid", reason),
    };
    let label = if team_pin.matches_item(item) {
        format!("{} (pinned)", text("label"))
    } else {
        text("label").to_string()
    };
    PmStatusRow {
        id: text("selector").to_string(),
        kind: ROW_KIND.to_string(),
        state: state.to_string(),
        summary: format!("{label} | {} | {detail}", text("disposition")),
    }
}

fn invalid(message: String) -> PmToolError {
    PmToolError::new("composition_invalid", message)
}

fn unread((code, message): (&'static str, String)) -> PmToolError {
    if code == "symlink_rejected" {
        return invalid(message);
    }
    PmToolError::new(
        CHECK_UNAVAILABLE,
        format!("작업 흐름을 지금 확인하지 못했어요. 잠시 뒤에 다시 확인해요. ({message})"),
    )
}

pub(crate) fn refuses_start(code: &str) -> bool {
    code.starts_with("composition_")
}

pub(crate) fn refusal_reach(code: &str) -> RefusalReach {
    if refuses_start(code) {
        RefusalReach::WaitingTasks
    } else {
        RefusalReach::ThisTask
    }
}

pub(super) fn check_team_pin(root: &Path) -> Result<TeamCompositionPin, PmToolError> {
    let team_pin = compositions::read_team_pin(root);
    match team_pin.check_default_start(compositions::builtin_pin_catalog()) {
        Some(conflict) => Err(PmToolError::new(conflict.code, conflict.message)),
        None => Ok(team_pin),
    }
}

pub(super) async fn check_default(
    data_dir: &Path,
    project: &(String, PathBuf),
) -> Result<(), PmToolError> {
    if !matches!(check_team_pin(&project.1)?, TeamCompositionPin::None) {
        return Ok(());
    }
    let ready: Vec<String> = rows(data_dir, project, None)
        .await?
        .into_iter()
        .filter(|row| row.state == READY)
        .map(|row| row.id)
        .collect();
    Err(PmToolError::new(
        "composition_required",
        format!(
            "this project has no default workflow, so a task with checks needs `composition`; pick the one that fits the task and say why, or ask the person: {}",
            ready.join(", ")
        ),
    ))
}

pub(super) fn check_team_pin_for_selector(root: &Path, selector: &str) -> Result<(), PmToolError> {
    let team_pin = compositions::read_team_pin(root);
    let (source, version) = match compositions::builtin_composition_version(selector) {
        Some(ver) => ("builtin", Some(ver)),
        None => ("custom", None),
    };
    if let Some(conflict) = team_pin.check_selector(
        source,
        selector,
        version,
        compositions::builtin_pin_catalog(),
    ) {
        return Err(PmToolError::new(conflict.code, conflict.message));
    }
    Ok(())
}

pub(super) fn is_list_filter(filter: Option<&str>) -> bool {
    filter.is_some_and(|filter| filter.eq_ignore_ascii_case(ROW_KIND))
}

pub(super) async fn rows(
    data_dir: &Path,
    (project_id, root): &(String, PathBuf),
    only: Option<&str>,
) -> Result<Vec<PmStatusRow>, PmToolError> {
    let kit_support = compositions::custom_workflow_support(data_dir, project_id, root);
    let team_pin = compositions::read_team_pin(root);
    let (builtins, customs) = compositions::list_items(data_dir, root, false)
        .await
        .map_err(unread)?;
    Ok(builtins
        .iter()
        .chain(&customs)
        .map(|item| row(item, kit_support, &team_pin))
        .filter(|row| only.is_none_or(|id| row.id == id))
        .collect())
}

async fn find(data_dir: &Path, root: &Path, selector: &str) -> Result<Option<Value>, PmToolError> {
    compositions::find_item(data_dir, root, selector)
        .await
        .map_err(unread)
}

async fn check_item(
    data_dir: &Path,
    (project_id, root): &(String, PathBuf),
    item: &Value,
    selector: &str,
    worker_provider: &str,
) -> Result<(), PmToolError> {
    let kit_support = compositions::custom_workflow_support(data_dir, project_id, root);
    let team_pin = compositions::read_team_pin(root);
    match usable(item, kit_support, &team_pin) {
        Usable::Ready => {}
        Usable::NeedsManaged => {
            return Err(PmToolError::new("composition_needs_managed", NEEDS_MANAGED));
        }
        Usable::BlockedByTeamPin(reason) => {
            return Err(PmToolError::new(
                crate::features::af_cli::team_pin::CONFLICT_CODE,
                reason,
            ));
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
        let full = compositions::CustomWorkflowSupport {
            pr: true,
            report: true,
        };
        let item = json!({"valid": false, "errors": [{"message": "no done step"}]});
        assert_eq!(
            usable(&item, full, &TeamCompositionPin::None),
            Usable::Invalid("no done step".to_string())
        );
        assert_eq!(
            row(
                &json!({"selector": "x", "valid": false}),
                full,
                &TeamCompositionPin::None
            )
            .state,
            "invalid"
        );
    }

    #[test]
    fn an_old_kit_refuses_only_workflows_made_in_the_project() {
        let full = compositions::CustomWorkflowSupport {
            pr: true,
            report: true,
        };
        let none = compositions::CustomWorkflowSupport {
            pr: false,
            report: false,
        };
        let custom = json!({"source": "custom", "valid": true, "nodes": []});
        let builtin = json!({"source": "builtin", "valid": true, "nodes": []});
        assert_eq!(
            usable(&custom, full, &TeamCompositionPin::None),
            Usable::Ready
        );
        assert_eq!(
            usable(&custom, none, &TeamCompositionPin::None),
            Usable::Invalid(KIT_TOO_OLD.to_string())
        );
        assert_eq!(
            usable(&builtin, none, &TeamCompositionPin::None),
            Usable::Ready
        );
    }

    #[test]
    fn afdesk5_kit_allows_custom_pr_but_rejects_custom_report_until_afdesk12() {
        let afdesk5_only = compositions::CustomWorkflowSupport {
            pr: true,
            report: false,
        };
        let afdesk12 = compositions::CustomWorkflowSupport {
            pr: true,
            report: true,
        };
        let custom_pr = json!({
            "source": "custom",
            "selector": ".agent-flow/compositions/custom-pr.yaml",
            "label": "custom-pr",
            "disposition": "pr",
            "summary": "pr",
            "valid": true,
            "nodes": [],
        });
        let custom_report = json!({
            "source": "custom",
            "selector": ".agent-flow/compositions/custom-report.yaml",
            "label": "custom-report",
            "disposition": "report",
            "summary": "report",
            "valid": true,
            "nodes": [],
        });
        let builtin_report = json!({
            "source": "builtin",
            "selector": "doc-stage1",
            "label": "문서 작성",
            "disposition": "report",
            "summary": "report",
            "valid": true,
            "nodes": [],
        });

        assert_eq!(
            usable(&custom_pr, afdesk5_only, &TeamCompositionPin::None),
            Usable::Ready
        );
        assert_eq!(
            row(&custom_pr, afdesk5_only, &TeamCompositionPin::None).state,
            "ready"
        );
        assert_eq!(
            usable(&custom_report, afdesk5_only, &TeamCompositionPin::None),
            Usable::Invalid(KIT_TOO_OLD_REPORT.to_string())
        );
        let rejected_row = row(&custom_report, afdesk5_only, &TeamCompositionPin::None);
        assert_eq!(rejected_row.state, "invalid");
        assert!(rejected_row.summary.contains("afdesk/12"));
        assert_eq!(
            usable(&builtin_report, afdesk5_only, &TeamCompositionPin::None),
            Usable::Ready
        );

        assert_eq!(
            usable(&custom_pr, afdesk12, &TeamCompositionPin::None),
            Usable::Ready
        );
        assert_eq!(
            usable(&custom_report, afdesk12, &TeamCompositionPin::None),
            Usable::Ready
        );
        assert_eq!(
            row(&custom_report, afdesk12, &TeamCompositionPin::None).state,
            "ready"
        );
    }

    #[test]
    fn team_pin_marks_conflicting_and_path_pinned_workflows_unusable() {
        let full = compositions::CustomWorkflowSupport {
            pr: true,
            report: true,
        };
        let id_pin = TeamCompositionPin::Id {
            id: "core-stage1".to_string(),
            version: 1,
        };
        let pinned_item = json!({
            "source": "builtin",
            "id": "core-stage1",
            "selector": "core-stage1",
            "label": "기본 개발 흐름",
            "disposition": "pr",
            "summary": "s",
            "valid": true,
            "yaml": "version: 1\n",
            "nodes": [],
        });
        let other_item = json!({
            "source": "builtin",
            "id": "bugfix",
            "selector": "bugfix",
            "label": "버그 수정",
            "disposition": "pr",
            "summary": "s",
            "valid": true,
            "yaml": "version: 1\n",
            "nodes": [],
        });
        assert_eq!(usable(&pinned_item, full, &id_pin), Usable::Ready);
        assert!(matches!(
            usable(&other_item, full, &id_pin),
            Usable::BlockedByTeamPin(_)
        ));
        let pinned_row = row(&pinned_item, full, &id_pin);
        assert_eq!(pinned_row.state, "ready");
        assert!(pinned_row.summary.contains("(pinned)"));
        let other_row = row(&other_item, full, &id_pin);
        assert_eq!(other_row.state, "blocked_by_team_pin");
        assert!(other_row.summary.contains("core-stage1@1"));

        let path_pin = TeamCompositionPin::Path {
            path: ".agent-flow/compositions/team.yaml".to_string(),
            blob_digest: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
        };
        let path_row = row(&pinned_item, full, &path_pin);
        assert_eq!(path_row.state, "blocked_by_team_pin");
        assert!(path_row.summary.contains("does not run a path-pinned"));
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
