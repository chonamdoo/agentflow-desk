use crate::bots::{BotPatchRequest, BotSubagentConfig, BotSubagentSpec, BotSummary};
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
        let seen = seen.cloned().unwrap_or_default().normalized();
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

    fn changed_elsewhere(&self, latest: &BotSubagentConfig) -> Option<&'static str> {
        fn clash<T: PartialEq>(next: &Option<T>, seen: &T, latest: &T) -> bool {
            latest != seen && next.as_ref().is_some_and(|next| next != latest)
        }
        [
            (
                clash(&self.mode, &self.seen.mode, &latest.mode),
                "서브 에이전트 방식",
            ),
            (
                clash(
                    &self.max_concurrency,
                    &self.seen.max_concurrency,
                    &latest.max_concurrency,
                ),
                "동시 실행",
            ),
            (
                clash(
                    &self.failover_on_limit,
                    &self.seen.failover_on_limit,
                    &latest.failover_on_limit,
                ),
                "한도 자동 전환",
            ),
            (
                clash(&self.sub_agents, &self.seen.sub_agents, &latest.sub_agents),
                "서브 에이전트 슬롯",
            ),
        ]
        .into_iter()
        .find_map(|(clashes, what)| clashes.then_some(what))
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

impl DeskClient {
    pub async fn edit_bot_subagents(
        &self,
        bot_id: &str,
        edit: &BotSubagentEdit,
    ) -> Result<BotSubagentSave, DeskError> {
        let detail = self.get_bot_detail(bot_id).await?;
        let latest = detail
            .subagent_config
            .or(detail.bot.subagent_config)
            .unwrap_or_default()
            .normalized();
        if let Some(what) = edit.changed_elsewhere(&latest) {
            return Ok(BotSubagentSave::ChangedElsewhere { what, latest });
        }
        let patch = BotPatchRequest {
            subagent_config: Some(edit.applied_to(&latest)),
            ..Default::default()
        };
        let saved = self.patch_bot(bot_id, &patch).await?;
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
        assert_eq!(edit.changed_elsewhere(&latest), None);
        assert_eq!(
            edit.applied_to(&latest),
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
        let off = BotSubagentConfig {
            mode: "off".to_string(),
            ..seen.clone()
        };
        assert_eq!(edit.changed_elsewhere(&off), Some("서브 에이전트 방식"));
        assert_eq!(edit.changed_elsewhere(&edit.applied_to(&seen)), None);
    }
}
