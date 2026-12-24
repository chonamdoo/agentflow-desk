use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use super::login_guard_consts::{ALLOWED_PATHS, CANARY, DENIED_LOGIN_PATHS};
use super::{
    LoginGuard, WriteTargetsInput, build_protected_path_input_with_home,
    is_forbidden_config_filename, is_protected_config_write_target_for_policy,
    is_protected_path_for_policy, registered_provider_home_env_vars,
};
use crate::features::read_api::system_fs::is_forbidden_config_relative_path;
use crate::providers::tests::LOCAL_DESCRIPTOR;
use crate::providers::{ProviderDescriptor, registered_descriptors};

#[test]
fn config_api_filename_guard_covers_every_provider_credential_file() {
    for descriptor in registered_descriptors() {
        assert_eq!(
            descriptor.credential_file_names().count() == 0,
            descriptor.id == LOCAL_DESCRIPTOR.id,
            "{}",
            descriptor.id
        );
        for name in descriptor.credential_file_names() {
            assert!(is_forbidden_config_filename(name), "{name}");
            assert!(is_forbidden_config_filename(&format!(
                "nested/{}",
                name.to_ascii_uppercase()
            )));
            assert!(!is_forbidden_config_filename(&format!("{name}.md")));
            assert!(!is_forbidden_config_filename(&format!("{name}/notes.md")));
        }
    }
}

#[test]
fn config_read_guard_blocks_every_provider_credential_file() {
    for name in registered_descriptors().flat_map(ProviderDescriptor::credential_file_names) {
        for blocked in [name.to_string(), format!("nested/{name}")] {
            assert!(
                is_forbidden_config_relative_path(Path::new(&blocked)),
                "{blocked}"
            );
        }
        assert!(!is_forbidden_config_relative_path(Path::new(&format!(
            "nested/{name}.md"
        ))));
    }
}

#[test]
fn config_write_guard_blocks_every_provider_credential_file() {
    let base = Path::new("/af-login-guard-project");
    let guarded = |rel: &str| {
        is_protected_config_write_target_for_policy(
            af_protocol::policy::ConfigWriteRoot::Project,
            base,
            rel,
            &base.join(rel),
            Path::new("/af-login-guard-data"),
            None,
        )
    };
    for name in registered_descriptors().flat_map(ProviderDescriptor::credential_file_names) {
        assert!(guarded(name), "{name}");
        assert!(guarded(&format!("nested/{name}")), "{name}");
        assert!(!guarded(&format!("nested/{name}.md")), "{name}");
    }
}

struct LinkCase {
    link: &'static str,
    inner: &'static str,
    real_path_blocked: bool,
}

const LINK_CASES: &[LinkCase] = &[
    LinkCase {
        link: ".claude/.credentials.json",
        inner: "",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".codex/auth.json",
        inner: "",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".synthetic/synthetic-login.json",
        inner: "",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".claude",
        inner: "/token",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".codex",
        inner: "/token",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".synthetic",
        inner: "/token",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".synthetic-store/synthetic-store.json",
        inner: "",
        real_path_blocked: false,
    },
    LinkCase {
        link: ".synthetic-store",
        inner: "/token",
        real_path_blocked: false,
    },
    LinkCase {
        link: ".config",
        inner: "/synthetic/token",
        real_path_blocked: false,
    },
];

fn blocked_by_every_guard(target: &Path, base: &Path, home: &str) -> bool {
    let data = base.join("data");
    let direct = is_protected_path_for_policy(target, &data, Some(home));
    let turn =
        af_protocol::policy::has_protected_write_target(&build_protected_path_input_with_home(
            &data,
            Some(home),
            &WriteTargetsInput::Targets(vec![target.to_path_buf()]),
        ));
    let config = is_protected_config_write_target_for_policy(
        af_protocol::policy::ConfigWriteRoot::Project,
        base,
        "notes.md",
        target,
        &data,
        Some(home),
    );
    assert_eq!([turn, config], [direct, direct], "{}", target.display());
    direct
}

