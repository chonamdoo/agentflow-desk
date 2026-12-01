use std::path::Path;

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct AfOutcome {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl AfOutcome {
    pub fn status(&self) -> Option<String> {
        self.report()
            .and_then(|report| report["status"].as_str().map(str::to_string))
    }

    fn report(&self) -> Option<Value> {
        self.stdout
            .lines()
            .rev()
            .find_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
    }

    pub fn succeeded_with(&self, statuses: &[&str]) -> bool {
        !self.timed_out
            && self.code == Some(0)
            && self
                .status()
                .is_some_and(|status| statuses.contains(&status.as_str()))
    }

    pub fn failure_reason(&self) -> String {
        if self.timed_out {
            return "af timed out".to_string();
        }
        let from_report = self
            .report()
            .and_then(|report| report["errors"][0]["message"].as_str().map(str::to_string));
        let from_stderr = self
            .stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string);
        let detail = from_report.or(from_stderr).unwrap_or_default();
        match self.code {
            Some(code) => format!("af exited {code}: {detail}")
                .trim_end_matches(": ")
                .to_string(),
            None => format!("af was terminated: {detail}"),
        }
    }
}

pub trait AfApplier: Send + Sync {
    fn put(&self, name: &str, from: &Path, signature: &Path) -> Result<AfOutcome, String>;
    fn remove(&self, name: &str) -> Result<AfOutcome, String>;
    fn trust_key_add(&self, key_file: &Path) -> Result<AfOutcome, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(code: Option<i32>, stdout: &str, stderr: &str) -> AfOutcome {
        AfOutcome {
            code,
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
            timed_out: false,
        }
    }

    #[test]
    fn success_needs_exit_zero_and_a_known_status() {
        let put = outcome(Some(0), "{\"status\":\"put\"}\n", "");
        assert!(put.succeeded_with(&["put", "same"]));
        assert!(!put.succeeded_with(&["removed"]));
        assert!(!outcome(Some(2), "{\"status\":\"put\"}", "").succeeded_with(&["put"]));
        assert!(!outcome(Some(0), "not json", "").succeeded_with(&["put"]));
    }

    #[test]
    fn the_failure_reason_prefers_the_structured_error() {
        let refused = outcome(
            Some(2),
            "{\"status\":\"refused\",\"errors\":[{\"code\":\"signer\",\"message\":\"not trusted\"}]}",
            "af: noise",
        );
        assert_eq!(refused.failure_reason(), "af exited 2: not trusted");
        assert_eq!(
            outcome(Some(2), "", "af: busy\n").failure_reason(),
            "af exited 2: af: busy"
        );
        assert_eq!(outcome(Some(1), "", "").failure_reason(), "af exited 1");
    }
}
