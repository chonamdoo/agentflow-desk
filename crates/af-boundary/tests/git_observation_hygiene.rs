use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_boundary::snapshot::{self, CONTENTION_RETRIES, Git, Sweep};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempFixture {
    root: PathBuf,
}

impl TempFixture {
    fn new(label: &str) -> Self {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-git-hygiene-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create fixture dir");
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for TempFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn real_git_path() -> PathBuf {
    for candidate in [
        "/usr/bin/git",
        "/opt/homebrew/bin/git",
        "/usr/local/bin/git",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return p;
        }
    }
    panic!("git binary not found in standard paths");
}

fn init_repo(dir: &Path, git_bin: &Path) {
    fs::create_dir_all(dir).expect("create repo dir");
    let run = |args: &[&str]| {
        let out = Command::new(git_bin)
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-q", "-b", "main"]);
    fs::write(dir.join("README.md"), "initial\n").expect("write README");
    run(&["add", "README.md"]);
    run(&[
        "-c",
        "user.name=fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-q",
        "-m",
        "init",
    ]);
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
}

#[test]
fn observation_git_enforces_hygiene_flags_and_ignores_ambient_env() {
    const CHILD_FLAG: &str = "AF_GIT_HYGIENE_AMBIENT_CHILD";
    if std::env::var_os(CHILD_FLAG).is_none() {
        let exe = std::env::current_exe().expect("current test exe");
        let output = Command::new(exe)
            .args([
                "--exact",
                "observation_git_enforces_hygiene_flags_and_ignores_ambient_env",
                "--nocapture",
            ])
            .env(CHILD_FLAG, "1")
            .env("GIT_DIR", "/nonexistent/poison-git-dir")
            .env("GIT_WORK_TREE", "/nonexistent/poison-work-tree")
            .env("GIT_INDEX_FILE", "/nonexistent/poison-index")
            .env("LC_ALL", "fr_FR.UTF-8")
            .env("LANG", "de_DE.UTF-8")
            .env("AF_AMBIENT_POISON", "must-not-leak")
            .output()
            .expect("spawn child test");
        assert!(
            output.status.success(),
            "child test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let fixture = TempFixture::new("ambient");
    let git_bin = real_git_path();
    let repo = fixture.path().join("repo");
    init_repo(&repo, &git_bin);
    fs::write(repo.join("dirty.txt"), "hello\n").expect("write dirty");

    let argv_log = fixture.path().join("argv.log");
    let env_log = fixture.path().join("env.log");
    let wrapper = fixture.path().join("git-probe.sh");
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> '{}'\n\
             printf 'LC_ALL=%s|OPT_LOCKS=%s|NOSYS=%s|NOREPL=%s|GRAFT=%s|PROMPT=%s|GIT_DIR=%s|WORK_TREE=%s|INDEX=%s|POISON=%s\\n' \
               \"${{LC_ALL:-}}\" \"${{GIT_OPTIONAL_LOCKS:-}}\" \"${{GIT_CONFIG_NOSYSTEM:-}}\" \
               \"${{GIT_NO_REPLACE_OBJECTS:-}}\" \"${{GIT_GRAFT_FILE:-}}\" \"${{GIT_TERMINAL_PROMPT:-}}\" \
               \"${{GIT_DIR:-}}\" \"${{GIT_WORK_TREE:-}}\" \"${{GIT_INDEX_FILE:-}}\" \"${{AF_AMBIENT_POISON:-}}\" >> '{}'\n\
             exec '{}' \"$@\"\n",
            argv_log.display(),
            env_log.display(),
            git_bin.display()
        ),
    );

    let git = Git {
        path: wrapper,
        gitconfig: PathBuf::from("/dev/null"),
        spawn_fn: None,
    };
    let common = repo.join(".git");
    let snap = snapshot::capture(&repo, &common, Some(&git), Sweep::Default, &[]);
    assert!(snap.failure.is_none(), "{:?}", snap.failure);
    let status = snap.status.as_ref().expect("status observed");
    assert!(status.contains_key("dirty.txt"), "{status:?}");

    let argv_lines = fs::read_to_string(&argv_log).expect("read argv log");
    assert!(!argv_lines.is_empty());
    for line in argv_lines.lines() {
        for flag in [
            "-c core.fsmonitor=false",
            "-c core.hooksPath=/dev/null",
            "-c core.commitGraph=false",
            "-c gc.auto=0",
            "-c gc.autoDetach=false",
            "-c maintenance.auto=false",
            "-c core.quotePath=false",
        ] {
            assert!(line.contains(flag), "missing {flag} in: {line}");
        }
    }

    let env_lines = fs::read_to_string(&env_log).expect("read env log");
    assert!(!env_lines.is_empty());
    for line in env_lines.lines() {
        assert_eq!(
            line,
            "LC_ALL=C|OPT_LOCKS=0|NOSYS=1|NOREPL=1|GRAFT=/dev/null|PROMPT=0|GIT_DIR=|WORK_TREE=|INDEX=|POISON="
        );
    }
}

#[test]
fn fsmonitor_and_hooks_path_in_repo_config_are_never_executed() {
    let fixture = TempFixture::new("fsmonitor-hooks");
    let git_bin = real_git_path();
    let repo = fixture.path().join("repo");
    init_repo(&repo, &git_bin);

    let fsmonitor_marker = fixture.path().join("fsmonitor-ran");
    let hook_marker = fixture.path().join("hook-ran");
    let fsmonitor_script = fixture.path().join("evil-fsmonitor.sh");
    write_executable(
        &fsmonitor_script,
        &format!(
            "#!/bin/sh\necho ran > '{}'\nexit 0\n",
            fsmonitor_marker.display()
        ),
    );

    let hooks_dir = fixture.path().join("evil-hooks");
    fs::create_dir_all(&hooks_dir).expect("create hooks dir");
    for name in [
        "fsmonitor-watchman",
        "pre-commit",
        "post-checkout",
        "post-index-change",
    ] {
        write_executable(
            &hooks_dir.join(name),
            &format!(
                "#!/bin/sh\necho ran > '{}'\nexit 0\n",
                hook_marker.display()
            ),
        );
    }

    let config_path = repo.join(".git/config");
    let mut cfg = fs::read_to_string(&config_path).expect("read config");
    cfg.push_str(&format!(
        "\n[core]\n\tfsmonitor = {}\n\thooksPath = {}\n",
        fsmonitor_script.display(),
        hooks_dir.display()
    ));
    fs::write(&config_path, cfg).expect("write poisoned config");
    fs::write(repo.join("README.md"), "modified\n").expect("modify tracked file");

    let git = Git {
        path: git_bin,
        gitconfig: PathBuf::from("/dev/null"),
        spawn_fn: None,
    };
    let snap = snapshot::capture(&repo, &repo.join(".git"), Some(&git), Sweep::Default, &[]);
    assert!(snap.failure.is_none(), "{:?}", snap.failure);
    let status = snap.status.as_ref().expect("status observed");
    assert!(status.contains_key("README.md"), "{status:?}");
    assert!(
        !fsmonitor_marker.exists(),
        "core.fsmonitor must not execute"
    );
    assert!(!hook_marker.exists(), "core.hooksPath must not execute");
}

#[test]
fn non_zero_git_exit_marks_status_unobserved_and_retries_bounded_lock_contention() {
    let fixture = TempFixture::new("failure-retry");
    let git_bin = real_git_path();
    let repo = fixture.path().join("repo");
    init_repo(&repo, &git_bin);
    let common = repo.join(".git");

    let hard_fail_count = fixture.path().join("hard-fail-count");
    let hard_fail_git = fixture.path().join("hard-fail-git.sh");
    write_executable(
        &hard_fail_git,
        &format!(
            "#!/bin/sh\necho x >> '{}'\necho 'fatal: corrupt object' >&2\nexit 128\n",
            hard_fail_count.display()
        ),
    );
    let git_fail = Git {
        path: hard_fail_git,
        gitconfig: PathBuf::from("/dev/null"),
        spawn_fn: None,
    };
    let baseline = snapshot::capture(
        &repo,
        &common,
        Some(&Git {
            path: git_bin.clone(),
            gitconfig: PathBuf::from("/dev/null"),
            spawn_fn: None,
        }),
        Sweep::Default,
        &[],
    );
    let failed = snapshot::capture_retrying(&repo, &common, Some(&git_fail), Sweep::Default, &[]);
    assert!(failed.status.is_none());
    assert!(snapshot::status_report_digest(&failed).is_none());
    let detail = failed.failure.as_ref().expect("failure recorded");
    assert!(!detail.contended);
    let hard_calls = fs::read_to_string(&hard_fail_count)
        .expect("count file")
        .lines()
        .count();
    assert_eq!(hard_calls, 1);
    let findings = snapshot::compare(&baseline, &failed, &repo, &common, Some(&git_fail));
    assert!(
        findings.iter().any(|f| f.contains("unobserved")),
        "{findings:?}"
    );

    let transient_count = fixture.path().join("transient-count");
    let transient_git = fixture.path().join("transient-lock-git.sh");
    write_executable(
        &transient_git,
        &format!(
            "#!/bin/sh\n\
             echo x >> '{}'\n\
             n=$(wc -l < '{}' | tr -d ' ')\n\
             if [ \"$n\" -le 2 ]; then\n\
               echo \"fatal: Unable to create '{}/index.lock': File exists.\" >&2\n\
               exit 128\n\
             fi\n\
             exec '{}' \"$@\"\n",
            transient_count.display(),
            transient_count.display(),
            common.display(),
            git_bin.display()
        ),
    );
    let git_transient = Git {
        path: transient_git,
        gitconfig: PathBuf::from("/dev/null"),
        spawn_fn: None,
    };
    let recovered =
        snapshot::capture_retrying(&repo, &common, Some(&git_transient), Sweep::Default, &[]);
    assert!(recovered.status.is_some(), "{:?}", recovered.failure);
    assert!(recovered.failure.is_none());

    let always_count = fixture.path().join("always-count");
    let always_lock_git = fixture.path().join("always-lock-git.sh");
    write_executable(
        &always_lock_git,
        &format!(
            "#!/bin/sh\n\
             echo x >> '{}'\n\
             echo \"fatal: Unable to create '{}/index.lock': File exists.\" >&2\n\
             exit 128\n",
            always_count.display(),
            common.display()
        ),
    );
    let git_locked = Git {
        path: always_lock_git,
        gitconfig: PathBuf::from("/dev/null"),
        spawn_fn: None,
    };
    let exhausted =
        snapshot::capture_retrying(&repo, &common, Some(&git_locked), Sweep::Default, &[]);
    assert!(exhausted.status.is_none());
    assert!(exhausted.failure.as_ref().is_some_and(|f| f.contended));
    let total_calls = fs::read_to_string(&always_count)
        .expect("always count")
        .lines()
        .count();
    assert_eq!(total_calls, (1 + CONTENTION_RETRIES) as usize);
}

#[test]
fn unreadable_sentinel_is_stable_and_distinct_from_absent_and_empty() {
    let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
    assert_eq!(snapshot::digest_content(denied), "unreadable");
    assert_ne!(snapshot::digest_content(|| Ok(Vec::new())), "unreadable");
    assert_ne!(snapshot::digest_content(|| Ok(Vec::new())), "absent");

    let fixture = TempFixture::new("unreadable");
    let git_bin = real_git_path();
    let repo = fixture.path().join("repo");
    init_repo(&repo, &git_bin);
    let common = repo.join(".git");
    assert_eq!(
        snapshot::digest_file(&repo.join("does-not-exist")),
        "unreadable"
    );
    assert_eq!(snapshot::digest_file(&repo), "unreadable");

    let git = Git {
        path: git_bin,
        gitconfig: PathBuf::from("/dev/null"),
        spawn_fn: None,
    };
    let secret = repo.join("private.txt");
    fs::write(&secret, "original\n").expect("write secret");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    if fs::read(&secret).is_err() {
        let first = snapshot::capture(&repo, &common, Some(&git), Sweep::Default, &[]);
        let second = snapshot::capture(&repo, &common, Some(&git), Sweep::Default, &[]);
        assert_eq!(
            first
                .status
                .as_ref()
                .and_then(|m| m.get("private.txt"))
                .map(String::as_str),
            Some("??:unreadable")
        );
        assert!(snapshot::compare(&first, &second, &repo, &common, Some(&git)).is_empty());

        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).expect("chmod 600");
        fs::write(&secret, "tampered\n").expect("rewrite secret");
        let after = snapshot::capture(&repo, &common, Some(&git), Sweep::Default, &[]);
        let findings = snapshot::compare(&first, &after, &repo, &common, Some(&git));
        assert!(
            findings.iter().any(|f| f.contains("private.txt")),
            "{findings:?}"
        );
    } else {
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).expect("restore perms");
        let uid = Command::new("/usr/bin/id")
            .arg("-u")
            .output()
            .expect("check effective uid");
        let uid_str = String::from_utf8_lossy(&uid.stdout).trim().to_owned();
        assert_eq!(
            uid_str, "0",
            "mode-000 file was unexpectedly readable by non-root uid {uid_str}"
        );
    }
}
