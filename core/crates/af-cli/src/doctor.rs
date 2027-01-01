//! `af doctor` (design §32.x `feat/1b-doctor`; §20.3 #8, product-gaps
//! G-P17, R14·R15 doctor, multi r1 K8 (b) / C16, packaging r1 §4.5).
//!
//! The origin's own, read-only diagnosis: it reads the installed kit.json,
//! the receipt and journal, the managed assets, the host registration
//! files, the pinned toolchain and provider executables, the active runs'
//! ledgers and the declarations, and prints one JSON line. It writes
//! nothing, takes no lock or lease, and repairs nothing: every finding
//! names the existing verb that repairs it. The skill and stack rows come
//! from the resolvers `start` uses (`af stack check`, `af skill check`).
//! Nothing here is an input of `next()`, a gate, run admission or install
//! (#295).

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::{fs, io};

use af_core::ledger::Record;
use af_core::record::Payload;
use af_install::kitjson::{Installed, KitRecord, Layout};
use serde_json::{Value, json};

use crate::Outcome;

/// Days before a retirement date from which a pinned model is a warning (G-P17).
pub const RETIREMENT_WINDOW_DAYS: i64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
}

impl Severity {
    fn name(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
        }
    }
}

/// One `checks[]` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub id: &'static str,
    pub severity: Severity,
    pub subject: String,
    pub message: String,
    /// `None` only for `host.grade`·`host.stale_row` (display-only grades).
    pub fix: Option<String>,
}

impl Check {
    fn row(&self) -> Value {
        json!({"id": self.id, "severity": self.severity.name(), "subject": self.subject,
               "message": self.message, "fix": self.fix})
    }
}

fn check(
    id: &'static str,
    severity: Severity,
    subject: impl Into<String>,
    message: impl Into<String>,
    fix: impl Into<String>,
) -> Check {
    Check {
        id,
        severity,
        subject: subject.into(),
        message: message.into(),
        fix: Some(fix.into()),
    }
}

use Severity::{Info, Warning};

/// The output body: sorted rows, the summary, the warning messages, rc.
pub fn body(installed: bool, conformance: Vec<Value>, mut checks: Vec<Check>) -> (Value, u8) {
    af_core::sort::by(&mut checks, &mut |a, b| {
        (a.id, &a.subject, &a.message).cmp(&(b.id, &b.subject, &b.message))
    });
    checks.dedup();
    let warnings: Vec<&str> = checks
        .iter()
        .filter(|c| c.severity == Warning)
        .map(|c| c.message.as_str())
        .collect();
    let rows: Vec<Value> = checks.iter().map(Check::row).collect();
    let code = if warnings.is_empty() { 0 } else { 1 };
    let body = json!({"doctor": {
        "kit_version": crate::VERSION,
        "installed": installed,
        "conformance": {"schema": 1, "hosts": conformance},
        "checks": rows,
        "summary": {"warning": warnings.len(), "info": checks.len() - warnings.len()},
        "warnings": warnings,
    }});
    (body, code)
}

// --- kit / install --------------------------------------------------------------------------

fn kit_checks(layout: &Layout, record: &KitRecord, out: &mut Vec<Check>) {
    let moved = record.moved_from(layout);
    if let Some(from) = &moved {
        out.push(check(
            "kit.moved",
            Warning,
            "kit",
            af_install::status::moved(from),
            "af install",
        ));
    } else {
        if let Err(why) = af_install::launcher::verify_binary(record) {
            out.push(check(
                "kit.binary",
                Warning,
                "kit",
                format!("the installed binary does not verify: {why}"),
                "af install --replace-managed-binary",
            ));
        }
        let binary = std::fs::canonicalize(record.binary_path()).ok();
        let mut links = record.links();
        if record.has_capability("afdesk/1") {
            let leader_afx = layout.leader.join(".agent-flow/bin/afx");
            if !links.contains(&leader_afx) {
                links.push(leader_afx);
            }
            let kit_afx = layout.common.join("agent-flow/kit/bin/afx");
            if !links.contains(&kit_afx) {
                links.push(kit_afx);
            }
        }
        for link in links {
            let subject = link
                .strip_prefix(&layout.leader)
                .map_or_else(|_| link.display().to_string(), |p| p.display().to_string());
            let is_link =
                std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink());
            let target = std::fs::canonicalize(&link).ok();
            if !is_link || target.is_none() || target != binary {
                out.push(check(
                    "kit.links",
                    Warning,
                    subject.clone(),
                    format!(
                        "{subject} is not a symlink to the installed binary (missing, replaced or pointing elsewhere)"
                    ),
                    "af install",
                ));
            }
        }
    }
    if let Some((installed, here)) = af_install::stale_origin(record) {
        out.push(stale_origin_check(record.version(), &installed, &here));
    }
    if std::fs::symlink_metadata(layout.leader.join(af_install::install::RECOVER)).is_ok() {
        out.push(check(
            "kit.records",
            Warning,
            "recover",
            "an `af install --recover` was interrupted",
            "af install --recover",
        ));
    }
    match af_install::install::read_journal(layout) {
        Ok(Some(j)) if !j.committed => out.push(check(
            "kit.records",
            Warning,
            "journal",
            format!(
                "install generation {} was interrupted (its journal is not committed)",
                j.generation
            ),
            "af install",
        )),
        Ok(_) => {}
        Err(e) => out.push(check(
            "kit.records",
            Warning,
            "journal",
            format!("the install journal is damaged: {e}"),
            "af install --recover",
        )),
    }
    match af_install::install::read_receipt(layout) {
        Ok(Some(receipt)) => asset_checks(&layout.leader, &receipt.files, out),
        Ok(None) => {}
        Err(e) => out.push(check(
            "kit.records",
            Warning,
            "receipt",
            format!("the asset receipt is damaged: {e}"),
            "af install --recover",
        )),
    }
}

fn stale_origin_check(installed_version: &str, installed: &str, machine_sha: &str) -> Check {
    check(
        "kit.stale_origin",
        Warning,
        "kit",
        format!(
            "stale installation — this repository runs agent-flow {} ({}) but this agent-flow-kit is {} ({})",
            installed_version,
            &installed[..installed.len().min(12)],
            crate::VERSION,
            &machine_sha[..machine_sha.len().min(12)],
        ),
        "agent-flow-kit install",
    )
}

pub fn annotate_relayed_report(
    stdout: &[u8],
    machine_sha: &str,
) -> io::Result<Option<(String, u8)>> {
    let mut body: Value = serde_json::from_slice(stdout)?;
    let Some(doctor) = body.get_mut("doctor").and_then(Value::as_object_mut) else {
        return Ok(None);
    };
    if doctor
        .get("self")
        .and_then(|s| s.get("sha256"))
        .and_then(Value::as_str)
        == Some(machine_sha)
        && doctor.contains_key("kit")
        && doctor.contains_key("project")
        && doctor.contains_key("state_root")
    {
        return Ok(None);
    }
    let cwd = std::env::current_dir()?;
    let common = af_git::common_dir(&cwd).map_err(|e| io::Error::other(e.to_string()))?;
    let leader = af_install::target::leader_of(&common)
        .ok_or_else(|| io::Error::other("repository has no leader checkout"))?;
    let kit = crate::registry::doctor_kit(&common, &leader, machine_sha)
        .map_err(|(why, _)| io::Error::other(why))?;
    let (state_root, project) = doctor_state_root_and_project(&leader, &common);
    let mut code = 0;
    if let (Some(digest), Some(version)) = (kit["digest"].as_str(), kit["version"].as_str())
        && digest != machine_sha
        && let Some(checks) = doctor.get_mut("checks").and_then(Value::as_array_mut)
    {
        let stale = stale_origin_check(version, digest, machine_sha);
        let index = checks.partition_point(|row| row["id"].as_str() < Some(stale.id));
        if checks.get(index).and_then(|row| row["id"].as_str()) != Some(stale.id) {
            checks.insert(index, stale.row());
        }
        let warnings: Vec<String> = checks
            .iter()
            .filter(|row| row["severity"] == "warning")
            .filter_map(|row| row["message"].as_str().map(str::to_owned))
            .collect();
        let summary = json!({"warning": warnings.len(), "info": checks.len() - warnings.len()});
        doctor.insert("warnings".to_owned(), json!(warnings));
        doctor.insert("summary".to_owned(), summary);
        code = 1;
    }
    if !doctor.contains_key("self")
        && let Installed::Present(rec) = af_install::kitjson::read(&Layout::new(&leader, &common))
    {
        doctor.insert(
            "self".to_owned(),
            json!({
                "exe": rec.binary_path().display().to_string(),
                "sha256": rec.binary_sha256(),
                "version": rec.version(),
            }),
        );
    }
    if !doctor.contains_key("state_root") {
        doctor.insert("state_root".to_owned(), state_root);
    }
    if !doctor.contains_key("project") {
        doctor.insert("project".to_owned(), project);
    }
    doctor.insert("kit".to_owned(), kit);
    Ok(Some((crate::line(&body), code)))
}

