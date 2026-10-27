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
pub mod claude;
pub mod exclude;
pub mod frontmatter;
pub mod fsutil;
pub mod install;
pub mod kitjson;
pub mod launcher;
pub mod skills;
pub mod state_root;
pub mod status;
pub mod target;
pub mod toolchain;

use std::fs::File;
use std::path::{Path, PathBuf};

use include_dir::{Dir, DirEntry, include_dir};

use kitjson::{Installed, KitRecord, Layout};

/// The installation this process is running from, when it is the
/// recorded installed binary (`<common>/agent-flow/kit/bin/af`).
pub fn installed_self() -> Option<KitRecord> {
    let exe = std::fs::read_link("/proc/self/exe").ok()?;
    let kit = exe.parent()?.parent()?;
    if kit.file_name()? != "kit" {
        return None;
    }
    let bytes = fsutil::read_regular(&kit.join("kit.json")).ok()??;
    let record = KitRecord::parse(&bytes).ok()?;
    launcher::running_installed(&record).then_some(record)
}

/// What the origin does with a command run in `cwd` (packaging r1 §4.2).
pub enum Relay {
    /// No installation to hand over to (or this process is it): run here.
    Here,
    /// Execute the verified installed binary through this fd.
    Exec(File, PathBuf),
    /// The installation is damaged or does not verify.
    Unverified(String),
}

pub fn relay(cwd: &Path) -> Relay {
    let Ok(common) = af_git::common_dir(cwd) else {
        return Relay::Here;
    };
    let Some(leader) = target::leader_of(&common) else {
        return Relay::Here;
    };
    match kitjson::read(&Layout::new(&leader, &common)) {
        Installed::Missing => Relay::Here,
        Installed::Damaged(why) => Relay::Unverified(why),
        Installed::Present(record) => {
            if launcher::running_installed(&record) {
                return Relay::Here;
            }
            match launcher::verify_binary(&record) {
                Ok(file) => Relay::Exec(file, record.binary_path()),
                Err(why) => Relay::Unverified(why),
            }
        }
    }
}

/// The embedded `assets/` tree.
pub static ASSETS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../assets");

fn collect<'a>(dir: &'a Dir<'a>, out: &mut Vec<String>) {
    for entry in dir.entries() {
        match entry {
            DirEntry::Dir(child) => collect(child, out),
            DirEntry::File(file) => {
                let path = file.path();
                let parts: Vec<&str> = path
                    .components()
                    .map(|c| {
                        c.as_os_str()
                            .to_str()
                            .expect("embedded asset paths are UTF-8")
                    })
                    .collect();
                out.push(parts.join("/"));
            }
        }
    }
}

/// Relative POSIX paths of every embedded asset file, sorted bytewise.
pub fn asset_paths() -> Vec<String> {
    let mut paths = Vec::new();
    collect(&ASSETS, &mut paths);
    paths.sort();
    paths
}

/// The bytes of one embedded asset.
pub fn asset_bytes(path: &str) -> Option<&'static [u8]> {
    ASSETS.get_file(path).map(|file| file.contents())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
