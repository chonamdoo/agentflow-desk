use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::str;

use af_desk_db::bot_workflows::{MAX_HANDED_INPUT_BYTES, cap_value, valid_rel_path};
use af_desk_db::workflow_trials::TrialEffectWrite;
use af_protocol::policy::{
    fold_path_case, is_protected_write_target, resolve_path_for_policy_strict,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const MAX_SNAPSHOT_FILE_BYTES: u64 = 1_048_576;
pub const MAX_TOTAL_OVERLAY_BYTES: usize = 8 * 1_048_576;

pub struct TrialOverlayFs {
    workspace_root: Option<PathBuf>,
    protected_login_dirs: Vec<String>,
    read_snapshots: BTreeMap<String, Vec<u8>>,
    overlay_writes: BTreeMap<String, Vec<u8>>,
    total_bytes: usize,
    effects: Vec<TrialEffectWrite>,
}

pub(super) fn normalize_rel_path(rel_path: &str) -> Result<(String, Vec<OsString>), &'static str> {
    let rel = valid_rel_path(rel_path, "relPath").map_err(|_| "E_WF_UNSAFE_PATH")?;
    let mut parts = Vec::new();
    for comp in Path::new(&rel).components() {
        match comp {
            Component::Normal(part) => parts.push(part.to_os_string()),
            _ => return Err("E_WF_UNSAFE_PATH"),
        }
    }
    if parts.is_empty() {
        return Err("E_WF_UNSAFE_PATH");
    }
    let normalized = parts
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let key = if cfg!(any(target_os = "macos", windows)) {
        fold_path_case(&normalized)
    } else {
        normalized
    };
    Ok((key, parts))
}

impl TrialOverlayFs {
    pub fn new(workspace_root: Option<PathBuf>, protected_login_dirs: Vec<String>) -> Self {
        Self {
            workspace_root,
            protected_login_dirs,
            read_snapshots: BTreeMap::new(),
            overlay_writes: BTreeMap::new(),
            total_bytes: 0,
            effects: Vec::new(),
        }
    }

