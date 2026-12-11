use alloc::string::{String, ToString};
use core::fmt;
use core::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseHostModeError(pub String);

impl fmt::Display for ParseHostModeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid host mode '{}': expected normal|boot-hold|quarantine|adopting",
            self.0
        )
    }
}

impl core::error::Error for ParseHostModeError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum HostMode {
    Normal,
    BootHold,
    Quarantine,
    Adopting,
}

impl HostMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::BootHold => "boot-hold",
            Self::Quarantine => "quarantine",
            Self::Adopting => "adopting",
        }
    }
}

impl FromStr for HostMode {
    type Err = ParseHostModeError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "normal" => Ok(Self::Normal),
            "boot-hold" => Ok(Self::BootHold),
            "quarantine" => Ok(Self::Quarantine),
            "adopting" => Ok(Self::Adopting),
            other => Err(ParseHostModeError(other.to_string())),
        }
    }
}
