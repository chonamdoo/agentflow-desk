//! Stack detection (PR 7, af-core `detect`) on arbitrary trees: directory
//! names from the rule vocabulary plus free names, manifest files with
//! arbitrary bytes. The trees keep what the scanner guarantees (unique
//! paths, depth = component count, unique file names per directory).
//! Oracles: no panic; detection is deterministic and independent of the
//! input order of directories and files (§32.8).
#![no_main]

use std::collections::BTreeSet;

use af_core::detect::{self, Content, Dir, File, Tree};
use arbitrary::{Arbitrary, Result, Unstructured};
use libfuzzer_sys::fuzz_target;

const NAMES: [&str; 16] = [
    "android",
    "ios",
    "app",
    "web",
    "src",
    "node_modules",
    ".git",
    "build",
    "lib",
    "packages",
    "server",
    "a",
    "b",
    "gradle",
    ".agent-flow",
    "vendor",
];
const FILES: [&str; 13] = [
    "Package.swift",
    "build.gradle",
    "build.gradle.kts",
    "libs.versions.toml",
    "package.json",
    "pom.xml",
    "pubspec.yaml",
    "pyproject.toml",
    "settings.gradle",
    "settings.gradle.kts",
    "tsconfig.json",
    "next.config.js",
    "app.json",
];

fn name(u: &mut Unstructured) -> Result<String> {
    if u.ratio(7, 8)? {
        Ok((*u.choose(&NAMES)?).to_owned())
    } else {
        String::arbitrary(u)
    }
}

fn content(u: &mut Unstructured) -> Result<Content> {
    Ok(match u.int_in_range(0..=7)? {
        0 => Content::Present,
        1 => Content::Symlink,
        2 => Content::Ignored,
        3 => Content::Unreadable(String::arbitrary(u)?),
        _ => Content::Bytes(Vec::<u8>::arbitrary(u)?),
    })
}

fn tree(u: &mut Unstructured) -> Result<(Tree, u32)> {
    let mut seen = BTreeSet::new();
    let mut dirs = Vec::new();
    let count = u.int_in_range(0..=8)?;
    for i in 0..=count {
        let path = if i == 0 {
            ".".to_owned()
        } else {
            let depth = u.int_in_range(1..=4)?;
            let mut parts = Vec::new();
            for _ in 0..depth {
                parts.push(name(u)?);
            }
            parts.join("/")
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        let depth = if path == "." {
            0
        } else {
            path.split('/').count() as u32
        };
        let mut names = BTreeSet::new();
        let mut files = Vec::new();
        for _ in 0..u.int_in_range(0..=4)? {
            let file = if u.ratio(9, 10)? {
                (*u.choose(&FILES)?).to_owned()
            } else {
                String::arbitrary(u)?
            };
            if names.insert(file.clone()) {
                files.push(File {
                    name: file,
                    content: content(u)?,
                });
            }
        }
        dirs.push(Dir {
            path,
            depth,
            symlink: u.ratio(1, 10)?,
            ignored: u.ratio(1, 10)?,
            nested_checkout: u.ratio(1, 16)?,
            files,
        });
    }
    Ok((Tree { dirs }, u.int_in_range(0..=6)?))
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok((tree, max_depth)) = tree(&mut u) else {
        return;
    };
    let report = detect::detect(&tree, max_depth);
    assert_eq!(
        report,
        detect::detect(&tree, max_depth),
        "not deterministic"
    );

    let mut reversed = tree.clone();
    reversed.dirs.reverse();
    for dir in &mut reversed.dirs {
        dir.files.reverse();
    }
    assert_eq!(
        report,
        detect::detect(&reversed, max_depth),
        "input order changed the report"
    );
    let _ = serde_json::to_string(&report);
});
