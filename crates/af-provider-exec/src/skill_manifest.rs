use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{self, ExecError, ExecResult};
use crate::json::{self, JsonRef, JsonValue};
use crate::lock;
use crate::sha256;

pub const MAX_SKILL_MANIFEST_BYTES: usize = 1024 * 1024;
pub const MAX_SKILL_RESOURCES: usize = 256;
pub const MAX_SKILL_FILE_BYTES: u64 = 16 * 1024 * 1024;

fn invalid_manifest(message: impl Into<String>) -> ExecError {
    ExecError::new("invalid_manifest", message, 2)
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse_digest(raw: &str) -> Option<&str> {
    let hex = raw.strip_prefix("sha256:")?;
    if is_lower_hex_64(hex) {
        Some(hex)
    } else {
        None
    }
}

fn validate_resource_uri(uri: &str) -> ExecResult<()> {
    if uri.is_empty()
        || lock::has_control_chars(uri)
        || uri.as_bytes().windows(3).any(|w| w == b"://")
    {
        return Err(invalid_manifest(error::concat_parts(&[
            "invalid resource uri '",
            uri,
            "'",
        ])));
    }
    if uri.starts_with('/') || uri.contains('\\') {
        return Err(ExecError::new(
            "path_escape",
            error::concat_parts(&["resource uri '", uri, "' escapes skill root"]),
            2,
        ));
    }
    for segment in uri.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(ExecError::new(
                "path_escape",
                error::concat_parts(&["resource uri '", uri, "' contains unsafe path segment"]),
                2,
            ));
        }
    }
    Ok(())
}

fn canonicalize_skill_root(root: &Path) -> ExecResult<PathBuf> {
    let raw = root
        .to_str()
        .ok_or_else(|| ExecError::invalid_args("root must be valid utf-8"))?;
    if raw.is_empty() || lock::has_control_chars(raw) {
        return Err(ExecError::invalid_args(
            "root must be a non-empty path without control characters",
        ));
    }
    if !root.is_absolute() {
        return Err(ExecError::invalid_args(error::concat_parts(&[
            "root must be an absolute path: '",
            raw,
            "'",
        ])));
    }
    if lock::is_forbidden_secret_path(root) {
        return Err(ExecError::new(
            "forbidden_path",
            error::concat_parts(&["root points to a forbidden secret path: '", raw, "'"]),
            2,
        ));
    }
    let canonical = fs::canonicalize(root).map_err(|err| {
        invalid_manifest(error::io_err_msg("failed to canonicalize root ", raw, &err))
    })?;
    if canonical != root && lock::is_forbidden_secret_path(&canonical) {
        let shown = canonical.to_string_lossy();
        return Err(ExecError::new(
            "forbidden_path",
            error::concat_parts(&[
                "canonical root '",
                &shown,
                "' points to a forbidden secret path",
            ]),
            2,
        ));
    }
    let meta = fs::metadata(&canonical).map_err(|err| {
        let shown = canonical.to_string_lossy();
        invalid_manifest(error::io_err_msg("failed to stat root ", &shown, &err))
    })?;
    if !meta.is_dir() {
        let shown = canonical.to_string_lossy();
        return Err(invalid_manifest(error::concat_parts(&[
            "root ",
            &shown,
            " is not a directory",
        ])));
    }
    Ok(canonical)
}

