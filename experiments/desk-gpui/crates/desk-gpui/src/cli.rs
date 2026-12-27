use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use std::path::{Component, Path, PathBuf};

pub const DEFAULT_REMOTE_ATTACH_PORT: u16 = 4327;
pub const DEFAULT_SERVER_PORT: u16 = 4317;
pub const WORKTREE_REFUSED_EXIT_CODE: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliDiffScope {
    Session,
    Uncommitted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeLaunchDecision {
    pub effective_home: Option<PathBuf>,
    pub effective_port: Option<u16>,
}

#[derive(Debug, Clone, Parser)]
#[command(name = "desk-gpui", about = "Nara GPUI workbench")]
pub struct Args {
    #[arg(long)]
    pub url: Option<String>,

    #[arg(long, env = "DESK_TOKEN", hide_env_values = true)]
    pub token: Option<String>,

    #[arg(long)]
    pub token_file: Option<PathBuf>,

    #[arg(long, alias = "data-dir")]
    pub home: Option<PathBuf>,

    #[arg(long)]
    pub port: Option<u16>,

    #[arg(long, num_args = 0..=1, default_missing_value = "", value_name = "NAME")]
    pub worktree: Option<String>,

    #[arg(long, default_value_t = false)]
    pub no_autostart: bool,

    #[arg(long)]
    pub server_entry: Option<PathBuf>,

    #[arg(long)]
    pub node_bin: Option<PathBuf>,

    #[arg(long, alias = "remote")]
    pub remote_ssh: Option<String>,

    #[arg(long)]
    pub remote_ssh_key: Option<PathBuf>,

    #[arg(long)]
    pub ssh_port: Option<u16>,

    #[arg(long, default_value_t = DEFAULT_REMOTE_ATTACH_PORT)]
    pub remote_attach_port: u16,

    #[arg(long, hide = true, default_value = "ssh")]
    pub ssh_bin: PathBuf,

    #[arg(long)]
    pub session_id: Option<String>,

    #[arg(long)]
    pub live_boxing: bool,

    #[arg(long)]
    pub pty_id: Option<String>,

    #[arg(long)]
    pub state_file: Option<PathBuf>,

    #[arg(long, value_enum, default_value = "session")]
    pub diff_scope: CliDiffScope,

    #[arg(long)]
    pub bench_report: Option<PathBuf>,

    #[arg(long)]
    pub pty_marker: Option<String>,

    #[arg(long)]
    pub auto_quit_after_ms: Option<u64>,
}

impl Args {
    pub fn is_remote_mode(&self) -> bool {
        self.remote_ssh
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
    }

    pub fn validate_mode(&self) -> Result<()> {
        if !self.is_remote_mode() {
            return Ok(());
        }
        if self.token.as_deref().is_some_and(|t| !t.trim().is_empty()) {
            bail!(
                "--token cannot be combined with --remote-ssh (install tokens never leave the VM)"
            );
        }
        if self.token_file.is_some() {
            bail!("--token-file cannot be combined with --remote-ssh");
        }
        if self.server_entry.is_some() {
            bail!("--server-entry cannot be combined with --remote-ssh");
        }
        if self.url.is_some() {
            bail!("--url cannot be combined with --remote-ssh");
        }
        if self.remote_attach_port == 0 {
            bail!("--remote-attach-port must be non-zero");
        }
        Ok(())
    }

    pub fn apply_worktree_decision(&mut self, decision: &WorktreeLaunchDecision) {
        self.home = decision.effective_home.clone();
        self.port = decision.effective_port;
    }

    pub fn resolve_explicit_token(&self) -> Result<Option<String>> {
        if self.is_remote_mode() {
            self.validate_mode()?;
            return Ok(None);
        }
        if let Some(token) = &self.token {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed.to_string()));
            }
        }
        if let Some(path) = &self.token_file {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read token file {}", path.display()))?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                bail!("token file {} is empty", path.display());
            }
            return Ok(Some(trimmed.to_string()));
        }
        Ok(None)
    }
}

