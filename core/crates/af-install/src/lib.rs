//! Project installation (packaging r1 §4–§5) and the embedded kit assets
//! (packaging r1 §6.3–§6.4).
//!
//! The whole `assets/` tree of the source repository is embedded in the
//! binary; nothing outside it is. `install` is the transaction of §5.1;
//! `launcher` judges and verifies the installed binary for the origin
//! relay (§4.2); `status` is the read-only report that also runs from the
//! origin when the installation is missing or damaged.
#![forbid(unsafe_code)]

pub mod active;
pub mod agy;
pub mod claude;
pub mod exclude;
pub mod extension;
pub mod frontmatter;
pub mod fsutil;
pub mod gc;
pub mod inflate;
pub mod install;
pub mod kitjson;
pub mod launcher;
pub mod records;
pub mod repoid;
pub mod skill_export;
pub mod skill_release;
pub mod skill_source;
pub mod skills;
pub mod state_root;
pub mod status;
pub mod target;
pub mod toolchain;
pub mod txn;
pub mod uninstall;
pub mod user_skills;
pub mod v1;

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use kitjson::{Installed, KitRecord, Layout};

/// The path naming this process's executable (§32.x feat/1b-darwin-port):
/// on Linux the `/proc/self/exe` magic link, which reads the running inode
/// even if its name was replaced; elsewhere the canonical
/// `std::env::current_exe()` — a name, so a replacement after `exec` is not
/// seen (the recorded TOCTOU window of the port).
pub fn self_exe() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        Ok(std::path::PathBuf::from("/proc/self/exe"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::fs::canonicalize(std::env::current_exe()?)
    }
}

/// The resolved file path of this process's executable.
pub fn self_exe_resolved() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link("/proc/self/exe")
    }
    #[cfg(not(target_os = "linux"))]
    {
        self_exe()
    }
}

/// The installation whose `kit/bin/af` this process runs, if any: the
/// record next to the executable (`None` when this is not a kit binary).
pub fn self_installation() -> Option<Installed> {
    let exe = self_exe_resolved().ok()?;
    let bin = exe.parent()?;
    let kit = bin.parent()?;
    if bin.file_name()? != "bin" || kit.file_name()? != "kit" || exe.file_name()? != "af" {
        return None;
    }
    let json = kit.join("kit.json");
    match fsutil::read_regular(&json) {
        Ok(None) => Some(Installed::Damaged(
            "kit.json is missing next to the installed binary".into(),
        )),
        Ok(Some(bytes)) => Some(match KitRecord::parse(&bytes) {
            Ok(record) => Installed::Present(record),
            Err(e) => Installed::Damaged(format!("kit.json: {e}")),
        }),
        Err(e) => Some(Installed::Damaged(format!("kit.json: {e}"))),
    }
}

/// What a command other than the self-handled ones does (packaging r1
/// §4.2, design §14.1 v2.10.4).
pub enum Relay {
    /// This process is the installed binary and it verifies: run here.
    Here,
    /// Execute the verified installed binary through this fd; the warning
    /// is the stale-installation line when this origin is another kit
    /// (packaging r1 §4.2·§4.3, display only).
    Exec {
        file: File,
        path: PathBuf,
        common: PathBuf,
        stale: Option<String>,
        hold_protocol: bool,
        start_args_m0: bool,
    },
    /// No installation was found (outside a repository, or not installed).
    NotFound(String),
    /// The installation is damaged or does not verify — including the
    /// installed binary called directly (same fd checks, never the inode
    /// alone).
    Unverified(String),
    /// Installed kit verified but lacks required capability (CONTRACTS.md §14 -> exit 78).
    KitTooOld {
        required: String,
        installed: Vec<String>,
    },
}

/// The installed binary runs from a place other than its recorded path
/// while the recorded one is gone: the repository moved (§14.1 v2.10.15 R2).
fn self_moved(record: &KitRecord) -> bool {
    let recorded = record.binary_path();
    let Ok(here) = std::env::current_exe() else {
        return false;
    };
    !recorded.exists()
        && here.ends_with(".git/agent-flow/kit/bin/af")
        && here.canonicalize().ok() != recorded.canonicalize().ok()
}

/// `(installed, here)` when this process's bytes are not the installed
/// kit's `kit.artifact_digest` (§32.x 1b-install-maint (a); `doctor`'s
/// `kit.stale_origin` uses the same judgement).
pub fn stale_origin(record: &KitRecord) -> Option<(String, String)> {
    let installed = record.str_at("kit", "artifact_digest")?;
    let here = self_digest()?;
    (here != installed).then(|| (installed.to_owned(), here.to_owned()))
}

