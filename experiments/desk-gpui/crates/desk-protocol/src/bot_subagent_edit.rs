use reqwest::Method;
use serde_json::{Value, json};

use crate::bots::{BotSubagentConfig, BotSubagentSpec, BotSummary};
use crate::client::DeskClient;
use crate::error::DeskError;

const MOST_SLOTS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotSubagentEdit {
    pub seen: BotSubagentConfig,
    mode: Option<String>,
    max_concurrency: Option<u8>,
    failover_on_limit: Option<bool>,
    sub_agents: Option<Vec<BotSubagentSpec>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BotSubagentSave {
    Saved(Box<BotSummary>),
    ChangedElsewhere {
        what: &'static str,
        latest: BotSubagentConfig,
    },
}

fn same_slot(seen: &BotSubagentSpec, shown: &BotSubagentSpec) -> bool {
    let without_effort = |slot: &BotSubagentSpec| BotSubagentSpec {
        effort: None,
        ..slot.clone()
    };
    without_effort(seen) == without_effort(shown)
        && (shown.effort.is_none() || shown.effort == seen.effort)
}

fn keep_unshown(
    seen: &[BotSubagentSpec],
    shown: &[BotSubagentSpec],
    edited: Vec<BotSubagentSpec>,
) -> (Vec<BotSubagentSpec>, Vec<BotSubagentSpec>) {
    let mut waiting = shown.iter().peekable();
    let mut pairs = Vec::new();
    let mut unshown = Vec::new();
    for (index, slot) in seen.iter().enumerate() {
        match waiting.next_if(|next| same_slot(slot, next)) {
            Some(next) => pairs.push((next, slot)),
            None => unshown.push((index, slot.clone())),
        }
    }
    let mut slots: Vec<BotSubagentSpec> = edited
        .into_iter()
        .map(|slot| {
            let untouched = pairs.iter().position(|(shown, _)| **shown == slot);
            untouched.map_or(slot, |at| pairs.remove(at).1.clone())
        })
        .collect();
    for (index, slot) in &unshown {
        slots.insert((*index).min(slots.len()), slot.clone());
    }
    (slots, unshown.into_iter().map(|(_, slot)| slot).collect())
}

impl BotSubagentEdit {
    pub fn new(
        seen: Option<&BotSubagentConfig>,
        shown: &BotSubagentConfig,
        edited: BotSubagentConfig,
    ) -> Result<Self, Vec<BotSubagentSpec>> {
        let seen = seen.cloned().unwrap_or_default();
        let sub_agents = if edited.sub_agents == shown.sub_agents {
            None
        } else {
            let (slots, unshown) =
                keep_unshown(&seen.sub_agents, &shown.sub_agents, edited.sub_agents);
            if slots.len() > MOST_SLOTS {
                return Err(unshown);
            }
            Some(slots)
        };
        Ok(Self {
            seen,
            mode: (edited.mode != shown.mode).then_some(edited.mode),
            max_concurrency: (edited.max_concurrency != shown.max_concurrency)
                .then_some(edited.max_concurrency),
            failover_on_limit: (edited.failover_on_limit != shown.failover_on_limit)
                .then_some(edited.failover_on_limit),
            sub_agents,
        })
    }

    fn apply_to_raw(&self, raw: &Value) -> Result<Value, &'static str> {
        let mut obj = raw.as_object().cloned().unwrap_or_default();
        if let Some(mode) = &self.mode {
            let latest_mode = obj
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or(self.seen.mode.as_str());
            if latest_mode != self.seen.mode && latest_mode != mode {
                return Err("서브 에이전트 방식");
            }
            obj.insert("mode".to_string(), json!(mode));
        }
        if let Some(max_concurrency) = self.max_concurrency {
            let latest_max = obj
                .get("maxConcurrency")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(self.seen.max_concurrency));
            if latest_max != u64::from(self.seen.max_concurrency)
                && latest_max != u64::from(max_concurrency)
            {
                return Err("동시 실행");
            }
            obj.insert("maxConcurrency".to_string(), json!(max_concurrency));
        }
        if let Some(failover_on_limit) = self.failover_on_limit {
            let latest_failover = obj
                .get("failoverOnLimit")
                .and_then(Value::as_bool)
                .unwrap_or(self.seen.failover_on_limit);
            if latest_failover != self.seen.failover_on_limit
                && latest_failover != failover_on_limit
            {
                return Err("한도 자동 전환");
            }
            obj.insert("failoverOnLimit".to_string(), json!(failover_on_limit));
        }
        if let Some(sub_agents) = &self.sub_agents {
            let raw_slots = match obj.get("subAgents") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(items)) => items.clone(),
                Some(_) => return Err("서브 에이전트 슬롯"),
            };
            let mut latest_slots = Vec::with_capacity(raw_slots.len());
            for item in &raw_slots {
                let parsed: BotSubagentSpec =
                    serde_json::from_value(item.clone()).map_err(|_| "서브 에이전트 슬롯")?;
                latest_slots.push(parsed);
            }
            if latest_slots != self.seen.sub_agents && latest_slots != *sub_agents {
                return Err("서브 에이전트 슬롯");
            }
            let same_count = raw_slots.len() == sub_agents.len();
            let mut remaining: Vec<(usize, BotSubagentSpec, Value)> = latest_slots
                .into_iter()
                .zip(raw_slots)
                .enumerate()
                .map(|(ix, (spec, raw))| (ix, spec, raw))
                .collect();
            let mut assigned: Vec<Option<Value>> = vec![None; sub_agents.len()];
            for (slot_ix, slot) in sub_agents.iter().enumerate() {
                if let Some(pos) = remaining
                    .iter()
                    .position(|(ix, prev, _)| *ix == slot_ix && prev == slot)
                {
                    assigned[slot_ix] = Some(remaining.remove(pos).2);
                }
            }
            for (slot_ix, slot) in sub_agents.iter().enumerate() {
                if assigned[slot_ix].is_some() {
                    continue;
                }
                if let Some(pos) = remaining.iter().position(|(_, prev, _)| prev == slot) {
                    assigned[slot_ix] = Some(remaining.remove(pos).2);
                }
            }
            for (slot_ix, slot) in sub_agents.iter().enumerate() {
                if assigned[slot_ix].is_some() {
                    continue;
                }
                if let Some(pos) = remaining
                    .iter()
                    .position(|(_, prev, _)| prev.harness == slot.harness)
                {
                    let (_, prev, mut raw_slot) = remaining.remove(pos);
                    patch_raw_slot(&mut raw_slot, &prev, slot, false);
                    assigned[slot_ix] = Some(raw_slot);
                }
            }
            let patched_slots: Vec<Value> = sub_agents
                .iter()
                .enumerate()
                .map(|(slot_ix, slot)| {
                    if let Some(existing) = assigned[slot_ix].take() {
                        existing
                    } else if same_count
                        && let Some(pos) = remaining.iter().position(|(ix, _, _)| *ix == slot_ix)
                    {
                        let (_, prev, mut raw_slot) = remaining.remove(pos);
                        patch_raw_slot(&mut raw_slot, &prev, slot, true);
                        raw_slot
                    } else {
                        serde_json::to_value(slot).unwrap_or_else(|_| json!({}))
                    }
                })
                .collect();
            obj.insert("subAgents".to_string(), Value::Array(patched_slots));
        }
        Ok(Value::Object(obj))
    }

    pub fn applied_to(&self, latest: &BotSubagentConfig) -> BotSubagentConfig {
        BotSubagentConfig {
            mode: self.mode.clone().unwrap_or_else(|| latest.mode.clone()),
            max_concurrency: self.max_concurrency.unwrap_or(latest.max_concurrency),
            failover_on_limit: self.failover_on_limit.unwrap_or(latest.failover_on_limit),
            sub_agents: self
                .sub_agents
                .clone()
                .unwrap_or_else(|| latest.sub_agents.clone()),
        }
    }
}

