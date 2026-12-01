use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::support::{
    CHANNEL, TestDir, channel_set, cli, digest_of, make_skill, overwrite, path_str, release_add,
    skill_md, stderr_text, stdout_json, tree_snapshot,
};

const MIB: usize = 1024 * 1024;

fn assert_refused_without_writing(
    dir: &TestDir,
    from: &Path,
    version: &str,
    code: &str,
    label: &str,
) {
    let before = tree_snapshot(&dir.store());
    let out = release_add(&dir.store(), from, version);
    assert_eq!(out.status.code(), Some(1), "{label}: {}", stderr_text(&out));
    assert!(
        stderr_text(&out).contains(code),
        "{label}: expected {code} in {}",
        stderr_text(&out)
    );
    assert_eq!(
        tree_snapshot(&dir.store()),
        before,
        "{label}: store changed"
    );
}

fn skill_with_files(dir: &TestDir, files: &[(String, Vec<u8>)]) -> PathBuf {
    let extra: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    make_skill(&dir.source_root(), "demo", "body", &extra)
}

#[test]
fn release_add_writes_the_documented_layout_and_manifest() {
    let dir = TestDir::new("layout");
    let binary: Vec<u8> = vec![0, 159, 146, 150, 255];
    let src = make_skill(
        &dir.source_root(),
        "demo",
        "layout",
        &[
            ("references/guide.md", b"guide text\n"),
            ("scripts/run.sh", b"#!/bin/sh\necho hi\n"),
            ("assets/blob.bin", &binary),
        ],
    );
    let out = cli(&[
        "release",
        "add",
        "--store",
        path_str(&dir.store()),
        "--from",
        path_str(&src),
        "--version",
        "1.2.3",
        "--provenance",
        "source=unit-test",
        "--provenance",
        "commit=abc123",
    ]);
    let printed = stdout_json(&out);
    assert_eq!(printed["status"], "created");

    let release_dir = dir.store().join("releases/demo/1.2.3");
    let manifest: Value =
        serde_json::from_slice(&fs::read(release_dir.join("release.json")).expect("release.json"))
            .expect("manifest json");
    assert_eq!(printed["release"], manifest);
    assert_eq!(manifest["schema"], 1);
    assert_eq!(manifest["name"], "demo");
    assert_eq!(manifest["version"], "1.2.3");
    assert_eq!(
        manifest["provenance"],
        json!({"source": "unit-test", "commit": "abc123"})
    );

    let skill_md_bytes = skill_md("demo", "layout").into_bytes();
    let expected: Vec<(&str, Vec<u8>)> = vec![
        ("SKILL.md", skill_md_bytes),
        ("assets/blob.bin", binary),
        ("references/guide.md", b"guide text\n".to_vec()),
        ("scripts/run.sh", b"#!/bin/sh\necho hi\n".to_vec()),
    ];
    let files = manifest["files"].as_array().expect("files");
    assert_eq!(files.len(), expected.len());
    for (entry, (path, bytes)) in files.iter().zip(&expected) {
        assert_eq!(entry["path"], *path);
        assert_eq!(
            format!("sha256:{}", entry["sha256"].as_str().expect("sha")),
            digest_of(bytes)
        );
        assert_eq!(entry["size"], bytes.len());
        assert_eq!(
            &fs::read(release_dir.join("files").join(path)).expect("stored"),
            bytes
        );
    }
}

#[test]
fn identical_readd_is_a_noop_and_changed_bytes_are_refused() {
    let dir = TestDir::new("immutable-cli");
    let src = make_skill(
        &dir.source_root(),
        "demo",
        "v1",
        &[("references/a.md", b"a")],
    );
    assert_eq!(
        stdout_json(&release_add(&dir.store(), &src, "1.0.0"))["status"],
        "created"
    );
    let before = tree_snapshot(&dir.store());

    let again = stdout_json(&release_add(&dir.store(), &src, "1.0.0"));
    assert_eq!(again["status"], "already_present");
    assert_eq!(tree_snapshot(&dir.store()), before);

    fs::write(src.join("references/a.md"), b"different").expect("modify");
    assert_refused_without_writing(&dir, &src, "1.0.0", "release_conflict", "changed bytes");

    fs::write(src.join("references/a.md"), b"a").expect("restore");
    fs::write(src.join("references/extra.md"), b"x").expect("add file");
    assert_refused_without_writing(&dir, &src, "1.0.0", "release_conflict", "extra file");

    fs::remove_file(src.join("references/extra.md")).expect("remove");
    fs::remove_file(src.join("references/a.md")).expect("remove");
    assert_refused_without_writing(&dir, &src, "1.0.0", "release_conflict", "removed file");
}

