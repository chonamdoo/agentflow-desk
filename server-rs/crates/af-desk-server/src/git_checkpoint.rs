use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

pub use af_desk_db::session_purge::{
    checkpoint_ref_component as ref_component, legacy_ref_component,
};
use af_desk_db::write::new_uuid;
use tokio::io::AsyncWriteExt;

pub use crate::isolated_git::{configure_isolated_git_cmd, run_isolated_git};

const CHECKPOINT_ROOT: &str = "refs/codeden/checkpoints";
const CHECKPOINT_CLEANUP_TIMEOUT: Duration = Duration::from_secs(15);

pub struct TempIndexDir(pub PathBuf);

impl TempIndexDir {
    pub fn create(tag: &str) -> Result<Self, String> {
        let short: String = ref_component(tag).chars().take(24).collect();
        let path = std::env::temp_dir().join(format!("codeden-idx-{short}-{}", new_uuid()));
        fs::create_dir_all(&path).map_err(|e| format!("Failed to create temp index dir: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
        }
        Ok(Self(path))
    }

    pub fn index_file(&self) -> PathBuf {
        self.0.join("index")
    }
}

impl Drop for TempIndexDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn checkpoint_ref(session_id: &str, index: i64) -> String {
    format!("{CHECKPOINT_ROOT}/{}/{index}", ref_component(session_id))
}

pub fn session_checkpoint_prefix(session_id: &str) -> String {
    format!("{CHECKPOINT_ROOT}/{}/", ref_component(session_id))
}

fn legacy_session_checkpoint_prefix(session_id: &str) -> String {
    format!("{CHECKPOINT_ROOT}/{}/", legacy_ref_component(session_id))
}

fn has_valid_checkpoint_suffix(prefix: &str, ref_name: &str) -> bool {
    ref_name
        .strip_prefix(prefix)
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

pub fn is_session_checkpoint_ref(session_id: &str, ref_name: &str) -> bool {
    if session_id.trim().is_empty() {
        return false;
    }
    has_valid_checkpoint_suffix(&session_checkpoint_prefix(session_id), ref_name)
}

fn is_legacy_session_checkpoint_ref(session_id: &str, ref_name: &str) -> bool {
    if session_id.trim().is_empty() {
        return false;
    }
    has_valid_checkpoint_suffix(&legacy_session_checkpoint_prefix(session_id), ref_name)
}

pub async fn max_session_checkpoint_ref_index(top: &Path, session_id: &str) -> Option<i64> {
    if session_id.trim().is_empty() {
        return None;
    }
    let pattern = format!("{CHECKPOINT_ROOT}/{}", ref_component(session_id));
    let prefix = session_checkpoint_prefix(session_id);
    let out = run_isolated_git(top, &["for-each-ref", "--format=%(refname)", &pattern])
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.trim().strip_prefix(&prefix))
        .filter(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|suffix| suffix.parse::<i64>().ok())
        .max()
}

pub fn is_valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn zero_oid_for(new_oid: &str) -> Result<String, String> {
    if !is_valid_oid(new_oid) {
        return Err("invalid oid".to_string());
    }
    Ok("0".repeat(new_oid.len()))
}

pub async fn ref_exists(top: &Path, ref_name: &str) -> bool {
    run_isolated_git(top, &["show-ref", "--verify", "--quiet", ref_name])
        .await
        .is_ok_and(|out| out.status.success())
}

pub async fn update_checkpoint_ref_cas(
    top: &Path,
    session_id: &str,
    ref_name: &str,
    new_oid: &str,
    expected_old_oid: Option<&str>,
    message: &str,
) -> Result<(), String> {
    if !is_session_checkpoint_ref(session_id, ref_name) {
        return Err(format!(
            "ref outside session checkpoint namespace: {ref_name}"
        ));
    }
    if !is_valid_oid(new_oid) {
        return Err("invalid new oid".to_string());
    }
    let old_oid = match expected_old_oid {
        Some(old) => {
            if !is_valid_oid(old) || old.len() != new_oid.len() {
                return Err("invalid expected old oid".to_string());
            }
            old.to_string()
        }
        None => zero_oid_for(new_oid)?,
    };
    let out = run_isolated_git(
        top,
        &["update-ref", "-m", message, ref_name, new_oid, &old_oid],
    )
    .await?;
    if !out.status.success() {
        return Err(format!(
            "git update-ref CAS failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckpointCleanupReport {
    pub deleted_refs: Vec<String>,
    pub skipped_repos: usize,
    pub failed_refs: usize,
}

async fn resolve_repo_common_dir(top: &Path) -> PathBuf {
    let resolved = run_isolated_git(top, &["rev-parse", "--git-common-dir"])
        .await
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|raw| !raw.is_empty())
        .map(|raw| {
            let p = PathBuf::from(raw);
            if p.is_relative() { top.join(p) } else { p }
        })
        .unwrap_or_else(|| top.to_path_buf());
    tokio::fs::canonicalize(&resolved).await.unwrap_or(resolved)
}

async fn commit_belongs_to_session(top: &Path, target: &str, session_id: &str) -> bool {
    let expected_line = format!("Session: {session_id}");
    let out = run_isolated_git(top, &["log", "-1", "--format=%B", target]).await;
    match out {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line.trim_end_matches('\r') == expected_line),
        _ => false,
    }
}

pub async fn cleanup_session_checkpoint_refs(
    repo_candidates: &[PathBuf],
    session_id: &str,
    recorded_refs: &[String],
    verify_commit_owner: bool,
) -> CheckpointCleanupReport {
    let mut report = CheckpointCleanupReport::default();
    if session_id.trim().is_empty() {
        return report;
    }
    let current_prefix = session_checkpoint_prefix(session_id);
    let legacy_prefix = legacy_session_checkpoint_prefix(session_id);
    let has_distinct_legacy = legacy_prefix != current_prefix;
    let pattern = format!("{CHECKPOINT_ROOT}/{}", ref_component(session_id));
    let mut seen_common_dirs = HashSet::new();

    for candidate in repo_candidates {
        if candidate.as_os_str().is_empty()
            || !tokio::fs::metadata(candidate)
                .await
                .is_ok_and(|meta| meta.is_dir())
        {
            report.skipped_repos += 1;
            continue;
        }
        let Ok(top) = git_top_level(candidate).await else {
            report.skipped_repos += 1;
            continue;
        };
        let common_dir = resolve_repo_common_dir(&top).await;
        if !seen_common_dirs.insert(common_dir) {
            continue;
        }

        let mut targets: BTreeMap<String, Option<String>> = BTreeMap::new();
        let listed = run_isolated_git(
            &top,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                &pattern,
            ],
        )
        .await;
        match listed {
            Ok(out) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    let mut parts = line.split_whitespace();
                    let Some(ref_name) = parts.next() else {
                        continue;
                    };
                    let oid = parts.next();
                    if !is_session_checkpoint_ref(session_id, ref_name) {
                        continue;
                    }
                    let expected = oid.filter(|s| is_valid_oid(s)).map(ToString::to_string);
                    let owner_target = expected.as_deref().unwrap_or(ref_name);
                    if verify_commit_owner
                        && !commit_belongs_to_session(&top, owner_target, session_id).await
                    {
                        continue;
                    }
                    targets.insert(ref_name.to_string(), expected);
                }
            }
            _ => {
                for ref_name in recorded_refs {
                    if is_session_checkpoint_ref(session_id, ref_name)
                        && ref_exists(&top, ref_name).await
                        && (!verify_commit_owner
                            || commit_belongs_to_session(&top, ref_name, session_id).await)
                    {
                        targets.entry(ref_name.clone()).or_insert(None);
                    }
                }
            }
        }

