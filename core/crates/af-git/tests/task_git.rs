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
    let private_pack = fs::read_dir(a.path.join(".git/objects/pack"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "pack"))
        .unwrap();
    let source_loose = source
        .join(".git/objects")
        .join(&base[..2])
        .join(&base[2..]);
    assert_ne!(
        fs::metadata(source_loose).unwrap().ino(),
        fs::metadata(private_pack).unwrap().ino()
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
        let object = fs::read_dir(a.path.join(".git/objects/pack"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "pack"))
            .unwrap();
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
    git(
        &a.path,
        &["commit", "--allow-empty", "-qm", "second candidate"],
    );
    let second = git(&a.path, &["rev-parse", "HEAD"]);
    assert_ne!(second, tip);
    let q2 = ctl
        .collect_after_stop(&a, &root, "second-q", &second, &second, limits())
        .unwrap();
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
    assert!(ctl.publish_task(&q2, stale, limits()).is_err());
    assert_eq!(git(&source, &["rev-parse", task_ref]), tip);
    assert!(!source.join(".git/refs/heads/af/run/another/head").exists());
    assert_eq!(git(&source, &["rev-parse", "refs/heads/int-run"]), moved);
    assert_eq!(git(&a.path, &["rev-parse", "HEAD"]), second);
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
            let directory = a.path.join(".git/objects").join(&base[..2]);
            fs::create_dir_all(&directory).unwrap();
            let object = directory.join(&base[2..]);
            fs::write(&object, "will be replaced").unwrap();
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

#[test]
fn opus_h1_quota_refusal_must_not_publish_a_truncated_controller_object() {
    let (root, source, base, ctl) = setup("opus-h1");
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
    fs::write(
        a.path.join("new-file.txt"),
        (0..12000)
            .map(|i| format!("{i:08x} different data\n"))
            .collect::<String>(),
    )
    .unwrap();
    git(&a.path, &["add", "new-file.txt"]);
    git(&a.path, &["commit", "-qm", "new"]);
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    let q = ctl
        .collect_after_stop(&a, &root, "quarantine", &tip, &tip, limits())
        .unwrap();
    let mut files = Vec::new();
    for directory in fs::read_dir(q.path().join("objects")).unwrap() {
        let directory = directory.unwrap();
        let prefix = directory.file_name().to_string_lossy().into_owned();
        if prefix.len() != 2 {
            continue;
        }
        for file in fs::read_dir(directory.path()).unwrap() {
            let file = file.unwrap();
            files.push((
                format!("{prefix}/{}", file.file_name().to_string_lossy()),
                file.metadata().unwrap().len(),
            ));
        }
    }
    files.sort();
    let mut preceding = 0;
    let mut target = None;
    for (name, size) in &files {
        if !source.join(".git/objects").join(name).exists() {
            target = Some(source.join(".git/objects").join(name));
            break;
        }
        preceding += size;
    }
    let target = target.unwrap();
    let guard = af_git::task::ImportGuard {
        integration_ref: "refs/heads/int-run",
        expected_integration: &base,
        task_ref,
        expected_task: None,
    };
    let refusal = ctl.publish_task(
        &q,
        guard,
        Limits {
            bytes: preceding + 1,
            files: 10000,
        },
    );
    println!("preexisting_bytes_before_first_new_object={preceding} refusal={refusal:?}");
    assert!(refusal.is_err());
    let visible = fs::metadata(&target).map(|m| m.len());
    let check = Command::new("/usr/bin/git")
        .args([
            "--git-dir",
            source.join(".git").to_str().unwrap(),
            "fsck",
            "--strict",
        ])
        .output()
        .unwrap();
    let retry = ctl.publish_task(&q, guard, limits());
    println!(
        "visible_new_object={target:?} bytes={visible:?} fsck_rc={:?} fsck_stderr={} retry={retry:?}",
        check.status.code(),
        String::from_utf8_lossy(&check.stderr)
    );
    assert!(
        visible.is_err(),
        "quota refusal exposed a partial final object"
    );
    assert!(check.status.success());
    assert!(retry.is_ok());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn opus_h2_valid_cross_pack_store_must_allocate_in_both_pack_orders() {
    use std::io::Write;
    use std::process::Stdio;
    let mut failures = Vec::new();
    for child_first in [true, false] {
        let (root, source, base, ctl) = setup(if child_first {
            "opus-h2-child-first"
        } else {
            "opus-h2-base-first"
        });
        git(&source, &["repack", "-ad"]);
        git(&source, &["prune-packed"]);
        let pack_dir = source.join(".git/objects/pack");
        let base_pack = fs::read_dir(&pack_dir)
            .unwrap()
            .map(|x| x.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "pack"))
            .unwrap();
        let base_bytes = fs::read(&base_pack).unwrap();
        fs::write(source.join("file.txt"), "new cross-pack commit\n").unwrap();
        git(&source, &["commit", "-qam", "next"]);
        let tip = git(&source, &["rev-parse", "HEAD"]);
        let mut pack = Command::new("/usr/bin/git")
            .args(["pack-objects", "--revs", "--stdout"])
            .current_dir(&source)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        pack.stdin
            .take()
            .unwrap()
            .write_all(format!("{tip}\n^{base}\n").as_bytes())
            .unwrap();
        let pack = pack.wait_with_output().unwrap();
        assert!(
            pack.status.success(),
            "{}",
            String::from_utf8_lossy(&pack.stderr)
        );
        for file in fs::read_dir(&pack_dir).unwrap() {
            fs::remove_file(file.unwrap().path()).unwrap();
        }
        let low = format!("pack-{}.pack", "0".repeat(40));
        let high = format!("pack-{}.pack", "f".repeat(40));
        fs::write(
            pack_dir.join(&low),
            if child_first {
                &pack.stdout
            } else {
                &base_bytes
            },
        )
        .unwrap();
        fs::write(
            pack_dir.join(&high),
            if child_first {
                &base_bytes
            } else {
                &pack.stdout
            },
        )
        .unwrap();
        git(
            &source,
            &["index-pack", pack_dir.join(&low).to_str().unwrap()],
        );
        git(
            &source,
            &["index-pack", pack_dir.join(&high).to_str().unwrap()],
        );
        git(&source, &["prune-packed"]);
        git(&source, &["fsck", "--strict", "--no-dangling"]);
        let result = ctl.allocate(
            &source.join(".git"),
            &root,
            "task",
            &tip,
            "refs/heads/af/run/task/head",
            limits(),
        );
        println!("child_first={child_first} source_fsck=PASS allocate={result:?}");
        if let Err(error) = result {
            failures.push((child_first, error.to_string()));
        }
        fs::remove_dir_all(root).unwrap();
    }
    assert!(
        failures.is_empty(),
        "valid source cross-pack stores refused: {failures:?}"
    );
}

#[test]
fn ignored_pack_metadata_has_independent_type_link_and_byte_guards() {
    for extension in ["idx", "rev", "keep"] {
        for variant in ["symlink", "fifo", "directory", "hardlink", "sparse"] {
            let (root, source, base, ctl) = setup(&format!("metadata-{extension}-{variant}"));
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
            let path = a
                .path
                .join(".git/objects/pack")
                .join(format!("pack-{}.{extension}", "f".repeat(40)));
            match variant {
                "symlink" => symlink(a.path.join("file.txt"), &path).unwrap(),
                "fifo" => assert!(
                    Command::new("/usr/bin/mkfifo")
                        .arg(&path)
                        .status()
                        .unwrap()
                        .success()
                ),
                "directory" => fs::create_dir(&path).unwrap(),
                "hardlink" => fs::hard_link(a.path.join("file.txt"), &path).unwrap(),
                "sparse" => fs::File::create(&path)
                    .unwrap()
                    .set_len(1024 * 1024)
                    .unwrap(),
                _ => unreachable!(),
            }
            let result = ctl.collect_after_stop(
                &a,
                &root,
                "quarantine",
                &base,
                &base,
                Limits {
                    bytes: 65536,
                    files: 10000,
                },
            );
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains(if variant == "sparse" {
                    "object bytes exceeded"
                } else {
                    "unsafe object file"
                }),
                "{variant}.{extension}: {error}"
            );
            assert!(path.symlink_metadata().is_ok());
            fs::remove_dir_all(root).unwrap();
        }
    }
}