fn patch_raw_slot(
    raw_slot: &mut Value,
    prev: &BotSubagentSpec,
    slot: &BotSubagentSpec,
    update_harness: bool,
) {
    if let Some(map) = raw_slot.as_object_mut() {
        if update_harness {
            map.insert("harness".to_string(), json!(slot.harness));
        }
        patch_opt_field(map, "model", &prev.model, &slot.model);
        patch_opt_field(map, "effort", &prev.effort, &slot.effort);
        patch_opt_field(map, "accountId", &prev.account_id, &slot.account_id);
        patch_opt_field(map, "role", &prev.role, &slot.role);
    }
}

fn patch_opt_field(
    map: &mut serde_json::Map<String, Value>,
    key: &str,
    prev: &Option<String>,
    next: &Option<String>,
) {
    if prev == next {
        return;
    }
    match next {
        Some(value) => {
            map.insert(key.to_string(), json!(value));
        }
        None => {
            map.remove(key);
        }
    }
}

fn raw_subagent_config(detail: &Value, seen: &BotSubagentConfig) -> Value {
    detail
        .get("subagentConfig")
        .filter(|v| !v.is_null())
        .or_else(|| {
            detail
                .get("bot")
                .and_then(|bot| bot.get("subagentConfig"))
                .filter(|v| !v.is_null())
        })
        .cloned()
        .unwrap_or_else(|| serde_json::to_value(seen).unwrap_or_else(|_| json!({})))
}

