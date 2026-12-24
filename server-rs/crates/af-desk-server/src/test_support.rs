use std::fs;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::provider_update::{LookupCacheConfig, LookupClock, TestRegistryOverride};
use crate::server::RunningServer;

pub fn set_test_provider_update_timeout(server: &RunningServer, timeout: Option<Duration>) {
    server.set_test_provider_update_timeout(timeout);
}

pub fn set_test_provider_update_registry(server: &RunningServer, ov: Option<TestRegistryOverride>) {
    server.set_test_provider_update_registry(ov);
}

pub fn set_test_provider_update_lookup_cache_config(
    server: &RunningServer,
    config: LookupCacheConfig,
) {
    server.set_test_provider_update_lookup_cache_config(config);
}

pub fn set_test_provider_update_lookup_clock(server: &RunningServer, clock: Arc<dyn LookupClock>) {
    server.set_test_provider_update_lookup_clock(clock);
}

pub fn set_test_material_ref_guard_disabled(server: &RunningServer, disabled: bool) {
    server.set_test_material_ref_guard_disabled(disabled);
}

#[cfg(unix)]
const FAKE_CLI_STUB: &str = r#"#!/bin/sh
if [ -f "$0.body" ]; then
    case $0 in
        */*) . "$0.body" ;;
        *) . "./$0.body" ;;
    esac
else
    af_fake_cli_body() (
        p=$0
        case $p in */*) ;; *) p=./$p ;; esac
        while [ ! -f "$p.body" ] && [ -L "$p" ]; do
            t=$(command -p readlink "$p")
            case $t in /*) p=$t ;; *) p=${p%/*}/$t ;; esac
        done
        printf '%s' "$p.body"
    )
    if [ ! -f "$(af_fake_cli_body)" ]; then
        printf 'fake cli body not found for %s\n' "$0" >&2
        exit 97
    fi
    . "$(af_fake_cli_body)"
fi
"#;

pub fn write_fake_cli(path: &Path, script: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fake cli parent");
    }
    let rewrite = path.symlink_metadata().is_ok();
    if rewrite {
        fs::remove_file(path).expect("remove previous fake cli");
    }
    #[cfg(unix)]
    if !rewrite && script.starts_with("#!/bin/sh\n") && link_fake_cli(path, script) {
        return;
    }
    fs::write(path, script).expect("write fake cli");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
    }
}

#[cfg(unix)]
fn link_fake_cli(path: &Path, script: &str) -> bool {
    let Some(shared) = shared_fake_cli() else {
        return false;
    };
    let body = with_suffix(path, ".body");
    let staged = with_suffix(path, &format!(".body.{}", uuid::Uuid::new_v4()));
    fs::write(&staged, script).expect("write fake cli body");
    fs::rename(&staged, &body).expect("publish fake cli body");
    fs::hard_link(shared, path).is_ok()
}

#[cfg(unix)]
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(unix)]
fn shared_fake_cli() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let shared = std::env::temp_dir().join("af-fake-cli-v1");
    let ready = || {
        fs::symlink_metadata(&shared)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o777 == 0o555)
            && fs::read_to_string(&shared).is_ok_and(|content| content == FAKE_CLI_STUB)
    };
    if !ready() {
        let staged = with_suffix(&shared, &format!(".{}", uuid::Uuid::new_v4()));
        fs::write(&staged, FAKE_CLI_STUB).ok()?;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o555)).ok()?;
        if fs::hard_link(&staged, &shared).is_err() && !ready() {
            fs::rename(&staged, &shared).ok()?;
        }
        let _ = fs::remove_file(&staged);
    }
    ready().then_some(shared)
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::write_fake_cli;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-fake-cli-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn run(path: &Path, args: &[&str]) -> (Option<i32>, String) {
        let out = Command::new(path)
            .args(args)
            .output()
            .expect("run fake cli");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    }

    fn inode(path: &Path) -> u64 {
        fs::metadata(path).expect("stat fake cli").ino()
    }

    #[test]
    fn two_fakes_share_one_file_and_keep_their_own_behavior() {
        let dir = temp_dir();
        let first = dir.join("first");
        let second = dir.join("second");
        write_fake_cli(&first, "#!/bin/sh\nprintf '%s|%s' \"$0\" \"$*\"\nexit 3\n");
        write_fake_cli(&second, "#!/bin/sh\nset -e\necho second\n");
        assert_eq!(inode(&first), inode(&second));
        assert_eq!(
            run(&first, &["a", "b c"]),
            (Some(3), format!("{}|a b c", first.display()))
        );
        assert_eq!(run(&second, &[]).1, "second\n");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn writing_the_same_path_again_runs_the_new_script() {
        let dir = temp_dir();
        let cli = dir.join("cli");
        write_fake_cli(&cli, "#!/bin/sh\necho old\n");
        let before = inode(&cli);
        write_fake_cli(&cli, "#!/bin/sh\necho new\n");
        assert_eq!(run(&cli, &[]), (Some(0), "new\n".to_string()));
        assert_ne!(inode(&cli), before);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_symlink_to_a_fake_finds_its_script() {
        let dir = temp_dir();
        let cli = dir.join("cli");
        let link = dir.join("link");
        write_fake_cli(&cli, "#!/bin/sh\necho linked\n");
        std::os::unix::fs::symlink("cli", &link).expect("symlink");
        assert_eq!(run(&link, &[]), (Some(0), "linked\n".to_string()));
        fs::remove_file(dir.join("cli.body")).expect("remove body");
        assert_eq!(run(&cli, &[]).0, Some(97));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn overwriting_a_fake_fails_and_leaves_the_others_alone() {
        let dir = temp_dir();
        let first = dir.join("first");
        let second = dir.join("second");
        write_fake_cli(&first, "#!/bin/sh\necho first\n");
        write_fake_cli(&second, "#!/bin/sh\necho second\n");
        assert!(fs::write(&first, "#!/bin/sh\necho changed\n").is_err());
        assert_eq!(run(&second, &[]).1, "second\n");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_script_for_another_interpreter_is_its_own_file() {
        let dir = temp_dir();
        let shared = dir.join("shared");
        let own = dir.join("own");
        write_fake_cli(&shared, "#!/bin/sh\necho shared\n");
        write_fake_cli(&own, "#!/usr/bin/env sh\necho own\n");
        assert_ne!(inode(&shared), inode(&own));
        assert_eq!(run(&own, &[]).1, "own\n");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn many_threads_can_write_fakes_together() {
        let dir = temp_dir();
        std::thread::scope(|scope| {
            for index in 0..8 {
                let cli = dir.join(format!("cli-{index}"));
                scope.spawn(move || {
                    write_fake_cli(&cli, &format!("#!/bin/sh\necho {index}\n"));
                    assert_eq!(run(&cli, &[]).1, format!("{index}\n"));
                });
            }
        });
        let _ = fs::remove_dir_all(dir);
    }
}
