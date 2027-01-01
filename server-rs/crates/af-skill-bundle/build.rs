use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

const ALLOWED_TOP_DIRS: &[&str] = &["references", "scripts", "assets"];
const FORBIDDEN_SEGMENTS: &[&str] = &[".git", ".agent-flow", "agent-flow"];
const WINDOWS_RESERVED_STEMS: &[&str] = &["con", "prn", "aux", "nul"];
const MAX_SEGMENT_BYTES: usize = 100;
const MAX_PATH_BYTES: usize = 240;
include!("src/core_owned_skills.rs");

fn is_windows_reserved(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .to_ascii_lowercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
    };
    WINDOWS_RESERVED_STEMS.contains(&stem.as_str()) || numbered("com") || numbered("lpt")
}

fn is_safe_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= MAX_SEGMENT_BYTES
        && !segment.starts_with('.')
        && !segment.ends_with('.')
        && !is_windows_reserved(segment)
        && !FORBIDDEN_SEGMENTS
            .iter()
            .any(|f| segment.eq_ignore_ascii_case(f))
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn assert_valid_skill_id(id: &str) {
    let bytes = id.as_bytes();
    assert!(
        !bytes.is_empty()
            && bytes.len() <= 64
            && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
            && bytes
                .iter()
                .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !is_windows_reserved(id)
            && !FORBIDDEN_SEGMENTS
                .iter()
                .any(|f| id.eq_ignore_ascii_case(f)),
        "Invalid skill id in skills.lock.json: {id}"
    );
}

fn assert_valid_version(version: &str) {
    assert!(
        !version.is_empty()
            && version != "."
            && version != ".."
            && !version.contains('/')
            && !version.contains('\\')
            && !version.contains('\0')
            && !version.contains("..")
            && is_safe_segment(version),
        "Invalid release version in skills.lock.json: {version}"
    );
}

fn assert_valid_rel_path(rel_path: &str) {
    assert!(
        !rel_path.is_empty()
            && rel_path.len() <= MAX_PATH_BYTES
            && !rel_path.starts_with('/')
            && !rel_path.contains('\\')
            && !rel_path.contains('\0'),
        "Unsafe relPath in skills.lock.json: {rel_path}"
    );
    let segments: Vec<&str> = rel_path.split('/').collect();
    for seg in &segments {
        assert!(
            is_safe_segment(seg),
            "Disallowed relPath segment '{seg}' in skills.lock.json: {rel_path}"
        );
    }
    if segments.len() == 1 {
        assert!(
            segments[0] == "SKILL.md" || segments[0] == "manifest.yaml",
            "Only SKILL.md and manifest.yaml may sit at the skill root: {rel_path}"
        );
    } else {
        assert!(
            ALLOWED_TOP_DIRS.contains(&segments[0]),
            "Top-level directory must be references, scripts, or assets: {rel_path}"
        );
    }
}

fn verify_regular_file_no_symlinks(repo_root: &Path, rel_from_root: &str) -> PathBuf {
    let root_meta = fs::symlink_metadata(repo_root).expect("stat repo_root");
    assert!(
        !root_meta.file_type().is_symlink() && root_meta.file_type().is_dir(),
        "Repository root is a symlink or not a directory: {}",
        repo_root.display()
    );
    let segments: Vec<&str> = rel_from_root.split('/').collect();
    let mut cur = repo_root.to_path_buf();
    for (idx, seg) in segments.iter().enumerate() {
        cur.push(seg);
        let meta = fs::symlink_metadata(&cur)
            .unwrap_or_else(|e| panic!("Failed to stat {}: {e}", cur.display()));
        assert!(
            !meta.file_type().is_symlink(),
            "Symlink rejected in build.rs at: {}",
            cur.display()
        );
        let is_last = idx + 1 == segments.len();
        if is_last {
            assert!(
                meta.file_type().is_file(),
                "Expected regular file in build.rs at: {}",
                cur.display()
            );
        } else {
            assert!(
                meta.file_type().is_dir(),
                "Expected directory in build.rs at: {}",
                cur.display()
            );
        }
    }
    cur
}