pub(crate) fn self_digest() -> Option<&'static str> {
    static SHA256: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SHA256
        .get_or_init(|| {
            self_exe()
                .and_then(std::fs::read)
                .ok()
                .map(|b| fsutil::sha256_hex(&b))
        })
        .as_deref()
}

fn records_hold_protocol(record: &KitRecord, layout: &Layout) -> bool {
    record.has_capability("afdesk/1")
        && record.value["kit"]["start_checks_hold"].as_bool() == Some(true)
        && record.str_at("kit", "artifact_digest") == Some(record.binary_sha256())
        && record.binary_path() == layout.binary()
        && record.str_at("root", "common_dir").map(Path::new) == Some(layout.common.as_path())
}

/// Verify the installed binary and its installation record's K11 protocol marker.
pub fn verified_hold_protocol(leader: &Path, common: &Path) -> bool {
    let layout = Layout::new(leader, common);
    let Installed::Present(record) = kitjson::read(&layout) else {
        return false;
    };
    record.moved_from(&layout).is_none()
        && records_hold_protocol(&record, &layout)
        && launcher::verify_binary(&record).is_ok()
}

fn stale_warning(record: &KitRecord) -> Option<String> {
    let (installed, here) = stale_origin(record)?;
    Some(format!(
        "af: warning: stale installation — {} runs agent-flow {} ({}) but this agent-flow-kit is \
         {} ({}); run `agent-flow-kit install` there to update",
        status::display_kit_path(Path::new(
            record.value["root"]["leader"].as_str().unwrap_or("")
        )),
        record.version(),
        &installed[..installed.len().min(12)],
        env!("CARGO_PKG_VERSION"),
        &here[..12]
    ))
}

pub fn relay(cwd: &Path) -> Relay {
    relay_with_cap(cwd, None)
}

pub fn verified_kit_binary(layout: &Layout, record: &kitjson::KitRecord) -> Result<File, String> {
    if let Some(from) = record.moved_from(layout) {
        return Err(status::moved(&from));
    }
    let binary = layout.binary();
    if record.binary_path() != binary {
        return Err(format!(
            "kit.json does not name {}",
            status::display_kit_path(&binary)
        ));
    }
    let file = launcher::verify_binary(record)?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if metadata.permissions().mode() & 0o111 == 0 {
        return Err(format!(
            "{} is not executable",
            status::display_kit_path(&binary)
        ));
    }
    Ok(file)
}

/// Resolve relay target like [`relay`], additionally enforcing `required_cap`
/// against `kit.json`'s `kit.capabilities` (CONTRACTS.md §14).
pub fn relay_with_cap(cwd: &Path, required_cap: Option<&str>) -> Relay {
    relay_with_caps(cwd, required_cap.as_slice())
}