fn verify_skill_manifest_rows(
    root: &Path,
    raw_json: &str,
) -> ExecResult<Vec<(String, String, u64)>> {
    if raw_json.len() > MAX_SKILL_MANIFEST_BYTES {
        return Err(invalid_manifest(error::msg_with_u64(
            "manifest exceeds ",
            MAX_SKILL_MANIFEST_BYTES as u64,
            " bytes",
        )));
    }
    let canonical_root = canonicalize_skill_root(root)?;
    let parsed = json::parse_borrowed(raw_json).map_err(|err| invalid_manifest(err.message))?;
    let obj = parsed
        .as_object()
        .ok_or_else(|| invalid_manifest("manifest root must be a json object"))?;

    let resources_val = json::obj_get(obj, "resources")
        .ok_or_else(|| invalid_manifest("manifest missing 'resources' field"))?;
    let JsonRef::Array(resources) = resources_val else {
        return Err(invalid_manifest(
            "manifest 'resources' must be an array of resource entries",
        ));
    };
    if resources.len() > MAX_SKILL_RESOURCES {
        return Err(invalid_manifest(error::msg_with_u64(
            "manifest exceeds maximum resource count of ",
            MAX_SKILL_RESOURCES as u64,
            "",
        )));
    }

    let mut verified_rows: Vec<(String, String, u64)> = Vec::with_capacity(resources.len());

    for item in resources {
        let entry = item
            .as_object()
            .ok_or_else(|| invalid_manifest("resource entry must be an object"))?;
        let uri = json::obj_get(entry, "uri")
            .and_then(JsonRef::as_str)
            .ok_or_else(|| invalid_manifest("resource entry missing string 'uri'"))?;
        validate_resource_uri(uri)?;
        if verified_rows.iter().any(|(seen, _, _)| seen == uri) {
            return Err(invalid_manifest(error::concat_parts(&[
                "duplicate resource uri '",
                uri,
                "'",
            ])));
        }

        let digest_raw = json::obj_get(entry, "digest")
            .and_then(JsonRef::as_str)
            .ok_or_else(|| {
                invalid_manifest(error::concat_parts(&[
                    "resource '",
                    uri,
                    "' missing string 'digest'",
                ]))
            })?;
        let expected_hex = parse_digest(digest_raw).ok_or_else(|| {
            invalid_manifest(error::concat_parts(&[
                "resource '",
                uri,
                "' digest must match sha256:<64-hex>",
            ]))
        })?;

        let expected_size = json::obj_get(entry, "size")
            .and_then(JsonRef::as_u64)
            .ok_or_else(|| {
                invalid_manifest(error::concat_parts(&[
                    "resource '",
                    uri,
                    "' missing non-negative integer 'size'",
                ]))
            })?;
        if expected_size > MAX_SKILL_FILE_BYTES {
            let mut msg = String::with_capacity(uri.len() + 48);
            msg.push_str("resource '");
            msg.push_str(uri);
            msg.push_str("' size exceeds ");
            error::push_u64(&mut msg, MAX_SKILL_FILE_BYTES);
            msg.push_str(" bytes");
            return Err(invalid_manifest(msg));
        }

        let target_path = canonical_root.join(uri);
        let (mut file, identity, canonical_file, meta) =
            lock::open_verified_regular_file(&target_path, "invalid_manifest", "invalid_manifest")?;

        if !canonical_file.starts_with(&canonical_root) {
            return Err(ExecError::new(
                "path_escape",
                error::concat_parts(&["resource '", uri, "' resolves outside skill root"]),
                2,
            ));
        }
        if meta.len() > MAX_SKILL_FILE_BYTES {
            let mut msg = String::with_capacity(uri.len() + 56);
            msg.push_str("resource '");
            msg.push_str(uri);
            msg.push_str("' file on disk exceeds ");
            error::push_u64(&mut msg, MAX_SKILL_FILE_BYTES);
            msg.push_str(" bytes");
            return Err(invalid_manifest(msg));
        }
        if meta.len() != expected_size {
            let mut msg = String::with_capacity(uri.len() + 64);
            msg.push_str("size mismatch for '");
            msg.push_str(uri);
            msg.push_str("': expected ");
            error::push_u64(&mut msg, expected_size);
            msg.push_str(", got ");
            error::push_u64(&mut msg, meta.len());
            return Err(ExecError::new("size_mismatch", msg, 2));
        }

        let actual_hex = sha256::digest_reader(&mut file)?;
        lock::verify_open_file_identity(&file, &canonical_file, &identity)?;
        if target_path != canonical_file {
            let post_meta = fs::metadata(&target_path).map_err(|err| {
                let shown = target_path.to_string_lossy();
                ExecError::io(error::io_err_msg("failed to stat ", &shown, &err))
            })?;
            if lock::FileIdentity::from_metadata(&post_meta) != identity {
                return Err(ExecError::new(
                    "file_changed",
                    error::concat_parts(&["resource '", uri, "' changed during verification"]),
                    2,
                ));
            }
        }

        if actual_hex != expected_hex {
            return Err(ExecError::new(
                "sha256_mismatch",
                error::concat_parts(&[
                    "sha256 mismatch for '",
                    uri,
                    "': expected ",
                    expected_hex,
                    ", got ",
                    &actual_hex,
                ]),
                2,
            ));
        }

        verified_rows.push((uri.to_string(), actual_hex, expected_size));
    }

    json::sort_by(&mut verified_rows, |a, b| a.0.cmp(&b.0));
    Ok(verified_rows)
}

