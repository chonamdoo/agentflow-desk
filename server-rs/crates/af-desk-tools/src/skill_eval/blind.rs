use std::fs;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use super::skill_bundle::sha256_hex_bytes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlindArm {
    pub label: String,
    pub workspace_dir: PathBuf,
    pub opaque_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlindPairing {
    pub arm_a: BlindArm,
    pub arm_b: BlindArm,
    pub baseline_arm_label: String,
    pub candidate_arm_label: String,
    pub seed: String,
}

fn opaque_hex(seed: &str, salt: &str) -> String {
    let full = sha256_hex_bytes(format!("{seed}:{salt}").as_bytes());
    full.chars().take(12).collect()
}

fn scrub_string(value: &str, scrub_markers: &[&str]) -> String {
    let mut out = value.to_string();
    for marker in scrub_markers {
        if !marker.is_empty() {
            out = out.replace(marker, "[REDACTED_ARM_ID]");
        }
    }
    out
}

fn scrub_rel_path(rel: &Path, scrub_markers: &[&str]) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in rel.components() {
        if let Component::Normal(seg) = comp {
            let raw = seg.to_string_lossy();
            let scrubbed =
                scrub_string(&raw, scrub_markers).replace("[REDACTED_ARM_ID]", "arm-item");
            out.push(scrubbed);
        }
    }
    out
}

fn is_ignored_dir(rel: &Path) -> bool {
    rel.components().any(|c| match c {
        Component::Normal(s) => s == ".git" || s == "__pycache__",
        _ => false,
    })
}

fn is_text_scrub_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "md" | "txt" | "json" | "yaml" | "yml"
            )
        })
}

fn copy_scrubbed_tree(
    source_dir: &Path,
    dest_dir: &Path,
    scrub_markers: &[&str],
) -> Result<(), String> {
    fs::create_dir_all(dest_dir)
        .map_err(|err| format!("Failed to create {}: {err}", dest_dir.display()))?;

    let mut items = Vec::new();
    let mut stack = vec![source_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            fs::read_dir(&dir).map_err(|err| format!("Failed to read {}: {err}", dir.display()))?;
        for entry_res in entries {
            let entry = entry_res.map_err(|err| err.to_string())?;
            let path = entry.path();
            let ft = entry.file_type().map_err(|err| err.to_string())?;
            if ft.is_symlink() {
                continue;
            }
            let rel = path
                .strip_prefix(source_dir)
                .map_err(|err| err.to_string())?
                .to_path_buf();
            if is_ignored_dir(&rel) {
                continue;
            }
            if ft.is_dir() {
                stack.push(path.clone());
            }
            items.push((path, rel, ft.is_dir()));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));

    for (item, rel, is_dir) in items {
        let scrubbed_rel = scrub_rel_path(&rel, scrub_markers);
        let target = dest_dir.join(scrubbed_rel);
        if is_dir {
            fs::create_dir_all(&target)
                .map_err(|err| format!("Failed to create {}: {err}", target.display()))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
        }
        if is_text_scrub_extension(&item) {
            let raw = fs::read_to_string(&item)
                .map_err(|err| format!("Failed to read {}: {err}", item.display()))?;
            let scrubbed = scrub_string(&raw, scrub_markers);
            fs::write(&target, scrubbed)
                .map_err(|err| format!("Failed to write {}: {err}", target.display()))?;
        } else {
            fs::copy(&item, &target).map_err(|err| {
                format!(
                    "Failed to copy {} -> {}: {err}",
                    item.display(),
                    target.display()
                )
            })?;
        }
    }

    Ok(())
}

pub fn materialize_blind_workspaces(
    baseline_dir: &Path,
    candidate_dir: &Path,
    root_tmp_dir: &Path,
    seed: &str,
    scrub_markers: &[&str],
) -> Result<BlindPairing, String> {
    let resolved_base = fs::canonicalize(baseline_dir).map_err(|err| {
        format!(
            "Failed to resolve baseline {}: {err}",
            baseline_dir.display()
        )
    })?;
    let resolved_cand = fs::canonicalize(candidate_dir).map_err(|err| {
        format!(
            "Failed to resolve candidate {}: {err}",
            candidate_dir.display()
        )
    })?;

    let coin_digest = Sha256::digest(format!("{seed}:coin").as_bytes());
    let baseline_is_a = (coin_digest.first().copied().unwrap_or(0) % 2) == 0;

    let id_a = format!("ws-{}", opaque_hex(seed, "arm-a"));
    let id_b = format!("ws-{}", opaque_hex(seed, "arm-b"));
    let dir_a = root_tmp_dir.join(&id_a);
    let dir_b = root_tmp_dir.join(&id_b);

    let (source_a, source_b) = if baseline_is_a {
        (&resolved_base, &resolved_cand)
    } else {
        (&resolved_cand, &resolved_base)
    };
    copy_scrubbed_tree(source_a, &dir_a, scrub_markers)?;
    copy_scrubbed_tree(source_b, &dir_b, scrub_markers)?;

    Ok(BlindPairing {
        arm_a: BlindArm {
            label: "A".to_string(),
            workspace_dir: dir_a,
            opaque_id: id_a,
        },
        arm_b: BlindArm {
            label: "B".to_string(),
            workspace_dir: dir_b,
            opaque_id: id_b,
        },
        baseline_arm_label: if baseline_is_a { "A" } else { "B" }.to_string(),
        candidate_arm_label: if baseline_is_a { "B" } else { "A" }.to_string(),
        seed: seed.to_string(),
    })
}
