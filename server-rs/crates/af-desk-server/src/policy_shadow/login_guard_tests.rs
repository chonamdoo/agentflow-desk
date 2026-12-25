use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::login_guard_consts::{ALLOWED_PATHS, CANARY, DENIED_LOGIN_PATHS};
use super::{
    LoginGuard, WriteTargetsInput, build_protected_path_input_with_home,
    is_forbidden_config_filename, is_protected_config_write_target_for_policy,
    is_protected_path_for_policy, registered_provider_home_env_vars,
};
use crate::policy_shadow::is_forbidden_config_relative_path;
use crate::providers::test_descriptors::LOCAL_DESCRIPTOR;
pub use crate::providers::{ProviderDescriptor, registered_descriptors};
use crate::session_runner::is_home_or_root_folder;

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

const LINK_CASES: &[(&str, &str)] = &[
    (".claude/.credentials.json", ""),
    (".codex/auth.json", ""),
    (".synthetic/synthetic-login.json", ""),
    (".claude", "/token"),
    (".codex", "/token"),
    (".synthetic", "/token"),
    (".synthetic-store/synthetic-store.json", ""),
    (".synthetic-store", "/token"),
    (".config", "/synthetic/token"),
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
fn linked_login_paths_are_blocked_by_name_and_at_their_real_location() {
    let root = std::env::temp_dir().join(format!("af-login-links-{}", uuid::Uuid::new_v4()));
    for (index, (link_rel, inner)) in LINK_CASES.iter().enumerate() {
        let base = root.join(index.to_string());
        let home = base.join("home");
        let data = base.join("data");
        let real = base.join("real");
        let link = home.join(link_rel);
        fs::create_dir_all(link.parent().expect("link parent")).expect("mkdir link parent");
        if inner.is_empty() {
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
        let rel = format!("{link_rel}{inner}");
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
        for spelled in every_spelling(&resolved_folder(&base).join("real")) {
            let spelled = spelled.display();
            assert!(blocked(&format!("{spelled}{inner}")), "{rel} {spelled}");
            assert!(
                !blocked(&format!("{spelled}-notes/a.md")),
                "{rel} {spelled}"
            );
        }
        assert!(!blocked(&format!("{home_name}/notes/{rel}.md")), "{rel}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_linked_login_folder_is_found_without_permission_to_open_it() {
    use std::os::unix::fs::PermissionsExt;
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let real = root.join("real");
        fs::create_dir_all(&real).expect("mkdir real");
        std::os::unix::fs::symlink(&real, home.join(".synthetic-store")).expect("symlink");
        fs::set_permissions(&real, fs::Permissions::from_mode(0o000)).expect("close real");
        assert!(fs::read_dir(&real).is_err());
        let blocked = is_protected_path_for_policy(&real, &root.join("data"), Some(home_name));
        fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).expect("reopen real");
        assert!(blocked);
    });
}

#[test]
fn login_links_that_lead_to_a_shared_folder_or_nowhere_block_nothing_else() {
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let link = home.join(".synthetic-store");
        let notes = home.join("repo/notes.md");
        for (target, target_blocked) in [
            (PathBuf::from("/"), false),
            (root.to_path_buf(), false),
            (home.clone(), false),
            (link.clone(), false),
            (root.join("missing"), true),
        ] {
            std::os::unix::fs::symlink(&target, &link).expect("symlink");
            assert!(
                blocked_by_every_guard(&link.join("token"), root, home_name),
                "{}",
                target.display()
            );
            assert!(
                !blocked_by_every_guard(&notes, root, home_name),
                "{}",
                target.display()
            );
            let env_link = link.to_str().expect("utf-8 link");
            for (home, env) in [(Some(home_name), &[][..]), (None, &[(env_link, false)][..])] {
                let dirs = LoginGuard::for_home_and_env(root, home, env).into_dirs();
                assert!(!dirs.contains(&"/".to_string()), "{}", target.display());
            }
            if target_blocked {
                assert!(blocked_by_every_guard(
                    &target.join("token"),
                    root,
                    home_name
                ));
            }
            fs::remove_file(&link).expect("remove link");
        }
    });
}