#[test]
fn allowlist_naming_and_version_violations_are_refused_without_writing() {
    type Build = Box<dyn Fn(&TestDir) -> PathBuf>;
    let cases: Vec<(&str, Build, &str, &str)> = vec![
        (
            "top-level file",
            Box::new(|d| make_skill(&d.source_root(), "demo", "b", &[("README.md", b"x")])),
            "1.0.0",
            "path_not_allowed",
        ),
        (
            "top-level directory",
            Box::new(|d| make_skill(&d.source_root(), "demo", "b", &[("docs/a.md", b"x")])),
            "1.0.0",
            "path_not_allowed",
        ),
        (
            "empty disallowed directory",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::create_dir(src.join("docs")).expect("mkdir");
                src
            }),
            "1.0.0",
            "path_not_allowed",
        ),
        (
            "hidden file",
            Box::new(|d| make_skill(&d.source_root(), "demo", "b", &[("references/.env", b"x")])),
            "1.0.0",
            "path_not_allowed",
        ),
        (
            "hidden directory",
            Box::new(|d| make_skill(&d.source_root(), "demo", "b", &[("scripts/.c/x.sh", b"x")])),
            "1.0.0",
            "path_not_allowed",
        ),
        (
            "unsafe character",
            Box::new(|d| {
                make_skill(
                    &d.source_root(),
                    "demo",
                    "b",
                    &[("references/a b.md", b"x")],
                )
            }),
            "1.0.0",
            "path_not_allowed",
        ),
        (
            "missing SKILL.md",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[("references/a.md", b"x")]);
                fs::remove_file(src.join("SKILL.md")).expect("remove");
                src
            }),
            "1.0.0",
            "missing_skill_md",
        ),
        (
            "missing description",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::write(src.join("SKILL.md"), "---\nname: demo\n---\nbody\n").expect("write");
                src
            }),
            "1.0.0",
            "invalid_frontmatter",
        ),
        (
            "no frontmatter",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::write(src.join("SKILL.md"), "just text\n").expect("write");
                src
            }),
            "1.0.0",
            "invalid_frontmatter",
        ),
        (
            "frontmatter name differs from directory",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::write(src.join("SKILL.md"), skill_md("other", "b")).expect("write");
                src
            }),
            "1.0.0",
            "name_mismatch",
        ),
        (
            "uppercase name",
            Box::new(|d| make_skill(&d.source_root(), "Demo", "b", &[])),
            "1.0.0",
            "invalid_skill_name",
        ),
        (
            "name longer than 64",
            Box::new(|d| make_skill(&d.source_root(), &"a".repeat(65), "b", &[])),
            "1.0.0",
            "invalid_skill_name",
        ),
        (
            "SKILL.md not UTF-8",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::write(src.join("SKILL.md"), [0xff, 0xfe, 0xfd]).expect("write");
                src
            }),
            "1.0.0",
            "invalid_skill_markdown",
        ),
        (
            "right-to-left override in SKILL.md",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::write(src.join("SKILL.md"), skill_md("demo", "x \u{202E} y")).expect("write");
                src
            }),
            "1.0.0",
            "invalid_skill_markdown",
        ),
        (
            "zero-width space in the description",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::write(
                    src.join("SKILL.md"),
                    "---\nname: demo\ndescription: pay\u{200B}load\n---\nbody\n",
                )
                .expect("write");
                src
            }),
            "1.0.0",
            "invalid_skill_markdown",
        ),
        (
            "flow sequence in the frontmatter",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::write(
                    src.join("SKILL.md"),
                    "---\nname: demo\ndescription: d\nallowed-tools: [Read]\n---\nbody\n",
                )
                .expect("write");
                src
            }),
            "1.0.0",
            "invalid_frontmatter",
        ),
        (
            "non-string name",
            Box::new(|d| {
                let src = make_skill(&d.source_root(), "demo", "b", &[]);
                fs::write(
                    src.join("SKILL.md"),
                    "---\nname: 123\ndescription: d\n---\nbody\n",
                )
                .expect("write");
                src
            }),
            "1.0.0",
            "invalid_frontmatter",
        ),
        (
            "two-part version",
            Box::new(|d| make_skill(&d.source_root(), "demo", "b", &[])),
            "1.0",
            "invalid_version",
        ),
        (
            "leading zero version",
            Box::new(|d| make_skill(&d.source_root(), "demo", "b", &[])),
            "01.0.0",
            "invalid_version",
        ),
        (
            "prerelease version",
            Box::new(|d| make_skill(&d.source_root(), "demo", "b", &[])),
            "1.0.0-rc.1",
            "invalid_version",
        ),
    ];
    for (label, build, version, code) in cases {
        let dir = TestDir::new("violation");
        let src = build(&dir);
        assert_refused_without_writing(&dir, &src, version, code, label);
    }
}

