//! Project installation (packaging r1 §5.1) and the embedded kit assets
//! (packaging r1 §6.3–§6.4).
//!
//! The whole `assets/` tree of the source repository is embedded in the
//! binary; nothing outside it is. The installation transaction arrives in
//! later stage-1 PRs.
#![forbid(unsafe_code)]

use include_dir::{Dir, DirEntry, include_dir};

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