pub fn find_linked_worktree_root(start: &Path) -> Option<PathBuf> {
    let resolved = if start.is_absolute() {
        start.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(start)
    };
    for dir in resolved.ancestors() {
        let dot_git = dir.join(".git");
        let Ok(meta) = std::fs::metadata(&dot_git) else {
            continue;
        };
        if meta.is_file() {
            return is_linked_worktree_git_file(&dot_git).then(|| dir.to_path_buf());
        }
        if meta.is_dir() {
            return None;
        }
    }
    None
}

fn is_linked_worktree_git_file(dot_git_file: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(dot_git_file) else {
        return false;
    };
    let Some(first_line) = raw.lines().next() else {
        return false;
    };
    let Some(gitdir) = first_line.trim().strip_prefix("gitdir:") else {
        return false;
    };
    is_worktree_gitdir(gitdir)
}

fn is_worktree_gitdir(gitdir: &str) -> bool {
    let trimmed = gitdir.trim();
    if trimmed.is_empty() {
        return false;
    }
    let normalized = trimmed.replace('\\', "/");
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() < 2 {
        return false;
    }
    let parent = segments[segments.len() - 2];
    let leaf = segments[segments.len() - 1];
    if parent != "worktrees" || matches!(leaf, "." | "..") {
        return false;
    }
    let after_last_git = match segments.iter().rposition(|&s| s == ".git") {
        Some(idx) => &segments[idx + 1..],
        None => &segments[..],
    };
    !after_last_git.contains(&"modules")
}

fn is_agentflow_desk_repo_root(root: &Path) -> bool {
    root.join("experiments")
        .join("desk-gpui")
        .join("Cargo.toml")
        .is_file()
}

fn detect_guarded_worktree_root(cwd: &Path, exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(exe_wt) = exe.and_then(find_linked_worktree_root) {
        return Some(exe_wt);
    }
    find_linked_worktree_root(cwd).filter(|root| is_agentflow_desk_repo_root(root))
}

pub fn check_current_process_worktree_guard(args: &Args) -> Result<WorktreeLaunchDecision> {
    let cwd = std::env::current_dir().context(
        "refused: failed to determine current working directory for worktree launch guard",
    )?;
    let current_exe = std::env::current_exe().ok();
    check_worktree_launch_guard(&cwd, current_exe.as_deref(), args)
}

pub fn check_worktree_launch_guard(
    cwd: &Path,
    exe: Option<&Path>,
    args: &Args,
) -> Result<WorktreeLaunchDecision> {
    let user_home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let temp_dir = std::env::temp_dir();
    check_worktree_launch_guard_with(cwd, exe, args, user_home.as_deref(), &temp_dir)
}

