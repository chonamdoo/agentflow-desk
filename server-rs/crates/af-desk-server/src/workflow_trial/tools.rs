use af_desk_db::workflow_trials::compute_canonical_sha256;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const TOOL_CATALOG_VERSION: i64 = 3;

pub struct ToolDescriptor {
    pub tool_id: &'static str,
    pub action_class: Option<&'static str>,
    pub base_decision: &'static str,
    pub trial_mode: &'static str,
    pub reason: Option<&'static str>,
}

pub const CLOSED_TOOL_CATALOG: &[ToolDescriptor] = &[
    ToolDescriptor {
        tool_id: "workspace.read",
        action_class: Some("read_local"),
        base_decision: "allow",
        trial_mode: "real",
        reason: None,
    },
    ToolDescriptor {
        tool_id: "workspace.write",
        action_class: Some("write_scoped"),
        base_decision: "ask",
        trial_mode: "overlay",
        reason: Some("overlay_only_in_trial"),
    },
    ToolDescriptor {
        tool_id: "data.compute",
        action_class: Some("read_local"),
        base_decision: "allow",
        trial_mode: "pure",
        reason: None,
    },
    ToolDescriptor {
        tool_id: "model.text",
        action_class: Some("read_local"),
        base_decision: "allow",
        trial_mode: "assumed",
        reason: Some("real_no_tools_with_bot_turn"),
    },
    ToolDescriptor {
        tool_id: "model.bot_turn",
        action_class: Some("read_local"),
        base_decision: "allow",
        trial_mode: "real",
        reason: Some("no_tools_only"),
    },
    ToolDescriptor {
        tool_id: "model.read",
        action_class: Some("read_remote"),
        base_decision: "deny",
        trial_mode: "blocked",
        reason: Some("egress_not_fenced"),
    },
    ToolDescriptor {
        tool_id: "owner.ask",
        action_class: None,
        base_decision: "allow",
        trial_mode: "assumed",
        reason: Some("owner_decision_assumed_in_trial"),
    },
    ToolDescriptor {
        tool_id: "model.review",
        action_class: Some("read_local"),
        base_decision: "allow",
        trial_mode: "assumed",
        reason: Some("stage1_model_free_stub"),
    },
    ToolDescriptor {
        tool_id: "personal.send",
        action_class: Some("send"),
        base_decision: "ask",
        trial_mode: "simulated",
        reason: Some("owner_approval_required"),
    },
    ToolDescriptor {
        tool_id: "af.delegate",
        action_class: Some("af_delegate"),
        base_decision: "ask",
        trial_mode: "simulated",
        reason: Some("owner_approval_required"),
    },
];

pub fn build_tool_catalog(
    bot_id: &str,
    project_id: Option<&str>,
    trigger_profile: &str,
    policy_epoch: i64,
    autonomy_level: i64,
) -> (Value, String) {
    let tools: Vec<Value> = CLOSED_TOOL_CATALOG
        .iter()
        .map(|d| {
            let (decision, reason) = match (d.tool_id, trigger_profile) {
                ("workspace.write", "schedule" | "event" | "watch") => {
                    ("ask", Some("trigger_ceiling_requires_manual"))
                }
                ("workspace.write", _) if autonomy_level >= 2 => ("allow", d.reason),
                ("workspace.write", _) => ("ask", Some("autonomy_below_l2")),
                _ => (d.base_decision, d.reason),
            };
            json!({
                "toolId": d.tool_id,
                "actionClass": d.action_class,
                "decision": decision,
                "trialMode": d.trial_mode,
                "reason": reason,
            })
        })
        .collect();
    let hash_input = json!({
        "catalogVersion": TOOL_CATALOG_VERSION,
        "tools": tools,
    });
    let tools_sha256 = compute_canonical_sha256(&hash_input);
    let payload = json!({
        "schema": 1,
        "catalogVersion": TOOL_CATALOG_VERSION,
        "botId": bot_id,
        "projectId": project_id,
        "triggerProfile": trigger_profile,
        "policyEpoch": policy_epoch,
        "tools": tools,
        "toolsSha256": tools_sha256,
    });
    (payload, tools_sha256)
}

pub fn required_tool_for_step(step: &Value) -> Option<&'static str> {
    let kind = step.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "file" => match step.get("mode").and_then(Value::as_str) {
            Some("read") => Some("workspace.read"),
            Some("write") => Some("workspace.write"),
            _ => None,
        },
        "check" | "decide_rule" | "tabular_query" | "extract" | "code" | "parallel" => {
            Some("data.compute")
        }
        "ai" | "bounded_repair" => Some("model.text"),
        "bot_turn" => Some("model.bot_turn"),
        "review" => Some("model.review"),
        "ask_owner" => Some("owner.ask"),
        "delegate_af" => Some("af.delegate"),
        "effect_send" => Some("personal.send"),
        "connector_read" => Some("model.read"),
        _ => None,
    }
}

pub fn is_known_tool_id(tool_id: &str) -> bool {
    CLOSED_TOOL_CATALOG.iter().any(|t| t.tool_id == tool_id)
}

pub fn is_tool_blocked(tool_id: &str) -> bool {
    CLOSED_TOOL_CATALOG
        .iter()
        .find(|t| t.tool_id == tool_id)
        .is_some_and(|t| t.base_decision == "deny" || t.trial_mode == "blocked")
}

#[derive(Clone, Copy, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectClass {
    FileWrite,
    DelegateAf,
    EffectSend,
    ModelCall,
}

impl EffectClass {
    pub fn action(self) -> &'static str {
        match self {
            Self::FileWrite => "write_scoped",
            Self::DelegateAf => "af_delegate",
            Self::EffectSend => "send",
            Self::ModelCall => "model_call",
        }
    }
}

pub fn tool_effect_class(step: &Value, model_trial: bool) -> Option<EffectClass> {
    match step.get("kind")?.as_str()? {
        "file" if step.get("mode")?.as_str()? == "write" => Some(EffectClass::FileWrite),
        "delegate_af" => Some(EffectClass::DelegateAf),
        "effect_send" => Some(EffectClass::EffectSend),
        "bot_turn" | "bounded_repair" => Some(EffectClass::ModelCall),
        "ai" if model_trial => Some(EffectClass::ModelCall),
        _ => None,
    }
}