/// The receipt's managed assets against the bytes on disk.
fn asset_checks(leader: &Path, files: &BTreeMap<String, String>, out: &mut Vec<Check>) {
    for (rel, digest) in files {
        if let Some(bad) = af_install::fsutil::unsafe_component(leader, Path::new(rel)) {
            out.push(check(
                "kit.asset",
                Warning,
                rel.clone(),
                format!(
                    "managed asset {rel}: {} is a symlink or not a directory — install keeps it untouched",
                    bad.display()
                ),
                "af install",
            ));
            continue;
        }
        match af_install::fsutil::read_regular(&leader.join(rel)) {
            Ok(None) => out.push(check(
                "kit.asset",
                Warning,
                rel.clone(),
                format!("managed asset {rel} is missing"),
                "af install",
            )),
            Err(e) => out.push(check(
                "kit.asset",
                Warning,
                rel.clone(),
                format!("managed asset {rel} cannot be read as a regular file: {e}"),
                "af install",
            )),
            Ok(Some(bytes)) if af_install::fsutil::sha256_hex(&bytes) != *digest => {
                out.push(check(
                    "kit.asset",
                    Info,
                    rel.clone(),
                    format!(
                        "managed asset {rel} is user-modified (install keeps the edit; --force-managed restores the kit bytes after a backup)"
                    ),
                    "af install --force-managed",
                ));
            }
            Ok(Some(_)) => {}
        }
    }
}

// --- host registration ----------------------------------------------------------------------

/// A host registration verifier: the problems of `host`'s registration
/// (empty = it matches the record). One rule for every host with an adapter
/// that registers (#295, design §32.x `feat/1b-codex-omp-adapters`): the
/// `status.hook_integrity` comparison of that host's managed projection.
type Verifier = fn(&str, &Layout, &KitRecord) -> Vec<String>;

fn verifier(host: &str) -> Option<Verifier> {
    match host {
        "claude" | "codex" | "omp" | "pi" | "agy" => {
            Some(af_install::status::registration_problems)
        }
        _ => None,
    }
}

fn names(value: &Value) -> Vec<String> {
    match value {
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Value::Object(m) => m.keys().cloned().collect(),
        _ => vec![],
    }
}

/// The hosts kit.json registers (`hooks.hosts`) or records a registration of.
pub fn registered_hosts(record: &KitRecord) -> Vec<String> {
    let mut hosts = names(&record.value["hooks"]["hosts"]);
    hosts.extend(names(&record.value["host_registrations"]));
    af_core::sort::ord(&mut hosts);
    hosts.dedup();
    hosts
}

fn host_checks(layout: &Layout, record: &KitRecord, out: &mut Vec<Check>) {
    for host in registered_hosts(record) {
        if host == "generic" {
            continue;
        }
        if host == "codex" {
            // Codex runs a project hook only after the user trusted it in
            // Codex (measured 0.165.0: per hook, per absolute path; untrusted
            // = silently not run). The trust store is not read here.
            out.push(check(
                "host.trust",
                Info,
                host.clone(),
                "codex runs the agent-flow hooks only once trusted in Codex (/hooks); trust is per checkout path and is not checked here".to_owned(),
                "codex (/hooks)",
            ));
        }
        if host == "agy" {
            out.push(check(
                "host.trust",
                Info,
                host.clone(),
                "agy loads a workspace hook only once the folder is trusted in agy; agent-flow neither reads nor writes agy's trust, so an untrusted folder and a hook that did not fire look the same here".to_owned(),
                "agy (trust this folder)",
            ));
            let codex_copies = layout.leader.join(".agents/skills").is_dir()
                && registered_hosts(record).iter().any(|h| h == "codex");
            if codex_copies {
                out.push(check(
                    "skill.warning",
                    Warning,
                    host.clone(),
                    "skill_export_visible_to: agy — the Codex skill copies under .agents/skills are also loaded by agy (not blocked)".to_owned(),
                    "af skill apply",
                ));
            }
        }
        match verifier(&host) {
            Some(verify) => {
                for problem in verify(&host, layout, record) {
                    out.push(check(
                        "host.registration",
                        Warning,
                        host.clone(),
                        format!("{host} registration: {problem}"),
                        "af install",
                    ));
                }
            }
            None => out.push(check(
                "host.registration",
                Info,
                host.clone(),
                format!(
                    "{host} registration cannot be verified by this kit (no {host} verifier) — another kit wrote it"
                ),
                ".agent-flow/bin/af doctor",
            )),
        }
    }
}

// --- toolchain / provider pins --------------------------------------------------------------

/// What a pinned executable looks like now: `Err(why)` when gone or not
/// executable, `Ok(true)` when its bytes still match the pin.
fn pin_state(pin: &Value) -> Result<bool, String> {
    let path = pin["path"].as_str().unwrap_or("");
    let meta = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return Err(format!("{path} is not an executable file"));
    }
    // FIFO/symlink-safe bounded read (`O_NOFOLLOW|O_NONBLOCK` on resolved canonical file, #158 M6).
    let canon = std::fs::canonicalize(path).map_err(|e| format!("{path}: {e}"))?;
    let bytes =
        crate::control::read_regular_file_limited(&canon, crate::control::MAX_PINNED_BINARY_BYTES)
            .map_err(|e| format!("{path}: {e}"))?;
    Ok(af_install::fsutil::sha256_hex(&bytes) == pin["sha256"].as_str().unwrap_or(""))
}