pub fn check_worktree_launch_guard_with(
    cwd: &Path,
    exe: Option<&Path>,
    args: &Args,
    user_home: Option<&Path>,
    temp_dir: &Path,
) -> Result<WorktreeLaunchDecision> {
    let linked_worktree_root = detect_guarded_worktree_root(cwd, exe);

    if args.is_remote_mode() {
        return Ok(WorktreeLaunchDecision {
            effective_home: args.home.clone(),
            effective_port: args.port,
        });
    }

    let explicit_home = args.home.as_deref().filter(|path| {
        path.to_str()
            .map_or(!path.as_os_str().is_empty(), |s| !s.trim().is_empty())
    });

    if let Some(wt_name) = &args.worktree {
        let effective_home = match explicit_home {
            Some(path) => {
                if is_primary_desk_home(path, cwd, user_home) {
                    bail!(
                        "refused: --worktree cannot target primary Nara data directory ({}); omit --data-dir or pass an isolated directory",
                        path.display()
                    );
                }
                path.to_path_buf()
            }
            None => {
                let anchor = linked_worktree_root.as_deref().unwrap_or(cwd);
                derive_worktree_home(wt_name, anchor, temp_dir)
            }
        };
        let effective_port = match args.port {
            Some(DEFAULT_SERVER_PORT) => {
                bail!(
                    "refused: --worktree cannot bind primary Nara port {}; omit --port for an ephemeral port or pass a distinct --port",
                    DEFAULT_SERVER_PORT
                );
            }
            Some(port) => port,
            None => 0,
        };
        return Ok(WorktreeLaunchDecision {
            effective_home: Some(effective_home),
            effective_port: Some(effective_port),
        });
    }

    if let Some(wt_root) = linked_worktree_root {
        let Some(home_path) = explicit_home else {
            bail!(
                "refused: unisolated local launch from linked git worktree ({}). Re-run with `--worktree`, pass explicit isolated `--data-dir <PATH> --port <PORT>` (not ~/.agentflow-desk or port {}), or attach with `--remote <SSH_TARGET>`",
                wt_root.display(),
                DEFAULT_SERVER_PORT
            );
        };
        if is_primary_desk_home(home_path, cwd, user_home) {
            bail!(
                "refused: linked git worktree ({}) cannot target primary Nara data directory ({}). Re-run with `--worktree` or an isolated `--data-dir <PATH> --port <PORT>`",
                wt_root.display(),
                home_path.display()
            );
        }
        let Some(port) = args.port else {
            bail!(
                "refused: linked git worktree ({}) requires an explicit isolated `--port <PORT>` (0 or != {}) alongside `--data-dir`, or re-run with `--worktree`",
                wt_root.display(),
                DEFAULT_SERVER_PORT
            );
        };
        if port == DEFAULT_SERVER_PORT {
            bail!(
                "refused: linked git worktree ({}) cannot bind primary Nara port {}. Use `--port 0`, a distinct `--port`, or `--worktree`",
                wt_root.display(),
                DEFAULT_SERVER_PORT
            );
        }
        return Ok(WorktreeLaunchDecision {
            effective_home: Some(home_path.to_path_buf()),
            effective_port: Some(port),
        });
    }

    Ok(WorktreeLaunchDecision {
        effective_home: args.home.clone(),
        effective_port: args.port,
    })
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn canonicalize_existing_prefix(path: &Path) -> PathBuf {
    let normalized = normalize_lexical(path);
    let mut existing = normalized.as_path();
    let mut tail = Vec::new();
    loop {
        if let Ok(canon) = std::fs::canonicalize(existing) {
            let mut result = canon;
            for segment in tail.into_iter().rev() {
                result.push(segment);
            }
            return result;
        }
        let Some(file_name) = existing.file_name() else {
            return normalized;
        };
        tail.push(file_name.to_os_string());
        let Some(parent) = existing.parent() else {
            return normalized;
        };
        existing = parent;
    }
}

fn resolve_against_cwd(cwd: &Path, candidate: &Path) -> PathBuf {
    let abs = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        cwd.join(candidate)
    };
    canonicalize_existing_prefix(&abs)
}

fn is_primary_desk_home(candidate: &Path, cwd: &Path, user_home: Option<&Path>) -> bool {
    let Some(home) = user_home else {
        return false;
    };
    let resolved_candidate = resolve_against_cwd(cwd, candidate);
    for name in [".agentflow-desk", ".codeden"] {
        let primary = resolve_against_cwd(cwd, &home.join(name));
        if resolved_candidate == primary || resolved_candidate.starts_with(&primary) {
            return true;
        }
    }
    false
}

