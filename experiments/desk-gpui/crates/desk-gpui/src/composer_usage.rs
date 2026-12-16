use desk_protocol::UsageSessionSummary;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SessionUsageReading {
    summary: Option<UsageSessionSummary>,
    pub(crate) stale: bool,
}

impl SessionUsageReading {
    pub(crate) fn get(&self, id: &str) -> Option<&UsageSessionSummary> {
        self.summary.as_ref().filter(|value| value.session_id == id)
    }

    pub(crate) fn refresh(&mut self, id: &str, response: Option<UsageSessionSummary>) {
        let previous = self.get(id).and_then(|s| s.context_usage.clone());
        self.summary = match response.filter(|s| s.session_id == id) {
            Some(mut current) => {
                current.context_usage = current.context_usage.filter(|reading| {
                    reading.usage_status != "observed" || reading.used_tokens.is_some()
                });
                self.stale = current.context_usage.is_none() && previous.is_some();
                if self.stale {
                    current.context_usage = previous;
                }
                Some(current)
            }
            None => {
                self.stale = previous.is_some();
                self.summary.take().filter(|s| s.session_id == id)
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: &str) -> UsageSessionSummary {
        UsageSessionSummary {
            session_id: id.to_owned(),
            context_usage: Some(desk_protocol::SessionContextUsageSummary {
                usage_status: "observed".to_owned(),
                used_tokens: Some(64000),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn missing_usage_keeps_only_the_same_sessions_reading_until_recovery() {
        for id in ["s-42", "bot:42", "room:42"] {
            let mut state = SessionUsageReading::default();
            state.refresh(id, Some(sample(id)));
            let partial = UsageSessionSummary {
                session_id: id.to_owned(),
                turns: 3,
                ..Default::default()
            };
            state.refresh(id, Some(partial));
            assert!(state.stale);
            assert_eq!(state.get(id).unwrap().turns, 3);
            assert_eq!(
                state.get(id).unwrap().context_usage,
                sample(id).context_usage
            );
            let mut missing = sample(id);
            missing.context_usage.as_mut().unwrap().used_tokens = None;
            state.refresh(id, Some(missing));
            assert!(state.stale);
            assert_eq!(
                state.get(id).unwrap().context_usage,
                sample(id).context_usage
            );
            state.refresh(id, None);
            assert!(state.stale);
            let mut zero = sample(id);
            zero.context_usage.as_mut().unwrap().used_tokens = Some(0);
            state.refresh(id, Some(zero.clone()));
            assert_eq!(state.get(id), Some(&zero));
            assert!(!state.stale);
            let mut unknown = sample(id);
            let context = unknown.context_usage.as_mut().unwrap();
            context.used_tokens = None;
            context.usage_status = "unknown".to_owned();
            state.refresh(id, Some(unknown.clone()));
            assert_eq!(state.get(id), Some(&unknown));
            assert!(!state.stale);
            state.refresh("s-43", Some(sample(id)));
            assert!(state.get("s-43").is_none());
            assert!(state.get(id).is_none());
            assert!(!state.stale);
        }
    }
}