fn toolchain_checks(record: &KitRecord, out: &mut Vec<Check>) {
    let toolchain = record.value["toolchain"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if toolchain.get("git").is_none_or(Value::is_null) {
        out.push(check(
            "toolchain.pin",
            Warning,
            "git",
            "git is not pinned in kit.json (stack detection and verify need it)",
            "af install",
        ));
    }
    for (name, pin) in &toolchain {
        if pin.is_null() {
            continue;
        }
        match pin_state(pin) {
            Err(why) => out.push(check(
                "toolchain.pin",
                Warning,
                name.clone(),
                format!("toolchain {name} pin is unusable: {why}"),
                "af install",
            )),
            Ok(false) => out.push(check(
                "toolchain.pin",
                Info,
                name.clone(),
                format!(
                    "toolchain {name} at {} changed since install (digest differs from the pin; observation only)",
                    pin["path"].as_str().unwrap_or("")
                ),
                "af install",
            )),
            Ok(true) => {}
        }
    }
    let providers = record.value["providers"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for (name, pin) in &providers {
        if pin.is_null() {
            continue;
        }
        match pin_state(pin) {
            Err(why) => out.push(check(
                "toolchain.provider",
                Warning,
                name.clone(),
                format!("provider CLI {name} pin is unusable: {why}"),
                "af install",
            )),
            Ok(false) => out.push(check(
                "toolchain.provider",
                Warning,
                name.clone(),
                format!(
                    "provider CLI {name} at {} drifted since install (digest differs from the pinned {}; C16)",
                    pin["path"].as_str().unwrap_or(""),
                    pin["version"].as_str().unwrap_or("version")
                ),
                "af install",
            )),
            Ok(true) => {}
        }
    }
}

// --- sandbox / reviewers --------------------------------------------------------------------

fn sandbox_checks(backend: af_sandbox::Backend, out: &mut Vec<Check>) {
    if !backend.is_available() && cfg!(target_os = "macos") {
        out.push(check(
            "sandbox.backend",
            Warning,
            "seatbelt",
            format!(
                "no Seatbelt sandbox backend ({} does not run) — reviewers and verify cannot launch",
                af_sandbox::seatbelt::SANDBOX_EXEC
            ),
            "af sandbox probe",
        ));
    } else if !backend.is_available() {
        let answer = backend
            .abi()
            .map_or_else(|| "none".to_owned(), |abi| abi.to_string());
        out.push(check(
            "sandbox.backend",
            Warning,
            "landlock",
            format!(
                "no Landlock sandbox backend (ABI ≥ {} needed, kernel answer: {answer}) — reviewers and verify cannot launch",
                af_sandbox::REQUIRED_ABI
            ),
            "af sandbox probe",
        ));
    }
}

#[cfg(target_os = "macos")]
fn detect_macos_developer_dir() -> Option<PathBuf> {
    if let Ok(target) = fs::read_link("/private/var/db/xcode_select_link") {
        return Some(target);
    }
    let output = std::process::Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .env_remove("DEVELOPER_DIR")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if raw.is_empty() {
        None
    } else {
        Some(PathBuf::from(raw))
    }
}

#[cfg(any(target_os = "macos", test))]
fn is_within_macos_system_read(path: &Path) -> bool {
    af_sandbox::profile::MACOS_SYSTEM_READ
        .iter()
        .any(|root| path.starts_with(root))
}

#[cfg(any(target_os = "macos", test))]
fn is_apple_developer_shim(name: &str, raw_path: &Path) -> bool {
    matches!(name, "git" | "python") && raw_path.starts_with("/usr/bin")
}

#[cfg(any(target_os = "macos", test))]
fn provider_shebang_uses_apple_python_shim(raw_path: &Path) -> bool {
    use std::io::Read;

    let Ok(canon) = fs::canonicalize(raw_path) else {
        return false;
    };
    let Ok(fd) = rustix::fs::open(
        &canon,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    ) else {
        return false;
    };
    let Ok(st) = rustix::fs::fstat(&fd) else {
        return false;
    };
    if (st.st_mode & 0o170000) != 0o100000 {
        return false;
    }
    let file = fs::File::from(fd);
    let mut buf = Vec::with_capacity(256);
    if file.take(256).read_to_end(&mut buf).is_err() {
        return false;
    }
    let first_line = buf.split(|&b| b == b'\n').next().unwrap_or(&[]);
    let Ok(line) = std::str::from_utf8(first_line) else {
        return false;
    };
    let Some(rest) = line.trim_end_matches('\r').strip_prefix("#!") else {
        return false;
    };
    let mut parts = rest.split_ascii_whitespace();
    match parts.next() {
        Some("/usr/bin/python3" | "/usr/bin/python") => true,
        Some("/usr/bin/env") => parts
            .find(|tok| !tok.starts_with('-'))
            .is_some_and(|tok| matches!(tok, "python" | "python3")),
        _ => false,
    }
}

#[cfg(any(target_os = "macos", test))]
fn sibling_dylib_dir(raw_path: &Path) -> Option<(PathBuf, PathBuf)> {
    let real = fs::canonicalize(raw_path).unwrap_or_else(|_| raw_path.to_path_buf());
    if is_within_macos_system_read(&real)
        || real.starts_with("/usr")
        || real.starts_with("/bin")
        || real.starts_with("/sbin")
    {
        return None;
    }
    let bin_dir = real.parent()?;
    let prefix = bin_dir.parent()?;
    let lib_dir = prefix.join("lib");
    let entries = fs::read_dir(&lib_dir).ok()?;
    let has_dylib = entries
        .flatten()
        .any(|entry| entry.path().extension().is_some_and(|ext| ext == "dylib"));
    if has_dylib {
        Some((bin_dir.to_path_buf(), lib_dir))
    } else {
        None
    }
}

#[cfg(any(target_os = "macos", test))]
fn macos_verify_limit_checks(
    backend: af_sandbox::Backend,
    kit: &serde_json::Map<String, Value>,
    network_isolated: bool,
    active_developer_dir: Option<&Path>,
    out: &mut Vec<Check>,
) {
    if !backend.is_available() {
        return;
    }
    if !network_isolated {
        out.push(check(
            "sandbox.verify_network",
            Info,
            "verify_network",
            "macOS lacks Linux network namespaces — verify gates with network: none fall back to the host network (inherit; W-NET)",
            "run verify on Linux for network: none isolation",
        ));
    }
    if !backend.scope() {
        out.push(check(
            "sandbox.managed_worker",
            Info,
            "managed_worker",
            "macOS Seatbelt does not provide scoped managed_worker confinement (scope: false; only verify and reviewer profiles are launchable)",
            "run managed_worker confinement on Linux with Landlock ABI >= 6",
        ));
    }
    if let Some(dev_dir) = active_developer_dir
        && !is_within_macos_system_read(dev_dir)
    {
        let mut warned_shim = false;
        if let Some(toolchain) = kit.get("toolchain").and_then(Value::as_object) {
            for (name, pin) in toolchain {
                let Some(path) = pin.get("path").and_then(Value::as_str) else {
                    continue;
                };
                if is_apple_developer_shim(name, Path::new(path)) {
                    warned_shim = true;
                    let clt_bin = if name == "python" { "python3" } else { name };
                    out.push(check(
                        "sandbox.macos_xcode_shim",
                        Warning,
                        name.clone(),
                        format!(
                            "pinned {name} ({path}) is an Apple xcrun shim targeting {}, outside Seatbelt MACOS_SYSTEM_READ — verify fails with toolchain_unreadable (libxcrun.dylib blocked)",
                            dev_dir.display()
                        ),
                        format!(
                            "sudo xcode-select -s /Library/Developer/CommandLineTools or af install --toolchain {name}=/Library/Developer/CommandLineTools/usr/bin/{clt_bin}"
                        ),
                    ));
                }
            }
        }
        if let Some(providers) = kit.get("providers").and_then(Value::as_object) {
            for (name, pin) in providers {
                let Some(path) = pin.get("path").and_then(Value::as_str) else {
                    continue;
                };
                if provider_shebang_uses_apple_python_shim(Path::new(path)) {
                    warned_shim = true;
                    out.push(check(
                        "sandbox.macos_xcode_shim",
                        Warning,
                        name.clone(),
                        format!(
                            "pinned provider {name} ({path}) invokes /usr/bin/python3 shim targeting {}, outside Seatbelt MACOS_SYSTEM_READ — review fails with review_unavailable (libxcrun.dylib blocked)",
                            dev_dir.display()
                        ),
                        "sudo xcode-select -s /Library/Developer/CommandLineTools or pin a reviewer CLI that does not invoke /usr/bin/python3",
                    ));
                }
            }
        }
        if !warned_shim {
            out.push(check(
                "sandbox.macos_xcode_shim",
                Info,
                "xcode-select",
                format!(
                    "active developer directory {} is outside Seatbelt MACOS_SYSTEM_READ — /usr/bin/* xcrun shims (python3, git) fail inside Seatbelt verify and review",
                    dev_dir.display()
                ),
                "sudo xcode-select -s /Library/Developer/CommandLineTools",
            ));
        }
    }
    if let Some(toolchain) = kit.get("toolchain").and_then(Value::as_object) {
        for name in ["git", "python", "uv", "node"] {
            let Some(path) = toolchain
                .get(name)
                .and_then(|pin| pin.get("path"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if let Some((bin_dir, lib_dir)) = sibling_dylib_dir(Path::new(path)) {
                let clt_bin = if name == "python" { "python3" } else { name };
                out.push(check(
                    "sandbox.macos_toolchain_rpath",
                    Warning,
                    name,
                    format!(
                        "pinned {name} ({path}) has sibling shared libraries under {} outside Seatbelt toolchain read_dirs ({}) — @rpath loads fail with toolchain_unreadable",
                        lib_dir.display(),
                        bin_dir.display()
                    ),
                    format!(
                        "af install --toolchain {name}=/Library/Developer/CommandLineTools/usr/bin/{clt_bin}"
                    ),
                ));
            }
        }
    }
}

fn reviewer_checks(
    record: &KitRecord,
    profile: &Value,
    backend: af_sandbox::Backend,
    out: &mut Vec<Check>,
) {
    let pool = crate::review::available(record, profile, backend);
    for reviewer in &pool {
        if crate::review::credentialed(&reviewer.provider) {
            continue;
        }
        let keys = af_review::launch::auth_env(&reviewer.provider).join(" or ");
        out.push(check(
            "host.reviewer_auth",
            Info,
            reviewer.provider.clone(),
            format!(
                "the {} reviewer has no credential in this environment — reviewers run in an isolated HOME without login files, so a review started from it is likely to block review_unavailable",
                reviewer.provider
            ),
            format!("set {keys} in the environment `af continue` runs in"),
        ));
    }
    if pool.len() >= 2 {
        return;
    }
    let (why, fix) = if backend.is_available() {
        (
            "pin the claude and codex CLIs",
            "af install --toolchain claude=<path> --toolchain codex=<path>",
        )
    } else if cfg!(target_os = "macos") {
        ("no Seatbelt sandbox backend", "af sandbox probe")
    } else {
        ("no Landlock sandbox backend", "af sandbox probe")
    };
    out.push(check(
        "host.reviewers",
        Warning,
        "reviewers",
        format!(
            "reviewers available: {} of 2 required ({why}) — `done` is not reachable; the review node will block review_unavailable",
            pool.len()
        ),
        fix,
    ));
}

// --- pricing calendar (G-P17) ---------------------------------------------------------------

/// Today's UTC date as days since 1970-01-01 (the calendar's only clock input).
fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| (d.as_secs() / 86_400) as i64)
}

/// The finding for a pinned model whose retirement date is `date`: retired
/// on or before `today`, or within [`RETIREMENT_WINDOW_DAYS`].
pub fn retirement(
    model: &str,
    date: &str,
    today: i64,
    pinned_by: &str,
    fix: &str,
) -> Option<Check> {
    let day = af_host::usage::civil_days(date)?;
    let left = day - today;
    let message = if left <= 0 {
        format!("model {model} ({pinned_by}) retired on {date}")
    } else if left <= RETIREMENT_WINDOW_DAYS {
        format!("model {model} ({pinned_by}) retires on {date} (in {left} days)")
    } else {
        return None;
    };
    Some(check("pricing.retirement", Warning, model, message, fix))
}

fn pinned_retirement_targets(
    runs: &[(String, Vec<Record>)],
    profile: Option<&Value>,
) -> Vec<(String, String, String)> {
    let mut pinned: Vec<(String, String, String)> = Vec::new();
    for (run, records) in runs {
        for r in records {
            if let Payload::RunCreated(created) = &r.payload {
                for p in &created.providers {
                    if p.role != "worker" {
                        continue;
                    }
                    pinned.push((
                        p.model.clone(),
                        format!("worker of run {run}"),
                        format!(
                            "af abort --run {run}, then af start --model worker=<another model>"
                        ),
                    ));
                }
            }
        }
    }
    if let Some(profile) = profile {
        for rule in crate::review::rules(profile) {
            for c in rule.candidates {
                if let Some(model) = c.model {
                    pinned.push((
                        model,
                        "a reviewer candidate of the next start".to_owned(),
                        "af stack check".to_owned(),
                    ));
                }
            }
        }
    }
    pinned
}

fn pricing_checks(
    runs: &[(String, Vec<Record>)],
    profile: Option<&Value>,
    today: i64,
    out: &mut Vec<Check>,
) -> Result<(), String> {
    let pricing = crate::host::pricing().map_err(|(e, _)| e)?;
    let pinned = pinned_retirement_targets(runs, profile);
    for (model, by, fix) in pinned {
        let Some(date) = pricing
            .models
            .get(&model)
            .and_then(|p| p.retirement_date.as_deref())
        else {
            continue;
        };
        out.extend(retirement(&model, date, today, &by, &fix));
    }
    Ok(())
}

// --- declarations (single resolvers) --------------------------------------------------------

fn stack_fix(code: &str) -> &'static str {
    match code {
        "ambiguous_stacks" => "af stack confirm --from-detect --select <profile>[:<root>]",
        "git_unavailable" => "af install",
        _ => "af stack check",
    }
}

fn banner_check(code: &str, text: &str) -> Check {
    let (severity, fix) = match code {
        "W-P2" => (Warning, "af stack confirm --from-detect"),
        "W-P1" => (Info, "af stack confirm --from-detect"),
        _ => (Info, "af stack list"),
    };
    check(
        "stack.banner",
        severity,
        code,
        format!("next start: {code} {text}"),
        fix,
    )
}

/// The stack rows; returns the next start's pins when it would pin.
fn stack_checks(
    layout: &Layout,
    tool: &Path,
    out: &mut Vec<Check>,
) -> Option<crate::start::StackPins> {
    let (report, pins) = match crate::stack_staging::check_at(&layout.leader, &layout.common, tool)
    {
        Ok(r) => r,
        Err((message, 2)) => {
            out.push(check(
                "stack.declaration",
                Warning,
                "declaration",
                format!("the next start would refuse: {message}"),
                "af stack check",
            ));
            return None;
        }
        Err((message, _)) => {
            out.push(failed("stack", &message));
            return None;
        }
    };
    for e in report["errors"].as_array().into_iter().flatten() {
        let code = e["code"].as_str().unwrap_or("declaration");
        out.push(check(
            "stack.declaration",
            Warning,
            code,
            format!(
                "the next start would refuse ({code}): {}",
                e["message"].as_str().unwrap_or("")
            ),
            stack_fix(code),
        ));
    }
    for b in report["warnings"].as_array().into_iter().flatten() {
        out.push(banner_check(
            b["code"].as_str().unwrap_or(""),
            b["text"].as_str().unwrap_or(""),
        ));
    }
    pins
}

/// `stack.apply` (§32.x feat/1b-stack-apply): an `af stack apply` that died
/// in its transaction (warning — rerunning it resumes), a journal that does
/// not read (info — the next apply keeps it aside), and a next-start pin
/// other than the one the last apply reported (info). Reads the journal only.
fn stack_apply_checks(
    layout: &Layout,
    pins: Option<&crate::start::StackPins>,
    out: &mut Vec<Check>,
) {
    let journal = match af_install::fsutil::Root::open(&layout.leader)
        .and_then(|root| af_install::txn::journal(&root, crate::stack_apply::JOURNAL))
    {
        Ok(j) => j,
        Err(e) => {
            out.push(failed("stack.apply", &e.to_string()));
            return;
        }
    };
    if let Some(why) = &journal.corrupt {
        out.push(check(
            "stack.apply",
            Info,
            "journal",
            format!("the stack apply journal does not read ({why}); the next `af stack apply` keeps it aside"),
            "af stack apply",
        ));
        return;
    }
    if let Some(open) = journal.open {
        out.push(check(
            "stack.apply",
            Warning,
            "journal",
            format!(
                "`af stack apply` stopped inside transaction {open} (the declaration files may be part-applied); \
                 running it again resumes and converges"
            ),
            "af stack apply",
        ));
        return;
    }
    let committed = |txn: u64| {
        journal
            .lines
            .iter()
            .any(|l| l["txn"].as_u64() == Some(txn) && l["state"] == "committed")
    };
    let last = journal.lines.iter().rev().find(|l| {
        l["state"] == "intent"
            && l["op"] == "stack.apply"
            && l["txn"].as_u64().is_some_and(committed)
    });
    if let (Some(last), Some(pins)) = (last, pins)
        && let Some(reported) = last["effective_digest"].as_str()
        && reported != pins.effective_digest
    {
        let txn = last["txn"].as_u64().unwrap_or(0);
        out.push(check(
            "stack.apply",
            Info,
            format!("txn {txn}"),
            format!(
                "the next start pins a different stack declaration than the last `af stack apply` (txn {txn}) \
                 reported (a hand edit, new staging or a profile change since)"
            ),
            "af stack list",
        ));
    }
}

/// `gate.gradle_wrapped` (freeze sheet G2): a gate that runs Gradle through
/// another program (`python3 run.py -- ./gradlew test`, `sh -c "gradle
/// test"`) is not a Gradle gate to the verify step — only argv starting with
/// `gradlew`/`gradle` turns on JUnit collection — so it ends `no_tests`.
/// Wrapper syntaxes are not recognised (v1 #473); the gate is named instead.
fn wrapped_gradle_checks(profile: &Value, out: &mut Vec<Check>) {
    let is_gradle = |word: &str| {
        let name = word.rsplit('/').next().unwrap_or(word);
        matches!(name, "gradlew" | "gradle")
    };
    for gate in profile["gates"].as_array().into_iter().flatten() {
        let argv: Vec<String> = gate["command"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| w.as_str().map(str::to_owned))
            .collect();
        let Some(first) = argv.first() else {
            continue;
        };
        let wrapped = !is_gradle(first)
            && argv[1..]
                .iter()
                .flat_map(|a| a.split_whitespace())
                .any(|w| is_gradle(w.trim_matches(|c| c == '"' || c == '\'')));
        if wrapped {
            let id = af_decl::profile::gate_display_id(
                gate["id"].as_str().unwrap_or("?"),
                gate["mode"] == "observe",
            );
            out.push(check(
                "gate.gradle_wrapped",
                Warning,
                id,
                format!(
                    "gate {id} runs Gradle through {first}: JUnit collection only turns on for argv that \
                     starts with gradlew/gradle, so this gate ends no_tests"
                ),
                "start the gate argv with ./gradlew (or gradle)",
            ));
        }
    }
}

fn skill_checks(out: &mut Vec<Check>) -> Option<(String, serde_json::Map<String, Value>)> {
    let (report, placements) = match crate::skill_cmd::check_report(None) {
        Ok(r) => r,
        Err((message, 2)) => {
            out.push(check(
                "skill.declaration",
                Warning,
                "declaration",
                format!("the next start would refuse: {message}"),
                "af skill check",
            ));
            return None;
        }
        Err((message, _)) => {
            out.push(failed("skill", &message));
            return None;
        }
    };
    for (key, id, severity) in [
        ("errors", "skill.declaration", Warning),
        ("warnings", "skill.warning", Info),
    ] {
        for f in report[key].as_array().into_iter().flatten() {
            let code = f["code"].as_str().unwrap_or("");
            out.push(check(
                id,
                severity,
                code,
                format!("next start: {code} {}", f["message"].as_str().unwrap_or("")),
                "af skill check",
            ));
        }
    }
    let composition = report["composition"].as_str()?.to_owned();
    Some((composition, placements))
}

/// Per node, the `(name, sha256)` sequence of non-empty placements.
fn placed_names(
    placements: &serde_json::Map<String, Value>,
) -> BTreeMap<String, Vec<(String, String)>> {
    af_core::sort::btree_map(placements.iter().filter_map(|(node, list)| {
        let names: Vec<(String, String)> = list
            .as_array()?
            .iter()
            .filter_map(|p| Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned())))
            .collect();
        (!names.is_empty()).then(|| (node.clone(), names))
    }))
}

