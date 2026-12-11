mod assertion;
mod compact_snapshot;
mod delta;
mod dom;
mod driver;
mod logs;
mod recording;
pub mod replay;
mod target;

use serde::{Deserialize, Serialize};

pub use assertion::UiAssertion;
pub use compact_snapshot::{CompactSnapshot, RedactedNode, compact_snapshot};
pub use delta::{
    Anchor, DeltaAnchors, SemanticDiff, compute_delta_anchors, semantic_diff, verify_delta_anchors,
};
pub use dom::nodes_from_dom;
pub use driver::{Action, SnapshotFixtureDriver, UiSurfaceDriver};
pub use logs::{LogLine, LogPage, LogRing};
pub use recording::UiRecording;
pub use target::{Position, RelocationError, Tier, TraceTargetDescriptor, relocate_target};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Surface {
    Web,
    Gpui,
    Android,
    Ios,
}

impl Surface {
    pub fn selector(self, id: &str) -> Option<String> {
        let prefix = match self {
            Self::Web => "testid",
            Self::Gpui => "gpui-id",
            Self::Android => "android-tag",
            Self::Ios => "ios-id",
        };
        (!id.is_empty()).then(|| format!("{prefix}:{id}"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SemanticNode {
    pub surface: Surface,
    #[serde(alias = "role")]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(
        default,
        alias = "test_id",
        alias = "testid",
        alias = "gpui-id",
        alias = "ios-id",
        alias = "android-tag"
    )]
    pub test_id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub selected: bool,
    pub checked: Option<bool>,
    pub container: Option<String>,
    pub bounds: Option<[i32; 4]>,
}