        if has_distinct_legacy {
            for ref_name in recorded_refs {
                if !is_legacy_session_checkpoint_ref(session_id, ref_name) {
                    continue;
                }
                let oid = run_isolated_git(&top, &["rev-parse", "--verify", "--quiet", ref_name])
                    .await
                    .ok()
                    .filter(|out| out.status.success())
                    .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
                    .filter(|s| is_valid_oid(s));
                let Some(oid) = oid else {
                    continue;
                };
                if commit_belongs_to_session(&top, &oid, session_id).await {
                    targets.entry(ref_name.clone()).or_insert(Some(oid));
                }
            }
        }

        if targets.is_empty() {
            continue;
        }
        let mut stdin_buf = String::new();
        for (ref_name, expected_oid) in &targets {
            if ref_name
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
            {
                continue;
            }
            match expected_oid.as_deref() {
                Some(oid) => stdin_buf.push_str(&format!("delete {ref_name} {oid}\n")),
                None => stdin_buf.push_str(&format!("delete {ref_name}\n")),
            }
        }
        if stdin_buf.is_empty() {
            continue;
        }
        let deleted = tokio::time::timeout(
            CHECKPOINT_CLEANUP_TIMEOUT,
            run_isolated_git_env(
                &top,
                &["update-ref", "--stdin"],
                &[],
                Some(stdin_buf.as_bytes()),
            ),
        )
        .await;
        match deleted {
            Ok(Ok(out)) if out.status.success() => {
                report.deleted_refs.extend(targets.into_keys());
            }
            _ => {
                report.failed_refs += targets.len();
            }
        }
    }

    report
}

