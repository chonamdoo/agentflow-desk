use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

use crate::config::{BridgeError, MAX_HANDOVER_WRITE_BYTES, err, map_err, miss};
use crate::process::{ToolEnvProfile, run_cmd_ok};
use crate::redact::redact_text;

fn overlaps(a: &Path, b: &Path) -> bool {
    a == b || a.starts_with(b) || b.starts_with(a)
}
fn canon(p: &Path, code: &'static str) -> Result<PathBuf, BridgeError> {
    map_err(fs::canonicalize(p), code)
}

#[cfg(unix)]
fn current_euid() -> Result<u32, BridgeError> {
    static CACHED: OnceLock<u32> = OnceLock::new();
    let uid = *CACHED.get_or_init(|| {
        fs::metadata("/proc/self")
            .ok()
            .map(|m| m.uid())
            .or_else(|| {
                let o = std::process::Command::new("/usr/bin/id")
                    .arg("-u")
                    .output()
                    .ok()?;
                o.status
                    .success()
                    .then(|| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
                    .flatten()
            })
            .unwrap_or(u32::MAX)
    });
    if uid == u32::MAX {
        err("euid_unavailable", "No euid")
    } else {
        Ok(uid)
    }
}

#[cfg(not(unix))]
fn current_euid() -> Result<u32, BridgeError> {
    Ok(0)
}

fn ensure_dir_0700(dir: &Path, uid: u32, code: &'static str) -> Result<(), BridgeError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return err("symlink_rejected", "Not a dir");
            }
            #[cfg(unix)]
            if meta.uid() != uid || (meta.mode() & 0o022) != 0 {
                return err("permission_denied", "Bad dir owner/mode");
            }
            #[cfg(not(unix))]
            let _ = uid;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut b = fs::DirBuilder::new();
            #[cfg(unix)]
            b.mode(0o700);
            map_err(b.create(dir), code)
        }
        Err(e) => err("handover_inspect_failed", format!("{e}")),
    }
}

pub fn normalize_abs_path(raw: &str) -> Result<PathBuf, BridgeError> {
    let t = raw.trim();
    if t.is_empty() || t.contains('\0') || !Path::new(t).is_absolute() {
        return err("invalid_path", format!("Invalid abs path: {t}"));
    }
    let mut out = PathBuf::new();
    for comp in Path::new(t).components() {
        match comp {
            Component::ParentDir => return err("path_traversal_rejected", "No '..'"),
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Ok(out)
}

fn check_ancestors_no_symlinks(path: &Path, req_exists: bool) -> Result<(), BridgeError> {
    let comps: Vec<Component<'_>> = path.components().collect();
    if comps.is_empty() {
        return err("invalid_path", "Empty path");
    }
    let mut cur = PathBuf::new();
    for (idx, comp) in comps.iter().enumerate() {
        match comp {
            Component::ParentDir => return err("path_traversal_rejected", "No '..'"),
            Component::CurDir => continue,
            Component::RootDir | Component::Prefix(_) => {
                cur.push(comp.as_os_str());
                continue;
            }
            Component::Normal(seg) => cur.push(seg),
        }
        let is_last = idx + 1 == comps.len();
        match fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => {
                if cfg!(target_os = "macos")
                    && !is_last
                    && matches!(cur.to_str(), Some("/var" | "/tmp" | "/etc"))
                {
                    continue;
                }
                return err("symlink_rejected", format!("Symlink: {}", cur.display()));
            }
            Ok(m) if !is_last && !m.file_type().is_dir() => return err("invalid_path", "Not dir"),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return if req_exists {
                    err("path_not_found", "Missing")
                } else {
                    Ok(())
                };
            }
            Err(e) => return err("path_inspect_failed", format!("{e}")),
        }
    }
    Ok(())
}

fn in_tmp_af(canon_path: &Path, canon_tmp: &Path) -> bool {
    let Ok(rel) = canon_path.strip_prefix(canon_tmp) else {
        return false;
    };
    matches!(rel.components().next().and_then(|c| match c { Component::Normal(s) => s.to_str(), _ => None }), Some(n) if n.starts_with("af-") && n.len() > 3 && n != "af-handover")
}