pub fn verify_skill_manifest_write_json(
    root: &Path,
    raw_json: &str,
    out: &mut String,
) -> ExecResult<()> {
    let verified_rows = verify_skill_manifest_rows(root, raw_json)?;
    out.push_str(r#"{"ok":true,"verified":["#);
    for (idx, (uri, sha, size)) in verified_rows.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(r#"{"sha256":"#);
        json::write_escaped_string(sha, out);
        out.push_str(r#","size":"#);
        error::push_u64(out, *size);
        out.push_str(r#","uri":"#);
        json::write_escaped_string(uri, out);
        out.push('}');
    }
    out.push_str("]}");
    Ok(())
}

pub fn verify_skill_manifest_str(root: &Path, raw_json: &str) -> ExecResult<JsonValue> {
    let verified_rows = verify_skill_manifest_rows(root, raw_json)?;
    let verified_json = verified_rows
        .into_iter()
        .map(|(uri, sha, size)| {
            let mut m = BTreeMap::new();
            m.insert("uri".to_string(), JsonValue::string(uri));
            m.insert("sha256".to_string(), JsonValue::string(sha));
            m.insert("size".to_string(), JsonValue::u64(size));
            JsonValue::Object(m)
        })
        .collect();

    let mut out = BTreeMap::new();
    out.insert("ok".to_string(), JsonValue::Bool(true));
    out.insert("verified".to_string(), JsonValue::Array(verified_json));
    Ok(JsonValue::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-skill-manifest-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn verifies_valid_manifest_and_sorts_output() {
        let dir = make_temp_dir("ok");
        fs::create_dir_all(dir.join("references")).expect("mkdir refs");
        let skill_bytes = b"# Skill\n";
        let ref_bytes = b"reference body";
        fs::write(dir.join("SKILL.md"), skill_bytes).expect("write skill");
        fs::write(dir.join("references/guide.md"), ref_bytes).expect("write ref");

        let manifest = format!(
            r#"{{"resources":[{{"uri":"references/guide.md","digest":"sha256:{}","size":{}}},{{"uri":"SKILL.md","digest":"sha256:{}","size":{}}}]}}"#,
            sha256::digest_hex(ref_bytes),
            ref_bytes.len(),
            sha256::digest_hex(skill_bytes),
            skill_bytes.len()
        );
        let res = verify_skill_manifest_str(&dir, &manifest).expect("verify ok");
        let obj = res.as_object().expect("obj");
        assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
        let verified = match obj.get("verified") {
            Some(JsonValue::Array(arr)) => arr,
            _ => panic!("verified array"),
        };
        assert_eq!(verified.len(), 2);
        assert_eq!(
            verified[0]
                .as_object()
                .and_then(|m| m.get("uri"))
                .and_then(JsonValue::as_str),
            Some("SKILL.md")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_path_escape_symlink_escape_secret_size_and_sha_mismatch() {
        let dir = make_temp_dir("err");
        let outside = make_temp_dir("outside");
        let outside_file = outside.join("secret.txt");
        fs::write(&outside_file, b"outside").expect("write outside");

        let skill_bytes = b"hello";
        fs::write(dir.join("SKILL.md"), skill_bytes).expect("write skill");
        let skill_sha = sha256::digest_hex(skill_bytes);

        let traversal = format!(
            r#"{{"resources":[{{"uri":"../outside.txt","digest":"sha256:{skill_sha}","size":5}}]}}"#
        );
        assert_eq!(
            verify_skill_manifest_str(&dir, &traversal)
                .expect_err("traversal")
                .code,
            "path_escape"
        );

        #[cfg(unix)]
        {
            let link_path = dir.join("escape-link.md");
            std::os::unix::fs::symlink(&outside_file, &link_path).expect("symlink");
            let sym_manifest = format!(
                r#"{{"resources":[{{"uri":"escape-link.md","digest":"sha256:{}","size":7}}]}}"#,
                sha256::digest_hex(b"outside")
            );
            assert_eq!(
                verify_skill_manifest_str(&dir, &sym_manifest)
                    .expect_err("symlink escape")
                    .code,
                "path_escape"
            );
        }

        fs::write(dir.join(".env"), b"KEY=1").expect("write .env");
        let secret_manifest = format!(
            r#"{{"resources":[{{"uri":".env","digest":"sha256:{}","size":5}}]}}"#,
            sha256::digest_hex(b"KEY=1")
        );
        assert_eq!(
            verify_skill_manifest_str(&dir, &secret_manifest)
                .expect_err("secret")
                .code,
            "forbidden_path"
        );

        let size_err = format!(
            r#"{{"resources":[{{"uri":"SKILL.md","digest":"sha256:{skill_sha}","size":99}}]}}"#
        );
        assert_eq!(
            verify_skill_manifest_str(&dir, &size_err)
                .expect_err("size")
                .code,
            "size_mismatch"
        );

        let sha_err = format!(
            r#"{{"resources":[{{"uri":"SKILL.md","digest":"sha256:{}","size":5}}]}}"#,
            "f".repeat(64)
        );
        assert_eq!(
            verify_skill_manifest_str(&dir, &sha_err)
                .expect_err("sha")
                .code,
            "sha256_mismatch"
        );

        let dynamic = r#"{"resources":"dynamic"}"#;
        assert_eq!(
            verify_skill_manifest_str(&dir, dynamic)
                .expect_err("dynamic")
                .code,
            "invalid_manifest"
        );

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }
}