#[test]
fn published_files_are_read_only_on_disk() {
    let dir = TestDir::new("read-only");
    let src = make_skill(
        &dir.source_root(),
        "demo",
        "b",
        &[("references/a.md", b"x")],
    );
    assert!(release_add(&dir.store(), &src, "1.0.0").status.success());
    let base = dir.store().join("releases/demo/1.0.0");
    for path in [
        base.join("release.json"),
        base.join("files/SKILL.md"),
        base.join("files/references/a.md"),
    ] {
        assert!(
            fs::metadata(&path).expect("meta").permissions().readonly(),
            "{}",
            path.display()
        );
    }
}

#[test]
fn channel_files_with_the_old_schema_are_refused_without_migration() {
    let dir = TestDir::new("old-schema");
    let src = make_skill(&dir.source_root(), "demo", "b", &[]);
    assert!(release_add(&dir.store(), &src, "1.0.0").status.success());
    fs::create_dir_all(dir.store().join("channels")).expect("channels");
    let legacy = "{\"schema\":1,\"revision\":1,\"active\":{\"demo\":\"1.0.0\"},\"retained\":[\"demo@1.0.0\"]}";
    let channel_file = dir.store().join("channels").join(format!("{CHANNEL}.json"));
    overwrite(&channel_file, legacy).expect("legacy channel");
    let out = channel_set(&dir.store(), "demo", "1.0.0", 1);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr_text(&out).contains("invalid_channel"),
        "{}",
        stderr_text(&out)
    );
    assert_eq!(fs::read_to_string(&channel_file).expect("channel"), legacy);
}

#[cfg(unix)]
#[test]
fn symlinks_are_refused() {
    let dir = TestDir::new("symlink");
    let src = make_skill(
        &dir.source_root(),
        "demo",
        "b",
        &[("references/a.md", b"x")],
    );
    std::os::unix::fs::symlink(src.join("references/a.md"), src.join("references/link.md"))
        .expect("symlink file");
    assert_refused_without_writing(&dir, &src, "1.0.0", "symlink_rejected", "file symlink");

    let dir = TestDir::new("symlink-dir");
    let src = make_skill(
        &dir.source_root(),
        "demo",
        "b",
        &[("references/a.md", b"x")],
    );
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(outside.join("secret.md"), b"s").expect("secret");
    std::os::unix::fs::symlink(&outside, src.join("assets")).expect("symlink dir");
    assert_refused_without_writing(&dir, &src, "1.0.0", "symlink_rejected", "directory symlink");

    let dir = TestDir::new("symlink-root");
    let real = make_skill(&dir.source_root(), "real", "b", &[]);
    let link = dir.source_root().join("demo");
    std::os::unix::fs::symlink(&real, &link).expect("symlink root");
    assert_refused_without_writing(&dir, &link, "1.0.0", "symlink_rejected", "root symlink");
}