fn verify_dir_absent_no_symlinks(repo_root: &Path, rel_from_root: &str) {
    let root_meta = fs::symlink_metadata(repo_root).expect("stat repo_root");
    assert!(
        !root_meta.file_type().is_symlink() && root_meta.file_type().is_dir(),
        "Repository root is a symlink or not a directory: {}",
        repo_root.display()
    );
    let segments: Vec<&str> = rel_from_root.split('/').collect();
    let mut cur = repo_root.to_path_buf();
    for (idx, seg) in segments.iter().enumerate() {
        cur.push(seg);
        let is_last = idx + 1 == segments.len();
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                assert!(
                    !is_last,
                    "Purged release directory must not exist on disk in build.rs: {}",
                    cur.display()
                );
                assert!(
                    !meta.file_type().is_symlink(),
                    "Symlink rejected in build.rs at: {}",
                    cur.display()
                );
                assert!(
                    meta.file_type().is_dir(),
                    "Expected directory in build.rs at: {}",
                    cur.display()
                );
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if let Some(parent) = cur.parent()
                    && parent.is_dir()
                {
                    println!("cargo:rerun-if-changed={}", parent.display());
                }
                return;
            }
            Err(err) => panic!("Failed to stat {}: {err}", cur.display()),
        }
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.join("../../..");
    let lock_path = verify_regular_file_no_symlinks(&repo_root, "skills/skills.lock.json");
    println!("cargo:rerun-if-changed={}", lock_path.display());
    let core_owned_path = verify_regular_file_no_symlinks(
        &repo_root,
        "server-rs/crates/af-skill-bundle/src/core_owned_skills.rs",
    );
    println!("cargo:rerun-if-changed={}", core_owned_path.display());

    let raw = fs::read_to_string(&lock_path).expect("read skills/skills.lock.json");
    let lock: Value = serde_json::from_str(&raw).expect("parse skills/skills.lock.json");
    let skills = lock["skills"]
        .as_array()
        .expect("skills.lock.json skills array");

    let mut arms = String::new();
    for entry in skills {
        let id = entry["id"].as_str().expect("skill id");
        assert_valid_skill_id(id);
        let releases = entry["releases"].as_array().expect("releases array");
        let has_active_release = releases.iter().any(|rel| {
            let revoked = rel["revoked"].as_bool().expect("release revoked");
            let purged = rel
                .get("purged")
                .map(|v| v.as_bool().expect("release purged"))
                .unwrap_or(false);
            !revoked && !purged
        });
        let all_revoked = !releases.is_empty()
            && releases
                .iter()
                .all(|rel| rel["revoked"].as_bool().expect("release revoked"));
        let allow_purge_without_successor = CORE_OWNED_SKILLS.contains(&id) && all_revoked;
        for release in releases {
            let version = release["version"].as_str().expect("release version");
            assert_valid_version(version);
            let source_path = release["source"]["path"].as_str().expect("source.path");
            let expected_source_path = format!("skills/desk/{id}/{version}");
            assert_eq!(
                source_path, expected_source_path,
                "Release {id}@{version} source.path must equal {expected_source_path}"
            );
            let revoked = release["revoked"].as_bool().expect("release revoked");
            let purged = release
                .get("purged")
                .map(|v| v.as_bool().expect("release purged"))
                .unwrap_or(false);
            let files = release["files"].as_array().expect("files array");
            if purged {
                assert!(
                    revoked,
                    "Purged release {id}@{version} must also be revoked in skills.lock.json"
                );
                assert!(
                    has_active_release || allow_purge_without_successor,
                    "Purged release {id}@{version} requires an active non-revoked successor in skills.lock.json"
                );
                for file in files {
                    let rel_path = file["relPath"].as_str().expect("relPath");
                    assert_valid_rel_path(rel_path);
                }
                verify_dir_absent_no_symlinks(&repo_root, source_path);
                continue;
            }

            let mut file_entries = String::new();
            for file in files {
                let rel_path = file["relPath"].as_str().expect("relPath");
                assert_valid_rel_path(rel_path);
                let repo_rel = format!("{source_path}/{rel_path}");
                let disk_path = verify_regular_file_no_symlinks(&repo_root, &repo_rel);
                println!("cargo:rerun-if-changed={}", disk_path.display());
                let rel_from_manifest = format!("/../../../{repo_rel}");
                file_entries.push_str(&format!(
                    "        ({rel_lit}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {path_lit}))),\n",
                    rel_lit = serde_json::to_string(rel_path).expect("quote rel_path"),
                    path_lit = serde_json::to_string(&rel_from_manifest).expect("quote path"),
                ));
            }
            arms.push_str(&format!(
                "        ({id_lit}, {ver_lit}) => Some(&[\n{file_entries}    ]),\n",
                id_lit = serde_json::to_string(id).expect("quote id"),
                ver_lit = serde_json::to_string(version).expect("quote version"),
            ));
        }
    }

    let generated = format!(
        "fn embedded_files_for(skill_id: &str, version: &str) -> Option<&'static [(&'static str, &'static [u8])]> {{\n    match (skill_id, version) {{\n{arms}        _ => None,\n    }}\n}}\n"
    );

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("embedded_releases_gen.rs"), generated)
        .expect("write embedded_releases_gen.rs");
}
