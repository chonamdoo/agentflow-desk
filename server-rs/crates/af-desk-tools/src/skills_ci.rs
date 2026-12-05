use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use af_skill_bundle::lock::{SkillLock, SkillRelease, read_skill_lock_file};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlapReport {
    passed: bool,
    skills_checked: usize,
    mcp_tools_checked: usize,
    threshold: f64,
    violations: Vec<OverlapViolation>,
    allowlisted: Vec<serde_json::Value>,
    all_releases: Vec<ReleaseEntry>,
    latest_releases: Vec<ReleaseEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlapViolation {
    kind: String,
    left: String,
    right: String,
    detail: String,
    score: Option<f64>,
    shared_triggers: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseEntry {
    id: String,
    version: String,
    source_path: String,
}

fn write_releases_tsv(
    entries: &[ReleaseEntry],
    skills_root: &Path,
    dest: &Path,
) -> Result<(), String> {
    let mut lines = Vec::with_capacity(entries.len());
    for entry in entries {
        let joined = skills_root.join(&entry.source_path);
        let release_dir = joined.parent().map(Path::to_path_buf).unwrap_or(joined);
        lines.push(format!(
            "{}\t{}\t{}",
            entry.id,
            entry.version,
            release_dir.display()
        ));
    }
    let body = if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    };
    fs::write(dest, body).map_err(|err| format!("failed to write {}: {err}", dest.display()))
}

pub fn format_overlap_report(
    report_path: &Path,
    skills_root: &Path,
    all_out: &Path,
    latest_out: &Path,
    stdout: &mut dyn Write,
) -> Result<(), String> {
    let raw = fs::read_to_string(report_path)
        .map_err(|err| format!("failed to read {}: {err}", report_path.display()))?;
    let report: OverlapReport = serde_json::from_str(&raw).map_err(|err| {
        format!(
            "invalid overlap report JSON {}: {err}",
            report_path.display()
        )
    })?;

    let status = if report.passed { "PASS" } else { "FAIL" };
    writeln!(
        stdout,
        "[{status}] Catalog overlap check (skills={}, releases={}, mcp_tools={}, threshold={:.2}, violations={}, allowlisted={})",
        report.skills_checked,
        report.all_releases.len(),
        report.mcp_tools_checked,
        report.threshold,
        report.violations.len(),
        report.allowlisted.len()
    )
    .map_err(|err| err.to_string())?;

    for (idx, item) in report.violations.iter().enumerate() {
        let score_part = item
            .score
            .map(|s| format!(" (score={s:.4})"))
            .unwrap_or_default();
        let shared_part = match item.shared_triggers.as_deref() {
            Some(list) if !list.is_empty() => format!(" [shared: {}]", list.join(", ")),
            _ => String::new(),
        };
        writeln!(
            stdout,
            "  {}. [{}] {} <-> {}: {}{}{}",
            idx + 1,
            item.kind,
            item.left,
            item.right,
            item.detail,
            score_part,
            shared_part
        )
        .map_err(|err| err.to_string())?;
    }

    write_releases_tsv(&report.all_releases, skills_root, all_out)?;
    write_releases_tsv(&report.latest_releases, skills_root, latest_out)?;
    Ok(())
}

fn read_lock(path: &Path) -> Result<SkillLock, String> {
    read_skill_lock_file(path)
        .map_err(|err| format!("invalid skills lock {}: {err}", path.display()))
}

fn lock_releases(lock: &SkillLock) -> BTreeMap<(&str, &str), &SkillRelease> {
    lock.skills
        .iter()
        .flat_map(|skill| {
            skill
                .releases
                .iter()
                .map(move |rel| ((skill.id.as_str(), rel.version.as_str()), rel))
        })
        .collect()
}

pub fn write_tier1_releases(
    all_tsv: &Path,
    lock_path: &Path,
    base_lock_path: &Path,
    dest: &Path,
    stdout: &mut dyn Write,
) -> Result<(), String> {
    let lock = read_lock(lock_path)?;
    let base_lock = read_lock(base_lock_path)?;
    let current = lock_releases(&lock);
    let base = lock_releases(&base_lock);

    let raw_tsv = fs::read_to_string(all_tsv)
        .map_err(|err| format!("failed to read {}: {err}", all_tsv.display()))?;
    let mut kept = Vec::new();
    for line in raw_tsv.lines().filter(|line| !line.is_empty()) {
        let mut cols = line.splitn(3, '\t');
        let (Some(id), Some(version), Some(_dir)) = (cols.next(), cols.next(), cols.next()) else {
            return Err(format!(
                "malformed release row in {}: {line}",
                all_tsv.display()
            ));
        };
        let skip = match (current.get(&(id, version)), base.get(&(id, version))) {
            (Some(cur), Some(old)) => {
                cur.revoked
                    && cur.files == old.files
                    && cur.tree == old.tree
                    && cur.body == old.body
            }
            _ => false,
        };
        if skip {
            writeln!(
                stdout,
                "    tier1: skip {id}@{version} (revoked in skills lock, unchanged since base lock)"
            )
            .map_err(|err| err.to_string())?;
        } else {
            kept.push(line);
        }
    }
    if kept.is_empty() {
        return Err(format!(
            "no tier1 releases left after revoked filtering of {}",
            all_tsv.display()
        ));
    }
    fs::write(dest, format!("{}\n", kept.join("\n")))
        .map_err(|err| format!("failed to write {}: {err}", dest.display()))
}

fn collect_skill_md_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if !root.is_dir() {
        return found;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() && path.file_name().and_then(|n| n.to_str()) == Some("SKILL.md")
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn parse_skill_name_and_version(text: &str, fallback_name: &str) -> (String, String) {
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;

    for line in text.lines() {
        if name.is_none()
            && let Some(rest) = line.strip_prefix("name:")
            && let Some(token) = rest.split_whitespace().next()
        {
            name = Some(token.to_string());
        }
        if version.is_none() {
            let leading_ws = line.len() - line.trim_start().len();
            if leading_ws > 0
                && let Some(rest) = line.trim_start().strip_prefix("version:")
            {
                let trimmed = rest.trim();
                if let Some(after_open) = trimmed.strip_prefix('"')
                    && let Some(end_quote) = after_open.find('"')
                {
                    let v = &after_open[..end_quote];
                    if !v.is_empty() {
                        version = Some(v.to_string());
                    }
                }
            }
        }
        if name.is_some() && version.is_some() {
            break;
        }
    }

    (
        name.unwrap_or_else(|| fallback_name.to_string()),
        version.unwrap_or_else(|| "unknown".to_string()),
    )
}

pub fn list_skill_versions(target_dir: &Path) -> Result<String, String> {
    let files = collect_skill_md_files(target_dir);
    let mut items = Vec::with_capacity(files.len());
    for md in files {
        let text = fs::read_to_string(&md)
            .map_err(|err| format!("failed to read {}: {err}", md.display()))?;
        let fallback = md
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .unwrap_or("unknown");
        let (name, ver) = parse_skill_name_and_version(&text, fallback);
        items.push(format!("{name}@{ver}"));
    }
    Ok(items.join(","))
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let Some(cmd) = args.first().map(String::as_str) else {
        let _ = writeln!(
            stderr,
            "Usage: af-skills-ci-helper <format-overlap|tier1-releases|list-skill-versions> ..."
        );
        return 2;
    };

    match cmd {
        "format-overlap" => {
            if args.len() != 5 {
                let _ = writeln!(
                    stderr,
                    "Usage: af-skills-ci-helper format-overlap <report-json> <skills-root> <all-tsv> <latest-tsv>"
                );
                return 2;
            }
            match format_overlap_report(
                Path::new(&args[1]),
                Path::new(&args[2]),
                Path::new(&args[3]),
                Path::new(&args[4]),
                stdout,
            ) {
                Ok(()) => 0,
                Err(err) => {
                    let _ = writeln!(stderr, "ERROR: {err}");
                    1
                }
            }
        }
        "tier1-releases" => {
            if args.len() != 5 {
                let _ = writeln!(
                    stderr,
                    "Usage: af-skills-ci-helper tier1-releases <all-tsv> <skills-lock> <base-lock> <tier1-tsv>"
                );
                return 2;
            }
            match write_tier1_releases(
                Path::new(&args[1]),
                Path::new(&args[2]),
                Path::new(&args[3]),
                Path::new(&args[4]),
                stdout,
            ) {
                Ok(()) => 0,
                Err(err) => {
                    let _ = writeln!(stderr, "ERROR: {err}");
                    1
                }
            }
        }
        "list-skill-versions" => {
            if args.len() != 2 {
                let _ = writeln!(
                    stderr,
                    "Usage: af-skills-ci-helper list-skill-versions <target-dir>"
                );
                return 2;
            }
            match list_skill_versions(Path::new(&args[1])) {
                Ok(out) => {
                    let _ = writeln!(stdout, "{out}");
                    0
                }
                Err(err) => {
                    let _ = writeln!(stderr, "ERROR: {err}");
                    1
                }
            }
        }
        "-h" | "--help" => {
            let _ = writeln!(
                stdout,
                "Usage: af-skills-ci-helper <format-overlap|tier1-releases|list-skill-versions> ..."
            );
            0
        }
        other => {
            let _ = writeln!(stderr, "ERROR: unknown subcommand '{other}'");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn make_tmp(prefix: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).expect("mkdir");
        p
    }

    #[test]
    fn formats_overlap_report_and_writes_tsvs() {
        let tmp = make_tmp("af-skills-ci-fmt");
        let report_path = tmp.join("report.json");
        let all_out = tmp.join("all.tsv");
        let latest_out = tmp.join("latest.tsv");
        let skills_root = tmp.join("skills");

        fs::write(
            &report_path,
            r#"{
  "passed": false,
  "skillsChecked": 2,
  "mcpToolsChecked": 5,
  "threshold": 0.55,
  "violations": [
    {
      "kind": "skill_description_overlap",
      "left": "alpha@1.0.0",
      "right": "beta@1.0.0",
      "detail": "too similar",
      "score": 0.81234,
      "sharedTriggers": ["k8s", "deploy"]
    }
  ],
  "allowlisted": [],
  "allReleases": [
    { "id": "alpha", "version": "1.0.0", "sourcePath": "alpha/1.0.0/SKILL.md" },
    { "id": "alpha", "version": "1.1.0", "sourcePath": "alpha/1.1.0/SKILL.md" }
  ],
  "latestReleases": [
    { "id": "alpha", "version": "1.1.0", "sourcePath": "alpha/1.1.0/SKILL.md" }
  ]
}"#,
        )
        .expect("write");

        let mut out = Vec::new();
        format_overlap_report(&report_path, &skills_root, &all_out, &latest_out, &mut out)
            .expect("format");
        let stdout = String::from_utf8(out).expect("utf8");
        assert!(stdout.contains("[FAIL] Catalog overlap check (skills=2, releases=2, mcp_tools=5, threshold=0.55, violations=1, allowlisted=0)"));
        assert!(stdout.contains("1. [skill_description_overlap] alpha@1.0.0 <-> beta@1.0.0: too similar (score=0.8123) [shared: k8s, deploy]"));

        let all_tsv = fs::read_to_string(&all_out).expect("read all");
        assert_eq!(all_tsv.lines().count(), 2);
        let latest_tsv = fs::read_to_string(&latest_out).expect("read latest");
        assert!(latest_tsv.contains("alpha\t1.1.0\t"));

        let _ = fs::remove_dir_all(&tmp);
    }

    fn repo_lock() -> SkillLock {
        read_skill_lock_file(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills/skills.lock.json"),
        )
        .expect("repo lock")
    }

    fn release_mut<'a>(lock: &'a mut SkillLock, id: &str, version: &str) -> &'a mut SkillRelease {
        lock.skills
            .iter_mut()
            .find(|s| s.id == id)
            .and_then(|s| s.releases.iter_mut().find(|r| r.version == version))
            .expect("release in lock")
    }

    fn run_tier1(
        tmp: &Path,
        tsv: &str,
        lock: &SkillLock,
        base: &SkillLock,
    ) -> Result<(String, String), String> {
        let all_tsv = tmp.join("all.tsv");
        let lock_path = tmp.join("lock.json");
        let base_path = tmp.join("base.json");
        let out_tsv = tmp.join("tier1.tsv");
        fs::write(&all_tsv, tsv).expect("write tsv");
        fs::write(&lock_path, serde_json::to_string(lock).expect("lock json")).expect("write lock");
        fs::write(&base_path, serde_json::to_string(base).expect("base json")).expect("write base");
        let mut out = Vec::new();
        write_tier1_releases(&all_tsv, &lock_path, &base_path, &out_tsv, &mut out)?;
        Ok((
            fs::read_to_string(&out_tsv).expect("read tier1"),
            String::from_utf8(out).expect("utf8"),
        ))
    }

    #[test]
    fn tier1_skips_only_revoked_releases_unchanged_since_base() {
        let tmp = make_tmp("af-skills-ci-tier1");
        let id = "multi-platform-ui-design";
        let tsv =
            format!("{id}\t1.0.0\t/s/1.0.0\n{id}\t1.0.1\t/s/1.0.1\nqa-summary\t1.0.0\t/s/qa\n");
        let lock = repo_lock();
        assert!(release_mut(&mut lock.clone(), id, "1.0.0").revoked);

        let mut base = lock.clone();
        release_mut(&mut base, id, "1.0.0").revoked = false;
        let (kept, out) = run_tier1(&tmp, &tsv, &lock, &base).expect("tier1");
        assert_eq!(
            kept,
            format!("{id}\t1.0.1\t/s/1.0.1\nqa-summary\t1.0.0\t/s/qa\n")
        );
        assert_eq!(
            out,
            format!(
                "    tier1: skip {id}@1.0.0 (revoked in skills lock, unchanged since base lock)\n"
            )
        );

        let mut modified_base = base.clone();
        release_mut(&mut modified_base, id, "1.0.0").tree.sha256 = "0".repeat(64);
        let (kept, out) = run_tier1(&tmp, &tsv, &lock, &modified_base).expect("tier1");
        assert_eq!(kept, tsv);
        assert!(out.is_empty());

        let mut born = lock.clone();
        release_mut(&mut born, id, "1.0.1").revoked = true;
        let mut born_base = base.clone();
        born_base
            .skills
            .iter_mut()
            .find(|s| s.id == id)
            .expect("skill")
            .releases
            .retain(|r| r.version != "1.0.1");
        let (kept, _) = run_tier1(&tmp, &tsv, &born, &born_base).expect("tier1");
        assert!(kept.contains(&format!("{id}\t1.0.1\t")), "{kept}");
        assert!(!kept.contains(&format!("{id}\t1.0.0\t")), "{kept}");

        let err = run_tier1(&tmp, &format!("{id}\t1.0.0\t/s/1.0.0\n"), &lock, &base)
            .expect_err("zero tier1 targets must fail");
        assert!(err.contains("no tier1 releases left"), "{err}");

        fs::write(tmp.join("bad.json"), r#"{"skills":[]}"#).expect("write");
        let err = write_tier1_releases(
            &tmp.join("all.tsv"),
            &tmp.join("bad.json"),
            &tmp.join("base.json"),
            &tmp.join("tier1.tsv"),
            &mut Vec::new(),
        )
        .expect_err("non-canonical lock must be rejected");
        assert!(err.contains("invalid skills lock"), "{err}");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn lists_sorted_skill_versions() {
        let tmp = make_tmp("af-skills-ci-list");
        let a_dir = tmp.join("alpha");
        let b_dir = tmp.join("beta");
        fs::create_dir_all(&a_dir).expect("mkdir");
        fs::create_dir_all(&b_dir).expect("mkdir");
        fs::write(
            a_dir.join("SKILL.md"),
            "---\nname: alpha-check\nmetadata:\n  version: \"1.10.0\"\n---\n",
        )
        .expect("write");
        fs::write(
            b_dir.join("SKILL.md"),
            "---\nname: beta-check\nmetadata:\n  version: \"1.0.0\"\n---\n",
        )
        .expect("write");

        let listed = list_skill_versions(&tmp).expect("list");
        assert_eq!(listed, "alpha-check@1.10.0,beta-check@1.0.0");

        let _ = fs::remove_dir_all(&tmp);
    }
}