#[test]
fn object_info_is_bounded_and_unreadable_info_fails_closed() {
    for unreadable in [false, true] {
        if unreadable && rustix::process::geteuid().is_root() {
            eprintln!("skip unreadable objects/info: mode 000 does not deny root");
            continue;
        }
        let (root, source, base, ctl) = setup(if unreadable {
            "info-permission"
        } else {
            "info-entries"
        });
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
        let info = a.path.join(".git/objects/info");
        if unreadable {
            fs::set_permissions(&info, fs::Permissions::from_mode(0o0)).unwrap();
        } else {
            for i in 0..20 {
                fs::write(info.join(format!("metadata-{i}")), b"info").unwrap();
            }
        }
        let result = ctl.collect_after_stop(
            &a,
            &root,
            "quarantine",
            &base,
            &base,
            Limits {
                bytes: 1024 * 1024,
                files: 10,
            },
        );
        fs::set_permissions(&info, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn allocation_exports_only_the_pinned_base_closure() {
    let (root, source, base, ctl) = setup("base-closure");
    fs::write(source.join("unrelated"), {
        let mut state = 23u64;
        (0..100000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect::<Vec<_>>()
    })
    .unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-qm", "unrelated branch"]);
    let unrelated = git(&source, &["rev-parse", "HEAD"]);
    // Invalid but unreachable input must not turn base-closure export into
    // a whole-controller-store fsck/copy dependency.
    fs::create_dir_all(source.join(".git/objects/ff")).unwrap();
    fs::write(
        source.join(".git/objects/ff").join("f".repeat(38)),
        "unreachable corrupt object",
    )
    .unwrap();
    let a = ctl
        .allocate(
            &source.join(".git"),
            &root,
            "task",
            &base,
            "refs/heads/af/run/task/head",
            Limits {
                bytes: 4096,
                files: 20,
            },
        )
        .unwrap();
    let absent = Command::new("/usr/bin/git")
        .args(["cat-file", "-e", &unrelated])
        .current_dir(&a.path)
        .status()
        .unwrap();
    assert!(!absent.success(), "allocation leaked a non-base commit");
    assert_eq!(git(&a.path, &["rev-parse", "HEAD"]), base);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn publication_excludes_worker_dangling_objects_and_preserves_controller_packs() {
    let (root, source, base, ctl) = setup("candidate-closure");
    git(&source, &["repack", "-ad"]);
    let inventory = || {
        fs::read_dir(source.join(".git/objects/pack"))
            .unwrap()
            .map(|e| {
                let path = e.unwrap().path();
                (path.clone(), fs::read(path).unwrap())
            })
            .collect::<Vec<_>>()
    };
    let before = inventory();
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
    fs::write(a.path.join("dangling"), "not part of any commit").unwrap();
    let dangling = git(&a.path, &["hash-object", "-w", "dangling"]);
    fs::write(a.path.join("file.txt"), "candidate").unwrap();
    git(&a.path, &["commit", "-qam", "candidate"]);
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    fs::write(
        a.path.join(".git/config"),
        "[core]\n repositoryformatversion = 999\n",
    )
    .unwrap();
    let q = ctl
        .collect_after_stop(&a, &root, "q", &tip, &tip, limits())
        .unwrap();
    git(&source, &["update-ref", "refs/heads/int-run", &base]);
    ctl.publish_task(
        &q,
        af_git::task::ImportGuard {
            integration_ref: "refs/heads/int-run",
            expected_integration: &base,
            task_ref: &a.branch,
            expected_task: None,
        },
        limits(),
    )
    .unwrap();
    assert_eq!(git(&source, &["rev-parse", &a.branch]), tip);
    assert!(
        !Command::new("/usr/bin/git")
            .args(["cat-file", "-e", &dangling])
            .current_dir(&source)
            .status()
            .unwrap()
            .success(),
        "dangling worker object imported"
    );
    for (path, bytes) in before {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn committed_ref_with_lost_output_is_unknown_and_reobserved_without_republishing() {
    use af_git::task::{ImportGuard, PublicationError};
    let (root, source, base, ctl) = setup("unknown");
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
    git(&a.path, &["commit", "--allow-empty", "-qm", "candidate"]);
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    let q = ctl
        .collect_after_stop(&a, &root, "q", &tip, &tip, limits())
        .unwrap();
    git(&source, &["update-ref", "refs/heads/int-run", &base]);
    let wrapper = root.join("git-output-loss");
    fs::write(&wrapper, "#!/bin/sh\ncase \"$*\" in *' update-ref --no-deref --stdin') /usr/bin/git \"$@\" || exit $?; /usr/bin/head -c 2097152 /dev/zero;; *) exec /usr/bin/git \"$@\";; esac\n").unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let lossy = Git::new(wrapper, Duration::from_secs(20)).unwrap();
    let guard = ImportGuard {
        integration_ref: "refs/heads/int-run",
        expected_integration: &base,
        task_ref: &a.branch,
        expected_task: None,
    };
    assert!(matches!(
        lossy.publish_task(&q, guard, limits()),
        Err(PublicationError::Unknown(_))
    ));
    let observed = ctl.publication_refs(&q).unwrap();
    assert_eq!(observed.task.as_deref(), Some(tip.as_str()));
    assert_eq!(observed.integration.as_deref(), Some(base.as_str()));
    assert!(ctl.publish_task(&q, guard, limits()).is_err());
    assert_eq!(ctl.publication_refs(&q).unwrap(), observed);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn publication_write_failure_child() {
    if std::env::var_os("AF_TASK_GIT_WRITE_FAILURE_CHILD").is_none() {
        return;
    }
    use af_git::task::ImportGuard;
    let (root, source, base, ctl) = setup("write-failure");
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
    let mut state = 7u64;
    let bytes = (0..32768)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect::<Vec<_>>();
    fs::write(a.path.join("file.txt"), bytes).unwrap();
    git(&a.path, &["commit", "-qam", "candidate"]);
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    let q = ctl
        .collect_after_stop(&a, &root, "q", &tip, &tip, limits())
        .unwrap();
    git(&source, &["update-ref", "refs/heads/int-run", &base]);
    let wrapper = root.join("git-write-limit");
    fs::write(&wrapper, "#!/bin/sh\n/usr/bin/git \"$@\" || exit $?\ncase \"$(pwd -P):$*\" in *'/export-'*' fsck --strict '*) /usr/bin/prlimit --pid \"$PPID\" --fsize=1024:unlimited;; esac\n").unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let bounded = Git::new(wrapper, Duration::from_secs(20)).unwrap();
    let old_limit = rustix::process::getrlimit(rustix::process::Resource::Fsize);
    let guard = ImportGuard {
        integration_ref: "refs/heads/int-run",
        expected_integration: &base,
        task_ref: &a.branch,
        expected_task: None,
    };
    let result = bounded.publish_task(&q, guard, limits());
    let actual_limit = rustix::process::getrlimit(rustix::process::Resource::Fsize);
    rustix::process::setrlimit(rustix::process::Resource::Fsize, old_limit).unwrap();
    assert_eq!(
        actual_limit.current,
        Some(1024),
        "write-failure fixture never armed"
    );
    println!("actual_write_failure={result:?}");
    assert!(result.is_err());
    let pack = source.join(".git/objects/pack");
    assert!(
        fs::read_dir(&pack).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("pack-")),
        "failed write exposed a final controller pack/index"
    );
    assert_eq!(ctl.publication_refs(&q).unwrap().task, None);
    git(&source, &["fsck", "--strict", "--no-dangling"]);
    ctl.publish_task(&q, guard, limits()).unwrap();
    assert_eq!(
        ctl.publication_refs(&q).unwrap().task.as_deref(),
        Some(tip.as_str())
    );
    fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn actual_partial_write_leaves_no_final_object_and_retry_succeeds() {
    let output = Command::new("/bin/sh")
        .args(["-c", "trap '' XFSZ; exec \"$@\"", "sh"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "publication_write_failure_child", "--nocapture"])
        .env("AF_TASK_GIT_WRITE_FAILURE_CHILD", "1")
        .output()
        .unwrap();
    println!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success());
}

#[test]
fn publication_rejects_valid_replacement_repositories_and_wrong_ref_names() {
    use af_git::task::{ImportGuard, PublicationError};
    for variant in ["controller", "quarantine", "task-ref", "integration-ref"] {
        let (root, source, base, ctl) = setup(&format!("publish-pin-{variant}"));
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
        git(&a.path, &["commit", "--allow-empty", "-qm", "candidate"]);
        let tip = git(&a.path, &["rev-parse", "HEAD"]);
        let q = ctl
            .collect_after_stop(&a, &root, "q", &tip, &tip, limits())
            .unwrap();
        git(&source, &["update-ref", "refs/heads/int-run", &base]);
        match variant {
            "controller" => {
                git(
                    &root,
                    &[
                        "clone",
                        "--bare",
                        source.join(".git").to_str().unwrap(),
                        root.join("replacement").to_str().unwrap(),
                    ],
                );
                fs::rename(source.join(".git"), root.join("preserved-controller")).unwrap();
                fs::rename(root.join("replacement"), source.join(".git")).unwrap();
            }
            "quarantine" => {
                fs::rename(q.path(), root.join("preserved-q")).unwrap();
                git(
                    &root,
                    &[
                        "clone",
                        "--bare",
                        root.join("preserved-q").to_str().unwrap(),
                        q.path().to_str().unwrap(),
                    ],
                );
            }
            _ => {}
        }
        let result = ctl.publish_task(
            &q,
            ImportGuard {
                integration_ref: if variant == "integration-ref" {
                    "refs/heads/int-elsewhere"
                } else {
                    "refs/heads/int-run"
                },
                expected_integration: &base,
                task_ref: if variant == "task-ref" {
                    "refs/heads/af/run/another/head"
                } else {
                    &a.branch
                },
                expected_task: None,
            },
            limits(),
        );
        assert!(
            matches!(result, Err(PublicationError::Refused(_))),
            "{variant}: {result:?}"
        );
        assert_eq!(git(&source, &["rev-parse", "refs/heads/int-run"]), base);
        assert!(
            git(
                &source,
                &["for-each-ref", "--format=%(refname)", "refs/heads/af"]
            )
            .is_empty()
        );
        assert!(q.path().exists());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn symbolic_task_ref_cannot_redirect_publication_into_the_leader() {
    use af_git::task::ImportGuard;
    let (root, source, base, ctl) = setup("symbolic-task-ref");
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
    git(&source, &["update-ref", "refs/heads/int-run", &base]);
    let q0 = ctl
        .collect_after_stop(&a, &root, "q0", &base, &base, limits())
        .unwrap();
    let mut guard = ImportGuard {
        integration_ref: "refs/heads/int-run",
        expected_integration: &base,
        task_ref: &a.branch,
        expected_task: None,
    };
    ctl.publish_task(&q0, guard, limits()).unwrap();
    git(&a.path, &["commit", "--allow-empty", "-qm", "candidate"]);
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    let q1 = ctl
        .collect_after_stop(&a, &root, "q1", &tip, &tip, limits())
        .unwrap();
    git(&source, &["symbolic-ref", &a.branch, "refs/heads/main"]);
    guard.expected_task = Some(&base);
    let result = ctl.publish_task(&q1, guard, limits());
    let leader = git(&source, &["rev-parse", "refs/heads/main"]);
    println!("publication={result:?} leader_before={base} leader_after={leader} candidate={tip}");
    assert_eq!(
        leader, base,
        "symbolic owned task ref redirected a controller write into leader"
    );
    assert!(
        result.is_err(),
        "symbolic task refs must refuse before publication"
    );
    assert_eq!(
        git(&source, &["symbolic-ref", &a.branch]),
        "refs/heads/main"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn symbolic_ref_race_at_transaction_dispatch_cannot_write_the_leader() {
    use af_git::task::ImportGuard;
    let (root, source, base, ctl) = setup("symbolic-task-race");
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
    git(&source, &["update-ref", "refs/heads/int-run", &base]);
    let q0 = ctl
        .collect_after_stop(&a, &root, "q0", &base, &base, limits())
        .unwrap();
    let mut guard = ImportGuard {
        integration_ref: "refs/heads/int-run",
        expected_integration: &base,
        task_ref: &a.branch,
        expected_task: None,
    };
    ctl.publish_task(&q0, guard, limits()).unwrap();
    git(&a.path, &["commit", "--allow-empty", "-qm", "candidate"]);
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    let q1 = ctl
        .collect_after_stop(&a, &root, "q1", &tip, &tip, limits())
        .unwrap();
    let wrapper = root.join("git-symref-race");
    let marker = root.join("race-armed");
    fs::write(&wrapper, format!("#!/bin/sh\ncase \"$*\" in *' update-ref '*'--stdin') /usr/bin/git symbolic-ref refs/heads/af/run/task/head refs/heads/main || exit $?; /usr/bin/git symbolic-ref refs/heads/af/run/task/head > '{}';; esac\nexec /usr/bin/git \"$@\"\n", marker.display())).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let race = Git::new(wrapper, Duration::from_secs(20)).unwrap();
    guard.expected_task = Some(&base);
    let result = race.publish_task(&q1, guard, limits());
    assert_eq!(
        fs::read_to_string(&marker).unwrap(),
        "refs/heads/main\n",
        "race fixture never installed the alias"
    );
    let leader = git(&source, &["rev-parse", "refs/heads/main"]);
    println!(
        "raced_publication={result:?} leader_before={base} leader_after={leader} candidate={tip}"
    );
    assert_eq!(
        leader, base,
        "late symbolic alias redirected publication into leader"
    );
    assert!(result.is_ok());
    assert_eq!(git(&source, &["rev-parse", &a.branch]), tip);
    assert!(
        !Command::new("/usr/bin/git")
            .args(["symbolic-ref", "--quiet", &a.branch])
            .current_dir(&source)
            .status()
            .unwrap()
            .success()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn publication_checks_only_candidate_closure_despite_unreachable_controller_corruption() {
    use af_git::task::ImportGuard;
    let (root, source, base, ctl) = setup("controller-unreachable");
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
    git(&a.path, &["commit", "--allow-empty", "-qm", "candidate"]);
    let tip = git(&a.path, &["rev-parse", "HEAD"]);
    let q = ctl
        .collect_after_stop(&a, &root, "q", &tip, &tip, limits())
        .unwrap();
    git(&source, &["update-ref", "refs/heads/int-run", &base]);
    let unrelated = source.join(".git/objects/ff").join("f".repeat(38));
    fs::create_dir_all(unrelated.parent().unwrap()).unwrap();
    fs::write(&unrelated, "invalid unreachable object; preserve bytes").unwrap();
    let blob = git(&source, &["rev-parse", &format!("{base}:file.txt")]);
    let mut tree_bytes = b"0100644 file.txt\0".to_vec();
    for chunk in blob.as_bytes().chunks_exact(2) {
        tree_bytes.push(u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap());
    }
    use std::io::Write;
    use std::process::Stdio;
    let mut hash = Command::new("/usr/bin/git")
        .args(["hash-object", "--literally", "-t", "tree", "-w", "--stdin"])
        .current_dir(&source)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    hash.stdin.take().unwrap().write_all(&tree_bytes).unwrap();
    let hash = hash.wait_with_output().unwrap();
    assert!(hash.status.success());
    let bad_tree = String::from_utf8(hash.stdout).unwrap().trim().to_owned();
    let strict = Command::new("/usr/bin/git")
        .args(["fsck", "--strict", "--no-dangling", &bad_tree])
        .current_dir(&source)
        .output()
        .unwrap();
    assert!(
        !strict.status.success()
            && String::from_utf8_lossy(&strict.stderr).contains("zeroPaddedFilemode"),
        "fixture did not create a strict-failing tree"
    );
    let bad_path = source
        .join(".git/objects")
        .join(&bad_tree[..2])
        .join(&bad_tree[2..]);
    let bad_before = fs::read(&bad_path).unwrap();
    let before = fs::read(&unrelated).unwrap();
    let result = ctl.publish_task(
        &q,
        ImportGuard {
            integration_ref: "refs/heads/int-run",
            expected_integration: &base,
            task_ref: &a.branch,
            expected_task: None,
        },
        limits(),
    );
    println!("unreachable_controller_corruption_publication={result:?}");
    assert!(
        result.is_ok(),
        "unreachable controller input blocked a valid private closure"
    );
    assert_eq!(git(&source, &["rev-parse", &a.branch]), tip);
    assert_eq!(fs::read(&unrelated).unwrap(), before);
    assert_eq!(fs::read(&bad_path).unwrap(), bad_before);
    assert_eq!(git(&source, &["rev-parse", "refs/heads/main"]), base);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn publication_reobservation_refuses_both_live_and_dangling_symbolic_aliases() {
    let mut accepted = Vec::new();
    for target in ["refs/heads/main", "refs/heads/not-present"] {
        let (root, source, base, ctl) = setup(if target.ends_with("main") {
            "observe-alias-live"
        } else {
            "observe-alias-dangling"
        });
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
        let q = ctl
            .collect_after_stop(&a, &root, "q", &base, &base, limits())
            .unwrap();
        git(&source, &["symbolic-ref", &a.branch, target]);
        let result = ctl.publication_refs(&q);
        println!("reobserve_target={target} result={result:?}");
        if result.is_ok() {
            accepted.push(target);
        }
        assert_eq!(git(&source, &["symbolic-ref", &a.branch]), target);
        fs::remove_dir_all(root).unwrap();
    }
    assert!(
        accepted.is_empty(),
        "symbolic aliases reported as direct/absent refs: {accepted:?}"
    );
}

#[test]
fn cross_pack_worker_collection_and_publication_preserve_exact_oids_in_both_orders() {
    use af_git::task::ImportGuard;
    use std::io::Write;
    use std::process::Stdio;
    let mut failures = Vec::new();
    for child_first in [true, false] {
        let (root, source, base, ctl) = setup(if child_first {
            "worker-crosspack-child-first"
        } else {
            "worker-crosspack-base-first"
        });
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
        let pack_dir = a.path.join(".git/objects/pack");
        let base_pack = fs::read_dir(&pack_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "pack"))
            .unwrap();
        let base_bytes = fs::read(base_pack).unwrap();
        fs::write(a.path.join("file.txt"), "cross-pack RED\n").unwrap();
        git(&a.path, &["commit", "-qam", "RED"]);
        let red = git(&a.path, &["rev-parse", "HEAD"]);
        git(
            &a.path,
            &["commit", "--allow-empty", "-qm", "GREEN handoff"],
        );
        let tip = git(&a.path, &["rev-parse", "HEAD"]);
        let mut pack = Command::new("/usr/bin/git")
            .args(["pack-objects", "--revs", "--stdout"])
            .current_dir(&a.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        pack.stdin
            .take()
            .unwrap()
            .write_all(format!("{tip}\n^{base}\n").as_bytes())
            .unwrap();
        let pack = pack.wait_with_output().unwrap();
        assert!(pack.status.success());
        for entry in fs::read_dir(&pack_dir).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let low = pack_dir.join(format!("pack-{}.pack", "0".repeat(40)));
        let high = pack_dir.join(format!("pack-{}.pack", "f".repeat(40)));
        fs::write(
            &low,
            if child_first {
                &pack.stdout
            } else {
                &base_bytes
            },
        )
        .unwrap();
        fs::write(
            &high,
            if child_first {
                &base_bytes
            } else {
                &pack.stdout
            },
        )
        .unwrap();
        git(&a.path, &["index-pack", low.to_str().unwrap()]);
        git(&a.path, &["index-pack", high.to_str().unwrap()]);
        git(&a.path, &["prune-packed"]);
        git(&a.path, &["fsck", "--strict", "--no-dangling"]);
        let collected = ctl.collect_after_stop(&a, &root, "q", &tip, &tip, limits());
        println!(
            "worker_crosspack_child_first={child_first} strict_source_fsck=PASS collect={collected:?}"
        );
        match collected {
            Err(error) => failures.push((child_first, error.to_string())),
            Ok(q) => {
                git(&source, &["update-ref", "refs/heads/int-run", &base]);
                ctl.publish_task(
                    &q,
                    ImportGuard {
                        integration_ref: "refs/heads/int-run",
                        expected_integration: &base,
                        task_ref: &a.branch,
                        expected_task: None,
                    },
                    limits(),
                )
                .unwrap();
                assert_eq!(git(&source, &["rev-parse", &a.branch]), tip);
                assert!(git(&source, &["rev-list", &a.branch]).contains(&red));
                assert_eq!(git(&source, &["rev-parse", "refs/heads/int-run"]), base);
                fs::remove_dir_all(root).unwrap();
            }
        }
    }
    assert!(
        failures.is_empty(),
        "cross-pack collection failures: {failures:?}"
    );
}

#[test]
fn corrupt_or_incomplete_private_candidate_closure_never_publishes() {
    use af_git::task::{ImportGuard, PublicationError};
    for corrupt in [true, false] {
        let (root, source, base, ctl) = setup(if corrupt {
            "candidate-corrupt"
        } else {
            "candidate-incomplete"
        });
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
        git(&a.path, &["commit", "--allow-empty", "-qm", "candidate"]);
        let tip = git(&a.path, &["rev-parse", "HEAD"]);
        let q = ctl
            .collect_after_stop(&a, &root, "q", &tip, &tip, limits())
            .unwrap();
        let candidate = q.path().join("objects").join(&tip[..2]).join(&tip[2..]);
        assert!(candidate.is_file());
        if corrupt {
            fs::write(&candidate, "broken candidate").unwrap();
        } else {
            fs::remove_file(&candidate).unwrap();
        }
        git(&source, &["update-ref", "refs/heads/int-run", &base]);
        let result = ctl.publish_task(
            &q,
            ImportGuard {
                integration_ref: "refs/heads/int-run",
                expected_integration: &base,
                task_ref: &a.branch,
                expected_task: None,
            },
            limits(),
        );
        assert!(matches!(result, Err(PublicationError::Refused(_))));
        assert_eq!(ctl.publication_refs(&q).unwrap().task, None);
        assert_eq!(git(&source, &["rev-parse", "refs/heads/main"]), base);
        git(&source, &["fsck", "--strict", "--no-dangling"]);
        fs::remove_dir_all(root).unwrap();
    }
}
