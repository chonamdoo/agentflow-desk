use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use af_desk_server::git_env::{strip_git_env_std, strip_git_env_tokio};
use af_desk_server::setup_status::{SetupProbeEnv, SetupStatusCache};

use super::runner;

#[test]
fn property_p07_cache_generations() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let root = std::env::temp_dir().join(format!("af-property-cache-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    let home = root.join("home");
    fs::create_dir(&home).unwrap();
    let providers = ["claude", "codex", "agy"];
    for provider in providers {
        let path = bin.join(provider);
        fs::write(
            &path,
            format!(
                r#"#!/bin/sh
base=$(/usr/bin/dirname "$0")
if [ "$1" = --version ]; then
  echo hit >> "$base/{provider}.hits"
  if [ -e "$base/{provider}.wait" ]; then
    /usr/bin/touch "$base/{provider}.started"
    while [ -e "$base/{provider}.wait" ]; do /bin/sleep 0.01; done
  fi
  echo '{provider} 1.2.3'
else
  echo '{{"loggedIn":true}}'
fi
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let cache = Arc::new(SetupStatusCache::default());
    cache.configure_for_test(
        Some(SetupProbeEnv::for_isolated_path(
            bin.clone(),
            home,
            Duration::from_secs(8),
        )),
        Some(Duration::from_secs(600)),
    );
    rt.block_on(cache.get_status(&root, false, false));
    let hits = || {
        providers.map(|id| {
            fs::read_to_string(bin.join(format!("{id}.hits")))
                .unwrap()
                .lines()
                .count()
        })
    };
    let finite = (1..8).flat_map(|mask| (0..3).map(move |during| [mask, during]));
    runner::check("P-07", finite, [8, 3], 4, |[mask, during]| {
        let before = hits();
        let mask = mask | 1 << during;
        let marked = providers[during as usize];
        let wait = bin.join(format!("{marked}.wait"));
        let started = bin.join(format!("{marked}.started"));
        fs::write(&wait, "").unwrap();
        for (i, provider) in providers.iter().enumerate() {
            if mask & (1 << i) != 0 {
                cache.invalidate_provider(provider);
            }
        }
        let probed = rt.block_on(async {
            let task_cache = Arc::clone(&cache);
            let dir = root.clone();
            let probe =
                tokio::spawn(async move { task_cache.get_status(&dir, false, false).await });
            let observed = tokio::time::timeout(Duration::from_secs(3), async {
                while !started.exists() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .is_ok();
            cache.invalidate_provider(marked);
            fs::remove_file(&wait).unwrap();
            probe.await.unwrap();
            observed
        });
        if started.exists() {
            fs::remove_file(&started).unwrap();
        }
        assert!(probed, "probe did not reach the synchronization point");
        let mid = hits();
        rt.block_on(cache.get_status(&root, false, false));
        let after = hits();
        for i in 0..providers.len() {
            if (mid[i] > before[i]) != (mask & (1 << i) != 0)
                || (after[i] > mid[i]) != (i == during as usize)
            {
                return Err(format!("probe counts {before:?} -> {mid:?} -> {after:?}"));
            }
        }
        Ok(())
    });
    fs::remove_dir_all(root).unwrap();
}

fn git_tree(path: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = vec![];
    for entry in fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(git_tree(&path));
        } else {
            files.push((path.display().to_string(), fs::read(path).unwrap()));
        }
    }
    files.sort();
    files
}

#[test]
fn property_p07_git_environment() {
    let root = std::env::temp_dir().join(format!("af-property-git-{}", std::process::id()));
    let outer = root.join("outer");
    let inner = root.join("inner");
    fs::create_dir_all(&outer).unwrap();
    fs::create_dir(&inner).unwrap();
    for dir in [&outer, &inner] {
        assert!(
            af_desk_server::git_env::git_std_command()
                .current_dir(dir)
                .args(["init", "--quiet"])
                .status()
                .unwrap()
                .success()
        );
    }
    let before = git_tree(&outer);
    let keys = [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_PREFIX",
    ];
    let rt = tokio::runtime::Runtime::new().unwrap();
    runner::check(
        "P-07",
        (0..128).flat_map(|mask| [[mask, 0], [mask, 1]]),
        [128, 2],
        8,
        |[mask, asynchronous]| {
            let mut cmd = std::process::Command::new("git");
            cmd.current_dir(&inner).args([
                "config",
                "--local",
                "property.marker",
                &mask.to_string(),
            ]);
            for (i, key) in keys.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    cmd.env(key, outer.join(".git"));
                }
            }
            let ensure_clean = |cmd: &std::process::Command| {
                for key in keys {
                    if !cmd.get_envs().any(|(k, value)| k == key && value.is_none()) {
                        return Err(format!("did not remove {key} for mask {mask}"));
                    }
                }
                Ok(())
            };
            let output = if asynchronous == 0 {
                strip_git_env_std(&mut cmd);
                ensure_clean(&cmd)?;
                cmd.output().unwrap()
            } else {
                let mut cmd = tokio::process::Command::from(cmd);
                strip_git_env_tokio(&mut cmd);
                ensure_clean(cmd.as_std())?;
                rt.block_on(async { cmd.output().await }).unwrap()
            };
            let local_config = fs::read_to_string(inner.join(".git/config")).unwrap();
            let marker = format!("marker = {mask}");
            if !output.status.success()
                || !local_config.lines().any(|line| line.trim() == marker)
                || git_tree(&outer) != before
            {
                return Err(format!(
                    "git config failed or changed outer repository for mask {mask}"
                ));
            }
            Ok(())
        },
    );
    fs::remove_dir_all(root).unwrap();
}