#[test]
fn a_login_link_to_a_folder_that_holds_a_settings_folder_blocks_only_the_login_files_there() {
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let shared = root.join("shared");
        fs::create_dir_all(shared.join("claude")).expect("mkdir shared");
        for (name, target) in [
            (".claude", shared.join("claude")),
            (".synthetic-store", shared.clone()),
        ] {
            std::os::unix::fs::symlink(target, home.join(name)).expect("symlink");
        }
        for (target, blocked) in [
            (home.join(".synthetic-store/token"), true),
            (shared.join("synthetic-store.json"), true),
            (shared.join("claude/token"), true),
            (shared.join("notes.md"), false),
        ] {
            assert_eq!(
                blocked_by_every_guard(&target, root, home_name),
                blocked,
                "{}",
                target.display()
            );
        }
        let settings = home.join(".claude");
        assert!(!is_protected_config_write_target_for_policy(
            af_protocol::policy::ConfigWriteRoot::Claude,
            &settings,
            "settings.json",
            &settings.join("settings.json"),
            &root.join("data"),
            Some(home_name),
        ));
    });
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
    let real = fs::canonicalize(&value).expect("canonicalize profile dir");
    let named = if value.starts_with(root) {
        value.clone()
    } else {
        Path::new("/private").join(value.strip_prefix("/").expect("absolute profile dir"))
    };
    let detour = root.join("detour");
    let _ = fs::remove_file(&detour);
    std::os::unix::fs::symlink(&value, &detour).expect("symlink detour");
    let mut targets = vec![
        (value.join("token"), true),
        (value.join("./missing/../token"), true),
        (named.join("token"), true),
        (real.join("token"), true),
        (detour.join("token"), true),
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

fn resolved_folder(path: &Path) -> PathBuf {
    fs::canonicalize(path).expect("canonicalize folder")
}

fn with_linked_home(run: impl FnOnce(&Path)) {
    let root = std::env::temp_dir().join(format!("af-linked-home-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("Home")).expect("mkdir home");
    std::os::unix::fs::symlink(root.join("Home"), root.join("Home-Link")).expect("symlink home");
    run(&root);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(target_os = "macos")]
fn other_spellings(path: &Path) -> Vec<PathBuf> {
    [
        "/System/Volumes/Data",
        "/system/volumes/data",
        "/.nofollow",
        "/.resolve/1",
        "/.nofollow/System/Volumes/Data",
    ]
    .map(|prefix| PathBuf::from(format!("{prefix}{}", path.display())))
    .to_vec()
}

#[cfg(not(target_os = "macos"))]
fn other_spellings(_path: &Path) -> Vec<PathBuf> {
    Vec::new()
}

fn every_spelling(path: &Path) -> Vec<PathBuf> {
    let mut names = other_spellings(path);
    names.push(path.to_path_buf());
    names
}

#[cfg(target_os = "macos")]
fn spelled_by_inode(path: &Path) -> PathBuf {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).expect("metadata");
    PathBuf::from(format!("/.vol/{}/{}", meta.dev(), meta.ino()))
}

fn with_plain_home(run: impl FnOnce(&Path)) {
    let root = std::env::temp_dir().join(format!("af-spelled-home-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("home/repo")).expect("mkdir home");
    let resolved = fs::canonicalize(&root).expect("canonicalize root");
    run(&resolved);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn every_spelling_of_a_folder_gets_the_same_verdict() {
    with_plain_home(|root| {
        let home = root.join("home");
        let other_homes = other_spellings(&home);
        let mut pairs = vec![(home.clone(), home.clone())];
        pairs.extend(
            other_homes
                .iter()
                .map(|other| (other.clone(), home.clone())),
        );
        pairs.extend(
            other_homes
                .iter()
                .map(|other| (home.clone(), other.clone())),
        );
        pairs.extend(
            other_homes
                .iter()
                .cloned()
                .zip(other_homes.iter().rev().cloned()),
        );
        for (spelled_home, target_home) in pairs {
            let home_name = spelled_home.to_str().expect("utf-8 home");
            for (rels, blocked) in [
                (DENIED_LOGIN_PATHS, true),
                (ALLOWED_PATHS, false),
                (&["repo/notes.md"][..], false),
            ] {
                for rel in rels {
                    let target = target_home.join(rel);
                    assert_eq!(
                        blocked_by_every_guard(&target, root, home_name),
                        blocked,
                        "HOME={home_name} {}",
                        target.display()
                    );
                }
            }
        }
    });
}

#[test]
fn links_to_plain_folders_stay_open() {
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let links = root.join("links");
        fs::create_dir_all(&links).expect("mkdir links");
        let mut target = home.join("repo");
        for name in ["first", "second", "third"] {
            let link = links.join(name);
            std::os::unix::fs::symlink(&target, &link).expect("symlink");
            for spelled in every_spelling(&link) {
                for inner in ["notes.md", "missing/notes.md"] {
                    let path = spelled.join(inner);
                    assert!(
                        !blocked_by_every_guard(&path, root, home_name),
                        "{}",
                        path.display()
                    );
                }
            }
            target = link;
        }
        std::os::unix::fs::symlink(root.join("unplugged/repo"), links.join("gone"))
            .expect("symlink");
        assert!(!blocked_by_every_guard(
            &links.join("gone/notes.md"),
            root,
            home_name
        ));
    });
}

#[test]
fn home_and_root_folders_are_recognized_in_every_spelling() {
    with_plain_home(|root| {
        let home = root.join("home");
        let links = root.join("links");
        fs::create_dir_all(&links).expect("mkdir links");
        fs::create_dir_all(root.join("home-notes")).expect("mkdir sibling");
        for (name, target) in [
            ("home", home.clone()),
            ("home-again", links.join("home")),
            ("root", PathBuf::from("/")),
            ("repo", home.join("repo")),
            ("repo-again", links.join("repo")),
        ] {
            std::os::unix::fs::symlink(target, links.join(name)).expect("symlink");
        }
        let mut home_names = every_spelling(&home);
        home_names.extend(every_spelling(&links.join("home")));
        let mut home_folders = home_names.clone();
        home_folders.extend([links.join("home-again"), home.join("repo/..")]);
        #[cfg(target_os = "macos")]
        home_folders.push(spelled_by_inode(&home));
        let mut plain_folders = vec![root.join("home-notes"), root.join("missing/repo")];
        for folder in [
            home.join("repo"),
            links.join("repo-again"),
            links.join("home/repo"),
        ] {
            plain_folders.extend(every_spelling(&folder));
        }
        for home_name in &home_names {
            for folder in &home_folders {
                assert!(
                    is_home_or_root_folder(folder, Some(home_name)),
                    "HOME={} {}",
                    home_name.display(),
                    folder.display()
                );
            }
            for folder in &plain_folders {
                assert!(
                    !is_home_or_root_folder(folder, Some(home_name)),
                    "HOME={} {}",
                    home_name.display(),
                    folder.display()
                );
            }
        }
        for folder in [Path::new("/"), &links.join("root")] {
            assert!(is_home_or_root_folder(folder, None), "{}", folder.display());
        }
        assert!(!is_home_or_root_folder(&home, None));
    });
}


#[test]
fn protected_folder_message_names_no_provider_folder() {
    let message = super::stop_deny_message(af_protocol::policy::PolicyDenyReason::ProtectedPath);
    for dir in registered_descriptors().flat_map(ProviderDescriptor::private_home_dirs) {
        assert!(!message.contains(dir), "{dir}: {message}");
    }
    assert!(message.contains("실제 위치") && message.contains("다시 골라"));
}

#[test]
fn every_spelling_of_a_profile_dir_gets_the_same_verdict() {
    with_plain_home(|root| {
        for (profile, spelled_profile) in [root, Path::new("/usr/local/af-login-name")]
            .map(|base| base.join("profile"))
            .iter()
            .flat_map(|dir| every_spelling(dir).into_iter().map(move |name| (dir, name)))
        {
            let sibling = profile.with_file_name("profile-notes");
            let value = spelled_profile.to_str().expect("utf-8 profile");
            for follows_links in [true, false] {
                let guard = || LoginGuard::for_home_and_env(root, None, &[(value, follows_links)]);
                for target in every_spelling(&profile.join("token")) {
                    let resolved = af_protocol::policy::resolve_path_for_policy(&target);
                    assert!(
                        af_protocol::policy::is_protected_write_target(
                            &resolved,
                            &guard().into_dirs()
                        ),
                        "{value} {}",
                        target.display()
                    );
                    assert!(
                        follows_links || guard().blocks_by_name(&target),
                        "{value} {}",
                        target.display()
                    );
                }
                for target in every_spelling(&sibling.join("a.md")) {
                    let resolved = af_protocol::policy::resolve_path_for_policy(&target);
                    assert!(
                        !guard().blocks_by_name(&target)
                            && !af_protocol::policy::is_protected_write_target(
                                &resolved,
                                &guard().into_dirs()
                            ),
                        "{value} {}",
                        target.display()
                    );
                }
            }
        }
    });
}

#[cfg(target_os = "macos")]
#[test]
fn a_path_that_hides_its_folder_is_blocked_like_any_unresolved_path() {
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let hidden = spelled_by_inode(&home);
        for target in [hidden.clone(), hidden.join("repo/notes.md")] {
            assert!(
                blocked_by_every_guard(&target, root, home_name),
                "{}",
                target.display()
            );
            assert!(
                LoginGuard::for_home(root, Some(home_name)).blocks_by_name(&target),
                "{}",
                target.display()
            );
        }
    });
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
        let resolved_home = resolved_folder(&root.join("Home"));
        let spelled_homes: Vec<_> = other_spellings(&resolved_home)
            .into_iter()
            .flat_map(|spelled| {
                [
                    (spelled.clone(), resolved_home.clone()),
                    (resolved_home.clone(), spelled),
                ]
            })
            .collect();
        for (home, repeated_home) in linked_homes
            .iter()
            .chain(&named_homes)
            .chain(&spelled_homes)
        {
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