    fn resolve_target_path(&self, parts: &[OsString]) -> Result<(PathBuf, PathBuf), &'static str> {
        let Some(root) = self.workspace_root.as_ref() else {
            return Err("E_WF_WORKSPACE_UNAVAILABLE");
        };
        let Some(resolved_root) = resolve_path_for_policy_strict(root) else {
            return Err("E_WF_WORKSPACE_UNAVAILABLE");
        };
        let mut target = root.clone();
        for part in parts {
            target.push(part);
            if let Ok(meta) = fs::symlink_metadata(&target)
                && meta.file_type().is_symlink()
            {
                return Err("E_WF_UNSAFE_PATH");
            }
        }
        if is_protected_write_target(&target.to_string_lossy(), &self.protected_login_dirs) {
            return Err("E_WF_UNSAFE_PATH");
        }
        Ok((resolved_root, target))
    }

    fn load_disk_snapshot_into_cache(
        &mut self,
        rel: &str,
        parts: &[OsString],
    ) -> Result<(), &'static str> {
        let (resolved_root, target) = self.resolve_target_path(parts)?;
        let Some(resolved_target) = resolve_path_for_policy_strict(&target) else {
            return Err("E_WF_FILE_READ_FAILED");
        };
        if is_protected_write_target(
            &resolved_target.to_string_lossy(),
            &self.protected_login_dirs,
        ) || !resolved_target.starts_with(&resolved_root)
        {
            return Err("E_WF_UNSAFE_PATH");
        }
        let sym_meta =
            fs::symlink_metadata(&resolved_target).map_err(|_| "E_WF_FILE_READ_FAILED")?;
        if !sym_meta.file_type().is_file() {
            return Err("E_WF_FILE_READ_FAILED");
        }
        let file = File::open(&resolved_target).map_err(|_| "E_WF_FILE_READ_FAILED")?;
        let open_meta = file.metadata().map_err(|_| "E_WF_FILE_READ_FAILED")?;
        if !open_meta.file_type().is_file() || open_meta.len() > MAX_SNAPSHOT_FILE_BYTES {
            return Err("E_WF_FILE_TOO_LARGE");
        }
        let mut bytes = Vec::new();
        file.take(MAX_SNAPSHOT_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "E_WF_FILE_READ_FAILED")?;
        if bytes.len() as u64 > MAX_SNAPSHOT_FILE_BYTES {
            return Err("E_WF_FILE_TOO_LARGE");
        }
        let _ = str::from_utf8(&bytes).map_err(|_| "E_WF_FILE_NOT_UTF8")?;
        if self.total_bytes.saturating_add(bytes.len()) > MAX_TOTAL_OVERLAY_BYTES {
            return Err("E_WF_OVERLAY_LIMIT_EXCEEDED");
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes.len());
        self.read_snapshots.insert(rel.to_string(), bytes);
        Ok(())
    }

    pub fn read_file_snapshot(
        &mut self,
        rel_path: &str,
    ) -> Result<(Value, usize, bool), &'static str> {
        let (rel, parts) = normalize_rel_path(rel_path)?;
        if let Some(bytes) = self.overlay_writes.get(&rel) {
            let text = str::from_utf8(bytes).map_err(|_| "E_WF_FILE_NOT_UTF8")?;
            return Ok(cap_value(
                Value::String(text.to_string()),
                MAX_HANDED_INPUT_BYTES,
            ));
        }
        if let Some(bytes) = self.read_snapshots.get(&rel) {
            let text = str::from_utf8(bytes).map_err(|_| "E_WF_FILE_NOT_UTF8")?;
            return Ok(cap_value(
                Value::String(text.to_string()),
                MAX_HANDED_INPUT_BYTES,
            ));
        }
        self.load_disk_snapshot_into_cache(&rel, &parts)?;
        let bytes = self
            .read_snapshots
            .get(&rel)
            .ok_or("E_WF_FILE_READ_FAILED")?;
        let text = str::from_utf8(bytes).map_err(|_| "E_WF_FILE_NOT_UTF8")?;
        Ok(cap_value(
            Value::String(text.to_string()),
            MAX_HANDED_INPUT_BYTES,
        ))
    }

    pub fn write_overlay_file(
        &mut self,
        rel_path: &str,
        content: &str,
        step_index: i64,
        captured_at: i64,
    ) -> Result<(String, usize), &'static str> {
        let (rel, parts) = normalize_rel_path(rel_path)?;
        if self.workspace_root.is_some() {
            let (resolved_root, target) = self.resolve_target_path(&parts)?;
            if target.try_exists().map_err(|_| "E_WF_UNSAFE_PATH")? {
                if !target.is_file() {
                    return Err("E_WF_UNSAFE_PATH");
                }
                let Some(resolved_target) = resolve_path_for_policy_strict(&target) else {
                    return Err("E_WF_UNSAFE_PATH");
                };
                if is_protected_write_target(
                    &resolved_target.to_string_lossy(),
                    &self.protected_login_dirs,
                ) || !resolved_target.starts_with(&resolved_root)
                {
                    return Err("E_WF_UNSAFE_PATH");
                }
            } else if let Some(parent) = target.parent()
                && parent.exists()
            {
                if !parent.is_dir() {
                    return Err("E_WF_UNSAFE_PATH");
                }
                let Some(resolved_parent) = resolve_path_for_policy_strict(parent) else {
                    return Err("E_WF_UNSAFE_PATH");
                };
                if is_protected_write_target(
                    &resolved_parent.to_string_lossy(),
                    &self.protected_login_dirs,
                ) || !resolved_parent.starts_with(&resolved_root)
                {
                    return Err("E_WF_UNSAFE_PATH");
                }
            }
        }
        let prefix = format!("{rel}/");
        if rel
            .match_indices('/')
            .any(|(end, _)| self.overlay_writes.contains_key(&rel[..end]))
            || self
                .overlay_writes
                .keys()
                .any(|key| key.starts_with(&prefix))
        {
            return Err("E_WF_UNSAFE_PATH");
        }
        let bytes = content.as_bytes().to_vec();
        if bytes.len() as u64 > MAX_SNAPSHOT_FILE_BYTES {
            return Err("E_WF_FILE_TOO_LARGE");
        }
        let prev_len = self.overlay_writes.get(&rel).map(Vec::len).unwrap_or(0);
        let next_total = self
            .total_bytes
            .saturating_sub(prev_len)
            .saturating_add(bytes.len());
        if next_total > MAX_TOTAL_OVERLAY_BYTES {
            return Err("E_WF_OVERLAY_LIMIT_EXCEEDED");
        }
        self.total_bytes = next_total;
        let payload_sha = sha256_hex(&bytes);
        let payload_bytes = bytes.len();
        self.overlay_writes.insert(rel, bytes);
        let effect_index = self.effects.len() as i64;
        self.effects.push(TrialEffectWrite {
            step_index,
            effect_index,
            effect_kind: "file.write".into(),
            disposition: "overlay".into(),
            target_label: rel_path.to_string(),
            payload_sha256: payload_sha.clone(),
            payload_bytes: payload_bytes as i64,
            captured_at,
        });
        Ok((payload_sha, payload_bytes))
    }

    pub fn record_simulated_effect(
        &mut self,
        effect_kind: &str,
        disposition: &str,
        target_label: &str,
        payload_bytes_src: &[u8],
        step_index: i64,
        captured_at: i64,
    ) {
        let effect_index = self.effects.len() as i64;
        self.effects.push(TrialEffectWrite {
            step_index,
            effect_index,
            effect_kind: effect_kind.into(),
            disposition: disposition.into(),
            target_label: target_label.into(),
            payload_sha256: sha256_hex(payload_bytes_src),
            payload_bytes: payload_bytes_src.len() as i64,
            captured_at,
        });
    }

    pub fn has_overlay_file(&self, rel_path: &str) -> bool {
        normalize_rel_path(rel_path)
            .ok()
            .is_some_and(|(rel, _)| self.overlay_writes.contains_key(&rel))
    }

    pub fn overlay_file_bytes(&self, rel_path: &str) -> Option<usize> {
        normalize_rel_path(rel_path)
            .ok()
            .and_then(|(rel, _)| self.overlay_writes.get(&rel).map(Vec::len))
    }

    pub fn overlay_file_text(&self, rel_path: &str) -> Option<String> {
        normalize_rel_path(rel_path).ok().and_then(|(rel, _)| {
            self.overlay_writes
                .get(&rel)
                .map(|b| String::from_utf8_lossy(b).into_owned())
        })
    }

    pub fn check_preserve_invariants(
        &mut self,
        preserve: &BTreeSet<String>,
    ) -> Result<(), &'static str> {
        let need_count = preserve.contains("link_count");
        let need_outside = preserve.contains("text_outside_href");
        if !need_count && !need_outside {
            return Ok(());
        }
        let paths: Vec<_> = self
            .effects
            .iter()
            .filter(|e| e.effect_kind == "file.write")
            .map(|e| e.target_label.clone())
            .collect();
        for path in paths {
            let (rel, parts) = normalize_rel_path(&path)?;
            if !self.read_snapshots.contains_key(&rel) && self.workspace_root.is_some() {
                let _ = self.load_disk_snapshot_into_cache(&rel, &parts);
            }
            let Some(orig_bytes) = self.read_snapshots.get(&rel) else {
                return Err("invariant_violation");
            };
            let Some(new_bytes) = self.overlay_writes.get(&rel) else {
                return Err("invariant_violation");
            };
            let orig_text = str::from_utf8(orig_bytes).map_err(|_| "invariant_violation")?;
            let new_text = str::from_utf8(new_bytes).map_err(|_| "invariant_violation")?;
            let (orig_count, orig_outside) = extract_links_and_outside_text(orig_text);
            let (new_count, new_outside) = extract_links_and_outside_text(new_text);
            if need_count && new_count < orig_count {
                return Err("invariant_violation");
            }
            if need_outside && new_outside != orig_outside {
                return Err("invariant_violation");
            }
        }
        Ok(())
    }

    pub fn into_effects(self) -> Vec<TrialEffectWrite> {
        self.effects
    }
}

