use std::collections::BTreeSet;

use crate::SkillBundleError;
use crate::store::intake::is_text_content;
use crate::store::manifest_yaml::{ManifestSummary, validate_manifest_yaml};
use crate::store::{MANIFEST_YAML, MAX_INJECTED_BYTES, MAX_TEXT_COMPANIONS, SKILL_MD};

pub(crate) struct GateFile<'a> {
    pub(crate) path: &'a str,
    pub(crate) bytes: &'a [u8],
}

fn reject(code: &'static str, message: impl Into<String>) -> SkillBundleError {
    SkillBundleError::rejected(code, message)
}

fn is_plain_text(bytes: &[u8]) -> bool {
    is_text_content(bytes) && !bytes.starts_with(b"\xef\xbb\xbf")
}

fn manifest_summary(
    skill_name: &str,
    files: &[GateFile<'_>],
) -> Result<ManifestSummary, SkillBundleError> {
    let Some(manifest) = files.iter().find(|file| file.path == MANIFEST_YAML) else {
        return Ok(ManifestSummary::default());
    };
    let paths: BTreeSet<&str> = files.iter().map(|file| file.path).collect();
    validate_manifest_yaml(skill_name, manifest.bytes, &paths)
}

fn enforce_injected_budget(
    files: &[GateFile<'_>],
    inject: &BTreeSet<&str>,
) -> Result<(), SkillBundleError> {
    let mut injected = 0u64;
    for file in files
        .iter()
        .filter(|file| file.path == SKILL_MD || inject.contains(file.path))
    {
        if !is_plain_text(file.bytes) {
            return Err(reject(
                "inject_not_text",
                format!(
                    "{} is injected into prompts and must be plain UTF-8 text",
                    file.path
                ),
            ));
        }
        injected += file.bytes.len() as u64;
    }
    if injected > MAX_INJECTED_BYTES {
        return Err(reject(
            "injected_too_large",
            format!(
                "SKILL.md and inject files total {injected} bytes; the limit is {MAX_INJECTED_BYTES}"
            ),
        ));
    }
    Ok(())
}

fn enforce_companion_limits(
    files: &[GateFile<'_>],
    inject: &BTreeSet<&str>,
) -> Result<(), SkillBundleError> {
    let mut text_companions = 0usize;
    for file in files.iter().filter(|file| {
        file.path != SKILL_MD && file.path != MANIFEST_YAML && !inject.contains(file.path)
    }) {
        if !is_plain_text(file.bytes) {
            return Err(reject(
                "binary_companion_unsupported",
                format!(
                    "Companion file {} is not plain UTF-8 text; agentflow-core refuses releases with non-text companions",
                    file.path
                ),
            ));
        }
        text_companions += 1;
    }
    if text_companions > MAX_TEXT_COMPANIONS {
        return Err(reject(
            "too_many_companions",
            format!("{text_companions} text companion files; the limit is {MAX_TEXT_COMPANIONS}"),
        ));
    }
    Ok(())
}

pub(crate) fn enforce_publish_gate(
    skill_name: &str,
    files: &[GateFile<'_>],
) -> Result<(), SkillBundleError> {
    let summary = manifest_summary(skill_name, files)?;
    let inject: BTreeSet<&str> = summary.inject.iter().map(String::as_str).collect();
    enforce_injected_budget(files, &inject)?;
    enforce_companion_limits(files, &inject)
}