#[test]
fn file_count_and_size_limits_hold_exactly_at_their_boundaries() {
    let accepted = |label: &str, files: Vec<(String, Vec<u8>)>| {
        let dir = TestDir::new("limit-ok");
        let src = skill_with_files(&dir, &files);
        let out = release_add(&dir.store(), &src, "1.0.0");
        assert!(out.status.success(), "{label}: {}", stderr_text(&out));
    };
    let refused = |label: &str, files: Vec<(String, Vec<u8>)>, code: &str| {
        let dir = TestDir::new("limit-bad");
        let src = skill_with_files(&dir, &files);
        assert_refused_without_writing(&dir, &src, "1.0.0", code, label);
    };
    let many = |count: usize| -> Vec<(String, Vec<u8>)> {
        (0..count)
            .map(|i| (format!("references/f{i:03}.md"), b"x".to_vec()))
            .collect()
    };
    let text = |len: usize| vec![b'a'; len];
    let skill_md_len = skill_md("demo", "body").len();

    accepted("512 files", many(511));
    refused("513 files", many(512), "too_many_files");

    accepted(
        "text file of 100000 bytes",
        vec![("references/t.md".into(), text(100_000))],
    );
    refused(
        "text file of 100001 bytes",
        vec![("references/t.md".into(), text(100_001))],
        "text_file_too_large",
    );

    let boundary_tail = 400_000 - 3 * 100_000 - skill_md_len;
    accepted(
        "text total of 400000 bytes",
        vec![
            ("references/a.md".into(), text(100_000)),
            ("references/b.md".into(), text(100_000)),
            ("references/c.md".into(), text(100_000)),
            ("references/d.md".into(), text(boundary_tail)),
        ],
    );
    refused(
        "text total of 400001 bytes",
        vec![
            ("references/a.md".into(), text(100_000)),
            ("references/b.md".into(), text(100_000)),
            ("references/c.md".into(), text(100_000)),
            ("references/d.md".into(), text(boundary_tail + 1)),
        ],
        "skill_text_too_large",
    );

    let binary = |len: usize| {
        let mut bytes = vec![0u8; len];
        bytes[len / 2] = 1;
        bytes
    };
    accepted(
        "binary asset above the text limits",
        vec![("assets/big.bin".into(), binary(300_000))],
    );
    accepted(
        "release of exactly 16 MiB",
        vec![("assets/big.bin".into(), binary(16 * MIB - skill_md_len))],
    );
    refused(
        "release of 16 MiB plus one byte",
        vec![("assets/big.bin".into(), binary(16 * MIB - skill_md_len + 1))],
        "release_too_large",
    );
}

#[test]
fn stale_expect_revision_is_refused_and_the_channel_file_is_unchanged() {
    let dir = TestDir::new("stale");
    for (version, body) in [("1.0.0", "one"), ("2.0.0", "two")] {
        let src = make_skill(&dir.source_root(), "demo", body, &[]);
        assert!(release_add(&dir.store(), &src, version).status.success());
    }
    let first = stdout_json(&channel_set(&dir.store(), "demo", "1.0.0", 0));
    assert_eq!(first["revision"], 1);

    let channel_file = dir.store().join("channels").join(format!("{CHANNEL}.json"));
    let before = fs::read(&channel_file).expect("channel file");
    let tree_before = tree_snapshot(&dir.store());

    for stale in [0, 2, 99] {
        let out = channel_set(&dir.store(), "demo", "2.0.0", stale);
        assert_eq!(out.status.code(), Some(1));
        assert!(
            stderr_text(&out).contains("stale_revision"),
            "{}",
            stderr_text(&out)
        );
        assert_eq!(fs::read(&channel_file).expect("channel file"), before);
    }
    assert_eq!(tree_snapshot(&dir.store()), tree_before);

    let ok = stdout_json(&channel_set(&dir.store(), "demo", "2.0.0", 1));
    assert_eq!(ok["revision"], 2);
    assert_eq!(ok["active"], json!({"demo": "2.0.0"}));
}

#[test]
fn channel_set_requires_an_existing_intact_release() {
    let dir = TestDir::new("set-missing");
    let src = make_skill(&dir.source_root(), "demo", "one", &[]);
    assert!(release_add(&dir.store(), &src, "1.0.0").status.success());

    let missing = channel_set(&dir.store(), "demo", "9.0.0", 0);
    assert_eq!(missing.status.code(), Some(1));
    assert!(stderr_text(&missing).contains("unknown_release"));

    overwrite(
        dir.store().join("releases/demo/1.0.0/files/SKILL.md"),
        b"tampered",
    )
    .expect("tamper");
    let tampered = channel_set(&dir.store(), "demo", "1.0.0", 0);
    assert_eq!(tampered.status.code(), Some(1));
    assert!(stderr_text(&tampered).contains("integrity_mismatch"));
    assert!(
        !dir.store()
            .join("channels")
            .join(format!("{CHANNEL}.json"))
            .exists()
    );
}

#[test]
fn channel_show_prints_state_and_an_unwritten_channel_is_revision_zero() {
    let dir = TestDir::new("show");
    let src = make_skill(&dir.source_root(), "demo", "one", &[]);
    assert!(release_add(&dir.store(), &src, "1.0.0").status.success());
    let show = |channel: &str| {
        stdout_json(&cli(&[
            "channel",
            "show",
            "--store",
            path_str(&dir.store()),
            "--channel",
            channel,
        ]))
    };
    assert_eq!(
        show(CHANNEL),
        json!({"schema": 2, "revision": 0, "active": {}, "retained": []})
    );
    activate_one(&dir);
    let release_json =
        fs::read(dir.store().join("releases/demo/1.0.0/release.json")).expect("release.json");
    assert_eq!(
        show(CHANNEL),
        json!({
            "schema": 2,
            "revision": 1,
            "active": {"demo": "1.0.0"},
            "retained": [{
                "release": "demo@1.0.0",
                "manifestSha256": af_skill_bundle::tree::sha256_lower_hex(&release_json)
            }]
        })
    );
}

