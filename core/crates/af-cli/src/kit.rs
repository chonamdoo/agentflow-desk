use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, LockError, TimedLock};
use crate::registry::{active_projects, check_state_root_pin, repo_leader, resolve_registrations};

fn map_lock_error(label: &str, err: LockError) -> (String, u8) {
    match err {
        LockError::Busy(why) => (format!("cannot acquire {label}: {why}"), 3),
        LockError::Io(why) => (format!("cannot acquire {label}: {why}"), 1),
    }
}

pub fn acquire_start_relay_lock(common: &Path) -> Result<TimedLock, (String, u8)> {
    TimedLock::acquire(
        &common.join("agent-flow/kit-start.lock"),
        "kit-start",
        Duration::from_secs(control::DEFAULT_LOCK_SECS),
        control::HolderKillPolicy::Never,
    )
    .map_err(|err| map_lock_error("kit-start.lock", err))
}

pub fn acquire_install_locks(
    common: &Path,
    verb: &str,
) -> Result<(TimedLock, TimedLock), (String, u8)> {
    let create = TimedLock::acquire(
        &crate::journal::lock_path(common),
        verb,
        Duration::from_secs(control::DEFAULT_LOCK_SECS),
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|err| map_lock_error("worktree-create.lock", err))?;
    let control = crate::registry::acquire_repo_lock(common, verb)?;
    Ok((control, create))
}

pub fn upgrade_install_options(
    args: &[String],
    installed: &af_install::kitjson::Installed,
    preserve_prompt_context: bool,
) -> Result<af_install::install::Options, (String, u8)> {
    let parse_options = |args: &[String]| match af_install::install::parse(args) {
        Ok(af_install::install::Parsed::Run(opts)) => Ok(opts),
        Ok(af_install::install::Parsed::Help) => Err(("unexpected install help".to_owned(), 2)),
        Err(e) => Err((format!("install: {e}"), 2)),
    };
    let mut merged = args.to_vec();
    if let af_install::kitjson::Installed::Present(record) = installed {
        let has_flag = |flag| args.iter().any(|arg| arg.split('=').next() == Some(flag));
        let registrations = record
            .value
            .get("host_registrations")
            .unwrap_or(&Value::Null);
        let hosts: Vec<&str> = ["claude", "codex", "omp", "pi", "agy"]
            .into_iter()
            .filter(|host| registrations.get(*host).is_some())
            .collect();
        let hooks = record.value.get("hooks").unwrap_or(&Value::Null);
        let specified = parse_options(args)?;
        let hosts_specified = has_flag("--hosts") || specified.ci;
        let keeps_claude = if hosts_specified {
            specified.claude
        } else {
            hosts.contains(&"claude")
        };
        let inherit_shared = specified.recover
            && specified.registration.is_none()
            && keeps_claude
            && specified.hooks
            && !specified.prompt_context
            && af_install::status::is_shared(&registrations["claude"]);
        let shared = inherit_shared
            || specified.registration == Some(af_install::install::RegistrationForm::Shared);
        if inherit_shared {
            merged.push("--registration=shared".to_owned());
        }
        if !hosts_specified {
            let hosts = if hosts.is_empty() {
                "none".to_owned()
            } else {
                hosts.join(",")
            };
            merged.push(format!("--hosts={hosts}"));
        }
        if !has_flag("--no-hooks")
            && !has_flag("--prompt-context")
            && !shared
            && !(hosts_specified && (specified.omp || specified.pi))
            && hooks["enabled"].as_bool() == Some(false)
            && (!hosts.is_empty() || !hosts_specified)
        {
            merged.push("--no-hooks".to_owned());
        }
        if preserve_prompt_context
            && hooks["prompt_context"].as_bool() == Some(true)
            && !has_flag("--no-hooks")
            && keeps_claude
            && !has_flag("--prompt-context")
            && !shared
        {
            merged.push("--prompt-context".to_owned());
        }
    }
    let mut opts = parse_options(&merged)?;
    if let af_install::kitjson::Installed::Present(record) = installed {
        use af_install::toolchain;
        for name in toolchain::TOOLCHAIN
            .iter()
            .chain(toolchain::EXPLICIT_TOOLCHAIN.iter())
            .map(|(name, _)| *name)
            .chain(toolchain::DIR_TOOLCHAIN)
        {
            if let Some(path) = record.toolchain_path(name) {
                opts.inherited_toolchain
                    .entry(name.to_owned())
                    .or_insert(path);
            }
        }
        for (name, _) in toolchain::PROVIDERS {
            if let Some(path) = record
                .value
                .get("providers")
                .and_then(|providers| providers.get(name))
                .and_then(|entry| entry.get("path"))
                .and_then(Value::as_str)
                .map(Path::new)
                .filter(|path| path.is_absolute())
            {
                opts.inherited_toolchain
                    .entry((*name).to_owned())
                    .or_insert_with(|| path.to_owned());
            }
        }
    }
    Ok(opts)
}