fn git_worktree_info(
    git_bin: &str,
    path: &Path,
    to: Duration,
) -> Result<(PathBuf, PathBuf, PathBuf, Option<PathBuf>), BridgeError> {
    let ps = miss(path.to_str(), "invalid_path", "Non-UTF-8")?;
    let ga = [
        "-C",
        ps,
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "rev-parse",
        "--show-toplevel",
        "--git-dir",
        "--git-common-dir",
    ];
    let out = run_cmd_ok(
        git_bin,
        &ga,
        ToolEnvProfile::Git,
        None,
        to,
        16 * 1024,
        "git_rev_parse_failed",
    )?;
    let ls: Vec<&str> = out
        .stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if ls.len() < 3 {
        return err("git_rev_parse_failed", "Incomplete rev-parse");
    }
    let abs = |r: &str| {
        if Path::new(r).is_absolute() {
            PathBuf::from(r)
        } else {
            path.join(r)
        }
    };
    let top = canon(&abs(ls[0]), "git_path_canonicalize_failed")?;
    let gd = canon(&abs(ls[1]), "git_path_canonicalize_failed")?;
    let cd = canon(&abs(ls[2]), "git_path_canonicalize_failed")?;
    let main = (cd.file_name().and_then(|n| n.to_str()) == Some(".git"))
        .then(|| cd.parent().map(Path::to_path_buf))
        .flatten();
    Ok((top, gd, cd, main))
}

pub fn verify_worktree_create_paths(
    git_bin: &str,
    repo_path: &str,
    wt_path: &str,
    tmp_root: &Path,
    to: Duration,
) -> Result<(PathBuf, PathBuf, PathBuf), BridgeError> {
    let canon_repo = canon(&normalize_abs_path(repo_path)?, "invalid_repo_path")?;
    if !canon_repo.is_dir() {
        return err("invalid_repo_path", "repo_path not dir");
    }
    let (top, _, cd, main_opt) = git_worktree_info(git_bin, &canon_repo, to)?;
    let norm = normalize_abs_path(wt_path)?;
    let canon_tmp = canon(tmp_root, "tmp_root_unavailable")?;
    check_ancestors_no_symlinks(&norm, false)?;
    match fs::symlink_metadata(&norm) {
        Ok(_) => return err("worktree_already_exists", "Target exists"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return err("path_inspect_failed", format!("{e}")),
    }
    let rel = norm
        .strip_prefix(tmp_root)
        .or_else(|_| norm.strip_prefix(&canon_tmp));
    let target = canon_tmp.join(map_err(rel, "outside_tmp_af_boundary")?);
    if !in_tmp_af(&target, &canon_tmp) {
        return err("outside_tmp_af_boundary", "Must sit under /tmp/af-*");
    }
    let mut existing = PathBuf::new();
    for comp in norm.components() {
        let next = existing.join(comp.as_os_str());
        if fs::symlink_metadata(&next).is_err() {
            break;
        }
        existing = next;
    }
    let canon_ex = canon(&existing, "path_canonicalize_failed")?;
    if canon_ex != canon_tmp && !in_tmp_af(&canon_ex, &canon_tmp) {
        return err("outside_tmp_af_boundary", "Escaped /tmp/af-*");
    }
    let main_ref = main_opt.unwrap_or_else(|| top.clone());
    if [canon_repo.as_path(), &top, &main_ref, &cd]
        .iter()
        .any(|p| overlaps(&target, p))
    {
        return err("worktree_overlaps_main_checkout", "Overlaps main checkout");
    }
    Ok((canon_repo, target, main_ref))
}

pub fn verify_linked_worktree_cwd(
    git_bin: &str,
    raw_cwd: &str,
    tmp_root: &Path,
    to: Duration,
) -> Result<PathBuf, BridgeError> {
    let norm = normalize_abs_path(raw_cwd)?;
    check_ancestors_no_symlinks(&norm, true)?;
    let meta = map_err(fs::symlink_metadata(&norm), "invalid_worker_cwd")?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return err("invalid_worker_cwd", "Worker cwd not dir");
    }
    let canon_cwd = canon(&norm, "invalid_worker_cwd")?;
    let canon_tmp = canon(tmp_root, "tmp_root_unavailable")?;
    if !in_tmp_af(&canon_cwd, &canon_tmp) {
        return err("cwd_outside_tmp_af", "Worker cwd outside /tmp/af-*");
    }
    let (top, gd, cd, main_opt) = git_worktree_info(git_bin, &canon_cwd, to)?;
    if gd == cd {
        return err("cwd_not_linked_worktree", "git-dir == git-common-dir");
    }
    if !in_tmp_af(&top, &canon_tmp) {
        return err("cwd_outside_tmp_af", "Toplevel outside /tmp/af-*");
    }
    if overlaps(&canon_cwd, &cd) || main_opt.as_ref().is_some_and(|m| overlaps(&canon_cwd, m)) {
        return err("cwd_is_main_checkout", "Overlaps main checkout");
    }
    Ok(canon_cwd)
}