pub fn relay_with_caps(cwd: &Path, required_caps: &[&str]) -> Relay {
    match af_git::task::journal::managed_cwd(cwd) {
        Ok(Some(_)) => return Relay::Unverified("managed task data cannot supply a controller installation; use the registered controller workspace".into()),
        Err(_) => return Relay::Unverified("managed task registration cannot be verified; use the controller workspace for status or recovery".into()),
        Ok(None) => {}
    }
    if let Some(own) = self_installation() {
        match own {
            // One fd: the file verify_binary() opened and checked must be the
            // inode this process executes (no second open in between).
            Installed::Present(record) if self_moved(&record) => {
                return Relay::Unverified(status::moved(Path::new(
                    record.value["root"]["leader"].as_str().unwrap_or(""),
                )));
            }
            Installed::Present(record) => match verified_kit_binary(
                &Layout::new(
                    Path::new(record.str_at("root", "leader").unwrap_or("")),
                    Path::new(record.str_at("root", "common_dir").unwrap_or("")),
                ),
                &record,
            ) {
                Ok(file) if launcher::is_running(&file) => {
                    // CONTRACTS.md §14 (#158 B16): verify cwd belongs to THIS kit's repository;
                    // if cwd is inside a different repository, fall through to inspect THAT
                    // repository's kit.json and capabilities instead of bypassing relay!
                    let own_common = record.value["root"]["common_dir"]
                        .as_str()
                        .map(PathBuf::from)
                        .and_then(|cp| std::fs::canonicalize(cp).ok());
                    let cwd_common = af_git::common_dir(cwd)
                        .ok()
                        .and_then(|cp| std::fs::canonicalize(cp).ok());
                    let same_repo = match (&own_common, &cwd_common) {
                        (Some(a), Some(b)) => a == b,
                        (_, None) => true,
                        _ => false,
                    };
                    if same_repo {
                        if let Some(&cap) =
                            required_caps.iter().find(|&&c| !record.has_capability(c))
                        {
                            return Relay::KitTooOld {
                                required: cap.to_owned(),
                                installed: record
                                    .capabilities()
                                    .into_iter()
                                    .map(str::to_owned)
                                    .collect(),
                            };
                        }
                        return Relay::Here;
                    }
                    // Foreign cwd repository: fall through to target repo relay + capability check.
                }
                Ok(_) => {
                    return Relay::Unverified(
                        "this binary is not the recorded installed binary".into(),
                    );
                }
                Err(why) => return Relay::Unverified(why),
            },
            Installed::Damaged(why) => return Relay::Unverified(why),
            Installed::Missing => return Relay::Unverified("kit.json is missing".into()),
        }
    }
    let common = match af_git::common_dir(cwd) {
        Ok(c) => c,
        Err(e) => return Relay::NotFound(e.to_string()),
    };
    let Some(leader) = target::leader_of(&common) else {
        return Relay::NotFound(format!(
            "{}: unsupported repository layout",
            common.display()
        ));
    };
    let layout = Layout::new(&leader, &common);
    match kitjson::read(&layout) {
        Installed::Missing => Relay::NotFound(format!("no installation in {}", leader.display())),
        Installed::Damaged(why) => Relay::Unverified(why),
        Installed::Present(record) => match verified_kit_binary(&layout, &record) {
            Ok(file) => {
                if let Some(&cap) = required_caps.iter().find(|&&c| !record.has_capability(c)) {
                    return Relay::KitTooOld {
                        required: cap.to_owned(),
                        installed: record
                            .capabilities()
                            .into_iter()
                            .map(str::to_owned)
                            .collect(),
                    };
                }
                if launcher::is_running(&file) {
                    return Relay::Here;
                }
                Relay::Exec {
                    file,
                    path: record.binary_path(),
                    hold_protocol: records_hold_protocol(&record, &layout),
                    common,
                    stale: stale_warning(&record),
                    start_args_m0: !record.has_capability("afdesk/2"),
                }
            }
            Err(why) => Relay::Unverified(why),
        },
    }
}

const PACK_MAGIC: &[u8; 8] = b"AFPACK01";
const PACK_MAX_BYTES: usize = 8 * 1024 * 1024;

static PACKED_ASSETS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets.pack.gz"));
static ASSETS_MAP: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();

fn unpack_assets(compressed: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let raw = inflate::gunzip(compressed, PACK_MAX_BYTES)
        .expect("embedded assets.pack.gz must decompress cleanly");
    assert!(
        raw.len() >= 12 && &raw[..8] == PACK_MAGIC,
        "embedded assets pack has invalid magic"
    );
    let count = u32::from_le_bytes(raw[8..12].try_into().expect("count")) as usize;
    let mut pos = 12usize;
    let mut map = BTreeMap::new();
    for _ in 0..count {
        let path_len = u32::from_le_bytes(raw[pos..pos + 4].try_into().expect("path_len")) as usize;
        pos += 4;
        let path = std::str::from_utf8(&raw[pos..pos + path_len])
            .expect("embedded asset path is UTF-8")
            .to_owned();
        pos += path_len;
        let data_len = u32::from_le_bytes(raw[pos..pos + 4].try_into().expect("data_len")) as usize;
        pos += 4;
        let data = raw[pos..pos + data_len].to_vec();
        pos += data_len;
        let prev = map.insert(path, data);
        assert!(prev.is_none(), "duplicate embedded asset path");
    }
    assert_eq!(pos, raw.len(), "trailing bytes in embedded assets pack");
    map
}

fn assets_map() -> &'static BTreeMap<String, Vec<u8>> {
    ASSETS_MAP.get_or_init(|| unpack_assets(PACKED_ASSETS))
}

/// Relative POSIX paths of every embedded asset file, sorted bytewise.
pub fn asset_paths() -> Vec<String> {
    assets_map().keys().cloned().collect()
}