pub(crate) fn run_install_for_repo(
    repo_dir: &Path,
    common: &Path,
    installed: &af_install::kitjson::Installed,
    origin: &af_install::install::Origin<'_>,
    install_locks: (TimedLock, TimedLock),
    verify_pin: bool,
) -> Result<(), (String, u8)> {
    let opts = upgrade_install_options(&[], installed, true)?;
    let env = af_install::state_root::Env::from_process();
    let _executable = guard_kit_executable(repo_dir, common)?;
    let outcome =
        af_install::install::install_under_create_lock(&opts, repo_dir, &env, origin, |c| {
            if verify_pin {
                check_state_root_pin(c, "install", &[]).map(|_| ())
            } else {
                Ok(())
            }
        });
    drop(install_locks);
    if outcome.code == 0 {
        Ok(())
    } else {
        Err((outcome.stderr, outcome.code))
    }
}

pub fn read_kit(
    common: &Path,
    leader: &Path,
) -> Result<af_install::kitjson::Installed, (String, u8)> {
    let layout = af_install::kitjson::Layout::new(leader, common);
    let installed = af_install::kitjson::read(&layout);
    crate::seams::fault("kit.checked")?;
    Ok(installed)
}

pub fn read_start_kit(
    common: &Path,
    leader: &Path,
) -> Result<af_install::kitjson::Installed, (String, u8)> {
    let installed = read_kit(common, leader)?;
    check_install_journal(common, leader)?;
    Ok(installed)
}