pub fn extract_links_and_outside_text(text: &str) -> (usize, String) {
    let mut count = 0usize;
    let mut outside = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut md_close_bracket_cursor = 0usize;
    let mut md_close_paren_cursor = 0usize;
    let mut md_dead_until = 0usize;
    let mut html_dead_until = 0usize;

    while i < len {
        let b = bytes[i];
        if (b == b'h' || b == b'H') && i >= html_dead_until {
            if let Some((next_i, has_url, replacement)) = parse_html_href_at(bytes, i) {
                if has_url {
                    count += 1;
                }
                outside.push_str(&replacement);
                i = next_i;
                continue;
            }
            if i + 4 < len && bytes[i..i + 4].eq_ignore_ascii_case(b"href") {
                let mut j = i + 4;
                while j < len && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= len || bytes[j] != b'=' {
                    html_dead_until = j;
                }
            }
        }
        if b == b'[' && i >= md_dead_until {
            if md_close_bracket_cursor <= i {
                md_close_bracket_cursor = i + 1;
                while md_close_bracket_cursor < len {
                    let cb = bytes[md_close_bracket_cursor];
                    if cb == b'\n' || cb == b']' {
                        break;
                    }
                    md_close_bracket_cursor += 1;
                }
            }
            if md_close_bracket_cursor < len && bytes[md_close_bracket_cursor] == b']' {
                if md_close_bracket_cursor + 1 < len && bytes[md_close_bracket_cursor + 1] == b'(' {
                    if md_close_paren_cursor <= md_close_bracket_cursor + 1 {
                        md_close_paren_cursor = md_close_bracket_cursor + 2;
                        while md_close_paren_cursor < len {
                            let cp = bytes[md_close_paren_cursor];
                            if cp == b'\n' || cp == b')' {
                                break;
                            }
                            md_close_paren_cursor += 1;
                        }
                    }
                    if md_close_paren_cursor < len && bytes[md_close_paren_cursor] == b')' {
                        let label = &text[i + 1..md_close_bracket_cursor];
                        let url = &text[md_close_bracket_cursor + 2..md_close_paren_cursor];
                        if !url.trim().is_empty() {
                            count += 1;
                        }
                        outside.push('[');
                        outside.push_str(label);
                        outside.push_str("]()");
                        i = md_close_paren_cursor + 1;
                        continue;
                    }
                    md_dead_until = md_close_paren_cursor;
                }
            } else {
                md_dead_until = md_close_bracket_cursor;
            }
        }
        let ch = text[i..].chars().next().unwrap_or('\0');
        outside.push(ch);
        i += ch.len_utf8();
    }
    (count, outside)
}

fn parse_html_href_at(bytes: &[u8], start: usize) -> Option<(usize, bool, String)> {
    let len = bytes.len();
    if start + 5 > len || !bytes[start..start + 4].eq_ignore_ascii_case(b"href") {
        return None;
    }
    let mut j = start + 4;
    while j < len && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j >= len || bytes[j] != b'=' {
        return None;
    }
    j += 1;
    while j < len && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j >= len {
        return None;
    }
    let first = bytes[j];
    if first == b'"' || first == b'\'' {
        let quote = first;
        let url_start = j + 1;
        let mut url_end = url_start;
        while url_end < len && bytes[url_end] != quote {
            url_end += 1;
        }
        if url_end >= len {
            return None;
        }
        let has_url = !bytes[url_start..url_end]
            .iter()
            .all(u8::is_ascii_whitespace);
        let q = quote as char;
        return Some((url_end + 1, has_url, format!("href={q}{q}")));
    }
    let url_start = j;
    let mut url_end = url_start;
    while url_end < len && !bytes[url_end].is_ascii_whitespace() && bytes[url_end] != b'>' {
        url_end += 1;
    }
    if url_end == url_start {
        return None;
    }
    Some((url_end, true, "href=".to_string()))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}