fn run_pin_checks(
    runs: &[(String, Vec<Record>)],
    stacks: Option<&crate::start::StackPins>,
    skills: Option<&(String, serde_json::Map<String, Value>)>,
    out: &mut Vec<Check>,
) {
    for (run, records) in runs {
        let Some(bundle) = records.iter().find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(b),
            _ => None,
        }) else {
            continue;
        };
        if let Some(pins) = stacks
            && bundle.profile.effective_digest != pins.effective_digest
        {
            out.push(check(
                "stack.run_pin",
                Info,
                run.clone(),
                format!(
                    "run {run} pinned a stack declaration the next start would not pin (pins never change: it keeps its own; new runs pin the current one)"
                ),
                format!("af stack list --run {run}"),
            ));
        }
        if let Some((composition, placements)) = skills {
            let key = format!("{}@{}", bundle.graph.id, bundle.graph.version);
            let pinned: serde_json::Map<String, Value> =
                af_core::sort::json_map(bundle.skills_placements.iter().map(|(node, list)| {
                    (
                        node.clone(),
                        Value::Array(list.iter().map(|(n, sha, _, _)| json!([n, sha])).collect()),
                    )
                }));
            if key == *composition && placed_names(&pinned) != placed_names(placements) {
                out.push(check(
                    "skill.run_pin",
                    Info,
                    run.clone(),
                    format!(
                        "run {run} pinned node skills the next start would not pin (pins never change: it keeps its own; new runs pin the current set)"
                    ),
                    format!("af skill list --run {run}"),
                ));
            }
        }
    }
}

fn failed(what: &str, why: &str) -> Check {
    check(
        "doctor.check",
        Warning,
        what,
        format!("the {what} check could not be evaluated: {why}"),
        "af doctor",
    )
}

// --- entry ----------------------------------------------------------------------------------

/// The active runs with a clean ledger, by id.
fn active_runs(layout: &Layout) -> Vec<(String, Vec<Record>)> {
    let mut runs: Vec<(String, Vec<Record>)> =
        crate::runsel::all_quiet(&layout.leader, &layout.common)
            .into_iter()
            .filter(|v| v.active)
            .filter_map(|v| Some((v.run, v.records?)))
            .filter(|(_, records)| !crate::runsel::ended(records))
            .collect();
    af_core::sort::by(&mut runs, &mut |a, b| a.0.cmp(&b.0));
    runs
}