#[test]
fn linked_login_paths_stay_blocked_by_name_and_only_settings_links_are_followed() {
    let root = std::env::temp_dir().join(format!("af-login-links-{}", uuid::Uuid::new_v4()));
    for (index, case) in LINK_CASES.iter().enumerate() {
        let base = root.join(index.to_string());
        let home = base.join("home");
        let data = base.join("data");
        let real = base.join("real");
        let link = home.join(case.link);
        fs::create_dir_all(link.parent().expect("link parent")).expect("mkdir link parent");
        if case.inner.is_empty() {
            fs::write(&real, CANARY).expect("real file");
        } else {
            fs::create_dir_all(&real).expect("real dir");
        }
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        let home_name = home.to_str().expect("utf-8 home");
        let resolved_home = fs::canonicalize(&home).expect("canonicalize home");
        let resolved_name = resolved_home.to_str().expect("utf-8 home");
        let guard = LoginGuard::for_home(&data, Some(home_name));
        for shared in af_protocol::policy::collect_protected_login_dirs_with_env(
            Some(&data),
            Some(home_name),
            &[],
        ) {
            assert!(guard.resolved_dirs.contains(&shared), "{shared}");
        }
        let rel = format!("{}{}", case.link, case.inner);
        let blocked = |target: &str| blocked_by_every_guard(Path::new(target), &base, home_name);
        for name in [
            format!("{home_name}/{rel}"),
            format!("{resolved_name}/{rel}"),
            format!("{home_name}/./{rel}"),
            format!("{home_name}//{rel}"),
            format!("{home_name}/missing/../{rel}"),
        ] {
            for spelled_home in [home_name, resolved_name] {
                assert!(
                    blocked_by_every_guard(Path::new(&name), &base, spelled_home),
                    "HOME={spelled_home} {name}"
                );
            }
        }
        let real_path = format!("{}{}", real.display(), case.inner);
        assert_eq!(blocked(&real_path), case.real_path_blocked, "{rel}");
        assert!(!blocked(&format!("{home_name}/notes/{rel}.md")), "{rel}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn login_store_names_ignore_letter_case() {
    let home = "/af-login-store-home";
    for name in [
        ".Synthetic-Store/token",
        ".config/SYNTHETIC/token",
        ".CONFIG/synthetic",
    ] {
        assert!(
            is_protected_path_for_policy(
                &Path::new(home).join(name),
                Path::new("/af-login-store-data"),
                Some(home)
            ),
            "{name}"
        );
    }
}

#[test]
fn login_names_ignore_letter_case_and_the_macos_private_prefix() {
    let data = Path::new("/af-login-name-data");
    for root in ["/etc", "/tmp", "/var"] {
        let short = format!("{root}/af-login-name");
        let long = format!("/private{short}");
        let spellings = [
            (short.clone(), false),
            (short.to_uppercase(), false),
            (long.clone(), true),
            (long.to_uppercase(), true),
        ];
        for (saved, saved_private) in &spellings {
            for (asked, asked_private) in &spellings {
                let same_dir = saved_private == asked_private || cfg!(target_os = "macos");
                for (guard, dir) in [
                    (
                        LoginGuard::for_home_and_env(data, None, &[(saved, false)]),
                        "",
                    ),
                    (
                        LoginGuard::for_home_and_env(data, Some(saved), &[]),
                        "/.synthetic-store",
                    ),
                ] {
                    let token = format!("{asked}{dir}/token");
                    let notes = format!("{asked}{dir}-notes/a.md");
                    assert!(
                        !same_dir || guard.blocks_by_name(Path::new(&token)),
                        "{saved} {token}"
                    );
                    assert!(!guard.blocks_by_name(Path::new(&notes)), "{saved} {notes}");
                    let dirs = guard.into_dirs();
                    assert!(
                        !same_dir || af_protocol::policy::is_protected_write_target(&token, &dirs),
                        "{saved} {token}: {dirs:?}"
                    );
                    assert!(
                        !af_protocol::policy::is_protected_write_target(&notes, &dirs),
                        "{saved} {notes}: {dirs:?}"
                    );
                }
            }
        }
    }
    let guard = LoginGuard::for_home_and_env(data, None, &[("/variable/login", false)]);
    assert!(guard.blocks_by_name(Path::new("/variable/login/token")));
    assert!(!guard.blocks_by_name(Path::new("/private/variable/login/token")));
}

const PROFILE_ENV_ROOT: &str = "AF_LOGIN_GUARD_PROFILE_ENV_ROOT";
const PROFILE_ENV_KEY: &str = "AF_LOGIN_GUARD_PROFILE_ENV_KEY";

fn run_profile_env_child(test: &str, root: &Path, home: &Path, key: &str, value: &Path) {
    let mut child = Command::new(std::env::current_exe().expect("test binary"));
    child.args([
        "--exact",
        &format!("policy_shadow::login_guard_tests::{test}"),
        "--nocapture",
    ]);
    for (other, _) in registered_provider_home_env_vars() {
        child.env_remove(other);
    }
    let output = child
        .env(PROFILE_ENV_ROOT, root)
        .env(PROFILE_ENV_KEY, key)
        .env("HOME", home)
        .env(key, value)
        .output()
        .expect("run child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "HOME={} {key}={} {stdout}{}",
        home.display(),
        value.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn without_private_prefix(path: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix("/private").ok()?;
    Some(Path::new("/").join(rest))
}

fn check_profile_env_dir(root: &Path, key: &str) {
    let value = PathBuf::from(std::env::var_os(key).expect("profile dir"));
    let home = std::env::var("HOME").expect("HOME");
    let follows_links = registered_descriptors().any(|descriptor| {
        descriptor.account_env.profile_dir.env_var_name() == key && descriptor.login_store.is_none()
    });
    let real = fs::canonicalize(&value).expect("canonicalize profile dir");
    let named = if value.starts_with(root) {
        value.clone()
    } else {
        Path::new("/private").join(value.strip_prefix("/").expect("absolute profile dir"))
    };
    let detour = root.join("detour");
    let _ = fs::remove_file(&detour);
    std::os::unix::fs::symlink(&value, &detour).expect("symlink detour");
    let real_blocked = follows_links || real == named;
    let mut targets = vec![
        (value.join("token"), true),
        (value.join("./missing/../token"), true),
        (named.join("token"), true),
        (real.join("token"), real_blocked),
        (detour.join("token"), real_blocked),
        (format!("{}-notes/a.md", value.display()).into(), false),
        (format!("{}-notes/a.md", named.display()).into(), false),
    ];
    targets.extend(without_private_prefix(&named).map(|short| (short.join("token"), true)));
    for (target, expected) in targets {
        assert_eq!(
            blocked_by_every_guard(&target, root, &home),
            expected,
            "{key}={} {}",
            value.display(),
            target.display()
        );
    }
}

#[test]
fn profile_env_dirs_stay_blocked_by_name_for_every_provider() {
    if let Some(root) = std::env::var_os(PROFILE_ENV_ROOT) {
        let key = std::env::var(PROFILE_ENV_KEY).expect("profile env key");
        check_profile_env_dir(Path::new(&root), &key);
        return;
    }
    let root = fs::canonicalize(std::env::temp_dir())
        .expect("canonicalize temp dir")
        .join(format!("af-profile-env-{}", uuid::Uuid::new_v4()));
    for dir in ["plain", "real", "parent/profile", "data", "home"] {
        fs::create_dir_all(root.join(dir)).expect("mkdir");
    }
    for (real, link) in [("real", "link"), ("parent", "parent-link")] {
        std::os::unix::fs::symlink(root.join(real), root.join(link)).expect("symlink");
    }
    for (key, _) in registered_provider_home_env_vars() {
        for dir in ["plain", "link", "parent-link/profile"] {
            let value = root.join(dir);
            for value in without_private_prefix(&value).into_iter().chain([value]) {
                run_profile_env_child(
                    "profile_env_dirs_stay_blocked_by_name_for_every_provider",
                    &root,
                    &root.join("home"),
                    key,
                    &value,
                );
            }
        }
    }
    let _ = fs::remove_dir_all(&root);
}

fn with_linked_home(run: impl FnOnce(&Path)) {
    let root = std::env::temp_dir().join(format!("af-linked-home-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("Home")).expect("mkdir home");
    std::os::unix::fs::symlink(root.join("Home"), root.join("Home-Link")).expect("symlink home");
    run(&root);
    let _ = fs::remove_dir_all(&root);
}

const DEFAULT_LOGIN_DIR: &str = ".gemini/antigravity-cli";

#[test]
fn default_login_dir_settings_stay_writable_when_a_profile_env_var_repeats_that_dir() {
    if let Some(root) = std::env::var_os(PROFILE_ENV_ROOT) {
        let root = Path::new(&root);
        let home = std::env::var("HOME").expect("HOME");
        let login_dir = Path::new(&home).join(DEFAULT_LOGIN_DIR);
        let settings = login_dir.join("settings.json");
        assert!(!is_protected_config_write_target_for_policy(
            af_protocol::policy::ConfigWriteRoot::Agy,
            &login_dir,
            "settings.json",
            &settings,
            &root.join("data"),
            Some(&home),
        ));
        assert!(blocked_by_every_guard(&settings, root, &home));
        return;
    }
    with_linked_home(|root| {
        let linked_home = root.join("Home-Link");
        let linked_homes = [
            (linked_home.clone(), linked_home.clone()),
            (linked_home.clone(), root.join("home-link")),
            (linked_home, root.join("Home")),
        ];
        let named_homes = [
            ("/af-default-login/Home", "/af-default-login/Home"),
            ("/af-default-login/Home", "/af-default-login/home"),
            ("/var/af-default-login/Home", "/var/af-default-login/home"),
            ("/var/af-default-login", "/private/var/af-default-login"),
            ("/private/var/af-default-login", "/var/af-default-login"),
            ("/tmp/af-default-login", "/private/tmp/af-default-login"),
            ("/private/tmp/af-default-login", "/tmp/af-default-login"),
            ("/private/tmp/af-default-login", "/TMP/AF-Default-Login"),
        ]
        .map(|(home, repeated_home)| (PathBuf::from(home), PathBuf::from(repeated_home)));
        for (home, repeated_home) in linked_homes.iter().chain(&named_homes) {
            for (key, _) in registered_provider_home_env_vars() {
                run_profile_env_child(
                    "default_login_dir_settings_stay_writable_when_a_profile_env_var_repeats_that_dir",
                    root,
                    home,
                    key,
                    &repeated_home.join(DEFAULT_LOGIN_DIR),
                );
            }
        }
    });
}

#[test]
fn provider_without_login_or_settings_leaves_every_other_guard_in_place() {
    assert_eq!(LOCAL_DESCRIPTOR.private_home_dirs().count(), 0);
    assert_eq!(LOCAL_DESCRIPTOR.credential_files().count(), 0);
    assert_eq!(LOCAL_DESCRIPTOR.credential_file_names().count(), 0);
    assert_eq!(LOCAL_DESCRIPTOR.credential_env_vars().count(), 0);
    let data = Path::new("/af-local-provider-data");
    let home = "/af-local-provider-home";
    let without_registry =
        af_protocol::policy::collect_protected_login_dirs_with_env(Some(data), Some(home), &[]);
    let guard = LoginGuard::for_home_and_env(data, Some(home), &[]).into_dirs();
    for dir in &without_registry {
        assert!(guard.contains(dir), "{dir}");
    }
    let without_home = LoginGuard::for_home_and_env(data, None, &[]).into_dirs();
    for dirs in [&without_registry, &guard, &without_home] {
        assert!(dirs.contains(&"/af-local-provider-data/vault".to_string()));
        for dir in dirs {
            assert!(dir.len() > 1 && dir != home, "{dir:?}");
        }
    }
    for rel in [".claude", ".codex", ".gemini/antigravity-cli"] {
        assert!(af_protocol::policy::is_protected_write_target(
            &format!("{home}/{rel}/token"),
            &without_registry
        ));
    }
    for (rels, expected) in [(DENIED_LOGIN_PATHS, true), (ALLOWED_PATHS, false)] {
        for rel in rels {
            let target = Path::new(home).join(rel);
            assert_eq!(
                is_protected_path_for_policy(&target, data, Some(home)),
                expected,
                "{rel}"
            );
        }
    }
    assert!(is_forbidden_config_filename("auth.json"));
    assert!(!is_forbidden_config_filename("notes.md"));
}
