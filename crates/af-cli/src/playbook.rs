//! Declarative role playbooks (`assets/playbooks/*.yaml`), `af skill preset`
//! preview/listing, and progressive `.agent-flow/experience/<domain>/`
//! discovery for `generic-bootstrap`.

use std::path::Path;

use serde_json::{Value, json};

use crate::skillset::{COMPANION_MAX_FILE, read_under_capped, text_problem};

pub const EXPERIENCE_DIR: &str = ".agent-flow/experience";
pub const EXPERIENCE_MAX_DOMAINS: usize = 32;

const PLAYBOOK_PREFIX: &str = "playbooks/";
const PLAYBOOK_SUFFIX: &str = ".yaml";

#[derive(Debug, PartialEq, Eq)]
pub enum PresetVerb {
    List { json: bool },
    Show { name: String, dry_run: bool },
}

/// All bundled starter playbook names, sorted.
pub fn names() -> Vec<String> {
    let mut out: Vec<String> = af_install::asset_paths()
        .iter()
        .filter_map(|p| {
            let rest = p
                .strip_prefix(PLAYBOOK_PREFIX)?
                .strip_suffix(PLAYBOOK_SUFFIX)?;
            (!rest.contains('/')).then(|| rest.to_owned())
        })
        .collect();
    out.sort();
    out
}

/// Raw embedded YAML bytes of starter playbook `name`.
pub fn bytes(name: &str) -> Option<&'static [u8]> {
    if !af_decl::schema::is_name(name) {
        return None;
    }
    af_install::asset_bytes(&format!("{PLAYBOOK_PREFIX}{name}{PLAYBOOK_SUFFIX}"))
}

