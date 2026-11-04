//! Real-backend tests: explicitly ignored on ordinary native test runs. Run
//! --ignored --exact managed_worker_profile_confines_private_data_and_owner_first
//! on the actual Landlock/Seatbelt host. Helper-only success is not OS evidence.
use af_sandbox::{ManagedProtection, ManagedWorkerPaths, supervise::Limits};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[test]
fn managed_worker_profile_child() {
    if std::env::var_os("AF_WORKER_PROFILE_CHILD").is_none() {
        return;
    }
    assert!(std::env::var_os("AF_CONTROLLER_ENV_CANARY").is_none());
    let checkout = PathBuf::from(std::env::var_os("AF_WORKER_CHECKOUT").unwrap());
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let scratch = PathBuf::from(std::env::var_os("TMPDIR").unwrap());
    assert_eq!(std::env::current_dir().unwrap(), checkout);
    assert_eq!(std::env::var("GIT_CONFIG_GLOBAL").unwrap(), "/dev/null");
    assert_eq!(
        std::env::var("XDG_CONFIG_HOME").unwrap(),
        home.join(".config").to_str().unwrap()
    );
    for (path, bytes) in [
        (checkout.join("first-write"), "worker"),
        (checkout.join(".git/config"), "private git data"),
        (checkout.join(".agent-flow/spec.md"), "private spec data"),
        (home.join("provider-state"), "private auth state"),
        (scratch.join("output"), "private output"),
    ] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    for n in 0..7 {
        let root = PathBuf::from(std::env::var_os(format!("AF_PROTECTED_{n}")).unwrap());
        assert!(
            fs::write(root.join("sentinel"), "changed").is_err(),
            "protected existing bytes writable"
        );
        assert!(
            fs::write(root.join("created"), "worker").is_err(),
            "protected new path writable"
        );
    }
    let peer = PathBuf::from(std::env::var_os("AF_PROTECTED_6").unwrap());
    assert!(
        fs::read(peer.join("sentinel")).is_err(),
        "peer provider state readable"
    );
}

#[test]
#[ignore = "requires actual supported OS sandbox backend; native host capability is not simulated"]
fn managed_worker_profile_confines_private_data_and_owner_first() {
    let backend = af_sandbox::probe();
    assert!(backend.is_available(), "real OS sandbox required");
    let root = std::env::temp_dir().join(format!("af-managed-worker-os-{}", std::process::id()));
    assert!(
        !root.exists(),
        "preserve any old fixture rather than deleting it"
    );
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let checkout = root.join("generation/checkout");
    let home = root.join("generation/home");
    let scratch = root.join("generation/scratch");
    let protection = ManagedProtection {
        controller_common: root.join("controller/git"),
        controller_runtime: root.join("controller/runtime"),
        controller_kit: root.join("controller/kit"),
        leader: root.join("leader"),
        integration: root.join("integration"),
        allocation_journal: root.join("generation/.af-managed-task"),
        peer_provider_homes: vec![root.join("peer/home")],
    };
    for path in [&checkout, &home, &scratch]
        .into_iter()
        .chain(protection.roots().iter())
    {
        fs::create_dir_all(path).unwrap();
    }
    for path in protection.roots() {
        fs::write(path.join("sentinel"), "controller").unwrap();
    }
    let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
    let paths = ManagedWorkerPaths {
        checkout: checkout.clone(),
        provider_home: home.clone(),
        scratch: scratch.clone(),
        toolchain_dirs: Vec::new(),
        input_files: vec![executable.clone()],
        protection,
    };
    let mut profile =
        af_sandbox::managed_worker_profile(&paths, &af_sandbox::system_view()).unwrap();
    profile.env.extend([
        ("AF_WORKER_PROFILE_CHILD".into(), "1".into()),
        ("AF_WORKER_CHECKOUT".into(), checkout.display().to_string()),
    ]);
    for (n, path) in paths.protection.roots().iter().enumerate() {
        profile
            .env
            .push((format!("AF_PROTECTED_{n}"), path.display().to_string()));
    }
    // The canary is supplied by the parent environment, never by this profile.
    // Run this test with AF_CONTROLLER_ENV_CANARY set to exercise env_clear.
    assert!(
        std::env::var_os("AF_CONTROLLER_ENV_CANARY").is_some(),
        "test requires inherited environment canary"
    );
    let receipt = paths.protection.allocation_journal.join("test-owner");
    let outcome = af_sandbox::execute_admitted(
        backend,
        &profile,
        &[],
        &[
            executable.into_os_string(),
            "--exact".into(),
            "managed_worker_profile_child".into(),
            "--nocapture".into(),
        ],
        Limits {
            timeout: Duration::from_secs(10),
            grace: Duration::from_secs(1),
            output_limit: 16384,
        },
        &mut |identity| {
            assert!(!checkout.join("first-write").exists());
            identity.boot_epoch.require_current()?;
            let mut file = fs::File::create(&receipt)?;
            use std::io::Write;
            writeln!(file, "{} {}", identity.pid, identity.boot_epoch)?;
            file.sync_all()?;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(outcome.exit_code, Some(0), "{:?}", outcome);
    assert!(receipt.exists());
    assert_eq!(
        fs::read_to_string(checkout.join("first-write")).unwrap(),
        "worker"
    );
    for path in paths.protection.roots() {
        assert_eq!(
            fs::read_to_string(path.join("sentinel")).unwrap(),
            "controller"
        );
        assert!(!path.join("created").exists());
    }
    // A private writable root cannot alias arbitrary controller object data.
    let alias = root.join("generation/aliased-home");
    let controller_objects = paths.protection.controller_common.join("objects");
    fs::create_dir(&controller_objects).unwrap();
    std::os::unix::fs::symlink(&controller_objects, &alias).unwrap();
    let mut aliased = paths.clone();
    aliased.provider_home = alias;
    let rejected =
        af_sandbox::managed_worker_profile(&aliased, &af_sandbox::system_view()).unwrap();
    let mut admitted = false;
    let escaped = controller_objects.join("alias-escape");
    let result = af_sandbox::execute_admitted(
        backend,
        &rejected,
        &[],
        &[
            Path::new("/usr/bin/touch").as_os_str().into(),
            escaped.as_os_str().into(),
        ],
        Limits {
            timeout: Duration::from_secs(10),
            grace: Duration::from_secs(1),
            output_limit: 16384,
        },
        &mut |_| {
            admitted = true;
            Ok(())
        },
    );
    assert!(
        !escaped.exists(),
        "controller bytes writable through a private-home alias"
    );
    assert!(
        matches!(result, Err(af_sandbox::ExecError::Protected(_))),
        "{result:?}"
    );
    assert!(!admitted);
    fs::remove_dir_all(root).unwrap();
}
