//! Real process admission bound to the durable private-task allocation journal.
//! These tests do not claim worker OS confinement or CLI/ledger integration.
use af_git::task::journal::{
    Intent, Journal, LaunchClaim, LaunchOwner, Preparation, Process, Request,
};
use af_git::task::{Allocation, Git, Limits};
use af_sandbox::supervise::{self, ProcessIdentity};
#[cfg(target_os = "linux")]
use std::time::Instant;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/git")
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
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
fn setup() -> (PathBuf, Journal, Intent, Allocation) {
    setup_layout(".af-managed-task", "checkout")
}
fn setup_layout(journal_name: &str, checkout_name: &str) -> (PathBuf, Journal, Intent, Allocation) {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-task-launch-{}-{n}", std::process::id()));
    fs::create_dir_all(root.join("source")).unwrap();
    fs::create_dir(root.join(journal_name)).unwrap();
    let root = root.canonicalize().unwrap();
    git(&root.join("source"), &["init", "-q", "-b", "main"]);
    git(
        &root.join("source"),
        &["commit", "-q", "--allow-empty", "-m", "base"],
    );
    let request = Request {
        common: root.join("source/.git"),
        parent: root.clone(),
        name: checkout_name.into(),
        generation: 1,
        base: git(&root.join("source"), &["rev-parse", "HEAD"]),
        branch: "refs/heads/af/run/task/head".into(),
        limits: Limits {
            bytes: 1024 * 1024,
            files: 1000,
        },
    };
    fs::write(
        root.join("request.json"),
        serde_json::to_vec(&request).unwrap(),
    )
    .unwrap();
    let journal = Journal::open(&root.join(journal_name)).unwrap();
    let intent = journal.begin(request).unwrap();
    let ctl = Git::new("/usr/bin/git".into(), Duration::from_secs(20)).unwrap();
    let Preparation::Ready(allocation) = journal.prepare(&ctl, &intent).unwrap() else {
        panic!("allocation not ready")
    };
    (root, journal, intent, allocation)
}
#[cfg(target_os = "linux")]
fn reopen_released(path: &Path) -> Journal {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match Journal::open(path) {
            Ok(journal) => return journal,
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                // The just-killed controller's held, pre-exec child inherits
                // its CLOEXEC lock until EOF refusal has actually exited.
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("released launch journal stayed locked: {error}"),
        }
    }
}
fn owner(id: ProcessIdentity) -> LaunchOwner {
    let pid = std::process::id();
    LaunchOwner {
        boot_epoch: id.boot_epoch.to_string(),
        attempt: 1,
        invocation: "invocation1".into(),
        supervisor: Process {
            pid,
            start_time: supervise::start_time_of(pid).unwrap(),
            pgid: rustix::process::getpgrp()
                .as_raw_nonzero()
                .get()
                .try_into()
                .unwrap(),
        },
        child: Process {
            pid: id.pid,
            start_time: id.start_time,
            pgid: id.pgid,
        },
    }
}
fn limits() -> supervise::Limits {
    supervise::Limits {
        timeout: Duration::from_secs(3),
        grace: Duration::from_millis(100),
        output_limit: 4096,
    }
}
fn command(allocation: &Allocation) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .current_dir(&allocation.path)
        .args(["-c", "printf 'worker\n' >> worker-runs"]);
    command
}

