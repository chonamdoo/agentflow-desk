use std::env;
use std::fs;
use std::path::PathBuf;

use serde_json::Value;

fn assert_safe_rel(value: &str) {
    assert!(
        !value.is_empty()
            && !value.starts_with('/')
            && !value.contains('\\')
            && !value.contains('\0')
            && !value.split('/').any(|seg| seg.is_empty() || seg == "." || seg == ".."),
        "Unsafe relative path in skills.lock.json: {value}"
    );
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.join("../../..");
    let lock_path = repo_root.join("skills/skills.lock.json");
    println!("cargo:rerun-if-changed={}", lock_path.display());

    let raw = fs::read_to_string(&lock_path).expect("read skills/skills.lock.json");
    let lock: Value = serde_json::from_str(&raw).expect("parse skills/skills.lock.json");
    let skills = lock["skills"]
        .as_array()
        .expect("skills.lock.json skills array");

    let mut arms = String::new();
    for entry in skills {
        let id = entry["id"].as_str().expect("skill id");
        let releases = entry["releases"].as_array().expect("releases array");
        for release in releases {
            let version = release["version"].as_str().expect("release version");
            let source_path = release["source"]["path"].as_str().expect("source.path");
            assert_safe_rel(source_path);
            let files = release["files"].as_array().expect("files array");

            let mut file_entries = String::new();
            for file in files {
                let rel_path = file["relPath"].as_str().expect("relPath");
                assert_safe_rel(rel_path);
                let disk_path = repo_root.join(source_path).join(rel_path);
                println!("cargo:rerun-if-changed={}", disk_path.display());
                let rel_from_manifest = format!("/../../../{source_path}/{rel_path}");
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
