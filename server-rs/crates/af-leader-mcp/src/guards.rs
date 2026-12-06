use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use crate::config::{BridgeError, MAX_HANDOVER_WRITE_BYTES, err, map_err};
use crate::process::run_command_bounded;
use crate::redact::redact_text;

fn overlaps(a: &Path, b: &Path) -> bool {
    a == b || a.starts_with(b) || b.starts_with(a)
}

fn canon(p: &Path, code: &'static str) -> Result<PathBuf, BridgeError> {
    map_err(fs::canonicalize(p), code)
}

#[cfg(unix)]
fn current_euid() -> Result<u32, BridgeError> {
    use std::os::unix::fs::MetadataExt;
    static CACHED: OnceLock<u32> = OnceLock::new();
    if let Some(&uid) = CACHED.get() {
        return Ok(uid);
    }
    let detected = fs::metadata("/proc/self")
        .ok()
        .map(|m| m.uid())
        .or_else(|| {
            let out = std::process::Command::new("/usr/bin/id")
                .arg("-u")
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().parse().ok())
                .flatten()
        });
    let uid = detected.ok_or_else(|| BridgeError::new("euid_unavailable", "No euid"))?;
    let _ = CACHED.set(uid);
    Ok(uid)
}

#[cfg(not(unix))]
fn current_euid() -> Result<u32, BridgeError> {
    Ok(0)
}

fn ensure_dir_0700(
    dir: &Path,
    uid: u32,
    check_mode: bool,
    code: &'static str,
) -> Result<(), BridgeError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return err("symlink_rejected", "Not a dir");
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.uid() != uid || (check_mode && (meta.mode() & 0o022) != 0) {
                    return err("permission_denied", "Bad dir owner/mode");
                }
            }
            #[cfg(not(unix))]
            let _ = (uid, check_mode);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut b = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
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
    let ps = path
        .to_str()
        .ok_or_else(|| BridgeError::new("invalid_path", "Non-UTF-8"))?;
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
    let out = run_command_bounded(
        git_bin,
        &ga,
        &[("GIT_OPTIONAL_LOCKS", "0")],
        None,
        to,
        16 * 1024,
    )?;
    if !out.success {
        return err("git_rev_parse_failed", out.stderr.trim());
    }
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
        let p = Path::new(r);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            path.join(p)
        }
    };
    let (top, gd, cd) = (
        canon(&abs(ls[0]), "git_path_canonicalize_failed")?,
        canon(&abs(ls[1]), "git_path_canonicalize_failed")?,
        canon(&abs(ls[2]), "git_path_canonicalize_failed")?,
    );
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
    let rel = map_err(
        norm.strip_prefix(tmp_root)
            .or_else(|_| norm.strip_prefix(&canon_tmp)),
        "outside_tmp_af_boundary",
    )?;
    let target = canon_tmp.join(rel);
    if !in_tmp_af(&target, &canon_tmp) {
        return err("outside_tmp_af_boundary", "Must sit under /tmp/af-*");
    }
    let mut existing = PathBuf::new();
    for comp in norm.components() {
        let next = existing.join(comp.as_os_str());
        if fs::symlink_metadata(&next).is_ok() {
            existing = next;
        } else {
            break;
        }
    }
    let canon_ex = canon(&existing, "path_canonicalize_failed")?;
    if canon_ex != canon_tmp && !in_tmp_af(&canon_ex, &canon_tmp) {
        return err("outside_tmp_af_boundary", "Escaped /tmp/af-*");
    }

    let main_ref = main_opt.unwrap_or_else(|| top.clone());
    if overlaps(&target, &canon_repo)
        || overlaps(&target, &top)
        || overlaps(&target, &main_ref)
        || overlaps(&target, &cd)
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
    ensure_dir_0700(handover_root, uid, true, "handover_root_create_failed")?;
    let canon_root = canon(handover_root, "handover_root_canonicalize_failed")?;

    let t = raw_path.trim();
    if t.is_empty() || t.contains('\0') {
        return err("invalid_handover_path", "Empty handover path");
    }
    let p = Path::new(t);
    let rel = if p.is_absolute() {
        map_err(
            p.strip_prefix(handover_root)
                .or_else(|_| p.strip_prefix(&canon_root)),
            "outside_handover_root",
        )?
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
                let s = s
                    .to_str()
                    .ok_or_else(|| BridgeError::new("invalid_handover_path", "UTF-8"))?;
                if !s.is_empty() {
                    segs.push(s.to_string());
                }
            }
        }
    }
    if segs.is_empty() {
        return err("invalid_handover_path", "Missing filename");
    }

    let mut cur_dir = canon_root.clone();
    for seg in &segs[..segs.len() - 1] {
        cur_dir.push(seg);
        ensure_dir_0700(&cur_dir, uid, false, "handover_dir_create_failed")?;
    }
    let target = cur_dir.join(&segs[segs.len() - 1]);
    match fs::symlink_metadata(&target) {
        Ok(m) if !m.file_type().is_symlink() && !m.file_type().is_file() => {
            return err("non_regular_file_rejected", "Not regular");
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return err("handover_inspect_failed", format!("{e}")),
    }

    let redacted = redact_text(content);
    let was_redacted = redacted != content;
    let bytes = redacted.as_bytes();
    if bytes.len() > MAX_HANDOVER_WRITE_BYTES {
        return err("handover_payload_too_large", "Payload > 1 MiB");
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW).mode(0o600);
    }
    let mut file = opts.open(&target).map_err(|e| {
        #[cfg(unix)]
        let code = if e.raw_os_error() == Some(libc::ELOOP) {
            "symlink_rejected"
        } else {
            "handover_open_failed"
        };
        #[cfg(not(unix))]
        let code = "handover_open_failed";
        BridgeError::new(code, format!("{e}"))
    })?;
    let meta = map_err(file.metadata(), "handover_inspect_failed")?;
    if !meta.is_file() {
        return err("non_regular_file_rejected", "Not regular file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != uid {
            return err("handover_permission_denied", "Owner mismatch");
        }
    }
    map_err(
        file.write_all(bytes).and_then(|()| file.sync_all()),
        "handover_write_failed",
    )?;
    let canon_target = canon(&target, "handover_canonicalize_failed")?;
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return err("outside_handover_root", "Escaped /tmp/af-handover");
    }
    Ok((canon_target, bytes.len(), was_redacted))
}

pub fn validate_head_sha_40_hex(sha: &str) -> Result<String, BridgeError> {
    let t = sha.trim();
    if t.len() != 40 || !t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return err("invalid_head_sha", "Must be 40 lowercase hex chars");
    }
    Ok(t.to_string())
}

pub fn build_pr_merge_args(
    pr: &str,
    repo: Option<&str>,
    approved_sha: &str,
) -> Result<Vec<String>, BridgeError> {
    let valid_sha = validate_head_sha_40_hex(approved_sha)?;
    let mut args = vec!["pr".into(), "merge".into(), pr.into()];
    if let Some(r) = repo {
        args.extend(["--repo".into(), r.into()]);
    }
    args.extend(["--merge".into(), "--match-head-commit".into(), valid_sha]);
    Ok(args)
}
