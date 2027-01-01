//! `evidence.tree.changed_paths` (design §9 R15 K-P4·D-P13, v2.10 escape).
//!
//! Input: the NUL-separated output of the fixed command
//! `git -c diff.renames=false -c core.quotePath=false diff-tree -r
//! --name-only -z --no-renames <base> <target>` (a rename is its deleted and
//! its added path). The list is sorted by raw bytes and deduplicated; the
//! digest is sha256 of the raw paths joined by NUL; strings are the §9
//! escape form. Above `max` entries the list is compressed to directory
//! prefixes (`dir/`) and marked truncated — `affected()` then means `all`.

use af_core::ledger::sha256_hex;
use af_core::paths::encode;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub paths: Vec<String>,
    pub digest: String,
    pub truncated: bool,
}

/// The raw paths of `diff-tree -z` output, sorted and deduplicated.
pub fn raw_paths(nul_separated: &[u8]) -> Vec<Vec<u8>> {
    let mut paths: Vec<Vec<u8>> = nul_separated
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    af_core::sort::ord(&mut paths);
    paths.dedup();
    paths
}

/// The first `depth` components of `path`, with a trailing `/` when the
/// path is deeper than that.
fn prefix(path: &[u8], depth: usize) -> Vec<u8> {
    let mut seen = 0;
    for (i, b) in path.iter().enumerate() {
        if *b == b'/' {
            seen += 1;
            if seen == depth {
                return path[..=i].to_vec();
            }
        }
    }
    path.to_vec()
}

/// Compress `paths` (sorted, unique) to at most `max` entries: the deepest
/// directory-prefix level that fits, else the first `max` top-level
/// prefixes (`[추정]` — §9 says only "접두 압축").
fn compress(paths: &[Vec<u8>], max: usize) -> Vec<Vec<u8>> {
    let deepest = paths
        .iter()
        .map(|p| p.iter().filter(|b| **b == b'/').count())
        .max()
        .unwrap_or(0);
    for depth in (1..=deepest.max(1)).rev() {
        let mut level: Vec<Vec<u8>> = paths.iter().map(|p| prefix(p, depth)).collect();
        af_core::sort::ord(&mut level);
        level.dedup();
        if level.len() <= max {
            return level;
        }
    }
    let mut top: Vec<Vec<u8>> = paths.iter().map(|p| prefix(p, 1)).collect();
    af_core::sort::ord(&mut top);
    top.dedup();
    top.truncate(max);
    top
}

/// `changed_paths`, its digest and the truncation flag.
pub fn changed_paths(nul_separated: &[u8], max: usize) -> Changed {
    let raw = raw_paths(nul_separated);
    let digest = sha256_hex(&raw.join(&0u8));
    let (kept, truncated) = if raw.len() > max {
        (compress(&raw, max), true)
    } else {
        (raw, false)
    };
    Changed {
        paths: kept.iter().map(|p| encode(p)).collect(),
        digest,
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_raw_sorted_unique_and_escaped() {
        let out = b"b.txt\0%41.txt\0bad\xff\0b.txt\0a/x\0";
        let c = changed_paths(out, 10);
        assert_eq!(c.paths, vec!["%2541.txt", "a/x", "b.txt", "bad%FF"]);
        assert_eq!(c.digest, sha256_hex(b"%41.txt\0a/x\0b.txt\0bad\xff"));
        assert!(!c.truncated);
    }

    #[test]
    fn empty_output_is_an_empty_list() {
        let c = changed_paths(b"", 10);
        assert!(c.paths.is_empty());
        assert_eq!(c.digest, sha256_hex(b""));
    }

    #[test]
    fn above_the_limit_the_list_is_compressed_and_truncated() {
        let out = b"src/a/1\0src/a/2\0src/b/1\0docs/x\0";
        let c = changed_paths(out, 3);
        assert!(c.truncated);
        assert_eq!(c.paths, vec!["docs/x", "src/a/", "src/b/"]);
        // The digest is still over every raw path.
        assert_eq!(c.digest, sha256_hex(b"docs/x\0src/a/1\0src/a/2\0src/b/1"));
        let tight = changed_paths(out, 1);
        assert_eq!(tight.paths, vec!["docs/"]);
        assert!(tight.truncated);
    }
}