#[test]
fn launch_ownership_is_once_and_durable_before_first_write() {
    let _serial = SERIAL.lock().unwrap();
    let (root, journal, intent, allocation) = setup();
    journal.publish(&intent, &allocation).unwrap();
    let marker = allocation.path.join("worker-runs");
    let mut admitted = None;
    let outcome = supervise::run_admitted(command(&allocation), limits(), || Ok(()), &mut |id| {
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !marker.exists(),
            "first worker write preceded ownership publication"
        );
        let owner = owner(id);
        assert_eq!(
            journal
                .claim_launch(&intent, &allocation, owner.clone())
                .unwrap(),
            LaunchClaim::Granted
        );
        assert_eq!(
            journal.launch_owner(&intent, &allocation).unwrap(),
            Some(owner.clone())
        );
        admitted = Some(owner);
        Ok(())
    })
    .unwrap();
    assert_eq!(outcome.exit_code, Some(0));
    assert!(!outcome.unreaped);
    assert_eq!(fs::read(&marker).unwrap(), b"worker\n");
    let admitted = admitted.unwrap();
    let original = fs::read(root.join(".af-managed-task/launch.json")).unwrap();
    // Matching bytes are an observation, never a second execution permit.
    assert_eq!(
        journal
            .claim_launch(&intent, &allocation, admitted.clone())
            .unwrap(),
        LaunchClaim::Existing(admitted.clone())
    );
    drop(journal);
    let journal = Journal::open(&root.join(".af-managed-task")).unwrap();
    let mut blocked = None;
    let second = supervise::run_admitted(command(&allocation), limits(), || Ok(()), &mut |id| {
        blocked = Some(id);
        match journal.claim_launch(&intent, &allocation, owner(id))? {
            LaunchClaim::Granted => Ok(()),
            LaunchClaim::Existing(old) => {
                assert_eq!(old, admitted);
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "generation already launched",
                ))
            }
        }
    })
    .unwrap_err();
    assert_eq!(second.kind(), io::ErrorKind::AlreadyExists);
    let id = blocked.unwrap();
    assert!(!supervise::still_running(id.pid, id.start_time));
    assert_eq!(fs::read(&marker).unwrap(), b"worker\n");
    assert_eq!(
        fs::read(root.join(".af-managed-task/launch.json")).unwrap(),
        original
    );
    let mut legacy: serde_json::Value = serde_json::from_slice(&original).unwrap();
    legacy["schema"] = serde_json::json!(1);
    legacy["owner"]
        .as_object_mut()
        .unwrap()
        .remove("boot_epoch");
    let old_bytes = serde_json::to_vec(&legacy).unwrap();
    fs::write(root.join(".af-managed-task/launch.json"), &old_bytes).unwrap();
    assert!(
        journal.launch_owner(&intent, &allocation).is_err(),
        "pre-epoch receipt cannot be adopted"
    );
    assert!(
        journal
            .claim_launch(&intent, &allocation, admitted)
            .is_err()
    );
    assert_eq!(
        fs::read(root.join(".af-managed-task/launch.json")).unwrap(),
        old_bytes
    );
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn launch_requires_the_published_identity_and_preserves_unsafe_records() {
    let _serial = SERIAL.lock().unwrap();
    let (root, journal, intent, allocation) = setup();
    let fake = owner(ProcessIdentity {
        boot_epoch: af_sandbox::epoch::current().unwrap(),
        pid: 2147483646,
        start_time: 9,
        pgid: 2147483646,
        group_keeper: None,
    });
    assert!(
        journal
            .claim_launch(&intent, &allocation, fake.clone())
            .is_err()
    );
    assert!(!root.join(".af-managed-task/launch.json").exists());
    journal.publish(&intent, &allocation).unwrap();
    let mut invalid = fake.clone();
    invalid.attempt = 0;
    assert!(journal.claim_launch(&intent, &allocation, invalid).is_err());
    assert!(!root.join(".af-managed-task/launch.json").exists());
    let mut missing_epoch = fake.clone();
    missing_epoch.boot_epoch.clear();
    assert!(
        journal
            .claim_launch(&intent, &allocation, missing_epoch)
            .is_err()
    );
    assert!(!root.join(".af-managed-task/launch.json").exists());
    fs::write(root.join("foreign"), b"do not replace").unwrap();
    std::os::unix::fs::symlink(
        root.join("foreign"),
        root.join(".af-managed-task/launch.json"),
    )
    .unwrap();
    assert!(
        journal
            .claim_launch(&intent, &allocation, fake.clone())
            .is_err()
    );
    assert_eq!(fs::read(root.join("foreign")).unwrap(), b"do not replace");
    fs::remove_file(root.join(".af-managed-task/launch.json")).unwrap();
    fs::hard_link(
        root.join("foreign"),
        root.join(".af-managed-task/launch.json"),
    )
    .unwrap();
    assert!(journal.launch_owner(&intent, &allocation).is_err());
    assert!(journal.claim_launch(&intent, &allocation, fake).is_err());
    assert_eq!(fs::read(root.join("foreign")).unwrap(), b"do not replace");
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn controller_death_after_ownership_before_release_preserves_unknown_generation() {
    const MODE: &str = "AF_TASK_LAUNCH_DEATH_ROOT";
    if let Some(root) = std::env::var_os(MODE) {
        let root = PathBuf::from(root);
        let request: Request =
            serde_json::from_slice(&fs::read(root.join("request.json")).unwrap()).unwrap();
        let journal = Journal::open(&root.join(".af-managed-task")).unwrap();
        let intent = journal.begin(request).unwrap();
        let allocation = journal.manifest(&intent).unwrap().unwrap();
        supervise::run_admitted(command(&allocation), limits(), || Ok(()), &mut |id| {
            assert_eq!(
                journal
                    .claim_launch(&intent, &allocation, owner(id))
                    .unwrap(),
                LaunchClaim::Granted
            );
            fs::write(root.join("owner-ready"), b"ready").unwrap();
            loop {
                std::thread::sleep(Duration::from_millis(10));
            }
        })
        .unwrap();
        panic!("controller must die before release");
    }
    let _serial = SERIAL.lock().unwrap();
    rustix::process::set_child_subreaper(rustix::process::Pid::from_raw(1)).unwrap();
    let (root, journal, intent, allocation) = setup();
    journal.publish(&intent, &allocation).unwrap();
    drop(journal);
    let mut controller = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "controller_death_after_ownership_before_release_preserves_unknown_generation",
            "--nocapture",
        ])
        .env(MODE, &root)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !root.join("owner-ready").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    if !root.join("owner-ready").exists() {
        controller.kill().unwrap();
        controller.wait().unwrap();
        panic!("owner publication not reached");
    }
    controller.kill().unwrap();
    assert!(!controller.wait().unwrap().success());
    let journal = reopen_released(&root.join(".af-managed-task"));
    let original = journal.launch_owner(&intent, &allocation).unwrap().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while supervise::still_running(original.child.pid, original.child.start_time)
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!supervise::still_running(
        original.child.pid,
        original.child.start_time
    ));
    let pid = rustix::process::Pid::from_raw(original.child.pid.try_into().unwrap()).unwrap();
    assert!(
        rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::empty())
            .unwrap()
            .is_some()
    );
    assert!(!allocation.path.join("worker-runs").exists());
    assert_eq!(
        journal
            .claim_launch(&intent, &allocation, original.clone())
            .unwrap(),
        LaunchClaim::Existing(original)
    );
    assert!(!allocation.path.join("worker-runs").exists());
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn immutable_launch_owner_survives_a_live_workers_private_git_replacement() {
    let _serial = SERIAL.lock().unwrap();
    let (root, journal, intent, allocation) = setup();
    journal.publish(&intent, &allocation).unwrap();
    let marker = allocation.path.join("private-git-replaced");
    let release = allocation.path.join("observer-finished");
    let expected = std::sync::Mutex::new(None::<LaunchOwner>);
    let mut child = Command::new("/bin/sh");
    child.current_dir(&allocation.path).args(["-c", "/bin/mv .git worker-git && /bin/mkdir .git && : > private-git-replaced; while [ ! -e observer-finished ]; do /bin/sleep 0.01; done"]);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !marker.exists() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(marker.exists(), "worker did not replace its private Git");
            let owner = expected.lock().unwrap().clone().unwrap();
            let identity = ProcessIdentity {
                boot_epoch: owner.boot_epoch.parse().unwrap(),
                pid: owner.child.pid,
                start_time: owner.child.start_time,
                pgid: owner.child.pgid,
                group_keeper: None,
            };
            assert!(
                identity.still_running().unwrap(),
                "observe the actual live owner"
            );
            let observed = journal.launch_owner(&intent, &allocation);
            fs::write(&release, "observer complete").unwrap();
            assert_eq!(
                observed.unwrap(),
                Some(owner),
                "worker data cannot hide the external owner receipt"
            );
        });
        let outcome = supervise::run_admitted(child, limits(), || Ok(()), &mut |id| {
            let value = owner(id);
            assert_eq!(
                journal.claim_launch(&intent, &allocation, value.clone())?,
                LaunchClaim::Granted
            );
            *expected.lock().unwrap() = Some(value);
            Ok(())
        })
        .unwrap();
        assert_eq!(outcome.exit_code, Some(0), "{outcome:?}");
    });
    let expected = expected.into_inner().unwrap().unwrap();
    let launch_bytes = fs::read(root.join(".af-managed-task/launch.json")).unwrap();
    assert_eq!(
        journal.registered_allocation(&intent).unwrap(),
        Some(allocation.clone())
    );
    assert!(
        journal.manifest(&intent).is_err(),
        "prelaunch Git identity checks remain strict"
    );
    assert!(
        journal
            .claim_launch(&intent, &allocation, expected.clone())
            .is_err(),
        "diagnostic owner is never a relaunch permit"
    );
    fs::rename(&allocation.path, root.join("preserved-worker-root")).unwrap();
    fs::create_dir(&allocation.path).unwrap();
    assert_eq!(
        journal.launch_owner(&intent, &allocation).unwrap(),
        Some(expected.clone()),
        "a replaced worker root cannot erase its original owner"
    );
    assert!(journal.manifest(&intent).is_err());
    assert_eq!(
        fs::read(root.join(".af-managed-task/launch.json")).unwrap(),
        launch_bytes,
        "diagnostics never rewrite ownership"
    );
    let prepared = root.join(".af-managed-task/prepared.json");
    let preparation_bytes = fs::read(&prepared).unwrap();
    fs::write(&prepared, b"{broken").unwrap();
    assert!(journal.registered_allocation(&intent).is_err());
    assert!(
        journal.launch_owner(&intent, &allocation).is_err(),
        "external corruption must still refuse"
    );
    fs::write(&prepared, &preparation_bytes).unwrap();
    fs::rename(
        root.join("source/.git"),
        root.join("source/preserved-common"),
    )
    .unwrap();
    fs::create_dir(root.join("source/.git")).unwrap();
    assert!(
        journal.launch_owner(&intent, &allocation).is_err(),
        "external controller anchor replacement must refuse"
    );
    assert_eq!(
        fs::read(root.join(".af-managed-task/launch.json")).unwrap(),
        launch_bytes
    );
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn launch_refuses_unregistered_layout_before_publishing_owner() {
    let _serial = SERIAL.lock().unwrap();
    for (journal_name, checkout_name) in
        [("journal", "checkout"), (".af-managed-task", "generation1")]
    {
        let (root, journal, intent, allocation) = setup_layout(journal_name, checkout_name);
        journal.publish(&intent, &allocation).unwrap();
        let identity = ProcessIdentity {
            boot_epoch: af_sandbox::epoch::current().unwrap(),
            pid: 2147483646,
            start_time: 9,
            pgid: 2147483646,
            group_keeper: None,
        };
        let result = journal.claim_launch(&intent, &allocation, owner(identity));
        assert!(
            result.is_err(),
            "unregistered layout received GO: {result:?}"
        );
        assert!(!root.join(journal_name).join("launch.json").exists());
        drop(journal);
        fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn own_crash_left_manifest_stage_is_cleaned_before_launch_registration() {
    let _serial = SERIAL.lock().unwrap();
    let (root, journal, intent, allocation) = setup();
    journal.publish(&intent, &allocation).unwrap();
    let dir = root.join(".af-managed-task");
    let original = fs::read(dir.join("manifest.json")).unwrap();
    fs::hard_link(dir.join("manifest.json"), dir.join(".stage-crash-cut")).unwrap();
    drop(journal);
    let journal = Journal::open(&dir).unwrap();
    let identity = ProcessIdentity {
        boot_epoch: af_sandbox::epoch::current().unwrap(),
        pid: 2147483646,
        start_time: 9,
        pgid: 2147483646,
        group_keeper: None,
    };
    let result = journal.claim_launch(&intent, &allocation, owner(identity));
    assert_eq!(result.unwrap(), LaunchClaim::Granted);
    assert!(
        !dir.join(".stage-crash-cut").exists(),
        "own crash staging link must not block relay registration"
    );
    assert_eq!(fs::read(dir.join("manifest.json")).unwrap(), original);
    assert!(
        af_git::task::journal::managed_cwd(&allocation.path)
            .unwrap()
            .is_some()
    );
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

/// Explicit native CLI composition check, separate from the ordinary library
/// suite. Requires the copied candidate binary, never a PATH/provider lookup.
#[test]
#[ignore = "requires AF_MANAGED_TEST_BIN pointing to the candidate af binary"]
fn admitted_registered_child_observes_controller_entry_refusal() {
    let _serial = SERIAL.lock().unwrap();
    let binary =
        PathBuf::from(std::env::var_os("AF_MANAGED_TEST_BIN").expect("explicit candidate binary"));
    assert!(binary.is_absolute() && binary.is_file());
    let (root, journal, intent, allocation) = setup();
    journal.publish(&intent, &allocation).unwrap();
    let mut command = Command::new(binary);
    command.current_dir(&allocation.path).arg("status");
    let result = supervise::run_admitted(command, limits(), || Ok(()), &mut |id| match journal
        .claim_launch(&intent, &allocation, owner(id))?
    {
        LaunchClaim::Granted => Ok(()),
        LaunchClaim::Existing(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "existing owner",
        )),
    })
    .unwrap();
    assert_eq!(result.exit_code, Some(2), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("managed_task_workspace"));
    assert!(
        journal
            .launch_owner(&intent, &allocation)
            .unwrap()
            .is_some()
    );
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn readonly_launch_observer_is_independent_of_the_live_writer_lease() {
    if let Some(input) = std::env::var_os("AF_TEST_OWNER_OBSERVER_INPUT") {
        let (path, intent, allocation): (PathBuf, Intent, Allocation) =
            serde_json::from_slice(&fs::read(input).unwrap()).unwrap();
        let observed = af_git::task::journal::observe_launch_owner(&path, &intent, &allocation)
            .unwrap()
            .unwrap();
        assert_eq!(
            observed.boot_epoch,
            af_sandbox::epoch::current().unwrap().to_string()
        );
        assert!(supervise::still_running(
            observed.child.pid,
            observed.child.start_time
        ));
        println!(
            "OWNER_OBSERVED={}",
            serde_json::to_string(&observed).unwrap()
        );
        return;
    }
    let _serial = SERIAL.lock().unwrap();
    let (root, journal, intent, allocation) = setup();
    journal.publish(&intent, &allocation).unwrap();
    let dir = root.join(".af-managed-task");
    let snapshot = || {
        let mut files = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (entry.file_name(), fs::read(entry.path()).unwrap())
            })
            .collect::<Vec<_>>();
        files.sort();
        files
    };
    let mut admitted = None;
    let result = supervise::run_admitted(command(&allocation), limits(), || Ok(()), &mut |id| {
        let owner = owner(id);
        assert_eq!(
            journal.claim_launch(&intent, &allocation, owner.clone())?,
            LaunchClaim::Granted
        );
        let input = root.join("observer-input.json");
        fs::write(
            &input,
            serde_json::to_vec(&(&dir, &intent, &allocation)).unwrap(),
        )?;
        let before = snapshot();
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "readonly_launch_observer_is_independent_of_the_live_writer_lease",
                "--nocapture",
            ])
            .env("AF_TEST_OWNER_OBSERVER_INPUT", &input)
            .output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains(&format!(
            "OWNER_OBSERVED={}",
            serde_json::to_string(&owner).unwrap()
        )));
        assert_eq!(
            snapshot(),
            before,
            "independent observer changed journal bytes/names"
        );
        admitted = Some(owner);
        Ok(())
    })
    .unwrap();
    assert_eq!(result.exit_code, Some(0));
    let expected = admitted.unwrap();
    assert_eq!(
        af_git::task::journal::observe_launch_owner(&dir, &intent, &allocation).unwrap(),
        Some(expected)
    );
    let preparation = dir.join("prepared.json");
    let original = fs::read(&preparation).unwrap();
    fs::write(&preparation, "damaged").unwrap();
    let before = snapshot();
    assert!(af_git::task::journal::observe_launch_owner(&dir, &intent, &allocation).is_err());
    assert_eq!(snapshot(), before);
    fs::write(&preparation, original).unwrap();
    fs::remove_file(dir.join("allocation.lock")).unwrap();
    let before = snapshot();
    assert!(af_git::task::journal::observe_launch_owner(&dir, &intent, &allocation).is_err());
    assert_eq!(
        snapshot(),
        before,
        "no-create observer recreated a missing lock"
    );
    drop(journal);
    fs::remove_dir_all(root).unwrap();
}