fn activate_one(dir: &TestDir) {
    assert!(
        channel_set(&dir.store(), "demo", "1.0.0", 0)
            .status
            .success()
    );
}

#[test]
fn concurrent_channel_set_processes_have_exactly_one_winner() {
    let dir = TestDir::new("race-cli");
    for (version, body) in [("1.0.0", "one"), ("2.0.0", "two")] {
        let src = make_skill(&dir.source_root(), "demo", body, &[]);
        assert!(release_add(&dir.store(), &src, version).status.success());
    }
    let store = dir.store();
    for round in 0u64..12 {
        let spawn = |version: &str| {
            Command::new(env!("CARGO_BIN_EXE_desk-skills"))
                .args(["channel", "set", "--store", path_str(&store)])
                .args([
                    "--channel",
                    CHANNEL,
                    "--skill",
                    "demo",
                    "--version",
                    version,
                ])
                .args(["--expect-revision", &round.to_string()])
                .env_clear()
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn")
        };
        let (first, second) = (spawn("1.0.0"), spawn("2.0.0"));
        let results = [first, second].map(|child| child.wait_with_output().expect("wait"));
        let winners = results.iter().filter(|out| out.status.success()).count();
        assert_eq!(winners, 1, "round {round}");
        let loser = results
            .iter()
            .find(|out| !out.status.success())
            .expect("loser");
        assert!(
            stderr_text(loser).contains("stale_revision"),
            "{}",
            stderr_text(loser)
        );
        let state = stdout_json(&cli(&[
            "channel",
            "show",
            "--store",
            path_str(&store),
            "--channel",
            CHANNEL,
        ]));
        assert_eq!(state["revision"], round + 1);
    }
}

#[test]
fn usage_mistakes_exit_with_status_two_and_touch_nothing() {
    let dir = TestDir::new("usage");
    let store = path_str(&dir.store()).to_string();
    let cases: Vec<Vec<&str>> = vec![
        vec!["release"],
        vec!["release", "add", "--store", &store],
        vec!["release", "remove", "--store", &store],
        vec![
            "channel",
            "set",
            "--store",
            &store,
            "--channel",
            "stable",
            "--skill",
            "demo",
            "--version",
            "1.0.0",
        ],
        vec![
            "channel",
            "set",
            "--store",
            &store,
            "--channel",
            "stable",
            "--skill",
            "demo",
            "--version",
            "1.0.0",
            "--expect-revision",
            "-1",
        ],
        vec![
            "channel",
            "show",
            "--store",
            &store,
            "--channel",
            "stable",
            "--channel",
            "other",
        ],
        vec!["--store", &store],
        vec!["--channel", "stable"],
    ];
    for args in cases {
        let out = cli(&args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr_text(&out)
        );
    }
    assert!(!dir.store().exists());
}

#[cfg(target_os = "linux")]
#[test]
fn release_add_succeeds_with_proc_masked_by_a_mount_namespace() {
    let dir = TestDir::new("no-proc-cli");
    let src = make_skill(
        &dir.source_root(),
        "demo",
        "b",
        &[("references/deep/a.md", b"x")],
    );
    let bin = env!("CARGO_BIN_EXE_desk-skills");
    let probe = Command::new("unshare")
        .args(["-m", "true"])
        .stderr(Stdio::null())
        .status();
    let namespaces_allowed = probe.is_ok_and(|status| status.success());
    if namespaces_allowed {
        let script = format!(
            "mount -t tmpfs none /proc && test ! -e /proc/self/fd && exec '{bin}' release add --store '{}' --from '{}' --version 1.0.0",
            path_str(&dir.store()),
            path_str(&src)
        );
        let out = Command::new("unshare")
            .args(["-m", "sh", "-c", &script])
            .output()
            .expect("run under unshare");
        assert!(out.status.success(), "{}", stderr_text(&out));
        assert!(
            dir.store()
                .join("releases/demo/1.0.0/release.json")
                .exists()
        );
    } else {
        let out = release_add(&dir.store(), &src, "1.0.0");
        assert!(out.status.success(), "{}", stderr_text(&out));
    }
}
