//! Actual restart/identity tests for the pre-launch allocation journal.
use af_git::task::journal::{Journal, Preparation, Request};
use af_git::task::{Git, Limits};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@e",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}
fn fixture(label: &str) -> (PathBuf, Request, Git) {
    let path = std::env::temp_dir().join(format!("af-task-journal-{}-{label}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(path.join("source")).unwrap();
    fs::create_dir(path.join("journal")).unwrap();
    let path = path.canonicalize().unwrap();
    let source = path.join("source");
    git(&source, &["init", "-q", "-b", "main"]);
    fs::write(source.join("file.txt"), "base\n").unwrap();
    git(&source, &["add", "file.txt"]);
    git(&source, &["commit", "-qm", "base"]);
    let base = git(&source, &["rev-parse", "HEAD"]);
    let request = Request {
        common: source.join(".git"),
        parent: path.clone(),
        name: "generation1".into(),
        generation: 1,
        base,
        branch: "refs/heads/af/run/task/head".into(),
        limits: Limits {
            bytes: 1024 * 1024,
            files: 1000,
        },
    };
    (
        path,
        request,
        Git::new("/usr/bin/git".into(), Duration::from_secs(20)).unwrap(),
    )
}
// Other test threads may briefly inherit an own, just-released flock at fork.
// Only own-drop recovery waits; active-owner refusal tests remain nonblocking.
fn reopen_released(path: &Path) -> Journal {
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        match Journal::open(path) {
            Ok(journal) => return journal,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(2))
            }
            Err(error) => panic!("own dropped journal did not release: {error}"),
        }
    }
}
fn ready(preparation: Preparation) -> af_git::task::Allocation {
    match preparation {
        Preparation::Ready(a) => a,
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn crash_child() {
    let Ok(root) = std::env::var("AF_JOURNAL_TEST_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let request: Request =
        serde_json::from_slice(&fs::read(root.join("request.json")).unwrap()).unwrap();
    let journal = Journal::open(&root.join("journal")).unwrap();
    let intent = journal.begin(request.clone()).unwrap();
    let cut = std::env::var("AF_JOURNAL_TEST_CUT").unwrap();
    if cut == "intent" {
        std::process::exit(91);
    }
    let ctl = Git::new("/usr/bin/git".into(), Duration::from_secs(20)).unwrap();
    if cut == "unrecorded" {
        let a = ctl
            .allocate(
                &request.common,
                &request.parent,
                &request.name,
                &request.base,
                &request.branch,
                request.limits,
            )
            .unwrap();
        fs::write(a.path.join("dirty.txt"), "preserve me\n").unwrap();
        std::process::exit(91);
    }
    let allocation = ready(journal.prepare(&ctl, &intent).unwrap());
    if cut == "prepared" {
        std::process::exit(91);
    }
    journal.publish(&intent, &allocation).unwrap();
    std::process::exit(91);
}

#[test]
fn actual_process_restart_at_intent_prepared_and_published_is_idempotent() {
    for cut in ["intent", "prepared", "published"] {
        let (root, request, ctl) = fixture(cut);
        fs::write(
            root.join("request.json"),
            serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash_child", "--nocapture"])
            .env("AF_JOURNAL_TEST_ROOT", &root)
            .env("AF_JOURNAL_TEST_CUT", cut)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(91));
        let journal = Journal::open(&root.join("journal")).unwrap();
        let intent = journal.begin(request.clone()).unwrap();
        let a = ready(journal.prepare(&ctl, &intent).unwrap());
        let before = journal.manifest(&intent).unwrap();
        assert_eq!(before.is_some(), cut == "published");
        journal.publish(&intent, &a).unwrap();
        let original = fs::read(root.join("journal/manifest.json")).unwrap();
        journal.publish(&intent, &a).unwrap();
        assert_eq!(
            fs::read(root.join("journal/manifest.json")).unwrap(),
            original
        );
        assert_eq!(journal.manifest(&intent).unwrap().unwrap(), a);
        drop(journal);
        let journal = reopen_released(&root.join("journal"));
        let intent = journal.begin(request).unwrap();
        assert_eq!(ready(journal.prepare(&ctl, &intent).unwrap()), a);
        assert_eq!(git(&a.path, &["rev-parse", "HEAD"]), a.base);
        drop(journal);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn unrecorded_generation_is_preserved_and_a_fresh_generation_recovers() {
    let (root, request, ctl) = fixture("unknown");
    fs::write(
        root.join("request.json"),
        serde_json::to_vec(&request).unwrap(),
    )
    .unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture"])
        .env("AF_JOURNAL_TEST_ROOT", &root)
        .env("AF_JOURNAL_TEST_CUT", "unrecorded")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(91));
    let journal = Journal::open(&root.join("journal")).unwrap();
    let intent = journal.begin(request.clone()).unwrap();
    assert!(
        matches!(journal.prepare(&ctl, &intent).unwrap(), Preparation::Uncertain { path } if path == root.join("generation1"))
    );
    assert!(journal.manifest(&intent).unwrap().is_none());
    assert_eq!(
        fs::read_to_string(root.join("generation1/dirty.txt")).unwrap(),
        "preserve me\n"
    );
    fs::create_dir(root.join("journal2")).unwrap();
    let next = Journal::open(&root.join("journal2")).unwrap();
    let mut request2 = request;
    request2.name = "generation2".into();
    request2.generation = 2;
    let next_intent = next.begin(request2).unwrap();
    let a = ready(next.prepare(&ctl, &next_intent).unwrap());
    next.publish(&next_intent, &a).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("generation1/dirty.txt")).unwrap(),
        "preserve me\n"
    );
    drop(next);
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn lock_changed_requests_corruption_and_replaced_paths_never_adopt_or_overwrite() {
    let (root, request, ctl) = fixture("conflict");
    let journal = Journal::open(&root.join("journal")).unwrap();
    assert!(Journal::open(&root.join("journal")).is_err());
    let intent = journal.begin(request.clone()).unwrap();
    let a = ready(journal.prepare(&ctl, &intent).unwrap());
    journal.publish(&intent, &a).unwrap();
    let original = fs::read(root.join("journal/intent.json")).unwrap();
    let mut changed = request.clone();
    changed.base = "a".repeat(40);
    assert!(journal.begin(changed).is_err());
    assert_eq!(
        fs::read(root.join("journal/intent.json")).unwrap(),
        original
    );
    fs::rename(&a.path, root.join("preserved")).unwrap();
    ctl.allocate(
        &request.common,
        &request.parent,
        &request.name,
        &request.base,
        &request.branch,
        request.limits,
    )
    .unwrap();
    assert!(journal.manifest(&intent).is_err());
    assert!(journal.prepare(&ctl, &intent).is_err());
    assert!(root.join("preserved/file.txt").exists());
    fs::write(root.join("journal/manifest.json"), b"{bad").unwrap();
    assert!(journal.manifest(&intent).is_err());
    assert_eq!(
        fs::read(root.join("journal/manifest.json")).unwrap(),
        b"{bad"
    );
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn interrupted_staging_links_resume_but_foreign_links_are_rejected() {
    let (root, request, ctl) = fixture("links");
    let journal = Journal::open(&root.join("journal")).unwrap();
    let intent = journal.begin(request.clone()).unwrap();
    let a = ready(journal.prepare(&ctl, &intent).unwrap());
    // Bytes left by a crash during an unpublished write have no authority.
    fs::write(root.join("journal/.stage-torn"), b"{partial").unwrap();
    journal.publish(&intent, &a).unwrap();
    assert_eq!(
        fs::read(root.join("journal/.stage-torn")).unwrap(),
        b"{partial"
    );
    fs::hard_link(
        root.join("journal/manifest.json"),
        root.join("journal/.stage-interrupted"),
    )
    .unwrap();
    drop(journal);
    let journal = reopen_released(&root.join("journal"));
    let intent = journal.begin(request).unwrap();
    assert_eq!(journal.manifest(&intent).unwrap().unwrap(), a);
    journal.publish(&intent, &a).unwrap();
    // An additional link outside the protected journal is never accepted.
    fs::hard_link(
        root.join("journal/manifest.json"),
        root.join("foreign-link"),
    )
    .unwrap();
    assert!(journal.manifest(&intent).is_err());
    assert!(root.join("foreign-link").exists());
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn replaced_lock_and_unsupported_or_corrupt_preparation_fail_closed() {
    for variant in ["lock", "schema", "corrupt"] {
        let (root, request, ctl) = fixture(variant);
        let journal = Journal::open(&root.join("journal")).unwrap();
        let intent = journal.begin(request.clone()).unwrap();
        let a = ready(journal.prepare(&ctl, &intent).unwrap());
        let prepared = root.join("journal/prepared.json");
        match variant {
            "lock" => {
                fs::rename(
                    root.join("journal/allocation.lock"),
                    root.join("journal/original-lock"),
                )
                .unwrap();
                fs::write(root.join("journal/allocation.lock"), b"replacement").unwrap();
                assert!(journal.begin(request).is_err());
            }
            "schema" => {
                let mut record: serde_json::Value =
                    serde_json::from_slice(&fs::read(&prepared).unwrap()).unwrap();
                record["schema"] = 99.into();
                fs::write(&prepared, serde_json::to_vec(&record).unwrap()).unwrap();
            }
            "corrupt" => fs::write(&prepared, b"{torn").unwrap(),
            _ => unreachable!(),
        }
        assert!(journal.prepare(&ctl, &intent).is_err());
        assert!(journal.publish(&intent, &a).is_err());
        assert!(!root.join("journal/manifest.json").exists());
        assert!(a.path.join("file.txt").exists());
        drop(journal);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn prepared_receipt_requires_syncable_private_git_metadata() {
    use std::os::unix::fs::PermissionsExt;
    let (root, request, _) = fixture("metadata-sync");
    let wrapper = root.join("git-broken-metadata");
    fs::write(&wrapper, "#!/bin/sh\ncase \"$*\" in *' reset --hard '*) /usr/bin/git \"$@\" || exit $?; /bin/rm .git/config; /usr/bin/mkfifo .git/config;; *) exec /usr/bin/git \"$@\";; esac\n").unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let ctl = Git::new(wrapper, Duration::from_secs(20)).unwrap();
    let journal = Journal::open(&root.join("journal")).unwrap();
    let intent = journal.begin(request.clone()).unwrap();
    assert!(
        journal.prepare(&ctl, &intent).is_err(),
        "prepared receipt published without validating/syncing Git metadata"
    );
    assert!(!root.join("journal/prepared.json").exists());
    assert!(!root.join("journal/manifest.json").exists());
    assert!(request.parent.join(&request.name).exists());
    assert!(matches!(
        journal.prepare(&ctl, &intent).unwrap(),
        Preparation::Uncertain { .. }
    ));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn external_managed_registration_is_readonly_and_ignores_mutable_private_git() {
    use af_git::task::journal::{MANAGED_JOURNAL, managed_cwd};
    let (root, mut request, ctl) = fixture("managed-registration");
    fs::rename(root.join("journal"), root.join(MANAGED_JOURNAL)).unwrap();
    request.name = "checkout".into();
    let journal = Journal::open(&root.join(MANAGED_JOURNAL)).unwrap();
    let intent = journal.begin(request).unwrap();
    let a = ready(journal.prepare(&ctl, &intent).unwrap());
    assert!(
        managed_cwd(&a.path).is_err(),
        "unpublished registration is uncertain"
    );
    journal.publish(&intent, &a).unwrap();
    let original = fs::read(root.join(MANAGED_JOURNAL).join("manifest.json")).unwrap();
    let scope = managed_cwd(&a.path).unwrap().unwrap();
    assert_eq!(scope.checkout, a.path);
    assert_eq!(scope.controller, a.controller_path);
    assert_eq!(scope.generation, 1);
    assert_eq!(scope.run, "run");
    fs::rename(a.path.join(".git"), a.path.join("worker-mutated-git")).unwrap();
    fs::create_dir(a.path.join(".git")).unwrap();
    assert_eq!(
        managed_cwd(&a.path).unwrap(),
        Some(scope.clone()),
        "private Git cannot erase external registration"
    );
    std::os::unix::fs::symlink(&a.path, root.join("alias")).unwrap();
    fs::create_dir(a.path.join("nested")).unwrap();
    assert_eq!(
        managed_cwd(&root.join("alias/nested")).unwrap(),
        Some(scope)
    );
    // The ordinary control must be outside the anchored generation container.
    // A sibling inside that container is itself an uncertain moved task root.
    let other = root.with_extension("ordinary");
    let _ = fs::remove_dir_all(&other);
    fs::create_dir_all(other.join("checkout")).unwrap();
    fs::create_dir(other.join(MANAGED_JOURNAL)).unwrap();
    for name in ["intent.json", "prepared.json", "manifest.json"] {
        fs::copy(
            root.join(MANAGED_JOURNAL).join(name),
            other.join(MANAGED_JOURNAL).join(name),
        )
        .unwrap();
    }
    assert!(
        managed_cwd(&other.join("checkout")).unwrap().is_none(),
        "exact copied records cannot claim other inodes"
    );
    assert_eq!(
        fs::read(root.join(MANAGED_JOURNAL).join("manifest.json")).unwrap(),
        original
    );
    fs::rename(&a.path, root.join("preserved")).unwrap();
    fs::create_dir(&a.path).unwrap();
    assert!(
        managed_cwd(&a.path).is_err(),
        "replaced registered root remains uncertain"
    );
    assert_eq!(
        fs::read(root.join(MANAGED_JOURNAL).join("manifest.json")).unwrap(),
        original
    );
    drop(journal);
    fs::remove_dir_all(other).unwrap();
    fs::remove_dir_all(root).unwrap();
}