pub fn check_install_journal(common: &Path, leader: &Path) -> Result<(), (String, u8)> {
    let layout = af_install::kitjson::Layout::new(leader, common);
    match fs::symlink_metadata(leader.join(af_install::install::RECOVER)) {
        Ok(_) => {
            return Err((
                "install recovery pending: run `af install --recover` to finish the interrupted recovery"
                    .to_owned(),
                2,
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err((format!("cannot inspect recovery marker: {error}"), 1)),
    }
    match af_install::install::read_journal(&layout) {
        Ok(None)
        | Ok(Some(af_install::records::Journal {
            committed: true, ..
        })) => Ok(()),
        Ok(Some(_)) => Err((
            "install recovery pending: run `af install` to finish the interrupted installation"
                .to_owned(),
            2,
        )),
        Err(error) => Err((
            format!("install recovery pending: {error}; run `af install --recover`"),
            2,
        )),
    }
}

pub fn kit_is_usable(common: &Path, record: &af_install::kitjson::KitRecord) -> bool {
    verified_kit(common, record).is_some()
}

fn verified_kit(common: &Path, record: &af_install::kitjson::KitRecord) -> Option<File> {
    let binary = common.join("agent-flow/kit/bin/af");
    if !fs::symlink_metadata(&binary).ok()?.is_file()
        || fs::canonicalize(binary).ok()? != fs::canonicalize(record.binary_path()).ok()?
    {
        return None;
    }
    af_install::launcher::verify_binary(record).ok()
}

#[cfg(target_os = "linux")]
pub fn guard_kit_executable(leader: &Path, common: &Path) -> Result<Option<OwnedFd>, (String, u8)> {
    use rustix::fs::{Mode, OFlags};

    let path = af_install::kitjson::Layout::new(leader, common).binary();
    let inaccessible = |e| {
        (
            format!("cannot protect kit executable {}: {e}", path.display()),
            1,
        )
    };
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() => return Ok(None),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(inaccessible(e)),
    }
    match rustix::fs::open(
        &path,
        OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => Ok(Some(fd)),
        Err(rustix::io::Errno::TXTBSY) => Err((
            "kit_upgrade_blocked: a process is executing the installed kit — retry when it exits"
                .to_owned(),
            78,
        )),
        Err(e) => Err(inaccessible(e.into())),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn guard_kit_executable(
    _leader: &Path,
    _common: &Path,
) -> Result<Option<OwnedFd>, (String, u8)> {
    Ok(None)
}

pub fn kit_upgrade_blocked(unfinished: &[String]) -> String {
    format!(
        "kit_upgrade_blocked: project has {} unfinished run(s) running an older kit — finish or abort them before upgrading ({})",
        unfinished.len(),
        unfinished.join(", ")
    )
}

pub(crate) fn auto_install_for_repo(
    leader: &Path,
    common: &Path,
    installed: &af_install::kitjson::Installed,
    install_locks: (TimedLock, TimedLock),
    verify_pin: bool,
) -> Result<&'static str, (String, u8)> {
    if af_install::self_installation().is_some() {
        return Err((
            "kit_too_old: automatic kit installation requires the machine layer; run the machine `af`".to_owned(),
            78,
        ));
    }
    let exe = af_install::self_exe_resolved()
        .map_err(|e| (format!("cannot resolve this executable: {e}"), 1))?;
    let bytes = af_install::self_exe()
        .and_then(fs::read)
        .map_err(|e| (format!("this executable's bytes: {e}"), 1))?;
    let origin = af_install::install::Origin {
        path: &exe,
        bytes: &bytes,
        version: crate::VERSION,
    };
    run_install_for_repo(
        leader,
        common,
        installed,
        &origin,
        install_locks,
        verify_pin,
    )?;
    let action = if matches!(installed, af_install::kitjson::Installed::Present(_)) {
        "upgraded"
    } else {
        "installed"
    };
    let caps = af_install::kitjson::CURRENT_CAPABILITIES.join(",");
    let _ = writeln!(
        io::stderr().lock(),
        "af: kit {action} {} ({caps})",
        crate::VERSION
    );
    Ok(action)
}

pub struct StartKit {
    installed: af_install::kitjson::Installed,
    executable: Option<File>,
}

impl StartKit {
    pub fn read(common: &Path, leader: &Path, capabilities: &[&str]) -> Self {
        let layout = af_install::kitjson::Layout::new(leader, common);
        let installed = af_install::kitjson::read(&layout);
        let executable = match &installed {
            af_install::kitjson::Installed::Present(record)
                if record.has_capability("afdesk/1")
                    && capabilities.iter().all(|c| record.has_capability(c)) =>
            {
                verified_kit(common, record)
            }
            _ => None,
        };
        Self {
            installed,
            executable,
        }
    }

    pub fn catalog_binary(&self, common: &Path, leader: &Path) -> Option<&File> {
        let af_install::kitjson::Installed::Present(record) = &self.installed else {
            return None;
        };
        if record
            .moved_from(&af_install::kitjson::Layout::new(leader, common))
            .is_some()
        {
            return None;
        }
        self.executable
            .as_ref()
            .filter(|file| !af_install::launcher::is_running(file))
    }

    pub fn matches_catalog_binary(&self, selected: &File) -> bool {
        self.executable
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .zip(selected.metadata().ok())
            .is_some_and(|(read, selected)| {
                read.dev() == selected.dev() && read.ino() == selected.ino()
            })
    }

    pub fn needs_legacy_start(&self) -> bool {
        matches!(
            &self.installed,
            af_install::kitjson::Installed::Present(record)
                if !record.has_capability("afdesk/2")
        )
    }

    pub fn prepare(
        &self,
        common: &Path,
        leader: &Path,
        capabilities: &[&str],
        validate_machine_install: impl FnOnce() -> Result<(), (String, u8)>,
    ) -> Result<Option<TimedLock>, (String, u8)> {
        use af_install::kitjson::Installed;
        let installing = self.executable.is_none();
        check_install_journal(common, leader)?;
        crate::seams::fault("kit.checked")?;
        if installing {
            check_start_upgrade(common, leader, capabilities)?;
            validate_machine_install()?;
        }
        let already_running = self
            .executable
            .as_ref()
            .is_some_and(af_install::launcher::is_running);
        let lock = (!already_running)
            .then(|| acquire_start_relay_lock(common))
            .transpose()?;
        let current = Self::read(common, leader, capabilities);
        let unchanged = match (&self.installed, &current.installed) {
            (Installed::Present(before), Installed::Present(after)) => before.value == after.value,
            (Installed::Missing, Installed::Missing) => true,
            (Installed::Damaged(before), Installed::Damaged(after)) => before == after,
            _ => false,
        };
        if !unchanged || installing != current.executable.is_none() {
            return Err((
                "the kit changed during start; run af start again".to_owned(),
                3,
            ));
        }
        check_install_journal(common, leader)?;
        if installing {
            let install_locks = acquire_install_locks(common, "start kit-check")?;
            check_state_root_pin(common, "start", &[])?;
            check_start_upgrade(common, leader, capabilities)?;
            auto_install_for_repo(leader, common, &current.installed, install_locks, true)?;
        }
        Ok(lock)
    }
}

fn check_start_upgrade(
    common: &Path,
    leader: &Path,
    required: &[&str],
) -> Result<(), (String, u8)> {
    let unfinished = unfinished_runs(common, leader)?;
    if !unfinished.is_empty() {
        return Err((kit_upgrade_blocked(&unfinished), 78));
    }
    if let Some(missing) = required
        .iter()
        .find(|c| !af_install::kitjson::CURRENT_CAPABILITIES.contains(c))
    {
        return Err((
            format!("kit_too_old: the machine af lacks {missing}; upgrade it first"),
            78,
        ));
    }
    Ok(())
}

pub fn machine_sha(self_sha: &str) -> String {
    let Some(af_install::kitjson::Installed::Present(record)) = af_install::self_installation()
    else {
        return self_sha.to_owned();
    };
    let origin = record.str_at("kit_origin", "path").map(Path::new);
    let sha = record.str_at("kit_origin", "sha256");
    if let (Some(path), Some(sha)) = (origin, sha)
        && af_install::fsutil::read_regular(path)
            .ok()
            .flatten()
            .is_some_and(|bytes| af_core::ledger::sha256_hex(&bytes) == sha)
    {
        sha.to_owned()
    } else {
        self_sha.to_owned()
    }
}

pub fn inspect_kit(common: &Path, leader: &Path, machine_sha: &str) -> Result<Value, (String, u8)> {
    Ok(match read_kit(common, leader)? {
        af_install::kitjson::Installed::Present(rec) if kit_is_usable(common, &rec) => json!({
            "version": rec.version(),
            "digest": rec.binary_sha256(),
            "capabilities": rec.capabilities(),
            "differs_from_machine": rec.binary_sha256() != machine_sha,
        }),
        _ => json!({
            "version": Value::Null,
            "digest": Value::Null,
            "capabilities": [],
            "differs_from_machine": true,
        }),
    })
}

pub fn doctor_kit(common: &Path, leader: &Path, machine_sha: &str) -> Result<Value, (String, u8)> {
    let mut kit = inspect_kit(common, leader, machine_sha)?;
    let upgradable = kit["differs_from_machine"] == true
        && matches!(unfinished_runs(common, leader), Ok(runs) if runs.is_empty());
    kit["upgradable"] = json!(upgradable);
    Ok(kit)
}

pub fn unfinished_runs(common: &Path, leader: &Path) -> Result<Vec<String>, (String, u8)> {
    let mut unfinished = Vec::new();
    let mut inspected_runs = BTreeSet::new();
    let runs_dir = common.join("agent-flow").join("runs");
    let runs_error = |e| (format!("cannot read runs directory: {e}"), 1);
    match fs::symlink_metadata(&runs_dir) {
        Ok(meta) if meta.is_dir() => {
            for entry in fs::read_dir(&runs_dir).map_err(runs_error)? {
                let entry = entry.map_err(runs_error)?;
                let kind = entry.file_type().map_err(runs_error)?;
                let run_id = entry.file_name().to_string_lossy().into_owned();
                if kind.is_dir() || crate::runsel::is_uuidv7(&run_id) {
                    if crate::board::run_unfinished_ro(leader, common, &run_id)
                        .map_err(|why| (format!("cannot determine unfinished runs: {why}"), 1))?
                    {
                        unfinished.push(run_id.clone());
                    }
                    inspected_runs.insert(run_id);
                }
            }
        }
        Ok(_) => return Err(("runs path is not a directory".to_owned(), 1)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(runs_error(e)),
    }
    match control::read(common) {
        Ok(Some(ctl)) => {
            for req_id in &ctl.request_order {
                if let Some(req) = ctl.requests_by_id.get(req_id)
                    && !inspected_runs.contains(&req.run)
                    && !ctl.cancelled_by_id.contains_key(req_id)
                {
                    unfinished.push(req.run.clone());
                }
            }
        }
        Ok(None) => {}
        Err(e) => return Err((format!("cannot read control ledger: {e}"), 1)),
    }
    af_core::sort::ord(&mut unfinished);
    unfinished.dedup();
    Ok(unfinished)
}

pub fn install_all() -> Outcome {
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    let projects = active_projects(&sr)?;

    let bytes = af_install::self_exe()
        .and_then(fs::read)
        .map_err(|e| (format!("this executable's bytes: {e}"), 1))?;
    let machine_sha = af_core::ledger::sha256_hex(&bytes);

    let exe = af_install::self_exe_resolved()
        .map_err(|e| (format!("cannot resolve this executable: {e}"), 1))?;
    let origin = af_install::install::Origin {
        path: &exe,
        bytes: &bytes,
        version: crate::VERSION,
    };

    let mut upgraded = Vec::new();
    let mut current = Vec::new();
    let mut skipped = Vec::new();
    let skip_entry = |proj: &crate::registry::RegisteredProject, why: String| {
        json!({
            "id": proj.id,
            "path": crate::registry::display_registry_path(&proj.path),
            "why": why,
        })
    };

    for (id, registration) in resolve_registrations(&sr, &projects) {
        let proj = &projects[&id];
        let common = match proj.registration_for_display(registration) {
            Ok(Some(common)) => common,
            Ok(None) => continue,
            Err((why, _)) => {
                skipped.push(skip_entry(proj, why));
                continue;
            }
        };
        if let Err(why) = af_install::state_root::check_repo_alias(&sr, &common) {
            skipped.push(skip_entry(proj, why));
            continue;
        }
        let leader = match repo_leader(&common) {
            Ok(leader) => leader,
            Err((why, _)) => {
                skipped.push(skip_entry(proj, why));
                continue;
            }
        };
        let locks = acquire_start_relay_lock(&common).and_then(|relay| {
            acquire_install_locks(&common, "install all").map(|install| (relay, install))
        });
        let (_relay_lock, install_locks) = match locks {
            Ok(pair) => pair,
            Err((_, 3)) => {
                skipped.push(skip_entry(proj, "busy".to_owned()));
                continue;
            }
            Err((why, _)) => {
                skipped.push(skip_entry(proj, why));
                continue;
            }
        };
        if let Err((why, _)) = check_state_root_pin(&common, "install", &[]) {
            skipped.push(skip_entry(proj, why));
            continue;
        }
        let installed = match read_kit(&common, &leader) {
            Ok(installed) => installed,
            Err((why, _)) => {
                skipped.push(skip_entry(proj, why));
                continue;
            }
        };
        if let Err((why, _)) = check_install_journal(&common, &leader) {
            skipped.push(skip_entry(proj, why));
            continue;
        }
        if matches!(
            &installed,
            af_install::kitjson::Installed::Present(rec)
                if rec.binary_sha256() == machine_sha && kit_is_usable(&common, rec)
        ) {
            current.push(json!({
                "id": proj.id,
                "path": crate::registry::display_registry_path(&proj.path),
            }));
            continue;
        }

        let unfinished = match unfinished_runs(&common, &leader) {
            Ok(u) => u,
            Err((why, _)) => {
                skipped.push(skip_entry(proj, why));
                continue;
            }
        };

        if !unfinished.is_empty() {
            skipped.push(json!({
                "id": proj.id,
                "path": crate::registry::display_registry_path(&proj.path),
                "why": "kit_upgrade_blocked",
                "unfinished_runs": unfinished,
            }));
            continue;
        }

        match run_install_for_repo(&leader, &common, &installed, &origin, install_locks, true) {
            Ok(()) => {
                upgraded.push(json!({
                    "id": proj.id,
                    "path": crate::registry::display_registry_path(&proj.path),
                }));
            }
            Err((err, _)) => {
                skipped.push(skip_entry(proj, err));
            }
        }
    }

    let code = if skipped.is_empty() { 0 } else { 4 };
    let resp = json!({
        "upgraded": upgraded,
        "current": current,
        "skipped": skipped,
    });
    Ok((crate::line(&resp), code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_kit_marks_corrupt_control_ledger_not_upgradable() {
        let base =
            std::env::temp_dir().join(format!("af-kit-doctor-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let leader = base.join("repo");
        let common = leader.join(".git");
        let runtime = common.join("agent-flow");
        fs::create_dir_all(&runtime).unwrap();
        fs::write(runtime.join("control.jsonl"), "{corrupt\n").unwrap();

        let kit = doctor_kit(&common, &leader, &"0".repeat(64)).unwrap();
        assert_eq!(kit["differs_from_machine"], true);
        assert_eq!(kit["upgradable"], false);

        let _ = fs::remove_dir_all(&base);
    }
}