/// Team skill sources (§32.x `feat/1b-skill-sources`): `skill.source` — a
/// pin's materialized copy is absent, unsafe or not the pinned digest (the
/// next start refuses `skills_out_of_sync`); `skill.source_cache` — the
/// pinned commit/archive is not in the skill cache (`sync` fetches it);
/// `skill.source_update` (W-S5) — the source holds something its pin does
/// not: a path source always (local, offline), git and tarball only with
/// `--refresh` (`ls-remote` and an in-memory download: nothing is written).
/// A refresh that cannot reach a source is `doctor.check`.
fn source_checks(layout: &Layout, record: &KitRecord, refresh: bool, out: &mut Vec<Check>) {
    use crate::skill_source as src;
    let decls = match crate::start::declarations_at(&layout.leader, &layout.common) {
        Ok(d) => d,
        // A declaration that does not read is the `skill.declaration` row's.
        Err(_) => return,
    };
    let pins = src::pins(&decls);
    if pins.is_empty() {
        return;
    }
    let tools = src::Tools::of(record, &layout.common);
    let cache = match src::cache_dir(false) {
        Ok(c) => c,
        Err(why) => {
            out.push(failed("skill source cache", &why));
            None
        }
    };
    let sources = src::sources(&decls);
    for pin in &pins {
        let Some(s) = sources.iter().find(|s| s.id == pin.source) else {
            continue;
        };
        let dir = format!("{}/{}", af_install::skill_source::MATERIAL_DIR, pin.name);
        let short = |d: &str| d[..d.len().min(12)].to_owned();
        let problem = match src::copy_state(&layout.leader, pin) {
            ("ok", _) => None,
            ("missing", _) => Some(format!("{dir}/ has not been materialized")),
            ("drift", Some(d)) => Some(format!(
                "{dir}/ holds digest {} but team.yaml pins {}",
                short(&d),
                short(&pin.digest)
            )),
            (_, why) => Some(format!(
                "{dir}/ is not a safe copy ({})",
                why.unwrap_or_default()
            )),
        };
        if let Some(problem) = problem {
            out.push(check(
                "skill.source",
                Warning,
                pin.name.clone(),
                format!(
                    "skill {:?} (team source {:?}): {problem} — skills out of sync: the next start refuses",
                    pin.name, pin.source
                ),
                "af skill sync",
            ));
        }
        if !src::cached(&tools, cache.as_deref(), s, pin) {
            out.push(check(
                "skill.source_cache",
                Info,
                pin.name.clone(),
                format!(
                    "skill {:?}: the pinned {} is not in the skill cache — `af skill sync` fetches it from {}",
                    pin.name,
                    if s.kind == "git" { "commit" } else { "archive" },
                    s.url
                ),
                "af skill sync",
            ));
        }
    }
    let findings = if refresh {
        src::refresh_findings(&tools, None, &layout.leader, &decls, false)
    } else {
        sources
            .iter()
            .filter(|s| s.kind == "path")
            .flat_map(|s| {
                let mine: Vec<&src::Pin> = pins.iter().filter(|p| p.source == s.id).collect();
                src::path_drift(&layout.leader, s, &mine)
            })
            .collect()
    };
    for f in findings {
        if f.code == "fetch" {
            out.push(failed("skill source refresh", &f.message));
        } else {
            out.push(check(
                "skill.source_update",
                Info,
                "W-S5",
                f.message,
                "af skill update --all",
            ));
        }
    }
}

fn pending_run_cleanup_entries(leader: &Path, common: &Path) -> Vec<Value> {
    let mut entries = crate::board::pending_run_cleanups_ro(leader, common);
    if !entries
        .iter()
        .any(|entry| entry["pending"][0].as_str() == Some("runs_dir"))
    {
        entries.extend(crate::scope::pending_cleanup_entries(leader, common));
    }
    entries
}

pub fn doctor_all() -> Outcome {
    let env = af_install::state_root::Env::unpinned_from_process();
    let (sr, source) = af_install::state_root::state_root_and_source(&env)
        .map_err(|e| (format!("state root: {e}"), 78))?;
    let projects = crate::registry::active_projects(&sr)?;

    let self_info = crate::control::self_info_json();
    let machine_sha =
        crate::registry::machine_sha(self_info["sha256"].as_str().unwrap_or_default());
    struct DoctorAllProjectRow {
        id: String,
        common: Option<PathBuf>,
        path: String,
        pending: Vec<Value>,
        pinned_str: Option<String>,
        mismatch: bool,
        kit: Value,
    }
    let mut project_rows: Vec<DoctorAllProjectRow> = Vec::new();
    for (id, registration) in crate::registry::resolve_registrations(&sr, &projects) {
        let proj = &projects[&id];
        let (common_opt, pending, pinned_str, mismatch, kit) =
            match proj.registration_for_display(registration) {
                Ok(Some(common)) => {
                    let leader =
                        af_install::target::leader_of(&common).unwrap_or_else(|| common.clone());
                    let mut p_entries = Vec::new();
                    match crate::control::pending_request_cleanups(&common) {
                        Ok(items) => p_entries.extend(items),
                        Err(e) => {
                            let msg =
                                format!("repository control ledger is corrupt or unreadable: {e}");
                            p_entries.push(json!({"pending": ["control_ledger"], "error": msg}));
                        }
                    }
                    p_entries.extend(pending_run_cleanup_entries(&leader, &common));

                    let pin_info = match crate::registry::read_project_json(&common) {
                        Ok(Some(p)) => {
                            let active_canon = fs::canonicalize(&sr).unwrap_or(sr.clone());
                            let pinned_canon =
                                fs::canonicalize(&p.state_root).unwrap_or(p.state_root.clone());
                            (
                                Some(p.state_root.display().to_string()),
                                active_canon != pinned_canon,
                            )
                        }
                        Ok(None) => (None, false),
                        Err((error, _)) => {
                            p_entries.push(json!({"pending": ["project_pin"], "error": error}));
                            (None, false)
                        }
                    };
                    let kit = match crate::registry::doctor_kit(&common, &leader, &machine_sha) {
                        Ok(kit) => kit,
                        Err((error, _)) => {
                            p_entries.push(json!({"pending": ["kit"], "error": error}));
                            json!({
                                "version": Value::Null,
                                "digest": Value::Null,
                                "capabilities": [],
                                "differs_from_machine": true,
                                "upgradable": false,
                            })
                        }
                    };
                    (Some(common), p_entries, pin_info.0, pin_info.1, kit)
                }
                Ok(None) => continue,
                Err((error, _)) => (
                    None,
                    vec![json!({
                        "pending": ["git_common_dir"],
                        "error": error,
                    })],
                    None,
                    false,
                    json!({
                        "version": Value::Null,
                        "digest": Value::Null,
                        "capabilities": [],
                        "differs_from_machine": true,
                        "upgradable": false,
                    }),
                ),
            };
        project_rows.push(DoctorAllProjectRow {
            id: proj.id.clone(),
            common: common_opt,
            path: crate::registry::display_registry_path(&proj.path).to_owned(),
            pending,
            pinned_str,
            mismatch,
            kit,
        });
    }
    let project_keys: Vec<(String, Option<PathBuf>)> = project_rows
        .iter()
        .map(|row| (row.id.clone(), row.common.clone()))
        .collect();
    let (per_project_roles, global_pending) =
        crate::roles::pending_role_cleanup_for_doctor_all(&sr, &project_keys);
    let mut projects_json = Vec::with_capacity(project_rows.len());
    for (mut row, role_pending) in project_rows.into_iter().zip(per_project_roles) {
        row.pending.extend(role_pending);
        projects_json.push(json!({
            "id": row.id,
            "path": row.path,
            "project": {"id": row.id, "registered": true},
            "pending_cleanup": row.pending,
            "kit": row.kit,
            "state_root": {
                "resolved": sr.display().to_string(),
                "source": source,
                "pinned": row.pinned_str,
                "mismatch": row.mismatch,
            }
        }));
    }
    let body = json!({
        "self": self_info,
        "projects": projects_json,
        "pending_cleanup": global_pending,
        "global": crate::global_hold::doctor_global_json(&sr),
    });
    Ok((crate::line(&body), 0))
}

