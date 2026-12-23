use std::cell::Cell;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::providers::SupportedProvider;

const BLOCKED_MESSAGE: &str = "시험에서 실제 CLI가 막힘";
const GUARD_STUB_MARKER: &str = ".cli-guard-stubs";

thread_local! {
    static BLOCKED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn blocks(bin_name: &str, path: &Path) -> bool {
    let is_provider_cli = SupportedProvider::ALL
        .iter()
        .any(|provider| provider.descriptor().binary_name == bin_name);
    if !is_provider_cli {
        return false;
    }
    let Ok(real) = path.canonicalize() else {
        return false;
    };
    let is_guard_stub = real
        .parent()
        .is_some_and(|dir| dir.join(GUARD_STUB_MARKER).is_file());
    if !is_guard_stub && allowed_roots().iter().any(|root| real.starts_with(root)) {
        return false;
    }
    BLOCKED.set(true);
    report(bin_name);
    true
}

pub(crate) fn forget_blocked() {
    BLOCKED.set(false);
}

pub(crate) fn abort_if_blocked(bin_name: &str) {
    if BLOCKED.get() {
        abort_run(bin_name);
    }
}

pub(crate) fn abort_run(bin_name: &str) -> ! {
    report(bin_name);
    std::process::abort()
}

fn allowed_roots() -> Vec<PathBuf> {
    let temp_dirs = [std::env::temp_dir(), PathBuf::from("/tmp")];
    let mut roots: Vec<PathBuf> = temp_dirs
        .iter()
        .filter_map(|dir| dir.canonicalize().ok())
        .collect();
    if let Ok(exe) = std::env::current_exe().and_then(|exe| exe.canonicalize()) {
        roots.extend(
            exe.ancestors()
                .filter(|dir| dir.join("CACHEDIR.TAG").is_file())
                .map(Path::to_path_buf),
        );
    }
    roots
}

fn report(bin_name: &str) {
    let thread = std::thread::current();
    let run = std::env::var("NEXTEST_TEST_NAME")
        .unwrap_or_else(|_| std::env::args().skip(1).collect::<Vec<_>>().join(" "));
    let line = format!(
        "{BLOCKED_MESSAGE}: {bin_name}, {} [{run}]\n",
        thread.name().unwrap_or("이름 없는 스레드")
    );
    let _ = std::io::stderr().write_all(line.as_bytes());
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::model_discovery::resolve_discovery_binary;
    use crate::providers::drivers::{ProviderCli, resolve_binary_for_name};
    use crate::routes_batch3::Batch3State;

    const OUTSIDE_TARGET: &str = "/bin/sh";
    const CHILD_ENV: &str = "AFDESK_CLI_BLOCK_CHILD";

    fn temp_root(label: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("af-cli-block-{label}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("temp root");
        root
    }

    fn stand_in_for_real_cli(dir: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(dir).expect("dir");
        let path = dir.join(name);
        symlink(OUTSIDE_TARGET, &path).expect("symlink");
        path
    }

    fn fake(dir: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(dir).expect("dir");
        let path = dir.join(name);
        fs::write(&path, "#!/bin/sh\nexit 0\n").expect("fake");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    #[test]
    fn a_link_in_a_temp_dir_to_a_file_outside_is_blocked_for_every_registered_provider() {
        let root = temp_root("link");
        for provider in SupportedProvider::ALL {
            let name = provider.descriptor().binary_name;
            let link = stand_in_for_real_cli(&root.join("bin"), name);
            assert!(blocks(name, &link), "{name}");
        }
        let other = stand_in_for_real_cli(&root.join("bin"), "git");
        assert!(!blocks("git", &other));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_fake_under_either_spelling_of_a_temp_dir_is_allowed() {
        let name = SupportedProvider::ALL[0].descriptor().binary_name;
        for base in [std::env::temp_dir(), PathBuf::from("/tmp")] {
            let root = base.join(format!("af-cli-block-spelling-{}", uuid::Uuid::new_v4()));
            let path = fake(&root, name);
            assert!(!blocks(name, &path), "{}", path.display());
            let real = path.canonicalize().expect("canonical");
            assert!(!blocks(name, &real), "{}", real.display());
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn the_search_skips_real_copies_on_path_and_in_home_and_takes_the_fake() {
        let root = temp_root("search");
        let (path_dir, home, fake_dir) = (root.join("path"), root.join("home"), root.join("fake"));
        for provider in SupportedProvider::ALL {
            let name = provider.descriptor().binary_name;
            stand_in_for_real_cli(&path_dir, name);
            stand_in_for_real_cli(&home.join(".local").join("bin"), name);
            let path_value = path_dir.display().to_string();
            assert_eq!(
                resolve_binary_for_name(name, Some(&home), Some(&path_value), &[]),
                None
            );
            let stub = fake(&fake_dir, name);
            let path_value = format!("{path_value}:{}", fake_dir.display());
            assert_eq!(
                resolve_binary_for_name(name, Some(&home), Some(&path_value), &[]),
                Some(stub)
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn model_discovery_sees_no_cli_instead_of_a_real_or_guard_stub_copy() {
        let root = temp_root("discovery");
        let (real_dir, guard_dir, home, fake_dir) = (
            root.join("real"),
            root.join("guard"),
            root.join("home"),
            root.join("fake"),
        );
        fs::create_dir_all(&guard_dir).expect("guard dir");
        fs::write(guard_dir.join(GUARD_STUB_MARKER), "").expect("marker");
        let blocked = format!("{}:{}", real_dir.display(), guard_dir.display());
        let with_fake = format!("{blocked}:{}", fake_dir.display());
        for provider in SupportedProvider::ALL {
            let name = provider.descriptor().binary_name;
            stand_in_for_real_cli(&real_dir, name);
            fake(&guard_dir, name);
            assert_eq!(
                resolve_discovery_binary(provider, Some(&home), Some(&blocked)),
                None
            );
            let own = fake(&fake_dir, name);
            assert_eq!(
                resolve_discovery_binary(provider, Some(&home), Some(&with_fake)),
                Some(own)
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_turn_that_only_finds_a_real_cli_aborts_and_names_the_test() {
        let provider = SupportedProvider::ALL[0];
        if let Some(root) = std::env::var_os(CHILD_ENV).map(PathBuf::from) {
            let _ = ProviderCli::resolve(&Batch3State::default(), provider, &root, &root);
            return;
        }
        let root = temp_root("abort");
        let name = provider.descriptor().binary_name;
        stand_in_for_real_cli(&root.join("path"), name);
        let test = "providers::test_cli_block::tests::a_turn_that_only_finds_a_real_cli_aborts_and_names_the_test";
        let output = std::process::Command::new(std::env::current_exe().expect("current exe"))
            .args(["--exact", test, "--nocapture"])
            .env(CHILD_ENV, &root)
            .env("HOME", root.join("home"))
            .env("PATH", root.join("path"))
            .env_remove("NEXTEST_TEST_NAME")
            .env_remove("AFDESK_TEST")
            .env_remove("AFDESK_TEST_PROVIDER_BIN")
            .output()
            .expect("child");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{stderr}");
        assert!(stderr.contains(BLOCKED_MESSAGE), "{stderr}");
        assert!(stderr.contains(test), "{stderr}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_shell_guard_reads_the_same_provider_names_as_the_registry() {
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/providers");
        let mut read_by_shell = std::collections::BTreeSet::new();
        for entry in fs::read_dir(&sources).expect("providers dir") {
            let path = entry.expect("entry").path();
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            for line in fs::read_to_string(&path).expect("source").lines() {
                let name = line
                    .trim_start()
                    .strip_prefix("binary_name: \"")
                    .and_then(|rest| rest.strip_suffix("\","));
                if let Some(name) = name {
                    read_by_shell.insert(name.to_string());
                }
            }
        }
        for provider in SupportedProvider::ALL {
            let binary = provider.descriptor().binary_name;
            assert_eq!(provider.id(), binary);
            assert!(read_by_shell.contains(binary), "{binary}");
        }
        assert_eq!(read_by_shell.len(), SupportedProvider::ALL.len());
    }
}