impl DeskClient {
    pub async fn edit_bot_subagents(
        &self,
        bot_id: &str,
        edit: &BotSubagentEdit,
    ) -> Result<BotSubagentSave, DeskError> {
        let url = self.bot_scoped_url(bot_id, None)?;
        let detail: Value = self
            .bots_send_json(Method::GET, url.clone(), Option::<&()>::None)
            .await?;
        let raw = raw_subagent_config(&detail, &edit.seen);
        let patched = match edit.apply_to_raw(&raw) {
            Ok(patched) => patched,
            Err(what) => {
                let latest: BotSubagentConfig = serde_json::from_value(raw).unwrap_or_default();
                return Ok(BotSubagentSave::ChangedElsewhere { what, latest });
            }
        };
        let body = json!({ "subagentConfig": patched });
        let env: Value = self.bots_send_json(Method::PATCH, url, Some(&body)).await?;
        let bot_val = env
            .get("bot")
            .cloned()
            .ok_or_else(|| DeskError::Protocol("bot record missing from response".to_string()))?;
        let saved: BotSummary = serde_json::from_value(bot_val)?;
        Ok(BotSubagentSave::Saved(Box::new(saved)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(harness: &str, effort: Option<&str>) -> BotSubagentSpec {
        BotSubagentSpec {
            harness: harness.to_string(),
            effort: effort.map(str::to_string),
            ..Default::default()
        }
    }

    fn config(slots: Vec<BotSubagentSpec>) -> BotSubagentConfig {
        BotSubagentConfig {
            sub_agents: slots,
            ..Default::default()
        }
    }

    #[test]
    fn only_the_changed_value_is_put_on_the_latest_config() {
        let seen = config(vec![slot("not-known-yet", Some("high"))]);
        let shown = config(vec![slot("not-known-yet", None)]);
        let edited = BotSubagentConfig {
            max_concurrency: 3,
            ..shown.clone()
        };
        let edit = BotSubagentEdit::new(Some(&seen), &shown, edited).expect("room for the slots");
        let latest = BotSubagentConfig {
            failover_on_limit: false,
            ..seen
        };
        let latest_raw = serde_json::to_value(&latest).unwrap();
        let applied = edit.apply_to_raw(&latest_raw).expect("no conflict");
        assert_eq!(
            serde_json::from_value::<BotSubagentConfig>(applied).unwrap(),
            BotSubagentConfig {
                max_concurrency: 3,
                ..latest
            }
        );
    }

    #[test]
    fn slots_that_are_not_shown_stay_where_they_were() {
        let seen = config(vec![
            slot("not-known-yet", Some("high")),
            slot("codex", Some("low")),
        ]);
        let shown = config(vec![slot("codex", Some("low"))]);
        let mut edited = shown.clone();
        edited.sub_agents.push(slot("claude", None));
        let edit = BotSubagentEdit::new(Some(&seen), &shown, edited).expect("room for the slots");
        assert_eq!(
            edit.applied_to(&seen).sub_agents,
            vec![
                slot("not-known-yet", Some("high")),
                slot("codex", Some("low")),
                slot("claude", None)
            ]
        );

        let mut removed = shown.clone();
        removed.sub_agents.clear();
        let edit = BotSubagentEdit::new(Some(&seen), &shown, removed).expect("room for the slots");
        assert_eq!(
            edit.applied_to(&seen).sub_agents,
            vec![slot("not-known-yet", Some("high"))]
        );
    }

    #[test]
    fn a_new_slot_is_refused_when_unshown_slots_take_the_room() {
        let hidden = slot("not-known-yet", None);
        let shown = config(vec![slot("codex", None), slot("claude", None)]);
        let mut seen = shown.clone();
        seen.sub_agents.push(hidden.clone());
        let mut edited = shown.clone();
        edited.sub_agents.push(slot("codex", Some("high")));
        assert_eq!(
            BotSubagentEdit::new(Some(&seen), &shown, edited),
            Err(vec![hidden])
        );
    }

    #[test]
    fn the_same_value_changed_elsewhere_is_reported() {
        let seen = config(Vec::new());
        let edited = BotSubagentConfig {
            mode: "manual".to_string(),
            ..seen.clone()
        };
        let edit = BotSubagentEdit::new(None, &seen, edited).expect("room for the slots");
        let off = serde_json::json!({ "mode": "off" });
        assert_eq!(edit.apply_to_raw(&off), Err("서브 에이전트 방식"));
        let applied = serde_json::to_value(edit.applied_to(&seen)).unwrap();
        assert!(edit.apply_to_raw(&applied).is_ok());
    }

    #[test]
    fn raw_patch_preserves_unsupported_mode_extra_slots_and_custom_effort() {
        let raw = serde_json::json!({
            "mode": "experimental_mode",
            "maxConcurrency": 2,
            "failoverOnLimit": true,
            "futureField": 42,
            "subAgents": [
                { "harness": "codex", "effort": "ultra" },
                { "harness": "claude" },
                { "harness": "agy" },
                { "harness": "future-1", "effort": "max" },
                { "harness": "future-2" }
            ]
        });
        let seen = config(vec![
            slot("codex", Some("ultra")),
            slot("claude", None),
            slot("agy", None),
        ]);
        let seen = BotSubagentConfig {
            mode: "auto".to_string(),
            max_concurrency: 2,
            failover_on_limit: true,
            sub_agents: seen.sub_agents,
        };
        let edited = BotSubagentConfig {
            max_concurrency: 3,
            ..seen.clone()
        };
        let edit = BotSubagentEdit::new(Some(&seen), &seen, edited).expect("room for slots");
        let patched = edit.apply_to_raw(&raw).expect("no conflict");
        assert_eq!(patched["mode"], "experimental_mode");
        assert_eq!(patched["maxConcurrency"], 3);
        assert_eq!(patched["failoverOnLimit"], true);
        assert_eq!(patched["futureField"], 42);
        assert_eq!(patched["subAgents"], raw["subAgents"]);
    }

    #[test]
    fn missing_server_config_starts_from_seen_defaults() {
        let seen = BotSubagentConfig::default();
        let edited = BotSubagentConfig {
            max_concurrency: 3,
            ..seen.clone()
        };
        let edit = BotSubagentEdit::new(None, &seen, edited).expect("room for slots");
        let raw = raw_subagent_config(&json!({}), &edit.seen);
        let patched = edit.apply_to_raw(&raw).expect("no conflict");
        assert_eq!(patched["mode"], "auto");
        assert_eq!(patched["failoverOnLimit"], true);
        assert_eq!(patched["maxConcurrency"], 3);
    }

    #[test]
    fn slot_edit_preserves_unknown_inner_fields_and_rejects_unparseable_slots() {
        let seen = config(vec![slot("codex", Some("low"))]);
        let mut edited = seen.clone();
        edited.sub_agents[0].effort = Some("high".to_string());
        let edit = BotSubagentEdit::new(Some(&seen), &seen, edited).expect("room for slots");
        let raw = json!({
            "mode": "auto",
            "maxConcurrency": 2,
            "failoverOnLimit": true,
            "subAgents": [
                { "harness": "codex", "effort": "low", "vendorMeta": { "kept": true } }
            ]
        });
        let patched = edit.apply_to_raw(&raw).expect("no conflict");
        assert_eq!(patched["subAgents"][0]["effort"], "high");
        assert_eq!(patched["subAgents"][0]["vendorMeta"], json!({"kept": true}));

        let bad_raw = json!({
            "subAgents": [{ "not_a_valid_slot": 123 }]
        });
        assert_eq!(edit.apply_to_raw(&bad_raw), Err("서브 에이전트 슬롯"));
        let non_array_raw = json!({
            "subAgents": "unexpected"
        });
        assert_eq!(edit.apply_to_raw(&non_array_raw), Err("서브 에이전트 슬롯"));
    }

    #[test]
    fn switching_unsupported_mode_to_off_has_no_false_conflict() {
        let seen = BotSubagentConfig {
            mode: "experimental_mode".to_string(),
            ..Default::default()
        };
        let shown = seen.normalized();
        let edited = BotSubagentConfig {
            mode: "off".to_string(),
            ..shown.clone()
        };
        let edit = BotSubagentEdit::new(Some(&seen), &shown, edited).expect("room for slots");
        let raw = json!({
            "mode": "experimental_mode",
            "maxConcurrency": 2,
            "failoverOnLimit": true,
            "subAgents": []
        });
        let patched = edit.apply_to_raw(&raw).expect("no false conflict");
        assert_eq!(patched["mode"], "off");
    }

    #[test]
    fn switching_slot_harness_preserves_unknown_inner_fields() {
        let seen = config(vec![slot("codex", Some("ultra"))]);
        let shown = seen.normalized();
        let mut edited = shown.clone();
        edited.sub_agents[0].harness = "claude".to_string();
        edited.sub_agents[0].effort = None;
        let edit = BotSubagentEdit::new(Some(&seen), &shown, edited).expect("room for slots");
        let raw = json!({
            "mode": "auto",
            "maxConcurrency": 2,
            "failoverOnLimit": true,
            "subAgents": [
                { "harness": "codex", "effort": "ultra", "vendorMeta": { "kept": true } }
            ]
        });
        let patched = edit.apply_to_raw(&raw).expect("no conflict");
        assert_eq!(patched["subAgents"][0]["harness"], "claude");
        assert_eq!(patched["subAgents"][0]["vendorMeta"], json!({"kept": true}));
        assert!(patched["subAgents"][0].get("effort").is_none());
    }

    #[test]
    fn multi_slot_reorder_and_duplicate_harness_keep_exact_match_metadata() {
        let seen = config(vec![slot("A", None), slot("B", None)]);
        let edited = config(vec![slot("C", None), slot("A", None)]);
        let edit = BotSubagentEdit::new(Some(&seen), &seen, edited).expect("room for slots");
        let raw = json!({
            "mode": "auto",
            "maxConcurrency": 2,
            "failoverOnLimit": true,
            "subAgents": [
                { "harness": "A", "vendorMeta": { "owner": "a" } },
                { "harness": "B", "vendorMeta": { "owner": "b" } }
            ]
        });
        let patched = edit.apply_to_raw(&raw).expect("no conflict");
        assert_eq!(patched["subAgents"][0]["harness"], "C");
        assert_eq!(patched["subAgents"][1]["harness"], "A");
        assert_eq!(
            patched["subAgents"][1]["vendorMeta"],
            json!({ "owner": "a" })
        );

        let seen_dup = config(vec![slot("codex", None), slot("claude", None)]);
        let edited_dup = config(vec![slot("claude", None), slot("claude", None)]);
        let edit_dup =
            BotSubagentEdit::new(Some(&seen_dup), &seen_dup, edited_dup).expect("room for slots");
        let raw_dup = json!({
            "mode": "auto",
            "maxConcurrency": 2,
            "failoverOnLimit": true,
            "subAgents": [
                { "harness": "codex", "vendorMeta": { "owner": "codex" } },
                { "harness": "claude", "vendorMeta": { "owner": "claude" } }
            ]
        });
        let patched_dup = edit_dup.apply_to_raw(&raw_dup).expect("no conflict");
        assert_eq!(patched_dup["subAgents"][0]["harness"], "claude");
        assert_eq!(
            patched_dup["subAgents"][0]["vendorMeta"],
            json!({ "owner": "codex" })
        );
        assert_eq!(patched_dup["subAgents"][1]["harness"], "claude");
        assert_eq!(
            patched_dup["subAgents"][1]["vendorMeta"],
            json!({ "owner": "claude" })
        );
    }
}