pub fn run(refresh: bool) -> Outcome {
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd)
        .map_err(|_| ("doctor: not inside a git repository".to_owned(), 2))?;
    let leader = af_install::target::leader_of(&common).ok_or_else(|| {
        (
            "doctor: the repository has no leader checkout (a bare or separate git dir)".to_owned(),
            2,
        )
    })?;
    let layout = Layout::new(&leader, &common);
    let record = match af_install::kitjson::read(&layout) {
        Installed::Present(record) => Some(record),
        Installed::Missing => None,
        Installed::Damaged(why) => {
            return Err((
                format!(
                    "doctor: the installation could not be verified: {why} (repair with `af install --recover`)"
                ),
                2,
            ));
        }
    };
    let c = crate::conformance::embedded().map_err(|e| (format!("doctor: {e}"), 1))?;
    let registered = record.as_ref().map(registered_hosts).unwrap_or_default();
    let mut checks = Vec::new();
    let mut hosts = Vec::new();
    for host in af_host::KNOWN_HOSTS {
        let (view, found) =
            crate::conformance::host_view(&c, host, registered.iter().any(|h| h == host.name()));
        hosts.push(view);
        checks.extend(found.into_iter().map(|(id, subject, message)| Check {
            id,
            severity: Warning,
            subject,
            message,
            fix: None,
        }));
    }
    residue_checks(&leader, &mut checks);
    let (state_root_json, project_json) =
        project_registration_checks(&leader, &common, &mut checks);
    let Some(record) = record else {
        checks.push(check(
            "kit.installed",
            Warning,
            "kit",
            "agent-flow is not installed in this repository (`af install`)",
            "af install",
        ));
        let pending_cleanup = match crate::control::pending_request_cleanups(&common) {
            Ok(items) => items,
            Err(e) => {
                let msg = format!("repository control ledger is corrupt or unreadable: {e}");
                checks.push(check(
                    "control.ledger",
                    Warning,
                    "control.jsonl",
                    msg.clone(),
                    "inspect <common>/agent-flow/control.jsonl",
                ));
                vec![json!({"pending": ["control_ledger"], "error": msg})]
            }
        };
        let gate_openers = collect_gate_openers(&common, &mut checks);
        let (mut body, code) = body(false, hosts, checks);
        attach_scope_fields(
            &mut body,
            &layout,
            &cwd,
            pending_cleanup,
            gate_openers,
            (state_root_json, project_json),
        )?;
        return Ok((line(&body), code));
    };
    kit_checks(&layout, &record, &mut checks);
    host_checks(&layout, &record, &mut checks);
    toolchain_checks(&record, &mut checks);
    let backend = crate::review::backend();
    sandbox_checks(backend, &mut checks);
    systemd_oomd_checks_from(crate::scope::probe_systemd_oomd().as_ref(), &mut checks);
    if let Some(sr_str) = state_root_json.get("resolved").and_then(Value::as_str) {
        for entry in crate::global_hold::unregistered_live_scopes(Path::new(sr_str)) {
            if let (Some(run_id), Some(scope_dir)) = (
                entry.get("run").and_then(Value::as_str),
                entry.get("scope").and_then(Value::as_str),
            ) {
                checks.push(check(
                    "scope.unregistered_live_scopes",
                    Warning,
                    run_id,
                    format!(
                        "unregistered repository has a live scope ({scope_dir}) outside global hold coverage"
                    ),
                    "af project add or af reconcile --all",
                ));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let dev_dir = detect_macos_developer_dir();
        macos_verify_limit_checks(
            backend,
            &record.value,
            af_sandbox::network::probe().is_ok(),
            dev_dir.as_deref(),
            &mut checks,
        );
    }
    let runs = active_runs(&layout);
    let pins = record
        .toolchain_path("git")
        .and_then(|tool| stack_checks(&layout, &tool, &mut checks));
    stack_apply_checks(&layout, pins.as_ref(), &mut checks);
    if let Some(pins) = &pins {
        for pinned in &pins.pinned {
            wrapped_gradle_checks(pinned.profile(), &mut checks);
        }
    }
    let profile = pins
        .as_ref()
        .and_then(|p| p.pinned.first())
        .map(|p| p.profile().clone());
    if let Some(profile) = &profile {
        reviewer_checks(&record, profile, backend, &mut checks);
    }
    let skills = skill_checks(&mut checks);
    source_checks(&layout, &record, refresh, &mut checks);
    run_pin_checks(&runs, pins.as_ref(), skills.as_ref(), &mut checks);
    if let Err(why) = pricing_checks(&runs, profile.as_ref(), today(), &mut checks) {
        checks.push(failed("pricing", &why));
    }
    let pending_cleanup = match crate::control::pending_request_cleanups(&common) {
        Ok(items) => items,
        Err(e) => {
            let msg = format!("repository control ledger is corrupt or unreadable: {e}");
            checks.push(check(
                "control.ledger",
                Warning,
                "control.jsonl",
                msg.clone(),
                "inspect <common>/agent-flow/control.jsonl",
            ));
            vec![json!({"pending": ["control_ledger"], "error": msg})]
        }
    };
    let gate_openers = collect_gate_openers(&common, &mut checks);
    let (mut body, code) = body(true, hosts, checks);
    attach_scope_fields(
        &mut body,
        &layout,
        &cwd,
        pending_cleanup,
        gate_openers,
        (state_root_json, project_json),
    )?;
    Ok((line(&body), code))
}

#[cfg(target_os = "macos")]
fn collect_gate_openers(common: &Path, checks: &mut Vec<Check>) -> Vec<Value> {
    let mut out = Vec::new();
    let runs_dir = common.join("agent-flow").join("runs");
    let Ok(entries) = std::fs::read_dir(&runs_dir) else {
        return out;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    af_core::sort::ord(&mut names);
    let gates: Vec<_> = names
        .iter()
        .map(|run| runs_dir.join(run).join("commit.gate"))
        .collect();
    let Ok(mut openers) = af_sandbox::groups::find_gate_openers(&gates) else {
        return out;
    };
    for (run_id, gate_path) in names.into_iter().zip(gates) {
        if let Some(pids) = openers.remove(&gate_path) {
            let pids_str = pids
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            checks.push(check(
                "scope.gate_openers",
                Warning,
                &run_id,
                format!("commit.gate is held open by process(es): {pids_str}"),
                format!("inspect or stop holding process(es) ({pids_str}), then re-run `af abort --run {run_id}`"),
            ));
            out.push(json!({
                "run": run_id,
                "gate": gate_path.display().to_string(),
                "pids": pids,
            }));
        }
    }
    out
}

#[cfg(not(target_os = "macos"))]
fn collect_gate_openers(_common: &Path, _checks: &mut Vec<Check>) -> Vec<Value> {
    Vec::new()
}

fn systemd_oomd_checks_from(
    assessment: Option<&crate::scope::SystemdOomdAssessment>,
    out: &mut Vec<Check>,
) {
    let Some(assessment) = assessment else {
        return;
    };
    if let Some(message) = assessment.warning_message() {
        out.push(check(
            "scope.systemd_oomd_drift",
            Warning,
            "systemd-oomd",
            message,
            "align ManagedOOMMemoryPressure across user@.service and ~/.config/systemd/user/-.slice.d/ (or set ManagedOOMMemoryPressure=auto) and re-run `af scope init --delegate`",
        ));
    }
}

fn project_registration_checks(
    leader: &Path,
    common: &Path,
    checks: &mut Vec<Check>,
) -> (Value, Value) {
    let env = af_install::state_root::Env::unpinned_from_process();
    let (active_sr, source) = af_install::state_root::state_root_and_source(&env)
        .unwrap_or_else(|_| (PathBuf::new(), "unknown"));
    project_registration_checks_with_active(leader, common, &active_sr, source, checks)
}

fn doctor_state_root_and_project(leader: &Path, common: &Path) -> (Value, Value) {
    let mut ignored = Vec::new();
    project_registration_checks(leader, common, &mut ignored)
}

fn project_registration_checks_with_active(
    leader: &Path,
    common: &Path,
    active_sr: &Path,
    source: &str,
    checks: &mut Vec<Check>,
) -> (Value, Value) {
    let proj_id = match crate::registry::project_id(common) {
        Ok(id) => id,
        Err(e) => {
            checks.push(check(
                "project.id",
                Warning,
                "project",
                format!("cannot resolve project id: {e}"),
                "af project add --rebind",
            ));
            String::new()
        }
    };
    let (pj, pin_error) = match crate::registry::read_project_json(common) {
        Ok(pj) => (pj, None),
        Err((msg, _)) => {
            checks.push(check(
                "project.pin",
                Warning,
                "project.json",
                msg.clone(),
                "inspect <common>/agent-flow/project.json or run `af project add --rebind`",
            ));
            (None, Some(msg))
        }
    };
    let (pinned_sr, mismatch) = if let Some(ref p) = pj {
        let active_canon = fs::canonicalize(active_sr).unwrap_or_else(|_| active_sr.to_path_buf());
        let pinned_canon = fs::canonicalize(&p.state_root).unwrap_or(p.state_root.clone());
        (
            Some(p.state_root.display().to_string()),
            active_canon != pinned_canon,
        )
    } else {
        (None, false)
    };
    let (registered_val, reg_error) = if let Some(err) = pin_error {
        (Value::Null, Some(err))
    } else if proj_id.is_empty() {
        (Value::Null, Some("missing project id".to_owned()))
    } else {
        match crate::registry::pin_registered(leader, &proj_id, pj.as_ref()) {
            Ok(registered) => (json!(registered), None),
            Err((msg, _)) => {
                checks.push(check(
                    "global.control.ledger",
                    Warning,
                    "control.jsonl",
                    msg.clone(),
                    "inspect <state_root>/control.jsonl",
                ));
                (Value::Null, Some(msg))
            }
        }
    };
    let state_root_json = json!({
        "resolved": active_sr.display().to_string(),
        "source": source,
        "pinned": pinned_sr,
        "mismatch": mismatch,
    });
    let mut project_json = json!({
        "id": proj_id,
        "registered": registered_val,
    });
    if let Some(err) = reg_error {
        project_json["error"] = json!(err);
    }
    (state_root_json, project_json)
}

fn attach_scope_fields(
    body: &mut Value,
    layout: &Layout,
    cwd: &Path,
    mut req_pending: Vec<Value>,
    gate_openers: Vec<Value>,
    (state_root_json, project_json): (Value, Value),
) -> Result<(), (String, u8)> {
    let leader = &layout.leader;
    let common = &layout.common;
    let scope = crate::scope::doctor_scope_json(leader, common, cwd);
    let self_info = crate::scope::doctor_self_json();
    let machine_sha =
        crate::registry::machine_sha(self_info["sha256"].as_str().unwrap_or_default());
    let kit = crate::registry::doctor_kit(common, leader, &machine_sha)?;
    // Union board & scope pending entries per run ID so neither hides the other (#158 M10).
    type PendingByRun = (String, (Vec<String>, Vec<String>));
    let mut by_run: Vec<PendingByRun> = Vec::new();
    let mut other_entries = Vec::new();
    for entry in pending_run_cleanup_entries(leader, common)
        .into_iter()
        .chain(crate::roles::pending_role_cleanup_entries())
    {
        if let Some(rid) = entry["run"].as_str() {
            let (p_set, r_set) = if let Some((_, pair)) = by_run.iter_mut().find(|(k, _)| k == rid)
            {
                pair
            } else {
                by_run.push((rid.to_owned(), (Vec::new(), Vec::new())));
                &mut by_run.last_mut().expect("just pushed").1
            };
            if let Some(arr) = entry["pending"].as_array() {
                for item in arr.iter().filter_map(Value::as_str) {
                    if !p_set.iter().any(|x| x == item) {
                        p_set.push(item.to_owned());
                    }
                }
            }
            if let Some(arr) = entry["recovery"].as_array() {
                for item in arr.iter().filter_map(Value::as_str) {
                    if item != "next_af_call" && !r_set.iter().any(|x| x == item) {
                        r_set.push(item.to_owned());
                    }
                }
            }
        } else {
            other_entries.push(entry);
        }
    }
    af_core::sort::by(&mut by_run, &mut |a, b| a.0.cmp(&b.0));
    for (rid, (mut p_set, mut r_set)) in by_run {
        af_core::sort::ord(&mut p_set);
        af_core::sort::ord(&mut r_set);
        req_pending.push(json!({
            "run": rid,
            "pending": p_set,
            "recovery": r_set,
        }));
    }
    req_pending.extend(other_entries);
    let pending = Value::Array(req_pending);
    let recovery = json!({"timer": crate::control::systemd_user_timer_available()});
    let limits = json!([
        "no_outside_call",
        "run_without_scope_template",
        "grade_c_d",
        "managed_task",
    ]);
    if let Some(doc) = body
        .as_object_mut()
        .and_then(|obj| obj.get_mut("doctor"))
        .and_then(Value::as_object_mut)
    {
        doc.insert("scope".to_owned(), scope);
        doc.insert("recovery".to_owned(), recovery);
        doc.insert("self".to_owned(), self_info);
        doc.insert("kit".to_owned(), kit);
        doc.insert("limits".to_owned(), limits);
        doc.insert("pending_cleanup".to_owned(), pending);
        #[cfg(target_os = "macos")]
        doc.insert("gate_openers".to_owned(), Value::Array(gate_openers));
        #[cfg(not(target_os = "macos"))]
        let _ = gate_openers;
        doc.insert("state_root".to_owned(), state_root_json);
        doc.insert("project".to_owned(), project_json);
    }
    Ok(())
}

// --- v1 residue (§32.x feat/1b-uninstall-v1) ------------------------------------------------

/// `v1.residue`: what `af_install::v1::scan` reads (read only). A
/// registration entry is a warning — `af install` refuses while it is there;
/// file residue and an uninspectable file are info (install does not refuse).
fn residue_checks(leader: &Path, out: &mut Vec<Check>) {
    let scan = af_install::v1::scan(leader);
    for entry in &scan.entries {
        let (message, fix) = if entry.exact {
            (
                format!("v1 hook registration left behind: {}", entry.line()),
                "af install --remove-v1-registrations".to_owned(),
            )
        } else {
            (
                format!(
                    "v1-looking hook registration (not an exact v1 entry of this checkout): {}",
                    entry.line()
                ),
                format!("remove the entry from {} yourself", entry.file),
            )
        };
        out.push(check("v1.residue", Warning, entry.file, message, fix));
    }
    for (path, why) in &scan.files {
        out.push(check(
            "v1.residue",
            Info,
            path.as_str(),
            format!("v1 residue: {path} ({why})"),
            format!("remove {path} yourself once v1 is gone"),
        ));
    }
    for (file, why) in &scan.uninspectable {
        out.push(check(
            "v1.residue",
            Info,
            file.as_str(),
            format!("{file} cannot be inspected for v1 residue ({why})"),
            format!("make {file} a regular JSON file"),
        ));
    }
}

fn line(value: &Value) -> String {
    format!("{}\n", serde_json::to_string(value).expect("serialises"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_gradle_check_redacts_observe_gate_id() {
        let id = "token=k30-synthetic-doctor";
        let mut checks = Vec::new();
        wrapped_gradle_checks(
            &json!({"gates": [{"id": id, "mode": "observe", "command": ["sh", "-c", "./gradlew test"]}]}),
            &mut checks,
        );
        let [check] = checks.as_slice() else {
            panic!("expected one wrapped Gradle check");
        };
        assert_eq!(check.subject, "<redacted:secret_shaped>");
        assert!(check.message.contains(&check.subject));
        assert!(!check.message.contains(id));
    }

    #[test]
    fn the_retirement_window_is_thirty_days_and_inclusive() {
        let today = af_host::usage::civil_days("2026-10-29").unwrap();
        let at = |date: &str| retirement("m", date, today, "worker of run r", "fix");
        assert!(
            at("2026-11-29").is_none(),
            "31 days ahead is outside the window"
        );
        let edge = at("2026-11-28").expect("30 days ahead warns");
        assert_eq!(
            edge.message,
            "model m (worker of run r) retires on 2026-11-28 (in 30 days)"
        );
        assert_eq!(
            (edge.id, edge.severity, edge.subject.as_str()),
            ("pricing.retirement", Warning, "m")
        );
        assert!(at("2026-10-30").unwrap().message.ends_with("(in 1 days)"));
        assert_eq!(
            at("2026-10-29").unwrap().message,
            "model m (worker of run r) retired on 2026-10-29"
        );
        assert!(at("2025-01-01").unwrap().message.contains("retired on"));
        assert!(at("not-a-date").is_none());
    }

    #[test]
    fn pricing_checks_skips_legacy_reviewer_provider_pin_and_keeps_worker_fix() {
        let run = "0194b8c0-1234-7000-8000-000000000001";
        let genesis = af_core::ledger::seal_genesis(
            run,
            json!({
                "schema": 1,
                "run": run,
                "ts": "2026-01-01T00:00:00Z",
                "actor": {"kind": "human"},
                "type": "run.created",
                "payload": {
                    "kit_version": "2.0.0-alpha.0",
                    "render_format": "1",
                    "pricing_digest": "0".repeat(64),
                    "prompt_protocol_digest": "0".repeat(64),
                    "providers": [
                        {"role": "worker", "model": "claude-sonnet-5-5"},
                        {"role": "reviewer", "model": "claude-opus-5-5"}
                    ],
                    "host_compat": {"host": "claude", "registered": false, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": "0".repeat(40),
                    "cost": {"coverage": "controller_spawned_only"}
                }
            })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        let records = af_core::read(&genesis, run).ledger.records;
        let profile = json!({
            "execution": {
                "reviewers": [
                    {"candidates": [{"provider": "claude", "model": "claude-opus-5-5"}]}
                ]
            }
        });
        let targets = pinned_retirement_targets(&[(run.to_owned(), records)], Some(&profile));
        assert_eq!(
            targets,
            vec![
                (
                    "claude-sonnet-5-5".to_owned(),
                    format!("worker of run {run}"),
                    format!("af abort --run {run}, then af start --model worker=<another model>"),
                ),
                (
                    "claude-opus-5-5".to_owned(),
                    "a reviewer candidate of the next start".to_owned(),
                    "af stack check".to_owned(),
                ),
            ]
        );
    }

    #[test]
    fn rows_are_sorted_deduplicated_and_rc_follows_warnings() {
        let rows = vec![
            check("toolchain.pin", Info, "git", "b", "af install"),
            check("kit.asset", Info, "z", "m", "af install --force-managed"),
            check("kit.asset", Info, "a", "m", "af install --force-managed"),
            check("kit.asset", Info, "a", "m", "af install --force-managed"),
        ];
        let (body, code) = body(true, vec![], rows.clone());
        assert_eq!(code, 0);
        let ids: Vec<(&str, &str)> = body["doctor"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["id"].as_str().unwrap(), c["subject"].as_str().unwrap()))
            .collect();
        assert_eq!(
            ids,
            [
                ("kit.asset", "a"),
                ("kit.asset", "z"),
                ("toolchain.pin", "git")
            ]
        );
        assert_eq!(body["doctor"]["summary"], json!({"warning": 0, "info": 3}));
        let mut warned = rows;
        warned.push(check(
            "kit.binary",
            Warning,
            "kit",
            "w",
            "af install --replace-managed-binary",
        ));
        let (body, code) = super::body(true, vec![], warned);
        assert_eq!(code, 1);
        assert_eq!(body["doctor"]["warnings"], json!(["w"]));
    }

    #[test]
    fn only_the_disagreement_banner_is_a_warning() {
        assert_eq!(banner_check("W-P2", "t").severity, Warning);
        for code in ["W-P1", "W-P3", "W-P5", "W-STAGED"] {
            assert_eq!(banner_check(code, "t").severity, Info, "{code}");
        }
        assert_eq!(
            stack_fix("ambiguous_stacks"),
            "af stack confirm --from-detect --select <profile>[:<root>]"
        );
        assert_eq!(stack_fix("multi_stack"), "af stack check");
    }

    #[test]
    fn project_registration_checks_reflect_ledger_and_errors() {
        let base_raw = std::env::temp_dir().join(format!("af-doc-reg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base_raw);
        fs::create_dir_all(base_raw.join("repo/.git/objects")).unwrap();
        fs::write(base_raw.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir_all(base_raw.join("s1")).unwrap();
        let base = fs::canonicalize(&base_raw).unwrap();
        let leader = base.join("repo");
        let common = leader.join(".git");
        let s1 = base.join("s1");
        let id = crate::registry::project_id(&common).unwrap();

        let seal = |mut rec: Value| -> Value {
            let h = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&rec));
            rec["hash"] = json!(h);
            rec
        };
        let genesis = seal(json!({
            "seq": 1,
            "ts": "2026-11-23T00:00:00Z",
            "type": "control.created",
            "prev_hash": "0".repeat(64),
            "payload": {"schema": 1, "scope": "global"}
        }));
        let added = seal(json!({
            "seq": 2,
            "ts": "2026-11-23T00:00:01Z",
            "type": "project.added",
            "prev_hash": genesis["hash"],
            "payload": {"id": id, "path": leader, "by": "ci"}
        }));
        let removed = seal(json!({
            "seq": 3,
            "ts": "2026-11-23T00:00:02Z",
            "type": "project.removed",
            "prev_hash": added["hash"],
            "payload": {"id": id, "path": leader, "by": "ci"}
        }));

        fs::create_dir_all(common.join("agent-flow")).unwrap();
        fs::write(
            common.join("agent-flow/project.json"),
            json!({"schema": 1, "id": id, "state_root": s1}).to_string(),
        )
        .unwrap();
        fs::write(s1.join("control.jsonl"), format!("{genesis}\n{added}\n")).unwrap();

        let mut checks = Vec::new();
        let (_, proj_active) =
            project_registration_checks_with_active(&leader, &common, &s1, "env", &mut checks);
        assert_eq!(proj_active["registered"], true);
        assert!(checks.is_empty(), "{checks:?}");

        fs::write(
            s1.join("control.jsonl"),
            format!("{genesis}\n{added}\n{removed}\n"),
        )
        .unwrap();
        let mut checks = Vec::new();
        let (_, proj_removed) =
            project_registration_checks_with_active(&leader, &common, &s1, "env", &mut checks);
        assert_eq!(proj_removed["registered"], false);
        assert!(checks.is_empty(), "{checks:?}");

        fs::write(s1.join("control.jsonl"), "{corrupt").unwrap();
        let mut checks = Vec::new();
        let (_, proj_corrupt_ledger) =
            project_registration_checks_with_active(&leader, &common, &s1, "env", &mut checks);
        assert!(proj_corrupt_ledger["registered"].is_null());
        assert!(proj_corrupt_ledger["error"].is_string());
        assert!(
            checks
                .iter()
                .any(|c| c.id == "global.control.ledger" && c.severity == Warning)
        );

        fs::write(common.join("agent-flow/project.json"), "{corrupt").unwrap();
        let mut checks = Vec::new();
        let (_, proj_corrupt_pin) =
            project_registration_checks_with_active(&leader, &common, &s1, "env", &mut checks);
        assert!(proj_corrupt_pin["registered"].is_null());
        assert!(proj_corrupt_pin["error"].is_string());
        assert!(
            checks
                .iter()
                .any(|c| c.id == "project.pin" && c.severity == Warning)
        );

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn every_registering_host_has_the_one_verifier() {
        for host in ["claude", "codex", "omp", "pi", "agy"] {
            assert!(verifier(host).is_some(), "{host}");
        }
        for host in ["generic", "other"] {
            assert!(verifier(host).is_none(), "{host}");
        }
    }

    #[test]
    fn macos_verify_limit_checks_reports_network_scope_and_xcode_shims() {
        let base = std::env::temp_dir().join(format!("af-doc-macos-shim-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let py_rev = base.join("claude");
        fs::write(&py_rev, "#!/usr/bin/python3 -I\nprint('ok')\n").unwrap();
        let clt_rev = base.join("codex");
        fs::write(
            &clt_rev,
            "#!/Library/Developer/CommandLineTools/usr/bin/python3\nprint('ok')\n",
        )
        .unwrap();

        let xcode = Path::new("/Applications/Xcode.app/Contents/Developer");
        let kit_shims = json!({
            "toolchain": {
                "git": {"path": "/usr/bin/git"},
                "python": {"path": "/usr/bin/python3"},
            },
            "providers": {
                "claude": {"path": py_rev},
                "codex": {"path": clt_rev},
            }
        });
        let mut checks = Vec::new();
        macos_verify_limit_checks(
            af_sandbox::Backend::Seatbelt,
            kit_shims.as_object().unwrap(),
            false,
            Some(xcode),
            &mut checks,
        );
        assert!(checks.iter().any(|c| {
            c.id == "sandbox.verify_network" && c.severity == Info && c.subject == "verify_network"
        }));
        assert!(checks.iter().any(|c| {
            c.id == "sandbox.managed_worker" && c.severity == Info && c.subject == "managed_worker"
        }));
        let shim_subjects: Vec<(&str, Severity)> = checks
            .iter()
            .filter(|c| c.id == "sandbox.macos_xcode_shim")
            .map(|c| (c.subject.as_str(), c.severity))
            .collect();
        assert!(
            shim_subjects.contains(&("git", Warning)),
            "{shim_subjects:?}"
        );
        assert!(
            shim_subjects.contains(&("python", Warning)),
            "{shim_subjects:?}"
        );
        assert!(
            shim_subjects.contains(&("claude", Warning)),
            "{shim_subjects:?}"
        );
        assert!(
            !shim_subjects.iter().any(|(s, _)| *s == "codex"),
            "{shim_subjects:?}"
        );

        let kit_clt = json!({
            "toolchain": {
                "git": {"path": "/Library/Developer/CommandLineTools/usr/bin/git"},
                "python": {"path": "/Library/Developer/CommandLineTools/usr/bin/python3"},
            },
            "providers": {
                "codex": {"path": clt_rev},
            }
        });
        let mut checks_clt = Vec::new();
        macos_verify_limit_checks(
            af_sandbox::Backend::Seatbelt,
            kit_clt.as_object().unwrap(),
            false,
            Some(xcode),
            &mut checks_clt,
        );
        let note: Vec<&Check> = checks_clt
            .iter()
            .filter(|c| c.id == "sandbox.macos_xcode_shim")
            .collect();
        assert_eq!(note.len(), 1);
        assert_eq!(note[0].subject, "xcode-select");
        assert_eq!(note[0].severity, Info);

        let mut checks_clt_dev = Vec::new();
        macos_verify_limit_checks(
            af_sandbox::Backend::Seatbelt,
            kit_shims.as_object().unwrap(),
            false,
            Some(Path::new("/Library/Developer/CommandLineTools")),
            &mut checks_clt_dev,
        );
        assert!(
            !checks_clt_dev
                .iter()
                .any(|c| c.id == "sandbox.macos_xcode_shim")
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn macos_verify_limit_checks_reports_sibling_dylib_rpath_and_skips_when_backend_absent() {
        let base = std::env::temp_dir().join(format!("af-doc-macos-rpath-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("bin")).unwrap();
        fs::create_dir_all(base.join("lib")).unwrap();
        let py = base.join("bin/python3");
        fs::write(&py, "#!/bin/sh\n").unwrap();
        fs::write(base.join("lib/libpython3.14.dylib"), b"stub").unwrap();

        let kit = json!({
            "toolchain": {
                "python": {"path": py},
            },
            "providers": {}
        });
        let mut checks = Vec::new();
        macos_verify_limit_checks(
            af_sandbox::Backend::Seatbelt,
            kit.as_object().unwrap(),
            false,
            Some(Path::new("/Library/Developer/CommandLineTools")),
            &mut checks,
        );
        assert!(checks.iter().any(|c| {
            c.id == "sandbox.macos_toolchain_rpath"
                && c.severity == Warning
                && c.subject == "python"
                && c.message.contains("@rpath")
        }));

        let mut absent = Vec::new();
        macos_verify_limit_checks(
            af_sandbox::Backend::Unavailable { abi: None },
            kit.as_object().unwrap(),
            false,
            Some(Path::new("/Applications/Xcode.app/Contents/Developer")),
            &mut absent,
        );
        assert!(absent.is_empty(), "{absent:?}");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn systemd_oomd_checks_from_reports_drift_and_oom_group_risk() {
        let drifted = crate::scope::SystemdOomdAssessment {
            user_service_policy: Some("kill".to_owned()),
            root_slice_policy: Some("auto".to_owned()),
            user_service_oom_group: Some(false),
            drift: true,
            oom_group_risk: false,
        };
        let mut checks = Vec::new();
        systemd_oomd_checks_from(Some(&drifted), &mut checks);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].id, "scope.systemd_oomd_drift");
        assert_eq!(checks[0].severity, Warning);
        assert_eq!(checks[0].subject, "systemd-oomd");
        assert!(checks[0].message.contains("systemd#43174"));
        assert!(
            checks[0]
                .fix
                .as_deref()
                .unwrap()
                .contains("af scope init --delegate")
        );

        let group_risk = crate::scope::SystemdOomdAssessment {
            user_service_policy: Some("auto".to_owned()),
            root_slice_policy: Some("auto".to_owned()),
            user_service_oom_group: Some(true),
            drift: false,
            oom_group_risk: true,
        };
        let mut group_checks = Vec::new();
        systemd_oomd_checks_from(Some(&group_risk), &mut group_checks);
        assert_eq!(group_checks.len(), 1);
        assert_eq!(group_checks[0].id, "scope.systemd_oomd_drift");
        assert!(group_checks[0].message.contains("memory.oom.group=1"));

        let clean = crate::scope::SystemdOomdAssessment {
            user_service_policy: Some("auto".to_owned()),
            root_slice_policy: Some("auto".to_owned()),
            user_service_oom_group: Some(false),
            drift: false,
            oom_group_risk: false,
        };
        let mut none_checks = Vec::new();
        systemd_oomd_checks_from(Some(&clean), &mut none_checks);
        systemd_oomd_checks_from(None, &mut none_checks);
        assert!(none_checks.is_empty());
    }
}
