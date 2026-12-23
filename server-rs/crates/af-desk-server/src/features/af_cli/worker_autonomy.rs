use std::path::Path;

use af_desk_db::settings::try_read_settings_json;
use af_protocol::policy::{AutonomyInput, AutonomyLevel, ElevationGrant, effective_autonomy};
use serde_json::Value;

use super::cli::WorkerAutonomyPreset;
use crate::policy_shadow::{read_owner_cap_level, read_unattended_cap_level};

pub(crate) async fn capped_worker_preset(
    data_dir: &Path,
    requested: WorkerAutonomyPreset,
    attended: bool,
) -> WorkerAutonomyPreset {
    let data_dir = data_dir.to_path_buf();
    let settings = tokio::task::spawn_blocking(move || try_read_settings_json(&data_dir)).await;
    match settings {
        Ok(Ok(settings)) => cap_worker_preset(&settings, requested, attended),
        Ok(Err(_)) | Err(_) => WorkerAutonomyPreset::Interactive,
    }
}

fn cap_worker_preset(
    settings: &Value,
    requested: WorkerAutonomyPreset,
    attended: bool,
) -> WorkerAutonomyPreset {
    let (level, _) = effective_autonomy(&AutonomyInput {
        requested: match requested {
            WorkerAutonomyPreset::Interactive => AutonomyLevel::Supervised,
            WorkerAutonomyPreset::WorkspaceAuto => AutonomyLevel::WorkspaceAuto,
            WorkerAutonomyPreset::FullBypass => AutonomyLevel::Full,
        },
        owner_cap: read_owner_cap_level(settings),
        unattended_cap: read_unattended_cap_level(settings),
        shape_cap: AutonomyLevel::Full,
        parent_cap: AutonomyLevel::Full,
        grant: ElevationGrant::Owner,
        attended,
        is_blackbox: false,
    });
    match level {
        AutonomyLevel::ReadOnly | AutonomyLevel::Supervised => WorkerAutonomyPreset::Interactive,
        AutonomyLevel::WorkspaceAuto => WorkerAutonomyPreset::WorkspaceAuto,
        AutonomyLevel::Full => WorkerAutonomyPreset::FullBypass,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{Value, json};

    use super::super::cli::WorkerAutonomyPreset::{self, FullBypass, Interactive, WorkspaceAuto};
    use super::{cap_worker_preset, capped_worker_preset};

    const PRESETS: [WorkerAutonomyPreset; 3] = [Interactive, WorkspaceAuto, FullBypass];

    fn caps(owner: Value, unattended: Value) -> Value {
        json!({ "autonomy": { "ownerCap": owner, "unattendedCap": unattended } })
    }

    #[test]
    fn caps_that_were_never_lowered_keep_every_preset() {
        for settings in [
            json!({}),
            json!({ "autonomy": { "default": "read_only" } }),
            caps(Value::Null, Value::Null),
            caps(json!("full"), json!("full")),
        ] {
            for requested in PRESETS {
                for attended in [true, false] {
                    assert_eq!(
                        cap_worker_preset(&settings, requested, attended),
                        requested,
                        "{settings} attended={attended}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_owner_cap_only_narrows() {
        for (cap, expected) in [
            ("read_only", [Interactive, Interactive, Interactive]),
            ("supervised", [Interactive, Interactive, Interactive]),
            ("auto", [Interactive, WorkspaceAuto, WorkspaceAuto]),
            ("full", PRESETS),
        ] {
            for attended in [true, false] {
                assert_eq!(
                    PRESETS.map(|requested| cap_worker_preset(
                        &caps(json!(cap), json!("full")),
                        requested,
                        attended
                    )),
                    expected,
                    "ownerCap={cap} attended={attended}"
                );
            }
        }
    }

    #[test]
    fn the_unattended_cap_only_reaches_work_nobody_started_by_hand() {
        for (cap, expected) in [
            ("read_only", [Interactive, Interactive, Interactive]),
            ("supervised", [Interactive, Interactive, Interactive]),
            ("auto", [Interactive, WorkspaceAuto, WorkspaceAuto]),
        ] {
            let settings = caps(json!("full"), json!(cap));
            assert_eq!(
                PRESETS.map(|requested| cap_worker_preset(&settings, requested, false)),
                expected,
                "unattendedCap={cap}"
            );
            assert_eq!(
                PRESETS.map(|requested| cap_worker_preset(&settings, requested, true)),
                PRESETS,
                "unattendedCap={cap}"
            );
        }
        assert_eq!(
            cap_worker_preset(&caps(json!("auto"), json!("full")), FullBypass, false),
            WorkspaceAuto
        );
    }

    #[tokio::test]
    async fn settings_that_cannot_be_read_give_no_permission() {
        let dir = std::env::temp_dir().join(format!("af-worker-cap-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create dir");
        assert_eq!(
            capped_worker_preset(&dir, FullBypass, true).await,
            FullBypass
        );
        for broken in ["{", "[]", "{\"autonomy\":7}"] {
            fs::write(dir.join("settings.json"), broken).expect("write settings");
            assert_eq!(
                capped_worker_preset(&dir, FullBypass, true).await,
                Interactive,
                "{broken}"
            );
        }
        fs::remove_dir_all(&dir).expect("remove dir");
    }
}
