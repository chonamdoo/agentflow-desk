use std::collections::{BTreeMap, BTreeSet};

use af_desk_db::{NewPmSwarmSlice, NewPmWorkTask, WorkCompletion};
use serde_json::{Map, Value, json};

use super::pm_mcp::{PmPlanSlice, PmToolError};

pub(crate) const PM_WORK_TASKS_GUIDANCE: &str = "Parallel work is not the default: do the work in this conversation. \
     Split it into tasks only when the owner asks for that, in words, with a command, or with a skill, or when you judge that separate tasks are needed. \
     In every case the only way is plan_slices and then the owner's approval; never hand the split to a provider's built-in swarm or sub-agents. \
     Give each task a short `title` and `kind`. Set `completion` to `checks` for code with an acceptance command, `human_choice` when the owner picks one of several results, and `human_approval` when the owner approves one result. \
     Use `dependsOn` for a task that needs the result of another. The host starts, counts, and finishes tasks. Never report a task as complete unless the host counts it as done.";

pub(crate) const WORK_FIELDS: [&str; 4] = ["kind", "title", "completion", "dependsOn"];
pub(crate) const DEPENDENCY_REJECTED: &str = "dependency_rejected";

const MAX_KIND_CHARS: usize = 40;
const MAX_TITLE_CHARS: usize = 120;
const MAX_REF_CHARS: usize = 64;
const MAX_DEPENDENCIES: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmWorkFields {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default = "completes_with_checks")]
    pub completion: WorkCompletion,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

fn completes_with_checks() -> WorkCompletion {
    WorkCompletion::Checks
}

impl Default for PmWorkFields {
    fn default() -> Self {
        Self {
            kind: None,
            title: None,
            completion: completes_with_checks(),
            depends_on: Vec::new(),
        }
    }
}

impl PmWorkFields {
    pub(crate) fn uses_checks(&self) -> bool {
        self.completion == WorkCompletion::Checks
    }

    pub(crate) fn from_args(args: &Map<String, Value>) -> Result<Self, PmToolError> {
        let completion = match args.get("completion") {
            None => WorkCompletion::Checks,
            Some(value) => value
                .as_str()
                .and_then(WorkCompletion::parse)
                .ok_or_else(|| {
                    invalid("`completion` must be checks, human_choice, or human_approval")
                })?,
        };
        let depends_on = match args.get("dependsOn") {
            None => Vec::new(),
            Some(value) => {
                let items = value
                    .as_array()
                    .filter(|items| items.len() <= MAX_DEPENDENCIES)
                    .ok_or_else(|| invalid("`dependsOn` must be a short array of slice refs"))?;
                items
                    .iter()
                    .map(|item| read_text(item, "dependsOn", MAX_REF_CHARS))
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        Ok(Self {
            kind: optional_text(args, "kind", MAX_KIND_CHARS)?,
            title: optional_text(args, "title", MAX_TITLE_CHARS)?,
            completion,
            depends_on,
        })
    }
}

fn invalid(message: impl Into<String>) -> PmToolError {
    PmToolError::new("invalid_params", message)
}

fn read_text(value: &Value, key: &str, max_chars: usize) -> Result<String, PmToolError> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| {
            !text.is_empty()
                && text.chars().count() <= max_chars
                && !text.chars().any(char::is_control)
        })
        .map(ToString::to_string)
        .ok_or_else(|| invalid(format!("`{key}` must be 1..={max_chars} characters")))
}

fn optional_text(
    args: &Map<String, Value>,
    key: &str,
    max_chars: usize,
) -> Result<Option<String>, PmToolError> {
    args.get(key)
        .map(|value| read_text(value, key, max_chars))
        .transpose()
}

pub(crate) fn extend_slice_schema(definitions: &mut [Value], tool: &str) {
    let Some(input) = definitions
        .iter_mut()
        .find(|definition| definition["name"] == tool)
        .map(|definition| &mut definition["inputSchema"])
    else {
        return;
    };
    input["required"] = json!(["slices"]);
    let item = &mut input["properties"]["slices"]["items"];
    item["required"] = json!(["ref", "task", "provider", "model"]);
    let text = |description: &str, max: usize| json!({ "type": "string", "description": description, "minLength": 1, "maxLength": max });
    item["properties"]["kind"] = text(
        "Short label shown to the owner, such as dev, design, or ad. It never changes behavior.",
        MAX_KIND_CHARS,
    );
    item["properties"]["title"] = text("Task title shown to the owner.", MAX_TITLE_CHARS);
    if let Some(Value::String(description)) =
        item.pointer_mut("/properties/composition/description")
    {
        description.push_str(" For now only a slice whose `completion` is checks can take one.");
    }
    item["properties"]["completion"] = json!({
        "type": "string",
        "description": "How the task ends. checks (default): a code worker that needs ownedPaths and acceptanceCommand. human_choice: a read-only session whose results the owner picks from. human_approval: a read-only session whose result the owner approves.",
        "enum": ["checks", "human_choice", "human_approval"],
    });
    item["properties"]["dependsOn"] = json!({
        "type": "array",
        "description": "Refs of slices in this plan that must be complete before this one starts.",
        "items": { "type": "string", "minLength": 1, "maxLength": MAX_REF_CHARS },
        "maxItems": MAX_DEPENDENCIES,
    });
}