pub async fn run_isolated_git_env(
    workdir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    stdin_bytes: Option<&[u8]>,
) -> Result<std::process::Output, String> {
    let mut cmd = crate::git_env::git_tokio_command();
    configure_isolated_git_cmd(&mut cmd, workdir);
    cmd.kill_on_drop(true);
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.args(args);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;
    if let Some(input) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin
            .write_all(input)
            .await
            .map_err(|e| format!("Failed to write git stdin: {e}"))?;
        drop(stdin);
    }
    child
        .wait_with_output()
        .await
        .map_err(|e| format!("Failed to wait for git: {e}"))
}

pub async fn git_top_level(workdir: &Path) -> Result<PathBuf, String> {
    let out = run_isolated_git(workdir, &["rev-parse", "--show-toplevel"]).await?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if raw.is_empty() {
        return Err("Not a git repository".to_string());
    }
    Ok(PathBuf::from(raw))
}

pub async fn snapshot_tree(top: &Path, session_id: &str) -> Result<String, String> {
    let tmp = TempIndexDir::create(session_id)?;
    let idx = tmp.index_file();
    let idx_s = idx.to_string_lossy().into_owned();
    let tmp_s = tmp.0.to_string_lossy().into_owned();
    let envs = [
        ("GIT_INDEX_FILE", idx_s.as_str()),
        ("TMPDIR", tmp_s.as_str()),
    ];
    let add = run_isolated_git_env(top, &["add", "-A", "--", "."], &envs, None).await?;
    if !add.status.success() {
        return Err(format!(
            "git add failed: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        ));
    }
    let write = run_isolated_git_env(top, &["write-tree"], &envs, None).await?;
    if !write.status.success() {
        return Err(format!(
            "git write-tree failed: {}",
            String::from_utf8_lossy(&write.stderr).trim()
        ));
    }
    let tree = String::from_utf8_lossy(&write.stdout).trim().to_string();
    if tree.is_empty() {
        return Err("git write-tree returned empty tree sha".to_string());
    }
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn git_ok(dir: &Path, args: &[&str]) -> String {
        let out = run_isolated_git(dir, args).await.expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    async fn init_temp_repo(label: &str) -> (PathBuf, String, String) {
        let dir = std::env::temp_dir().join(format!("af-cp-test-{label}-{}", new_uuid()));
        fs::create_dir_all(&dir).expect("create temp repo");
        git_ok(&dir, &["init", "-b", "main"]).await;
        let envs = [
            ("GIT_AUTHOR_NAME", "Test"),
            ("GIT_AUTHOR_EMAIL", "test@localhost"),
            ("GIT_COMMITTER_NAME", "Test"),
            ("GIT_COMMITTER_EMAIL", "test@localhost"),
        ];
        fs::write(dir.join("a.txt"), "one").expect("write a.txt");
        git_ok(&dir, &["add", "a.txt"]).await;
        let c1 = run_isolated_git_env(&dir, &["commit", "-m", "one"], &envs, None)
            .await
            .expect("commit one");
        assert!(c1.status.success());
        let sha1 = git_ok(&dir, &["rev-parse", "HEAD"]).await;
        fs::write(dir.join("a.txt"), "two").expect("write a.txt v2");
        git_ok(&dir, &["add", "a.txt"]).await;
        let c2 = run_isolated_git_env(&dir, &["commit", "-m", "two"], &envs, None)
            .await
            .expect("commit two");
        assert!(c2.status.success());
        let sha2 = git_ok(&dir, &["rev-parse", "HEAD"]).await;
        (dir, sha1, sha2)
    }

    #[tokio::test]
    async fn checkpoint_ref_cas_rejects_mismatch_and_outside_namespace() {
        let (repo, sha1, sha2) = init_temp_repo("cas").await;
        let r0 = checkpoint_ref("s-cas", 0);

        update_checkpoint_ref_cas(&repo, "s-cas", &r0, &sha1, None, "create")
            .await
            .expect("initial cas create");
        assert_eq!(git_ok(&repo, &["rev-parse", &r0]).await, sha1);

        assert!(
            update_checkpoint_ref_cas(&repo, "s-cas", &r0, &sha2, None, "dup-create")
                .await
                .is_err()
        );
        assert_eq!(git_ok(&repo, &["rev-parse", &r0]).await, sha1);

        let wrong_old = "a".repeat(sha1.len());
        assert!(
            update_checkpoint_ref_cas(&repo, "s-cas", &r0, &sha2, Some(&wrong_old), "mismatch")
                .await
                .is_err()
        );
        assert_eq!(git_ok(&repo, &["rev-parse", &r0]).await, sha1);

        update_checkpoint_ref_cas(&repo, "s-cas", &r0, &sha2, Some(&sha1), "advance")
            .await
            .expect("matching cas update");
        assert_eq!(git_ok(&repo, &["rev-parse", &r0]).await, sha2);

        for bad_ref in [
            "refs/heads/main".to_string(),
            checkpoint_ref("other", 0),
            format!("{}../other/0", session_checkpoint_prefix("s-cas")),
            format!("{}notdigits", session_checkpoint_prefix("s-cas")),
        ] {
            assert!(
                update_checkpoint_ref_cas(&repo, "s-cas", &bad_ref, &sha1, None, "bad")
                    .await
                    .is_err(),
                "expected rejection for {bad_ref}"
            );
        }
        assert_eq!(git_ok(&repo, &["rev-parse", "refs/heads/main"]).await, sha2);
        let _ = fs::remove_dir_all(&repo);
    }

    #[tokio::test]
    async fn cleanup_removes_only_target_session_refs_and_skips_missing_repo() {
        let (repo, sha1, sha2) = init_temp_repo("cleanup").await;
        let target_0 = checkpoint_ref("s-del", 0);
        let target_1 = checkpoint_ref("s-del", 1);
        let sibling = checkpoint_ref("s-del-other", 0);
        let prefix_twin = checkpoint_ref("s-del2", 0);
        let other = checkpoint_ref("s-keep", 0);
        let same_name_branch = "refs/heads/s-del";

        update_checkpoint_ref_cas(&repo, "s-del", &target_0, &sha1, None, "cp")
            .await
            .expect("t0");
        update_checkpoint_ref_cas(&repo, "s-del", &target_1, &sha2, None, "cp")
            .await
            .expect("t1");
        update_checkpoint_ref_cas(&repo, "s-del-other", &sibling, &sha1, None, "cp")
            .await
            .expect("sibling");
        update_checkpoint_ref_cas(&repo, "s-del2", &prefix_twin, &sha1, None, "cp")
            .await
            .expect("twin");
        update_checkpoint_ref_cas(&repo, "s-keep", &other, &sha1, None, "cp")
            .await
            .expect("other");
        git_ok(&repo, &["update-ref", same_name_branch, &sha1]).await;

        let wt_dir = std::env::temp_dir().join(format!("af-cp-wt-{}", new_uuid()));
        git_ok(
            &repo,
            &["worktree", "add", "--detach", &wt_dir.to_string_lossy()],
        )
        .await;

        let tampered_recorded = vec![
            target_0.clone(),
            "refs/heads/main".to_string(),
            same_name_branch.to_string(),
            other.clone(),
            format!("{}../s-keep/0", session_checkpoint_prefix("s-del")),
        ];
        let report = cleanup_session_checkpoint_refs(
            &[wt_dir.clone(), repo.clone()],
            "s-del",
            &tampered_recorded,
            false,
        )
        .await;
        assert_eq!(
            report.deleted_refs,
            vec![target_0.clone(), target_1.clone()]
        );
        assert_eq!(report.failed_refs, 0);

        assert!(!ref_exists(&repo, &target_0).await);
        assert!(!ref_exists(&repo, &target_1).await);
        assert_eq!(git_ok(&repo, &["rev-parse", &sibling]).await, sha1);
        assert_eq!(git_ok(&repo, &["rev-parse", &prefix_twin]).await, sha1);
        assert_eq!(git_ok(&repo, &["rev-parse", &other]).await, sha1);
        assert_eq!(git_ok(&repo, &["rev-parse", "refs/heads/main"]).await, sha2);
        assert_eq!(git_ok(&repo, &["rev-parse", same_name_branch]).await, sha1);

        let missing = repo.join("does-not-exist");
        let missing_report = cleanup_session_checkpoint_refs(&[missing], "s-del", &[], false).await;
        assert_eq!(missing_report.skipped_repos, 1);
        assert_eq!(missing_report.failed_refs, 0);

        let _ = git_ok(
            &repo,
            &["worktree", "remove", "--force", &wt_dir.to_string_lossy()],
        )
        .await;
        let _ = fs::remove_dir_all(&wt_dir);
        let _ = fs::remove_dir_all(&repo);
    }

    #[tokio::test]
    async fn ref_component_is_injective_and_protects_underscore_session_and_legacy_commits() {
        let (repo, sha1, _sha2) = init_temp_repo("injective").await;
        assert_ne!(ref_component("s.1"), ref_component("s_1"));
        assert_ne!(ref_component("s.1"), ref_component("s/1"));
        assert_ne!(
            ref_component("s_1--x0000000000000000"),
            ref_component("s.1")
        );
        assert_eq!(ref_component("s_1"), "s_1");
        assert_eq!(ref_component("s-1"), "s-1");

        let dot_ref = checkpoint_ref("s.1", 0);
        let under_ref = checkpoint_ref("s_1", 0);
        assert_ne!(dot_ref, under_ref);

        let tree = git_ok(&repo, &["rev-parse", "HEAD^{tree}"]).await;
        let envs = [
            ("GIT_AUTHOR_NAME", "Test"),
            ("GIT_AUTHOR_EMAIL", "test@localhost"),
            ("GIT_COMMITTER_NAME", "Test"),
            ("GIT_COMMITTER_EMAIL", "test@localhost"),
        ];
        let mk_commit = |session_id: &str| {
            let repo = repo.clone();
            let tree = tree.clone();
            let msg = format!("AgentFlow checkpoint 0\n\nSession: {session_id}\n");
            async move {
                let out = run_isolated_git_env(
                    &repo,
                    &["commit-tree", &tree, "-F", "-"],
                    &envs,
                    Some(msg.as_bytes()),
                )
                .await
                .expect("commit-tree");
                assert!(out.status.success());
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            }
        };
        let dot_commit = mk_commit("s.1").await;
        let under_commit = mk_commit("s_1").await;

        update_checkpoint_ref_cas(&repo, "s.1", &dot_ref, &dot_commit, None, "cp")
            .await
            .expect("dot ref");
        update_checkpoint_ref_cas(&repo, "s_1", &under_ref, &under_commit, None, "cp")
            .await
            .expect("under ref");

        let report = cleanup_session_checkpoint_refs(
            std::slice::from_ref(&repo),
            "s.1",
            std::slice::from_ref(&under_ref),
            true,
        )
        .await;
        assert_eq!(report.deleted_refs, vec![dot_ref.clone()]);
        assert_eq!(report.failed_refs, 0);
        assert!(!ref_exists(&repo, &dot_ref).await);
        assert_eq!(
            git_ok(&repo, &["rev-parse", &under_ref]).await,
            under_commit
        );

        let legacy_dot_ref = "refs/codeden/checkpoints/s_1/1".to_string();
        let legacy_dot_commit = mk_commit("s.1").await;
        git_ok(&repo, &["update-ref", &legacy_dot_ref, &legacy_dot_commit]).await;
        let legacy_report = cleanup_session_checkpoint_refs(
            std::slice::from_ref(&repo),
            "s.1",
            &[under_ref.clone(), legacy_dot_ref.clone()],
            true,
        )
        .await;
        assert_eq!(legacy_report.deleted_refs, vec![legacy_dot_ref.clone()]);
        assert!(!ref_exists(&repo, &legacy_dot_ref).await);
        assert_eq!(
            git_ok(&repo, &["rev-parse", &under_ref]).await,
            under_commit
        );

        assert!(is_valid_oid(&sha1));
        let _ = fs::remove_dir_all(&repo);
    }
}