pub fn write_handover_file_safe(
    handover_root: &Path,
    raw_path: &str,
    content: &str,
) -> Result<(PathBuf, usize, bool), BridgeError> {
    let uid = current_euid()?;
    check_ancestors_no_symlinks(handover_root, false)?;
    ensure_dir_0700(handover_root, uid, "handover_root_create_failed")?;
    let canon_root = canon(handover_root, "handover_root_canonicalize_failed")?;

    let t = raw_path.trim();
    if t.is_empty() || t.contains('\0') {
        return err("invalid_handover_path", "Empty path");
    }
    let p = Path::new(t);
    let rel = if p.is_absolute() {
        let stripped = p
            .strip_prefix(handover_root)
            .or_else(|_| p.strip_prefix(&canon_root));
        map_err(stripped, "outside_handover_root")?
    } else {
        p
    };
    let mut segs = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return err("path_traversal_rejected", "Forbidden component");
            }
            Component::CurDir => {}
            Component::Normal(s) => {
                let s = miss(s.to_str(), "invalid_handover_path", "UTF-8")?;
                if !s.is_empty() {
                    segs.push(s.to_string());
                }
            }
        }
    }
    let (fname, parents) = miss(
        segs.split_last(),
        "invalid_handover_path",
        "Missing filename",
    )?;

    let mut cur_dir = canon_root.clone();
    for seg in parents {
        cur_dir.push(seg);
        ensure_dir_0700(&cur_dir, uid, "handover_dir_create_failed")?;
    }
    check_ancestors_no_symlinks(&cur_dir, true)?;
    let canon_dir = canon(&cur_dir, "handover_canonicalize_failed")?;
    if !canon_dir.starts_with(&canon_root) {
        return err("outside_handover_root", "Escaped root");
    }

    let target = canon_dir.join(fname);
    if matches!(fs::symlink_metadata(&target), Ok(m) if !m.file_type().is_symlink() && !m.file_type().is_file())
    {
        return err("non_regular_file_rejected", "Not regular");
    }

    let redacted = redact_text(content);
    let (was_redacted, bytes) = (redacted != content, redacted.as_bytes());
    if bytes.len() > MAX_HANDOVER_WRITE_BYTES {
        return err("handover_payload_too_large", "Payload > 1 MiB");
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600);
    let mut file = opts.open(&target).map_err(|e| {
        #[cfg(unix)]
        if e.raw_os_error() == Some(libc::ELOOP) {
            return BridgeError::new("symlink_rejected", format!("{e}"));
        }
        BridgeError::new("handover_open_failed", format!("{e}"))
    })?;
    let meta = map_err(file.metadata(), "handover_inspect_failed")?;
    if !meta.is_file() {
        return err("non_regular_file_rejected", "Not regular file");
    }
    #[cfg(unix)]
    if meta.uid() != uid {
        return err("handover_permission_denied", "Owner mismatch");
    } else if meta.nlink() != 1 {
        return err("hardlink_rejected", "Hardlinked target forbidden");
    }
    let canon_target = canon(&target, "handover_canonicalize_failed")?;
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return err("outside_handover_root", "Escaped /tmp/af-handover");
    }
    let w = file
        .set_len(0)
        .and_then(|()| file.write_all(bytes))
        .and_then(|()| file.sync_all());
    map_err(w, "handover_write_failed")?;
    Ok((canon_target, bytes.len(), was_redacted))
}

pub fn validate_head_sha_40_hex(sha: &str) -> Result<String, BridgeError> {
    let t = sha.trim();
    if t.len() != 40 || !t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return err("invalid_head_sha", "40 lowercase hex");
    }
    Ok(t.to_string())
}

pub fn build_pr_merge_args(
    pr: &str,
    repo: Option<&str>,
    approved_sha: &str,
) -> Result<Vec<String>, BridgeError> {
    let sha = validate_head_sha_40_hex(approved_sha)?;
    let mut args = vec!["pr".into(), "merge".into(), pr.into()];
    if let Some(r) = repo {
        args.extend(["--repo".into(), r.into()]);
    }
    args.extend(["--merge".into(), "--match-head-commit".into(), sha]);
    Ok(args)
}