/// The bytes of one embedded asset.
pub fn asset_bytes(path: &str) -> Option<&'static [u8]> {
    assets_map().get(path).map(Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_protocol_requires_a_marker_bound_to_the_installed_binary() {
        let leader = Path::new("/repo");
        let layout = Layout::new(leader, &leader.join(".git"));
        let digest = "a".repeat(64);
        let mut record = KitRecord::parse(
            &serde_json::to_vec(&serde_json::json!({
                "schema": kitjson::SCHEMA,
                "generation": 1,
                "kit": {
                    "version": "2.0.0-alpha.0",
                    "target": "x86_64-unknown-linux-musl",
                    "artifact_digest": digest,
                    "capabilities": ["afdesk/1"],
                },
                "root": {"leader": leader, "common_dir": layout.common},
                "binary": {"path": layout.binary(), "sha256": digest},
                "hooks": {},
                "managed_hooks": {},
                "host_registrations": {},
            }))
            .unwrap(),
        )
        .unwrap();

        assert!(!records_hold_protocol(&record, &layout));
        record.value.get_mut("kit").unwrap()["start_checks_hold"] = true.into();
        assert!(records_hold_protocol(&record, &layout));
        record.value.get_mut("binary").unwrap()["sha256"] = "b".repeat(64).into();
        assert!(!records_hold_protocol(&record, &layout));
    }

    #[test]
    fn verified_hold_protocol_verifies_installed_binary_and_marker() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!(
            "af-install-hold-proto-{}",
            repoid::uuidv7().unwrap()
        ));
        let leader = base.join("repo");
        let common = leader.join(".git");
        let layout = Layout::new(&leader, &common);
        std::fs::create_dir_all(layout.binary().parent().unwrap()).unwrap();
        let bin_bytes = b"#!/bin/sh\nexit 0\n";
        std::fs::write(layout.binary(), bin_bytes).unwrap();
        std::fs::set_permissions(layout.binary(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let digest = fsutil::sha256_hex(bin_bytes);

        let write_kit = |start_checks_hold: Option<bool>| {
            let mut kit = serde_json::json!({
                "version": "2.0.0-alpha.0",
                "target": "test-target",
                "artifact_digest": digest,
                "capabilities": ["afdesk/1"],
            });
            if let Some(flag) = start_checks_hold {
                kit["start_checks_hold"] = flag.into();
            }
            let record = serde_json::json!({
                "schema": kitjson::SCHEMA,
                "generation": 1,
                "kit": kit,
                "root": {"leader": leader, "common_dir": common},
                "binary": {"path": layout.binary(), "sha256": digest},
                "hooks": {},
                "managed_hooks": {},
                "host_registrations": {},
            });
            std::fs::write(layout.kit_json(), serde_json::to_vec(&record).unwrap()).unwrap();
        };

        write_kit(None);
        assert!(!verified_hold_protocol(&leader, &common));
        write_kit(Some(false));
        assert!(!verified_hold_protocol(&leader, &common));
        write_kit(Some(true));
        assert!(verified_hold_protocol(&leader, &common));

        std::fs::write(layout.binary(), b"tampered").unwrap();
        assert!(!verified_hold_protocol(&leader, &common));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn asset_paths_are_sorted_relative_and_unique() {
        let paths = asset_paths();
        assert!(!paths.is_empty());
        assert!(paths.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(
            paths
                .iter()
                .all(|p| !p.starts_with('/') && !p.contains('\\'))
        );
    }

    #[test]
    fn every_listed_path_resolves_to_its_bytes() {
        for path in asset_paths() {
            assert!(asset_bytes(&path).is_some(), "{path}");
        }
    }

    #[test]
    fn stage1_composition_registry_files_are_embedded() {
        for path in [
            "compositions/core-stage1/1.yaml",
            "compositions/enabled.json",
            "compositions/eval_status.json",
            "compositions/registry.json",
            "pricing.json",
        ] {
            assert!(asset_bytes(path).is_some(), "{path}");
        }
    }

    #[test]
    fn packed_assets_round_trip_matches_disk_and_compresses() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut raw_total = 0usize;
        for path in asset_paths() {
            let embedded = asset_bytes(&path).expect("listed asset");
            let on_disk = std::fs::read(root.join(&path)).expect("asset file on disk");
            assert_eq!(embedded, on_disk.as_slice(), "mismatch for {path}");
            raw_total += on_disk.len();
        }
        assert!(
            PACKED_ASSETS.len() < raw_total / 2,
            "expected >50% compression: packed={} raw={}",
            PACKED_ASSETS.len(),
            raw_total
        );
    }
}