pub(crate) fn check_dependencies(slices: &[PmPlanSlice]) -> Result<(), PmToolError> {
    let fail = |message: String| PmToolError::new("invalid_dependency", message);
    let mut waiting: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for slice in slices {
        let needed: BTreeSet<&str> = slice.work.depends_on.iter().map(String::as_str).collect();
        for reference in &needed {
            if *reference == slice.slice_ref
                || !slices.iter().any(|other| other.slice_ref == *reference)
            {
                return Err(fail(format!(
                    "slice {} depends on {reference}, which is not another slice of this plan",
                    slice.slice_ref
                )));
            }
        }
        waiting.insert(&slice.slice_ref, needed);
    }
    while !waiting.is_empty() {
        let ready: Vec<&str> = waiting
            .iter()
            .filter(|(_, needed)| needed.iter().all(|other| !waiting.contains_key(other)))
            .map(|(slice_ref, _)| *slice_ref)
            .collect();
        if ready.is_empty() {
            return Err(fail("slice dependencies form a cycle".to_string()));
        }
        for slice_ref in ready {
            waiting.remove(slice_ref);
        }
    }
    Ok(())
}

pub(crate) fn check_task_count(slices: &[PmPlanSlice]) -> Result<(), PmToolError> {
    match slices {
        [only] if !only.work.uses_checks() => Err(PmToolError::new(
            "plan_needs_two_tasks",
            "A single task without checks belongs in the current conversation; do it here",
        )),
        _ => Ok(()),
    }
}

pub(crate) fn move_rejected_dependents(
    accepted: &mut Vec<PmPlanSlice>,
    rejected: &mut Vec<PmPlanSlice>,
) -> Vec<String> {
    let mut moved = Vec::new();
    while let Some(index) = accepted.iter().position(|slice| {
        slice
            .work
            .depends_on
            .iter()
            .any(|needed| rejected.iter().any(|other| other.slice_ref == *needed))
    }) {
        let slice = accepted.remove(index);
        moved.push(slice.slice_ref.clone());
        rejected.push(slice);
    }
    moved
}

pub(crate) fn stored_slice_json(
    slice: &PmPlanSlice,
    owned_paths: &[String],
    with_work_fields: bool,
) -> Value {
    let mut stored = json!({
        "ref": slice.slice_ref,
        "task": slice.task,
        "ownedPaths": owned_paths,
        "acceptanceCommand": slice.acceptance_command,
        "provider": slice.provider,
        "model": slice.model,
        "effort": slice.effort,
    });
    if with_work_fields {
        stored["kind"] = json!(slice.work.kind);
        stored["title"] = json!(slice.work.title);
        stored["completion"] = json!(slice.work.completion);
        stored["dependsOn"] = json!(slice.work.depends_on);
    }
    stored
}

pub(crate) fn new_work_task(slice: &PmPlanSlice, input: NewPmSwarmSlice) -> NewPmWorkTask {
    NewPmWorkTask {
        slice: input,
        completion: slice.work.completion,
        kind: slice.work.kind.clone(),
        title: slice.work.title.clone(),
        depends_on: slice.work.depends_on.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(slice_ref: &str, completion: WorkCompletion, depends_on: &[&str]) -> PmPlanSlice {
        PmPlanSlice {
            slice_ref: slice_ref.to_string(),
            task: "t".to_string(),
            owned_paths: Vec::new(),
            acceptance_command: String::new(),
            provider: "claude".to_string(),
            model: "m".to_string(),
            effort: None,
            work: PmWorkFields {
                completion,
                depends_on: depends_on.iter().map(ToString::to_string).collect(),
                ..PmWorkFields::default()
            },
            composition: None,
        }
    }

    #[test]
    fn dependencies_must_point_at_other_slices_without_a_cycle() {
        let choice = WorkCompletion::HumanChoice;
        let valid = [
            slice("post", choice, &["poster", "copy"]),
            slice("poster", choice, &[]),
            slice("copy", choice, &["poster"]),
        ];
        assert!(check_dependencies(&valid).is_ok());
        for broken in [
            vec![slice("a", choice, &["a"])],
            vec![slice("a", choice, &["missing"])],
            vec![slice("a", choice, &["b"]), slice("b", choice, &["a"])],
        ] {
            let err = check_dependencies(&broken).expect_err("broken dependency");
            assert_eq!(err.code, "invalid_dependency");
        }
    }

    #[test]
    fn one_task_without_checks_stays_in_the_conversation() {
        let err = check_task_count(&[slice("a", WorkCompletion::HumanApproval, &[])])
            .expect_err("single task");
        assert_eq!(err.code, "plan_needs_two_tasks");
        assert!(check_task_count(&[slice("a", WorkCompletion::Checks, &[])]).is_ok());
    }

    #[test]
    fn a_rejected_slice_takes_its_dependents_with_it() {
        let choice = WorkCompletion::HumanChoice;
        let mut accepted = vec![
            slice("post", choice, &["copy"]),
            slice("copy", choice, &["poster"]),
            slice("api", WorkCompletion::Checks, &[]),
        ];
        let mut rejected = vec![slice("poster", choice, &[])];
        let moved = move_rejected_dependents(&mut accepted, &mut rejected);
        assert_eq!(moved, ["copy", "post"]);
        assert_eq!(accepted.len(), 1);
    }

    #[test]
    fn work_fields_reject_values_outside_the_contract() {
        for args in [
            json!({ "completion": "self_report" }),
            json!({ "completion": 1 }),
            json!({ "kind": "가".repeat(41) }),
            json!({ "title": "  " }),
            json!({ "dependsOn": "a" }),
            json!({ "dependsOn": [1] }),
        ] {
            let map = args.as_object().expect("object");
            assert!(PmWorkFields::from_args(map).is_err(), "{args}");
        }
        let args = json!({ "kind": "가".repeat(40), "completion": "human_choice" });
        let fields = PmWorkFields::from_args(args.as_object().expect("object")).expect("valid");
        assert!(!fields.uses_checks());
    }
}
