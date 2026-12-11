use serde_json::Value;
use std::{fs, path::Path};

pub fn install(root: &Path, proposal: &Value) {
    fs::write(root.join("proposal.json"), proposal.to_string()).expect("write proposal");
    let script = root.join("fake-provider.sh");
    fs::write(
        script,
        concat!(
            "#!/bin/sh\nset -eu\n",
            include_str!("room_native_tool.sh"),
            r#"
native_tool propose_next_actions "$(cat "${0%/*}/proposal.json")"
printf '%s\n' '{"thread_id":"room","last_agent_message":"제안합니다"}'
"#
        ),
    )
    .expect("write room provider");
}
