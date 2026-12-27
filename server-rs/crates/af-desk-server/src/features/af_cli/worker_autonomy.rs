use std::path::Path;

use af_desk_db::settings::try_read_settings_json;
use af_protocol::policy::{AutonomyInput, AutonomyLevel, ElevationGrant, effective_autonomy};
use serde_json::Value;

use super::cli::{WorkerAutonomyPreset, with_exec_args};
use crate::policy_shadow::{read_owner_cap_level, read_unattended_cap_level};
use crate::providers::SupportedProvider;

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

pub(crate) async fn lowered_start_args(
    data_dir: &Path,
    start_args: &[String],
    attended: bool,
) -> Option<Vec<String>> {
    let (at, recorded_len, recorded, provider) = recorded_permission(start_args)?;
    let allowed = capped_worker_preset(data_dir, recorded, attended).await;
    if allowed == recorded {
        return None;
    }
    let mut lowered = start_args.to_vec();
    lowered.splice(
        at..at + recorded_len,
        with_exec_args(Vec::new(), allowed.exec_args(provider)),
    );
    Some(lowered)
}

fn recorded_permission(
    start_args: &[String],
) -> Option<(usize, usize, WorkerAutonomyPreset, SupportedProvider)> {
    [
        WorkerAutonomyPreset::FullBypass,
        WorkerAutonomyPreset::WorkspaceAuto,
    ]
    .into_iter()
    .flat_map(|preset| SupportedProvider::ALL.map(|provider| (preset, provider)))
    .find_map(|(preset, provider)| {
        let pairs = with_exec_args(Vec::new(), preset.exec_args(provider));
        if pairs.is_empty() {
            return None;
        }
        let at = start_args
            .windows(pairs.len())
            .position(|window| window == pairs)?;
        Some((at, pairs.len(), preset, provider))
    })
}

pub(crate) const fn preset_to_autonomy_level(preset: WorkerAutonomyPreset) -> AutonomyLevel {
    match preset {
        WorkerAutonomyPreset::Interactive => AutonomyLevel::Supervised,
        WorkerAutonomyPreset::WorkspaceAuto => AutonomyLevel::WorkspaceAuto,
        WorkerAutonomyPreset::FullBypass => AutonomyLevel::Full,
    }
}

pub(crate) const fn worker_preset_for_autonomy(level: AutonomyLevel) -> WorkerAutonomyPreset {
    match level {
        AutonomyLevel::ReadOnly | AutonomyLevel::Supervised => WorkerAutonomyPreset::Interactive,
        AutonomyLevel::WorkspaceAuto => WorkerAutonomyPreset::WorkspaceAuto,
        AutonomyLevel::Full => WorkerAutonomyPreset::FullBypass,
    }
}

fn cap_worker_preset(
    settings: &Value,
    requested: WorkerAutonomyPreset,
    attended: bool,
) -> WorkerAutonomyPreset {
    let (level, _) = effective_autonomy(&AutonomyInput {
        requested: preset_to_autonomy_level(requested),
        owner_cap: read_owner_cap_level(settings),
        unattended_cap: read_unattended_cap_level(settings),
        shape_cap: AutonomyLevel::Full,
        parent_cap: AutonomyLevel::Full,
        grant: ElevationGrant::Owner,
        attended,
        is_blackbox: false,
    });
    worker_preset_for_autonomy(level)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{Value, json};

    use super::super::cli::WorkerAutonomyPreset::{self, FullBypass, Interactive, WorkspaceAuto};
    use super::{cap_worker_preset, capped_worker_preset, lowered_start_args};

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

    #[test]
    fn supervised_owner_cap_strips_bypass_flags_for_every_coding_provider_descriptor() {
        use crate::providers::SupportedProvider;

        let settings = caps(json!("supervised"), json!("full"));
        for provider in SupportedProvider::ALL {
            if !provider.descriptor().capabilities.af_coding_delegation {
                continue;
            }
            let effective = cap_worker_preset(&settings, FullBypass, true);
            assert_eq!(effective, Interactive, "{}", provider.id());
            let exec_args = effective.exec_args(provider);
            assert!(
                exec_args.is_empty(),
                "{} leaked exec_args under supervised ownerCap: {exec_args:?}",
                provider.id()
            );
            for bypass in provider.descriptor().af_worker.exec_args.full_bypass {
                assert!(
                    !exec_args.contains(bypass),
                    "{} kept full bypass flag {bypass} under supervised ownerCap",
                    provider.id()
                );
            }
        }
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

    #[tokio::test]
    async fn recorded_start_arguments_lose_only_the_permission_above_the_caps() {
        let dir = std::env::temp_dir().join(format!("af-worker-cap-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create dir");
        let args = |values: &[&str]| values.iter().map(ToString::to_string).collect::<Vec<_>>();
        let pin = ["--exec-arg", "--model", "--exec-arg", "pinned", "the task"];
        let recorded = |permission: &[&str]| {
            let mut out = args(&["--effort", "high"]);
            out.extend(args(permission));
            out.extend(args(&pin));
            out
        };
        for (full, auto) in [
            (
                vec!["--exec-arg", "--dangerously-skip-permissions"],
                vec!["--exec-arg", "--permission-mode", "--exec-arg", "auto"],
            ),
            (
                vec!["--exec-arg", "--dangerously-bypass-approvals-and-sandbox"],
                vec![
                    "--exec-arg",
                    "-c",
                    "--exec-arg",
                    "sandbox_mode=\"workspace-write\"",
                    "--exec-arg",
                    "-c",
                    "--exec-arg",
                    "approval_policy=\"never\"",
                ],
            ),
        ] {
            for (owner, unattended, attended, sent, expected) in [
                ("full", "full", false, &full, None),
                ("full", "supervised", true, &full, None),
                ("auto", "full", true, &full, Some(&auto)),
                ("auto", "full", true, &auto, None),
                ("supervised", "full", true, &full, Some(&Vec::new())),
                ("supervised", "full", true, &auto, Some(&Vec::new())),
                ("full", "auto", false, &full, Some(&auto)),
                ("full", "supervised", false, &auto, Some(&Vec::new())),
            ] {
                let settings = caps(json!(owner), json!(unattended));
                fs::write(dir.join("settings.json"), settings.to_string()).expect("write settings");
                assert_eq!(
                    lowered_start_args(&dir, &recorded(sent), attended).await,
                    expected.map(|permission| recorded(permission)),
                    "ownerCap={owner} unattendedCap={unattended} attended={attended} {sent:?}"
                );
            }
            fs::write(dir.join("settings.json"), "{").expect("write settings");
            assert_eq!(
                lowered_start_args(&dir, &recorded(&full), true).await,
                Some(recorded(&[]))
            );
            assert_eq!(lowered_start_args(&dir, &recorded(&[]), true).await, None);
        }
        fs::remove_dir_all(&dir).expect("remove dir");
    }
}
