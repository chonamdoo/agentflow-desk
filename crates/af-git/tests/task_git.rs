//! Actual Git/filesystem oracles for §7.1a (not worker lifecycle evidence).
use af_git::task::{Git, Limits};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@e",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}
fn setup(name: &str) -> (PathBuf, PathBuf, String, Git) {
    let root = std::env::temp_dir().join(format!("af-task-git-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("source")).unwrap();
    let root = root.canonicalize().unwrap();
    let source = root.join("source");
    git(&source, &["init", "-q", "-b", "main"]);
    fs::write(source.join("file.txt"), "base\n").unwrap();
    git(&source, &["add", "file.txt"]);
    git(&source, &["commit", "-qm", "base"]);
    let base = git(&source, &["rev-parse", "HEAD"]);
    let ctl = Git::new(PathBuf::from("/usr/bin/git"), Duration::from_secs(20)).unwrap();
    (root, source, base, ctl)
}
fn limits() -> Limits {
    Limits {
        bytes: 16 * 1024 * 1024,
        files: 10000,
    }
}

#[test]
fn private_objects_and_multi_commit_empty_commit_oids_survive_collection() {
    let (root, source, base, ctl) = setup("history");
    let a = ctl
        .allocate(
            &source.join(".git"),
            &root,
            "task",
            &base,
            "refs/heads/af/run/task/head",
            limits(),
        )
        .unwrap();
    let source_loose = source
        .join(".git/objects")
        .join(&base[..2])
        .join(&base[2..]);
    let private_loose = a
        .path
        .join(".git/objects")
        .join(&base[..2])
        .join(&base[2..]);
    assert_ne!(
        fs::metadata(source_loose).unwrap().ino(),
        fs::metadata(private_loose).unwrap().ino()
    );
    assert!(!a.path.join(".git/objects/info/alternates").exists());
    fs::write(a.path.join("file.txt"), "RED\n").unwrap();
    git(&a.path, &["commit", "-qam", "RED"]);
    let red = git(&a.path, &["rev-parse", "HEAD"]);
    fs::write(a.path.join("file.txt"), "GREEN\n").unwrap();
    git(&a.path, &["commit", "-qam", "GREEN"]);
    git(&a.path, &["commit", "--allow-empty", "-qm", "rebuttal"]);
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    let q = ctl
        .collect_after_stop(&a, &root, "quarantine", &tip, &tip, limits())
        .unwrap();
    assert_eq!(git(q.path(), &["rev-parse", "refs/heads/candidate"]), tip);
    assert!(git(q.path(), &["rev-list", "refs/heads/candidate"]).contains(&red));
    assert_eq!(git(&source, &["rev-parse", "HEAD"]), base);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn worker_git_config_and_hooks_are_never_executed_during_collection() {
    let (root, source, base, ctl) = setup("config");
    let a = ctl
        .allocate(
            &source.join(".git"),
            &root,
            "task",
            &base,
            "refs/heads/af/run/task/head",
            limits(),
        )
        .unwrap();
    fs::write(
        a.path.join(".git/config"),
        format!(
            "[core]\n hooksPath = {}\n fsmonitor = touch {}\n[include]\n path = /does/not/exist\n",
            root.join("hooks").display(),
            root.join("BAD").display()
        ),
    )
    .unwrap();
    fs::create_dir(root.join("hooks")).unwrap();
    fs::write(
        root.join("hooks/reference-transaction"),
        format!("#!/bin/sh\ntouch {}\n", root.join("BAD").display()),
    )
    .unwrap();
    fs::set_permissions(
        root.join("hooks/reference-transaction"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    let q = ctl
        .collect_after_stop(&a, &root, "quarantine", &base, &base, limits())
        .unwrap();
    assert_eq!(git(q.path(), &["rev-parse", "refs/heads/candidate"]), base);
    assert!(!root.join("BAD").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn symlinked_object_component_handoff_mismatch_and_quota_refuse_without_adoption() {
    let (root, source, base, ctl) = setup("reject");
    let a = ctl
        .allocate(
            &source.join(".git"),
            &root,
            "task",
            &base,
            "refs/heads/af/run/task/head",
            limits(),
        )
        .unwrap();
    assert!(
        ctl.collect_after_stop(&a, &root, "mismatch", &base, &"b".repeat(40), limits())
            .is_err()
    );
    assert!(
        ctl.collect_after_stop(
            &a,
            &root,
            "tiny",
            &base,
            &base,
            Limits { bytes: 1, files: 1 }
        )
        .is_err()
    );
    let objects = a.path.join(".git/objects");
    fs::rename(&objects, a.path.join("objects-preserved")).unwrap();
    symlink(source.join(".git/objects"), &objects).unwrap();
    assert!(
        ctl.collect_after_stop(&a, &root, "symlink", &base, &base, limits())
            .is_err()
    );
    assert!(a.path.join("objects-preserved").exists());
    assert_eq!(git(&source, &["rev-parse", "HEAD"]), base);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn directory_replacement_corruption_and_hardlinks_fail_without_touching_worker_files() {
    for variant in ["root", "git", "objects", "corrupt", "hardlink"] {
        let (root, source, base, ctl) = setup(variant);
        let a = ctl
            .allocate(
                &source.join(".git"),
                &root,
                "task",
                &base,
                "refs/heads/af/run/task/head",
                limits(),
            )
            .unwrap();
        fs::write(a.path.join("dirty.txt"), "preserve dirty\n").unwrap();
        fs::write(a.path.join("ignored.tmp"), "preserve ignored\n").unwrap();
        let object = a
            .path
            .join(".git/objects")
            .join(&base[..2])
            .join(&base[2..]);
        match variant {
            "root" => {
                fs::rename(&a.path, root.join("original-task")).unwrap();
                ctl.allocate(
                    &source.join(".git"),
                    &root,
                    "task",
                    &base,
                    "refs/heads/af/run/task/head",
                    limits(),
                )
                .unwrap();
            }
            "git" | "objects" => {
                let path = if variant == "git" {
                    a.path.join(".git")
                } else {
                    a.path.join(".git/objects")
                };
                fs::rename(&path, a.path.join("preserved-original")).unwrap();
                let replacement = ctl
                    .allocate(
                        &source.join(".git"),
                        &root,
                        "replacement",
                        &base,
                        "refs/heads/af/run/task/head",
                        limits(),
                    )
                    .unwrap();
                let from = if variant == "git" {
                    replacement.path.join(".git")
                } else {
                    replacement.path.join(".git/objects")
                };
                fs::rename(from, &path).unwrap();
            }
            "corrupt" => fs::write(&object, "broken object\n").unwrap(),
            "hardlink" => fs::hard_link(&object, a.path.join("object-link")).unwrap(),
            _ => unreachable!(),
        }
        assert!(
            ctl.collect_after_stop(&a, &root, "quarantine", &base, &base, limits())
                .is_err(),
            "{variant}"
        );
        let preserved = if variant == "root" {
            root.join("original-task")
        } else {
            a.path.clone()
        };
        assert_eq!(
            fs::read_to_string(preserved.join("dirty.txt")).unwrap(),
            "preserve dirty\n"
        );
        assert_eq!(
            fs::read_to_string(preserved.join("ignored.tmp")).unwrap(),
            "preserve ignored\n"
        );
        assert_eq!(git(&source, &["rev-parse", "HEAD"]), base);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn copied_pack_is_reindexed_without_using_a_workers_index_or_alternates() {
    let (root, source, base, ctl) = setup("pack");
    let a = ctl
        .allocate(
            &source.join(".git"),
            &root,
            "task",
            &base,
            "refs/heads/af/run/task/head",
            limits(),
        )
        .unwrap();
    git(&a.path, &["repack", "-ad"]);
    for entry in fs::read_dir(a.path.join(".git/objects/pack")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|x| x == "idx") {
            fs::remove_file(&path).unwrap();
            fs::write(path, "malicious index bytes\n").unwrap();
        }
    }
    let q = ctl
        .collect_after_stop(&a, &root, "quarantine", &base, &base, limits())
        .unwrap();
    assert_eq!(git(q.path(), &["rev-parse", "refs/heads/candidate"]), base);
    git(&source, &["update-ref", "refs/heads/int-run", &base]);
    ctl.publish_task(
        &q,
        af_git::task::ImportGuard {
            integration_ref: "refs/heads/int-run",
            expected_integration: &base,
            task_ref: "refs/heads/af/run/task/head",
            expected_task: None,
        },
        limits(),
    )
    .unwrap();
    assert_eq!(
        git(&source, &["rev-parse", "refs/heads/af/run/task/head"]),
        base
    );
    fs::write(
        a.path.join(".git/objects/info/alternates"),
        source.join(".git/objects").as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    assert!(
        ctl.collect_after_stop(&a, &root, "alternate", &base, &base, limits())
            .is_err()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn metadata_entries_cannot_bypass_the_collection_count_bound() {
    let (root, source, base, ctl) = setup("entry-quota");
    let a = ctl
        .allocate(
            &source.join(".git"),
            &root,
            "task",
            &base,
            "refs/heads/af/run/task/head",
            limits(),
        )
        .unwrap();
    for number in 0..20 {
        let name = format!("pack-{number:040x}.idx");
        fs::write(
            a.path.join(".git/objects/pack").join(name),
            "ignored index\n",
        )
        .unwrap();
    }
    assert!(
        ctl.collect_after_stop(
            &a,
            &root,
            "quarantine",
            &base,
            &base,
            Limits {
                bytes: 16 * 1024 * 1024,
                files: 10
            }
        )
        .is_err()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn validated_history_publishes_only_the_task_ref_with_expected_integration_cas() {
    use af_git::task::ImportGuard;
    let (root, source, base, ctl) = setup("publish");
    let task_ref = "refs/heads/af/run/task/head";
    git(&source, &["update-ref", "refs/heads/int-run", &base]);
    let a = ctl
        .allocate(
            &source.join(".git"),
            &root,
            "task",
            &base,
            task_ref,
            limits(),
        )
        .unwrap();
    fs::write(a.path.join("file.txt"), "RED\n").unwrap();
    git(&a.path, &["commit", "-qam", "RED"]);
    let red = git(&a.path, &["rev-parse", "HEAD"]);
    git(
        &a.path,
        &["commit", "--allow-empty", "-qm", "GREEN handoff"],
    );
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    let q = ctl
        .collect_after_stop(&a, &root, "quarantine", &tip, &tip, limits())
        .unwrap();
    let guard = ImportGuard {
        integration_ref: "refs/heads/int-run",
        expected_integration: &base,
        task_ref,
        expected_task: None,
    };
    ctl.publish_task(&q, guard, limits()).unwrap();
    assert_eq!(git(&source, &["rev-parse", task_ref]), tip);
    assert!(git(&source, &["rev-list", task_ref]).contains(&red));
    assert_eq!(git(&source, &["rev-parse", "refs/heads/int-run"]), base);
    assert_eq!(git(&source, &["rev-parse", "HEAD"]), base);
    // Another publisher cannot overwrite the task ref or skip the int CAS.
    assert!(ctl.publish_task(&q, guard, limits()).is_err());
    fs::write(source.join("file.txt"), "concurrent user change\n").unwrap();
    git(&source, &["commit", "-qam", "concurrent user"]);
    let moved = git(&source, &["rev-parse", "HEAD"]);
    git(&source, &["update-ref", "refs/heads/int-run", &moved]);
    let stale = ImportGuard {
        integration_ref: "refs/heads/int-run",
        expected_integration: &base,
        task_ref,
        expected_task: Some(&tip),
    };
    assert!(ctl.publish_task(&q, stale, limits()).is_err());
    assert_eq!(git(&source, &["rev-parse", task_ref]), tip);
    assert!(!source.join(".git/refs/heads/af/run/another/head").exists());
    assert_eq!(git(&source, &["rev-parse", "refs/heads/int-run"]), moved);
    assert_eq!(git(&a.path, &["rev-parse", "HEAD"]), tip);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn allocation_uses_its_own_config_even_with_source_attributes_and_executable_hooks() {
    let (root, source, _, ctl) = setup("source-config");
    fs::write(source.join(".gitattributes"), "*.txt filter=evil\n").unwrap();
    git(&source, &["add", ".gitattributes"]);
    git(&source, &["commit", "-qm", "attributes"]);
    let base = git(&source, &["rev-parse", "HEAD"]);
    let hooks = root.join("evil-hooks");
    fs::create_dir(&hooks).unwrap();
    let script = hooks.join("post-checkout");
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch {}\n", root.join("BAD").display()),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let mut config = fs::read_to_string(source.join(".git/config")).unwrap();
    config.push_str(&format!("[core]\n hooksPath = {}\n fsmonitor = touch {}\n[filter \"evil\"]\n smudge = touch {}; cat\n", hooks.display(), root.join("BAD").display(), root.join("BAD").display()));
    fs::write(source.join(".git/config"), config).unwrap();
    let a = ctl
        .allocate(
            &source.join(".git"),
            &root,
            "task",
            &base,
            "refs/heads/af/run/task/head",
            limits(),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(a.path.join("file.txt")).unwrap(),
        "base\n"
    );
    assert!(!root.join("BAD").exists());
    assert!(
        !fs::read_to_string(a.path.join(".git/config"))
            .unwrap()
            .contains("evil")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn unrelated_handoff_and_symlinked_loose_object_fail_closed() {
    for variant in ["unrelated", "loose-symlink"] {
        let (root, source, base, ctl) = setup(variant);
        let a = ctl
            .allocate(
                &source.join(".git"),
                &root,
                "task",
                &base,
                "refs/heads/af/run/task/head",
                limits(),
            )
            .unwrap();
        let candidate = if variant == "unrelated" {
            git(&a.path, &["checkout", "--orphan", "unrelated"]);
            git(
                &a.path,
                &["commit", "--allow-empty", "-qm", "unrelated history"],
            );
            git(&a.path, &["rev-parse", "HEAD"])
        } else {
            let object = a
                .path
                .join(".git/objects")
                .join(&base[..2])
                .join(&base[2..]);
            fs::remove_file(&object).unwrap();
            symlink(
                source
                    .join(".git/objects")
                    .join(&base[..2])
                    .join(&base[2..]),
                &object,
            )
            .unwrap();
            base.clone()
        };
        assert!(
            ctl.collect_after_stop(&a, &root, "quarantine", &candidate, &candidate, limits())
                .is_err()
        );
        assert_eq!(git(&source, &["rev-parse", "HEAD"]), base);
        assert!(a.path.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
