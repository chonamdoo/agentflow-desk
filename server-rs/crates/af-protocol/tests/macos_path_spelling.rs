#![cfg(target_os = "macos")]

use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};

use af_protocol::policy::{
    collect_protected_login_dirs_with_env, is_protected_write_target, resolve_path_for_policy,
    resolve_path_for_policy_strict,
};

struct TempRoot(PathBuf);

impl TempRoot {
    fn new(label: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let dir = std::env::temp_dir().join(format!("{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp root");
        Self(fs::canonicalize(dir).expect("canonicalize temp root"))
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn other_spellings(path: &Path) -> Vec<PathBuf> {
    let name = path.display();
    [
        format!("/System/Volumes/Data{name}"),
        format!("/system/volumes/DATA{name}"),
        format!("/.nofollow{name}"),
        format!("/.NoFollow{name}"),
        format!("/.resolve/0{name}"),
        format!("/.resolve/1{name}"),
        format!("/.nofollow/System/Volumes/Data{name}"),
        format!("/.resolve/1/.nofollow/System/Volumes/Data{name}"),
    ]
    .map(PathBuf::from)
    .to_vec()
}

#[test]
fn every_spelling_of_a_path_resolves_to_the_same_name() {
    let root = TempRoot::new("af-path-spelling");
    let folder = root.0.join("folder");
    fs::create_dir_all(folder.join("inner")).expect("create folder");
    symlink(folder.join("inner"), root.0.join("link")).expect("symlink");
    for (target, resolved) in [
        (folder.clone(), folder.clone()),
        (
            folder.join("missing/file.md"),
            folder.join("missing/file.md"),
        ),
        (root.0.join("missing"), root.0.join("missing")),
        (root.0.join("link/../file.md"), folder.join("file.md")),
    ] {
        for spelled in other_spellings(&target) {
            assert_eq!(
                resolve_path_for_policy_strict(&spelled).as_ref(),
                Some(&resolved),
                "{}",
                spelled.display()
            );
        }
    }
}

#[test]
fn a_link_to_another_spelling_resolves_to_the_same_name() {
    let root = TempRoot::new("af-path-spelling-link");
    let folder = root.0.join("folder");
    fs::create_dir_all(&folder).expect("create folder");
    for (index, spelled) in other_spellings(&folder).iter().enumerate() {
        let link = root.0.join(format!("link-{index}"));
        symlink(spelled, &link).expect("symlink");
        assert_eq!(
            resolve_path_for_policy_strict(&link.join("file.md")),
            Some(folder.join("file.md")),
            "{}",
            spelled.display()
        );
    }
}

#[test]
fn a_path_that_hides_its_folder_is_not_resolved() {
    let root = TempRoot::new("af-path-spelling-inode");
    let meta = fs::metadata(&root.0).expect("metadata");
    let hidden = PathBuf::from(format!("/.vol/{}/{}", meta.dev(), meta.ino()));
    assert!(hidden.is_dir(), "{}", hidden.display());
    let link = root.0.join("link");
    symlink(&hidden, &link).expect("symlink");
    for path in [
        hidden.clone(),
        hidden.join("file.md"),
        hidden.join("../../../file.md"),
        link.join("file.md"),
    ] {
        assert_eq!(
            resolve_path_for_policy_strict(&path),
            None,
            "{}",
            path.display()
        );
    }
}

#[test]
fn a_data_volume_folder_missing_from_the_root_keeps_its_name() {
    let only_there = "/System/Volumes/Data/af-only-on-the-data-volume";
    for (name, resolved) in [
        ("/System/Volumes/Data", "/System/Volumes/Data"),
        (only_there, only_there),
        (
            "/System/Volumes/Data/private/../af-only-on-the-data-volume",
            only_there,
        ),
    ] {
        assert_eq!(resolve_path_for_policy(Path::new(name)), resolved);
    }
}

#[test]
fn login_dirs_are_protected_in_every_spelling_of_home_and_target() {
    let root = TempRoot::new("af-path-spelling-home");
    let home = root.0.join("home");
    fs::create_dir_all(home.join(".claude")).expect("create settings dir");
    let spelled = |path: &Path| {
        let mut names = other_spellings(path);
        names.push(path.to_path_buf());
        names
    };
    for spelled_home in spelled(&home) {
        let dirs = collect_protected_login_dirs_with_env(None, spelled_home.to_str(), &[]);
        for (rel, protected) in [
            (".claude/settings.json", true),
            (".codex/config.toml", true),
            (".claude-notes/a.md", false),
            ("repo/a.md", false),
        ] {
            for target in spelled(&home.join(rel)) {
                assert_eq!(
                    is_protected_write_target(&resolve_path_for_policy(&target), &dirs),
                    protected,
                    "HOME={} {}",
                    spelled_home.display(),
                    target.display()
                );
            }
        }
    }
}
