use serde::{Deserialize, Serialize};

use super::{
    DeltaAnchors, RelocationError, SemanticNode, TraceTargetDescriptor, relocate_target,
    verify_delta_anchors,
};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "predicate", rename_all = "snake_case", deny_unknown_fields)]
pub enum UiAssertion {
    Exists {
        target: TraceTargetDescriptor,
    },
    NotExists {
        target: TraceTargetDescriptor,
    },
    TextEquals {
        target: TraceTargetDescriptor,
        text: String,
    },
    AnchorsHold {
        anchors: DeltaAnchors,
    },
}

impl UiAssertion {
    pub fn verify(&self, nodes: &[SemanticNode]) -> Result<(), String> {
        match self {
            Self::Exists { target } => relocate_target(target, nodes)
                .map(|_| ())
                .map_err(|err| format!("targetDescriptor: {err:?}")),
            Self::NotExists { target } => match relocate_target(target, nodes) {
                Err(RelocationError::TargetNotFound) => Ok(()),
                Err(err) => Err(format!("targetDescriptor: {err:?}")),
                Ok(_) => Err("targetDescriptor: control still present".into()),
            },
            Self::TextEquals { target, text } => {
                let (i, _) = relocate_target(target, nodes)
                    .map_err(|err| format!("targetDescriptor: {err:?}"))?;
                if &nodes[i].text != text {
                    return Err("text_equals: text differs".into());
                }
                Ok(())
            }
            Self::AnchorsHold { anchors } => verify_delta_anchors(anchors, nodes),
        }
    }
}