pub fn parse_preset(rest: &[String]) -> Result<PresetVerb, String> {
    match rest {
        [] => Err("preset needs `list` or `<name> [--dry-run]`".to_owned()),
        [first, tail @ ..] if first == "list" => {
            let mut json = false;
            for arg in tail {
                match arg.as_str() {
                    "--json" if !json => json = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(PresetVerb::List { json })
        }
        [name, tail @ ..] if !name.starts_with('-') => {
            if !af_decl::schema::is_name(name) {
                return Err(format!(
                    "preset name {name:?} is not a valid skill/preset name"
                ));
            }
            let mut dry_run = false;
            for arg in tail {
                match arg.as_str() {
                    "--dry-run" if !dry_run => dry_run = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(PresetVerb::Show {
                name: name.clone(),
                dry_run,
            })
        }
        [other, ..] => Err(format!("unexpected argument {other:?}")),
    }
}

pub fn run_preset(verb: PresetVerb) -> Result<(String, u8), (String, u8)> {
    match verb {
        PresetVerb::List { json: as_json } => {
            let presets = names();
            if as_json {
                let rows: Vec<Value> = presets
                    .iter()
                    .map(|n| {
                        let summary = bytes(n)
                            .and_then(|b| std::str::from_utf8(b).ok())
                            .and_then(|t| t.lines().next())
                            .and_then(|l| l.strip_prefix("# "))
                            .unwrap_or("");
                        json!({"name": n, "summary": summary})
                    })
                    .collect();
                let mut s = serde_json::to_string(&json!({"presets": rows})).expect("serialises");
                s.push('\n');
                Ok((s, 0))
            } else {
                let mut out = String::new();
                for n in presets {
                    out.push_str(&n);
                    out.push('\n');
                }
                Ok((out, 0))
            }
        }
        PresetVerb::Show { name, dry_run } => {
            let Some(raw) = bytes(&name) else {
                return Err((
                    format!(
                        "skill preset: unknown preset {name:?} (available: {})",
                        names().join(", ")
                    ),
                    2,
                ));
            };
            let text = std::str::from_utf8(raw)
                .map_err(|_| (format!("skill preset: {name:?} is not valid UTF-8"), 1))?;
            let mut cx = af_decl::schema::Cx::new();
            let src = cx.add(format!("playbooks/{name}.yaml"));
            let node = af_decl::yaml::load(raw, &format!("playbooks/{name}.yaml"), src)
                .map_err(|e| (format!("skill preset: invalid YAML in {name:?}: {e}"), 1))?;
            let team = af_decl::team::validate(&cx, &node).map_err(|e| {
                (
                    format!("skill preset: invalid team template {name:?}: {e}"),
                    1,
                )
            })?;
            if dry_run {
                let out = json!({
                    "preset": name,
                    "dry_run": true,
                    "writes": 0,
                    "architecture": team.architecture,
                    "skills": team.skills["skills"],
                    "attach": team.skills["attach"],
                    "template": text,
                });
                let mut s = serde_json::to_string_pretty(&out).expect("serialises");
                s.push('\n');
                Ok((s, 0))
            } else {
                Ok((text.to_owned(), 0))
            }
        }
    }
}

/// One discovered domain experience entry under `.agent-flow/experience/<domain>/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExperienceFile {
    pub domain: String,
    pub rel_in_domain: &'static str,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

/// Discover safe, plain UTF-8, non-secret `INDEX.md` and `EXPERIENCE.md` files
/// under `.agent-flow/experience/<domain>/` without following symlinks.
pub fn discover_experience(leader: &Path) -> Vec<ExperienceFile> {
    let root = leader.join(EXPERIENCE_DIR);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut domains: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let meta = std::fs::symlink_metadata(e.path()).ok()?;
            if !meta.file_type().is_dir() {
                return None;
            }
            let name = e.file_name().to_str()?.to_owned();
            af_decl::schema::is_name(&name).then_some(name)
        })
        .collect();
    domains.sort();
    domains.truncate(EXPERIENCE_MAX_DOMAINS);

    let mut out = Vec::new();
    for domain in domains {
        for file in ["INDEX.md", "EXPERIENCE.md"] {
            let rel = format!("{EXPERIENCE_DIR}/{domain}/{file}");
            let Ok(Some(bytes)) = read_under_capped(leader, &rel, COMPANION_MAX_FILE) else {
                continue;
            };
            if bytes.is_empty() || text_problem(&bytes).is_some() {
                continue;
            }
            if let Ok(text) = std::str::from_utf8(&bytes)
                && af_core::secret::secret_shaped(text).is_some()
            {
                continue;
            }
            let sha256 = af_core::ledger::sha256_hex(&bytes);
            out.push(ExperienceFile {
                domain: domain.clone(),
                rel_in_domain: file,
                sha256,
                bytes,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_bundled_playbooks_validate_against_team_schema() {
        let presets = names();
        assert_eq!(
            presets,
            vec![
                "android-agent",
                "backend-agent",
                "base-engineering",
                "doc-agent",
                "flutter-agent",
                "general-assistant",
                "generic-bootstrap",
                "ios-agent",
                "review-agent",
                "rn-agent",
                "web-agent",
            ]
        );
        let coding_presets = [
            "android-agent",
            "backend-agent",
            "base-engineering",
            "flutter-agent",
            "generic-bootstrap",
            "ios-agent",
            "rn-agent",
            "web-agent",
        ];
        let non_coding_presets = ["doc-agent", "general-assistant"];
        let coding_skills = [
            "code-generation-discipline",
            "clean-architecture-core",
            "ddd-architecture",
            "app-shell-error-contract",
            "code-review",
        ];
        for name in &presets {
            let (out, rc) = run_preset(PresetVerb::Show {
                name: name.clone(),
                dry_run: true,
            })
            .unwrap_or_else(|e| panic!("preset {name} failed: {e:?}"));
            assert_eq!(rc, 0);
            let parsed: Value = serde_json::from_str(&out).expect("valid JSON");
            assert_eq!(parsed["preset"], *name);
            assert_eq!(parsed["dry_run"], true);
            assert_eq!(parsed["writes"], 0);

            let raw = bytes(name).expect("preset bytes");
            let mut cx = af_decl::schema::Cx::new();
            let src = cx.add(format!("playbooks/{name}.yaml"));
            let node = af_decl::yaml::load(raw, &format!("playbooks/{name}.yaml"), src).unwrap();
            let team = af_decl::team::validate(&cx, &node).unwrap();
            let skills = team.json["skills"].as_array().unwrap();
            let declared: Vec<&str> = skills
                .iter()
                .map(|s| {
                    let skill_name = s["name"].as_str().unwrap();
                    if s["source"] == "kit" {
                        assert!(
                            af_install::asset_bytes(&format!("skills/{skill_name}/SKILL.md"))
                                .is_some(),
                            "preset {name}: kit skill {skill_name:?} missing from embedded assets"
                        );
                    }
                    skill_name
                })
                .collect();
            if let Some(attach) = team.json["attach"].as_object() {
                for nodes in attach.values() {
                    for list in nodes.as_object().unwrap().values() {
                        for item in list.as_array().unwrap() {
                            let s = item.as_str().unwrap();
                            assert!(
                                declared.contains(&s),
                                "preset {name}: attached skill {s:?} not declared in skills"
                            );
                        }
                    }
                }
            }
            if coding_presets.contains(&name.as_str()) {
                assert!(
                    skills.iter().any(|s| {
                        s["name"] == "code-generation-discipline" && s["lock"] == true
                    }),
                    "coding preset {name} must pin code-generation-discipline with lock: true"
                );
                assert!(
                    declared.contains(&"code-review"),
                    "coding preset {name} must declare code-review"
                );
                let work_attached = team.json["attach"]["core-stage1@1"]["work"]
                    .as_array()
                    .unwrap();
                assert!(
                    work_attached
                        .iter()
                        .any(|v| v == "code-generation-discipline"),
                    "coding preset {name} must attach code-generation-discipline on work"
                );
                let rev_attached = team.json["attach"]["core-stage1@1"]["review:correctness"]
                    .as_array()
                    .unwrap();
                assert!(
                    rev_attached.iter().any(|v| v == "code-review"),
                    "coding preset {name} must attach code-review on review:correctness"
                );
            }
            if non_coding_presets.contains(&name.as_str()) {
                assert_eq!(team.architecture.as_deref(), Some("none"));
                for banned in coding_skills {
                    assert!(
                        !declared.contains(&banned),
                        "non-coding preset {name} must not declare {banned}"
                    );
                }
            }
        }
    }

    #[test]
    fn discover_experience_reads_plain_text_and_skips_symlinks_and_secrets() {
        let tmp = std::env::temp_dir().join(format!(
            "af-s3-exp-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let rust_dir = tmp.join(EXPERIENCE_DIR).join("rust-compiler");
        std::fs::create_dir_all(&rust_dir).unwrap();
        std::fs::write(rust_dir.join("INDEX.md"), "# Rust Compiler Index\n- LTO\n").unwrap();
        std::fs::write(
            rust_dir.join("EXPERIENCE.md"),
            "# Lessons\nUse panic=abort for size.\n",
        )
        .unwrap();
        let secret_dir = tmp.join(EXPERIENCE_DIR).join("leaky");
        std::fs::create_dir_all(&secret_dir).unwrap();
        let fake_secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        std::fs::write(secret_dir.join("INDEX.md"), fake_secret).unwrap();

        let huge_dir = tmp.join(EXPERIENCE_DIR).join("oversized");
        std::fs::create_dir_all(&huge_dir).unwrap();
        std::fs::write(huge_dir.join("INDEX.md"), "# Valid index\n").unwrap();
        std::fs::write(
            huge_dir.join("EXPERIENCE.md"),
            vec![b'a'; COMPANION_MAX_FILE + 64 * 1024],
        )
        .unwrap();

        let sym_dir = tmp.join(EXPERIENCE_DIR).join("symlinked");
        std::fs::create_dir_all(&sym_dir).unwrap();
        std::os::unix::fs::symlink(rust_dir.join("INDEX.md"), sym_dir.join("INDEX.md")).unwrap();

        let found = discover_experience(&tmp);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].domain, "oversized");
        assert_eq!(found[0].rel_in_domain, "INDEX.md");
        assert_eq!(found[1].domain, "rust-compiler");
        assert_eq!(found[1].rel_in_domain, "INDEX.md");
        assert_eq!(found[2].domain, "rust-compiler");
        assert_eq!(found[2].rel_in_domain, "EXPERIENCE.md");
        assert_eq!(found[0].sha256.len(), 64);
        assert_eq!(found[1].sha256.len(), 64);
        assert_eq!(found[2].sha256.len(), 64);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
