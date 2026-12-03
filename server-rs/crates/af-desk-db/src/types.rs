use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BotMessagePhase {
    Pending,
    Pass1,
    Pass2,
    Done,
    Failed,
}

impl BotMessagePhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Pass1 => "pass1",
            Self::Pass2 => "pass2",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    pub const fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }

    pub const fn rank(self) -> u8 {
        match self {
            Self::Pending => 0,
            Self::Pass1 => 1,
            Self::Pass2 => 2,
            Self::Done | Self::Failed => 3,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "pending" => Some(Self::Pending),
            "pass1" => Some(Self::Pass1),
            "pass2" => Some(Self::Pass2),
            "done" => Some(Self::Done),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

impl fmt::Display for BotMessagePhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BotMessagePhase {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}