fn sanitize_worktree_slug(raw: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            slug.push(ch);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    let capped: String = trimmed.chars().take(48).collect();
    let final_slug = capped.trim_matches('-');
    if final_slug.is_empty() {
        "worktree".to_string()
    } else {
        final_slug.to_string()
    }
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn derive_worktree_home(wt_name: &str, context_path: &Path, temp_dir: &Path) -> PathBuf {
    let trimmed = wt_name.trim();
    let slug = if !trimmed.is_empty() {
        sanitize_worktree_slug(trimmed)
    } else {
        let base = context_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(sanitize_worktree_slug)
            .unwrap_or_else(|| "worktree".to_string());
        let canonical = canonicalize_existing_prefix(context_path);
        let hash = fnv1a_32(canonical.to_string_lossy().as_bytes());
        format!("{base}-{hash:08x}")
    };
    temp_dir.join("agentflow-desk-worktrees").join(slug)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn hides_desk_token_env_value_in_help() {
        let cmd = Args::command();
        let token_arg = cmd
            .get_arguments()
            .find(|arg| arg.get_id() == "token")
            .expect("token arg");
        assert!(token_arg.is_hide_env_values_set());

        let mut test_cmd = Args::command();
        let help = test_cmd.render_help().to_string();
        assert!(help.contains("[env: DESK_TOKEN]"));
        assert!(!help.contains("DESK_TOKEN="));
    }

    #[test]
    fn parses_server_autostart_flags() {
        let defaults = Args::try_parse_from(["desk-gpui"]).expect("parse defaults");
        assert!(!defaults.no_autostart);
        assert!(defaults.server_entry.is_none());
        assert!(defaults.node_bin.is_none());
        assert!(!defaults.is_remote_mode());

        let parsed = Args::try_parse_from([
            "desk-gpui",
            "--no-autostart",
            "--server-entry",
            "/tmp/desk-server/cli.js",
            "--node-bin",
            "/opt/homebrew/bin/node",
        ])
        .expect("parse server flags");
        assert!(parsed.no_autostart);
        assert_eq!(
            parsed.server_entry,
            Some(PathBuf::from("/tmp/desk-server/cli.js"))
        );
        assert_eq!(
            parsed.node_bin,
            Some(PathBuf::from("/opt/homebrew/bin/node"))
        );
    }

    #[test]
    fn cli_remote_ssh_parses_and_rejects_incompatible_local_flags() {
        let remote = Args::try_parse_from([
            "desk-gpui",
            "--remote-ssh",
            "afdesk@10.6.4.21",
            "--remote-ssh-key",
            "/tmp/afdesk_fwd_key",
            "--remote-attach-port",
            "4327",
        ])
        .expect("parse remote flags");
        assert!(remote.is_remote_mode());
        assert!(remote.validate_mode().is_ok());

        for bad_argv in [
            vec![
                "desk-gpui",
                "--remote-ssh",
                "afdesk@vm",
                "--token",
                "local-tok",
            ],
            vec![
                "desk-gpui",
                "--remote-ssh",
                "afdesk@vm",
                "--token-file",
                "/tmp/tok",
            ],
            vec![
                "desk-gpui",
                "--remote-ssh",
                "afdesk@vm",
                "--server-entry",
                "/tmp/cli.js",
            ],
            vec![
                "desk-gpui",
                "--remote-ssh",
                "afdesk@vm",
                "--url",
                "http://127.0.0.1:4317",
            ],
        ] {
            let parsed = Args::try_parse_from(bad_argv).expect("clap parse");
            assert!(parsed.validate_mode().is_err());
        }
    }

    struct TempFixture {
        root: PathBuf,
    }

    impl TempFixture {
        fn new(label: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "desk-gpui-cli-guard-{label}-{}-{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("create temp fixture root");
            Self { root }
        }
    }

    impl Drop for TempFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn create_agentflow_linked_worktree(wt_root: &Path, name: &str) {
        let cargo_dir = wt_root.join("experiments").join("desk-gpui");
        std::fs::create_dir_all(&cargo_dir).expect("create experiments/desk-gpui");
        std::fs::write(cargo_dir.join("Cargo.toml"), "[workspace]\n").expect("write Cargo.toml");
        std::fs::write(
            wt_root.join(".git"),
            format!("gitdir: /tmp/fake-main/.git/worktrees/{name}\n"),
        )
        .expect("write .git file");
    }

    #[test]
    fn linked_worktree_without_worktree_flag_is_refused() {
        let fixture = TempFixture::new("refused");
        let wt_root = fixture.root.join("wt-alpha");
        create_agentflow_linked_worktree(&wt_root, "wt-alpha");
        let nested = wt_root.join("experiments").join("desk-gpui");
        let exe_in_wt = nested.join("target").join("debug").join("desk-gpui");

        let user_home = fixture.root.join("user-home");
        let temp_base = fixture.root.join("tmp");
        std::fs::create_dir_all(&user_home).expect("create user home");
        std::fs::create_dir_all(&temp_base).expect("create temp base");

        let args = Args::try_parse_from(["desk-gpui"]).expect("parse args");
        for (cwd, exe) in [
            (wt_root.as_path(), None),
            (nested.as_path(), None),
            (user_home.as_path(), Some(exe_in_wt.as_path())),
        ] {
            let err =
                check_worktree_launch_guard_with(cwd, exe, &args, Some(&user_home), &temp_base)
                    .expect_err("linked worktree without --worktree must be refused");
            let msg = err.to_string();
            assert!(msg.contains("refused:"), "missing refused prefix: {msg}");
            assert!(msg.contains("--worktree"), "missing --worktree hint: {msg}");
        }
    }

    #[test]
    fn linked_worktree_with_worktree_flag_derives_isolated_home_and_ephemeral_port() {
        let fixture = TempFixture::new("wt-flag");
        let wt_root = fixture.root.join("wt-beta");
        create_agentflow_linked_worktree(&wt_root, "wt-beta");

        let user_home = fixture.root.join("user-home");
        let temp_base = fixture.root.join("tmp");
        std::fs::create_dir_all(&user_home).expect("create user home");
        std::fs::create_dir_all(&temp_base).expect("create temp base");

        let mut bare_args =
            Args::try_parse_from(["desk-gpui", "--worktree", "--no-autostart"]).expect("parse");
        assert!(bare_args.no_autostart);
        let decision = check_worktree_launch_guard_with(
            &wt_root,
            None,
            &bare_args,
            Some(&user_home),
            &temp_base,
        )
        .expect("linked worktree with --worktree must succeed");
        assert_eq!(decision.effective_port, Some(0));
        let isolated_home = decision.effective_home.clone().expect("isolated home");
        assert!(isolated_home.starts_with(temp_base.join("agentflow-desk-worktrees")));
        assert!(!isolated_home.starts_with(user_home.join(".agentflow-desk")));
        bare_args.apply_worktree_decision(&decision);
        assert_eq!(bare_args.home, Some(isolated_home));
        assert_eq!(bare_args.port, Some(0));

        let named_args =
            Args::try_parse_from(["desk-gpui", "--worktree=track-7"]).expect("parse named");
        let named_decision = check_worktree_launch_guard_with(
            &wt_root,
            None,
            &named_args,
            Some(&user_home),
            &temp_base,
        )
        .expect("named worktree must succeed");
        assert_eq!(
            named_decision.effective_home,
            Some(temp_base.join("agentflow-desk-worktrees").join("track-7"))
        );
        assert_eq!(named_decision.effective_port, Some(0));
    }

    #[test]
    fn linked_worktree_with_remote_flag_is_allowed() {
        let fixture = TempFixture::new("remote");
        let wt_root = fixture.root.join("wt-remote");
        create_agentflow_linked_worktree(&wt_root, "wt-remote");

        let user_home = fixture.root.join("user-home");
        let temp_base = fixture.root.join("tmp");

        for argv in [
            vec!["desk-gpui", "--remote", "afdesk@10.6.4.21"],
            vec!["desk-gpui", "--remote-ssh", "afdesk@10.6.4.21"],
        ] {
            let args = Args::try_parse_from(argv).expect("parse remote args");
            assert!(args.is_remote_mode());
            let decision = check_worktree_launch_guard_with(
                &wt_root,
                None,
                &args,
                Some(&user_home),
                &temp_base,
            )
            .expect("remote attach from linked worktree must be allowed");
            assert_eq!(decision.effective_home, None);
            assert_eq!(decision.effective_port, None);
        }
    }

    #[test]
    fn normal_repo_with_git_directory_without_worktree_flag_is_allowed() {
        let fixture = TempFixture::new("normal-repo");
        let repo_root = fixture.root.join("main-repo");
        let nested = repo_root.join("experiments").join("desk-gpui");
        std::fs::create_dir_all(repo_root.join(".git")).expect("create .git dir");
        std::fs::create_dir_all(&nested).expect("create nested dir");
        std::fs::write(nested.join("Cargo.toml"), "[workspace]\n").expect("write Cargo.toml");

        let user_home = fixture.root.join("user-home");
        let temp_base = fixture.root.join("tmp");
        let args = Args::try_parse_from(["desk-gpui"]).expect("parse defaults");

        let decision =
            check_worktree_launch_guard_with(&nested, None, &args, Some(&user_home), &temp_base)
                .expect("normal repo without --worktree must succeed");
        assert_eq!(decision.effective_home, None);
        assert_eq!(decision.effective_port, None);
    }

    #[test]
    fn linked_worktree_accepts_explicit_isolated_data_dir_and_port_and_rejects_unsafe_overrides() {
        let fixture = TempFixture::new("explicit-overrides");
        let wt_root = fixture.root.join("wt-explicit");
        create_agentflow_linked_worktree(&wt_root, "wt-explicit");

        let user_home = fixture.root.join("user-home");
        let primary_home = user_home.join(".agentflow-desk");
        let primary_sub = primary_home.join("nested");
        let legacy_home = user_home.join(".codeden");
        let isolated_dir = fixture.root.join("isolated-data");
        let temp_base = fixture.root.join("tmp");
        std::fs::create_dir_all(&primary_home).expect("create primary home");

        let ok_args = Args::try_parse_from([
            "desk-gpui",
            "--data-dir",
            isolated_dir.to_str().expect("utf8"),
            "--port",
            "4517",
        ])
        .expect("parse explicit isolated");
        let ok_decision = check_worktree_launch_guard_with(
            &wt_root,
            None,
            &ok_args,
            Some(&user_home),
            &temp_base,
        )
        .expect("explicit isolated data-dir + port must succeed");
        assert_eq!(ok_decision.effective_home, Some(isolated_dir.clone()));
        assert_eq!(ok_decision.effective_port, Some(4517));

        let ephemeral_args = Args::try_parse_from([
            "desk-gpui",
            "--data-dir",
            isolated_dir.to_str().expect("utf8"),
            "--port",
            "0",
        ])
        .expect("parse ephemeral port");
        let ephemeral_decision = check_worktree_launch_guard_with(
            &wt_root,
            None,
            &ephemeral_args,
            Some(&user_home),
            &temp_base,
        )
        .expect("port 0 is isolated");
        assert_eq!(ephemeral_decision.effective_port, Some(0));

        let bad_cases = [
            vec![
                "desk-gpui".to_string(),
                "--data-dir".to_string(),
                isolated_dir.to_string_lossy().into_owned(),
            ],
            vec![
                "desk-gpui".to_string(),
                "--data-dir".to_string(),
                isolated_dir.to_string_lossy().into_owned(),
                "--port".to_string(),
                DEFAULT_SERVER_PORT.to_string(),
            ],
            vec![
                "desk-gpui".to_string(),
                "--data-dir".to_string(),
                primary_home.to_string_lossy().into_owned(),
                "--port".to_string(),
                "4517".to_string(),
            ],
            vec![
                "desk-gpui".to_string(),
                "--data-dir".to_string(),
                primary_sub.to_string_lossy().into_owned(),
                "--port".to_string(),
                "4517".to_string(),
            ],
            vec![
                "desk-gpui".to_string(),
                "--data-dir".to_string(),
                legacy_home.to_string_lossy().into_owned(),
                "--port".to_string(),
                "4517".to_string(),
            ],
            vec![
                "desk-gpui".to_string(),
                "--worktree".to_string(),
                "--port".to_string(),
                DEFAULT_SERVER_PORT.to_string(),
            ],
            vec![
                "desk-gpui".to_string(),
                "--worktree".to_string(),
                "--data-dir".to_string(),
                primary_home.to_string_lossy().into_owned(),
            ],
        ];
        for argv in bad_cases {
            let parsed = Args::try_parse_from(&argv).expect("clap parse");
            let err = check_worktree_launch_guard_with(
                &wt_root,
                None,
                &parsed,
                Some(&user_home),
                &temp_base,
            )
            .expect_err(&format!("expected refusal for {argv:?}"));
            assert!(
                err.to_string().contains("refused:"),
                "missing refused prefix for {argv:?}: {err}"
            );
        }
    }

    #[test]
    fn relative_data_dir_resolves_against_cwd_not_exe_and_does_not_expand_tilde() {
        let fixture = TempFixture::new("cwd-vs-exe");
        let wt_root = fixture.root.join("wt-dev");
        create_agentflow_linked_worktree(&wt_root, "wt-dev");
        let exe_in_wt = wt_root
            .join("experiments")
            .join("desk-gpui")
            .join("target")
            .join("debug")
            .join("desk-gpui");

        let user_home = fixture.root.join("user-home");
        let primary_home = user_home.join(".agentflow-desk");
        let temp_base = fixture.root.join("tmp");
        std::fs::create_dir_all(&primary_home).expect("create primary home");
        std::fs::create_dir_all(&temp_base).expect("create temp base");

        for relative_primary in [".agentflow-desk", ".codeden"] {
            let args = Args::try_parse_from([
                "desk-gpui",
                "--data-dir",
                relative_primary,
                "--port",
                "4517",
            ])
            .expect("parse relative primary");
            let err = check_worktree_launch_guard_with(
                &user_home,
                Some(&exe_in_wt),
                &args,
                Some(&user_home),
                &temp_base,
            )
            .expect_err("relative --data-dir pointing to primary home from cwd must be refused");
            assert!(
                err.to_string().contains("refused:"),
                "missing refused prefix for {relative_primary}: {err}"
            );
        }

        let isolated_cwd = fixture.root.join("isolated-cwd");
        std::fs::create_dir_all(&isolated_cwd).expect("create isolated cwd");
        let literal_tilde_args = Args::try_parse_from([
            "desk-gpui",
            "--data-dir",
            "~/.agentflow-desk",
            "--port",
            "4517",
        ])
        .expect("parse literal tilde");
        let decision = check_worktree_launch_guard_with(
            &isolated_cwd,
            Some(&exe_in_wt),
            &literal_tilde_args,
            Some(&user_home),
            &temp_base,
        )
        .expect("literal tilde is relative to cwd like resolve_desk_home");
        assert_eq!(
            decision.effective_home,
            Some(PathBuf::from("~/.agentflow-desk"))
        );
        assert_eq!(decision.effective_port, Some(4517));
    }

    #[test]
    fn git_submodule_and_unrelated_repo_worktree_with_external_exe_are_not_refused() {
        let fixture = TempFixture::new("submodule-and-unrelated");
        let user_home = fixture.root.join("user-home");
        let temp_base = fixture.root.join("tmp");
        std::fs::create_dir_all(&user_home).expect("create user home");
        std::fs::create_dir_all(&temp_base).expect("create temp base");

        let external_exe = fixture
            .root
            .join("Applications")
            .join("AgentFlow.app")
            .join("Contents")
            .join("MacOS")
            .join("desk-gpui");

        let args = Args::try_parse_from(["desk-gpui"]).expect("parse defaults");

        for (label, gitdir_line) in [
            ("submodule-standard", "gitdir: ../.git/modules/sub\n"),
            (
                "submodule-under-worktrees",
                "gitdir: /worktrees/main/.git/modules/sub\n",
            ),
            (
                "submodule-inside-worktree",
                "gitdir: /main/.git/worktrees/wt-1/modules/sub\n",
            ),
        ] {
            let sub_root = fixture.root.join(label);
            let cargo_dir = sub_root.join("experiments").join("desk-gpui");
            std::fs::create_dir_all(&cargo_dir).expect("create submodule dirs");
            std::fs::write(cargo_dir.join("Cargo.toml"), "[workspace]\n")
                .expect("write Cargo.toml");
            std::fs::write(sub_root.join(".git"), gitdir_line).expect("write submodule .git");
            assert_eq!(find_linked_worktree_root(&sub_root), None);
            let sub_exe = cargo_dir.join("target").join("debug").join("desk-gpui");
            check_worktree_launch_guard_with(
                &sub_root,
                Some(&sub_exe),
                &args,
                Some(&user_home),
                &temp_base,
            )
            .expect("git submodule must not be refused");
        }

        let unrelated_wt = fixture.root.join("unrelated-repo-wt");
        std::fs::create_dir_all(&unrelated_wt).expect("create unrelated wt");
        std::fs::write(
            unrelated_wt.join(".git"),
            "gitdir: /tmp/other-repo/.git/worktrees/feature-1\n",
        )
        .expect("write unrelated .git file");

        check_worktree_launch_guard_with(
            &unrelated_wt,
            Some(&external_exe),
            &args,
            Some(&user_home),
            &temp_base,
        )
        .expect("installed exe launched from unrelated repo worktree must not be refused");

        let desk_wt = fixture.root.join("agentflow-desk-wt");
        create_agentflow_linked_worktree(&desk_wt, "agentflow-desk-wt");
        let err_from_desk_wt = check_worktree_launch_guard_with(
            &desk_wt,
            Some(&external_exe),
            &args,
            Some(&user_home),
            &temp_base,
        )
        .expect_err("agentflow-desk linked worktree must be refused");
        assert!(err_from_desk_wt.to_string().contains("refused:"));

        let dev_exe_in_unrelated_wt = unrelated_wt.join("target").join("debug").join("desk-gpui");
        let err_from_wt_exe = check_worktree_launch_guard_with(
            &user_home,
            Some(&dev_exe_in_unrelated_wt),
            &args,
            Some(&user_home),
            &temp_base,
        )
        .expect_err("dev binary inside any linked worktree must be refused");
        assert!(err_from_wt_exe.to_string().contains("refused:"));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_to_primary_desk_home_is_refused() {
        let fixture = TempFixture::new("symlink-primary");
        let wt_root = fixture.root.join("wt-symlink");
        create_agentflow_linked_worktree(&wt_root, "wt-symlink");

        let user_home = fixture.root.join("user-home");
        let primary_home = user_home.join(".agentflow-desk");
        let temp_base = fixture.root.join("tmp");
        std::fs::create_dir_all(&primary_home).expect("create primary home");
        std::fs::create_dir_all(&temp_base).expect("create temp base");

        let alias = fixture.root.join("alias_to_primary");
        std::os::unix::fs::symlink(&primary_home, &alias).expect("create symlink to primary home");
        let alias_nested = alias.join("nested").join("subdir");

        for argv in [
            vec![
                "desk-gpui".to_string(),
                "--data-dir".to_string(),
                alias.to_string_lossy().into_owned(),
                "--port".to_string(),
                "4517".to_string(),
            ],
            vec![
                "desk-gpui".to_string(),
                "--data-dir".to_string(),
                alias_nested.to_string_lossy().into_owned(),
                "--port".to_string(),
                "4517".to_string(),
            ],
            vec![
                "desk-gpui".to_string(),
                "--worktree".to_string(),
                "--data-dir".to_string(),
                alias.to_string_lossy().into_owned(),
            ],
        ] {
            let args = Args::try_parse_from(&argv).expect("parse symlink args");
            let err = check_worktree_launch_guard_with(
                &wt_root,
                None,
                &args,
                Some(&user_home),
                &temp_base,
            )
            .expect_err(&format!(
                "symlink to primary home must be refused: {argv:?}"
            ));
            assert!(
                err.to_string().contains("refused:"),
                "missing refused prefix: {err}"
            );
        }
    }

    #[test]
    fn nested_normal_repo_inside_linked_worktree_stops_at_nearest_git_dir() {
        let fixture = TempFixture::new("nested-normal");
        let wt_root = fixture.root.join("outer-wt");
        create_agentflow_linked_worktree(&wt_root, "outer-wt");
        let inner_repo = wt_root.join("subrepo");
        std::fs::create_dir_all(inner_repo.join(".git")).expect("create inner .git dir");

        let user_home = fixture.root.join("user-home");
        let temp_base = fixture.root.join("tmp");
        let args = Args::try_parse_from(["desk-gpui"]).expect("parse defaults");

        let decision = check_worktree_launch_guard_with(
            &inner_repo,
            None,
            &args,
            Some(&user_home),
            &temp_base,
        )
        .expect("nearest .git is a directory");
        assert_eq!(decision.effective_home, None);
        assert_eq!(decision.effective_port, None);
    }
}
