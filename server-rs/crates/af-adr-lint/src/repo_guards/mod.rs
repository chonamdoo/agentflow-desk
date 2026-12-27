pub mod af_boundaries;
pub mod anti_slop;
pub mod bot_walls;
pub mod single_core;
pub mod skill_parity;
pub mod ts_tok;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use crate::Violation;
use crate::repo_guards::af_boundaries::scan_af_boundaries_in_repo;
use crate::repo_guards::anti_slop::{find_unreferenced_internal_exports, scan_anti_slop_source};
use crate::repo_guards::bot_walls::scan_bot_walls_in_repo;
use crate::repo_guards::skill_parity::check_skill_catalog_parity;
use crate::text::parallel_flat_map_try;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RepoGuardRule {
    NoStaticExtensionImport,
    NoInspirationNames,
    NoPrimaryUiForbiddenTokens,
    HotPathNoTimers,
    HotPathNoPerTickAllocOrSort,
    P5NoSlopCommentsOrEmptyCatch,
    NoSilentCatch,
    NoStubOkTrue,
    NoUnreferencedInternalExport,
    NoAfOutsideInvoker,
    NoRoleInputOutsideWake,
    NoDirectAfLedgerWrite,
    NoAfImportFromQa,
    NoDirectAfImportInBots,
    NoExtensionProcessOrCoreImport,
    NoFocusedTest,
    NoUnreasonedTestSkip,
    NoLowValueComments,
    NoServerRsToDeskGpuiDep,
    BotWallsCargoDeps,
    BotWallsRustCdpInjection,
    BotWallsWebDeps,
    BotWallsWebStealthScript,
    SkillCatalogParity,
    NoCapabilityNotBuilt,
    NoG3SettingsPending,
    ClassABBoundary,
}

impl RepoGuardRule {
    pub const ALL: [Self; 27] = [
        Self::NoStaticExtensionImport,
        Self::NoInspirationNames,
        Self::NoPrimaryUiForbiddenTokens,
        Self::HotPathNoTimers,
        Self::HotPathNoPerTickAllocOrSort,
        Self::P5NoSlopCommentsOrEmptyCatch,
        Self::NoSilentCatch,
        Self::NoStubOkTrue,
        Self::NoUnreferencedInternalExport,
        Self::NoAfOutsideInvoker,
        Self::NoRoleInputOutsideWake,
        Self::NoDirectAfLedgerWrite,
        Self::NoAfImportFromQa,
        Self::NoDirectAfImportInBots,
        Self::NoExtensionProcessOrCoreImport,
        Self::NoFocusedTest,
        Self::NoUnreasonedTestSkip,
        Self::NoLowValueComments,
        Self::NoServerRsToDeskGpuiDep,
        Self::BotWallsCargoDeps,
        Self::BotWallsRustCdpInjection,
        Self::BotWallsWebDeps,
        Self::BotWallsWebStealthScript,
        Self::SkillCatalogParity,
        Self::NoCapabilityNotBuilt,
        Self::NoG3SettingsPending,
        Self::ClassABBoundary,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoStaticExtensionImport => "no-static-extension-import",
            Self::NoInspirationNames => "no-inspiration-names",
            Self::NoPrimaryUiForbiddenTokens => "no-primary-ui-forbidden-tokens",
            Self::HotPathNoTimers => "hot-path-no-timers",
            Self::HotPathNoPerTickAllocOrSort => "hot-path-no-per-tick-alloc-or-sort",
            Self::P5NoSlopCommentsOrEmptyCatch => "p5-no-slop-comments-or-empty-catch",
            Self::NoSilentCatch => "no-silent-catch",
            Self::NoStubOkTrue => "no-stub-ok-true",
            Self::NoUnreferencedInternalExport => "no-unreferenced-internal-export",
            Self::NoAfOutsideInvoker => "no-af-outside-invoker",
            Self::NoRoleInputOutsideWake => "no-role-input-outside-wake",
            Self::NoDirectAfLedgerWrite => "no-direct-af-ledger-write",
            Self::NoAfImportFromQa => "no-af-import-from-qa",
            Self::NoDirectAfImportInBots => "no-direct-af-import-in-bots",
            Self::NoExtensionProcessOrCoreImport => "no-extension-process-or-core-import",
            Self::NoFocusedTest => "no-focused-test",
            Self::NoUnreasonedTestSkip => "no-unreasoned-test-skip",
            Self::NoLowValueComments => "no-low-value-comments",
            Self::NoServerRsToDeskGpuiDep => "no-server-rs-to-desk-gpui-dep",
            Self::BotWallsCargoDeps => "bot-walls-cargo-deps",
            Self::BotWallsRustCdpInjection => "bot-walls-rust-cdp-injection",
            Self::BotWallsWebDeps => "bot-walls-web-deps",
            Self::BotWallsWebStealthScript => "bot-walls-web-stealth-script",
            Self::SkillCatalogParity => "skill-catalog-parity",
            Self::NoCapabilityNotBuilt => "no-capability-not-built",
            Self::NoG3SettingsPending => "no-g3-settings-pending",
            Self::ClassABBoundary => "class-a-b-boundary",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RepoGuardRules {
    enabled: BTreeSet<RepoGuardRule>,
}

impl RepoGuardRules {
    pub fn all() -> Self {
        Self {
            enabled: RepoGuardRule::ALL.into_iter().collect(),
        }
    }

    pub fn without(mut self, rule: RepoGuardRule) -> Self {
        self.enabled.remove(&rule);
        self
    }

    pub fn is_enabled(&self, rule: RepoGuardRule) -> bool {
        self.enabled.contains(&rule)
    }
}

#[derive(Debug, Clone)]
pub struct RepoGuardConfig {
    pub repo_root: PathBuf,
    pub base_ref: String,
    pub staged_only: bool,
    pub rules: RepoGuardRules,
}

impl RepoGuardConfig {
    pub fn new(repo_root: PathBuf, base_ref: String, staged_only: bool) -> Self {
        Self {
            repo_root,
            base_ref,
            staged_only,
            rules: RepoGuardRules::all(),
        }
    }
}

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    ".git",
    ".turbo",
    "drizzle",
    "target",
    "__tests__",
    "release",
    "release-test",
    ".stage",
];

pub fn check_repo_guards(
    config: &RepoGuardConfig,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    if !config.repo_root.is_dir() {
        return Err(format!(
            "repo guards target is not a directory: {}",
            config.repo_root.display()
        ));
    }

    let (base_ref, changed_set, staged_set) = if config.staged_only {
        let staged: BTreeSet<String> = list_git_paths(
            &config.repo_root,
            &["diff", "--cached", "--name-only", "--diff-filter=ACMR"],
        )?
        .into_iter()
        .collect();
        ("HEAD".to_string(), staged.clone(), staged)
    } else {
        let merge_base = resolve_git_merge_base(&config.repo_root, &config.base_ref)?;
        let changed = list_changed_files(&config.repo_root, &merge_base)?;
        (merge_base, changed, BTreeSet::new())
    };

    let (
        main_anti_slop,
        server_anti_slop,
        af_res,
        desk_dep_res,
        bot_res,
        skill_res,
        cap_res,
        g3_res,
        class_ab_res,
        ui_anti_slop,
    ) = thread::scope(|scope| {
        let base_ref_ref = base_ref.as_str();
        let changed_ref = &changed_set;
        let staged_ref = &staged_set;
        let main_h = scope.spawn(move || -> Result<Vec<Violation>, String> {
            let mut local_violations = Vec::new();
            let mut files = Vec::new();
            for sub in ["app", "crates", "extensions"] {
                let dir = config.repo_root.join(sub);
                if dir.is_dir() {
                    walk_dir(&dir, &config.repo_root, &mut files)?;
                }
            }
            let code_files: Vec<_> = files
                .into_iter()
                .filter(|(_, rel)| is_checked_code_ext(rel))
                .collect();
            let need_all_sources = config
                .rules
                .is_enabled(RepoGuardRule::NoUnreferencedInternalExport)
                && code_files.iter().any(|(_, rel)| {
                    (!config.staged_only || staged_ref.contains(rel)) && changed_ref.contains(rel)
                });
            let entries = parallel_flat_map_try(&code_files, 16, |(full, rel), out| {
                let is_staged = !config.staged_only || staged_ref.contains(rel);
                if !need_all_sources && !is_staged {
                    return Ok(());
                }
                let Some(source) = read_source_lossy(full)? else {
                    return Ok(());
                };
                let mut file_violations = Vec::new();
                let mut strict_entry = None;
                let mut base_entry = None;
                if is_staged {
                    let strict = changed_ref.contains(rel);
                    if strict && need_all_sources {
                        strict_entry = Some((rel.clone(), source.clone()));
                        if let Ok(base_text) = run_git(
                            &config.repo_root,
                            &["show", &format!("{base_ref_ref}:{rel}")],
                        ) {
                            base_entry = Some((rel.clone(), base_text));
                        }
                    }
                    scan_anti_slop_source(
                        rel,
                        &source,
                        strict,
                        &config.rules,
                        &mut file_violations,
                    );
                }
                let all_entry = need_all_sources.then(|| (rel.clone(), source));
                out.push((all_entry, strict_entry, base_entry, file_violations));
                Ok(())
            })?;
            let (mut all_sources, mut strict_sources, mut base_sources) =
                (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
            for (all_entry, strict_entry, base_entry, file_violations) in entries {
                if let Some((k, v)) = all_entry {
                    all_sources.insert(k, v);
                }
                if let Some((k, v)) = strict_entry {
                    strict_sources.insert(k, v);
                }
                if let Some((k, v)) = base_entry {
                    base_sources.insert(k, v);
                }
                local_violations.extend(file_violations);
            }
            if config
                .rules
                .is_enabled(RepoGuardRule::NoUnreferencedInternalExport)
                && !strict_sources.is_empty()
            {
                find_unreferenced_internal_exports(
                    &strict_sources,
                    &all_sources,
                    &base_sources,
                    &mut local_violations,
                );
            }
            Ok(local_violations)
        });

        let server_h = scope.spawn(|| -> Result<Vec<Violation>, String> {
            let mut local = Vec::new();
            let server_rs_dir = config.repo_root.join("server-rs");
            if server_rs_dir.is_dir() {
                let mut rs_files = Vec::new();
                walk_dir(&server_rs_dir, &config.repo_root, &mut rs_files)?;
                let targets: Vec<_> = rs_files
                    .into_iter()
                    .filter(|(_, rel)| {
                        rel.ends_with(".rs") && (!config.staged_only || staged_ref.contains(rel))
                    })
                    .collect();
                local = parallel_flat_map_try(&targets, 16, |(full, rel), out| {
                    if let Some(source) = read_source_lossy(full)? {
                        scan_anti_slop_source(rel, &source, false, &config.rules, out);
                    }
                    Ok(())
                })?;
            }
            Ok(local)
        });

        let af_h = scope.spawn(|| -> Result<Vec<Violation>, String> {
            let mut local = Vec::new();
            scan_af_boundaries_in_repo(
                &config.repo_root,
                config.staged_only.then_some(staged_ref),
                &config.rules,
                &mut local,
            )?;
            Ok(local)
        });

        let desk_dep_h = scope.spawn(|| -> Vec<Violation> {
            let mut local = Vec::new();
            if config
                .rules
                .is_enabled(RepoGuardRule::NoServerRsToDeskGpuiDep)
            {
                crate::manifests::check_server_rs_no_desk_gpui_deps(&config.repo_root, &mut local);
            }
            local
        });

        let bot_h = scope.spawn(|| -> Result<Vec<Violation>, String> {
            let mut local = Vec::new();
            scan_bot_walls_in_repo(
                &config.repo_root,
                config.staged_only,
                staged_ref,
                &config.rules,
                &mut local,
            )?;
            Ok(local)
        });

        let skill_h = scope.spawn(|| -> Result<Vec<Violation>, String> {
            let mut local = Vec::new();
            check_skill_catalog_parity(&config.repo_root, &config.rules, &mut local)?;
            Ok(local)
        });

        let cap_h = scope.spawn(|| -> Result<Vec<Violation>, String> {
            let mut local = Vec::new();
            if config.rules.is_enabled(RepoGuardRule::NoCapabilityNotBuilt) {
                crate::w7b1_ratchets::check_capability_not_built_repo(
                    &config.repo_root,
                    RepoGuardRule::NoCapabilityNotBuilt.as_str(),
                    &mut local,
                )?;
            }
            Ok(local)
        });

        let g3_h = scope.spawn(|| -> Vec<Violation> {
            let mut local = Vec::new();
            if config.rules.is_enabled(RepoGuardRule::NoG3SettingsPending) {
                crate::w7b1_ratchets::check_pending_file_zero(
                    &config.repo_root,
                    crate::w7b1_ratchets::G3_PENDING_PATH,
                    RepoGuardRule::NoG3SettingsPending.as_str(),
                    false,
                    &mut local,
                );
            }
            local
        });

        let class_ab_h = scope.spawn(|| -> Result<Vec<Violation>, String> {
            let mut local = Vec::new();
            if config.rules.is_enabled(RepoGuardRule::ClassABBoundary) {
                crate::w7b1_ratchets::check_class_ab_repo_isolation(&config.repo_root, &mut local)?;
            }
            Ok(local)
        });

        let ui_h = scope.spawn(|| -> Result<Vec<Violation>, String> {
            let mut targets = Vec::new();
            for sub in ["experiments/desk-gpui", "mobile"] {
                let dir = config.repo_root.join(sub);
                if !dir.is_dir() {
                    continue;
                }
                let mut ui_files = Vec::new();
                walk_dir(&dir, &config.repo_root, &mut ui_files)?;
                targets.extend(ui_files.into_iter().filter(|(_, rel)| {
                    is_checked_code_ext(rel) && (!config.staged_only || staged_ref.contains(rel))
                }));
            }
            parallel_flat_map_try(&targets, 16, |(full, rel), out| {
                if let Some(source) = read_source_lossy(full)? {
                    scan_anti_slop_source(rel, &source, false, &config.rules, out);
                }
                Ok(())
            })
        });

        let join_err = |h: thread::ScopedJoinHandle<'_, Result<Vec<Violation>, String>>| {
            h.join()
                .unwrap_or_else(|_| Err("worker thread panicked".to_string()))
        };
        let join_vec = |h: thread::ScopedJoinHandle<'_, Vec<Violation>>| {
            h.join().map_err(|_| "worker thread panicked".to_string())
        };

        (
            join_err(main_h),
            join_err(server_h),
            join_err(af_h),
            join_vec(desk_dep_h),
            join_err(bot_h),
            join_err(skill_h),
            join_err(cap_h),
            join_vec(g3_h),
            join_err(class_ab_h),
            join_err(ui_h),
        )
    });

    violations.extend(main_anti_slop?);
    violations.extend(server_anti_slop?);
    violations.extend(af_res?);
    violations.extend(desk_dep_res?);
    violations.extend(bot_res?);
    violations.extend(skill_res?);
    violations.extend(cap_res?);
    violations.extend(g3_res?);
    violations.extend(class_ab_res?);
    violations.extend(ui_anti_slop?);

    Ok(())
}

pub(crate) fn run_git(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .current_dir(repo_root)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git {args:?}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn resolve_git_merge_base(repo_root: &Path, base_branch: &str) -> Result<String, String> {
    let out = run_git(repo_root, &["merge-base", base_branch, "HEAD"])
        .map_err(|e| format!("failed to resolve merge-base against {base_branch:?}: {e}"))?;
    let sha = out.trim().to_string();
    if sha.is_empty() {
        return Err(format!("empty merge-base against {base_branch:?}"));
    }
    Ok(sha)
}

fn list_changed_files(repo_root: &Path, merge_base: &str) -> Result<BTreeSet<String>, String> {
    let mut changed = BTreeSet::new();
    let range = format!("{merge_base}..HEAD");
    for args in [
        &["diff", "--cached", "--name-only", "--diff-filter=ACMR"][..],
        &["diff", "--name-only", "--diff-filter=ACMR"],
        &["ls-files", "--others", "--exclude-standard"],
        &["diff", "--name-only", "--diff-filter=ACMR", range.as_str()],
    ] {
        changed.extend(list_git_paths(repo_root, args)?);
    }
    Ok(changed)
}

fn list_git_paths(repo_root: &Path, args: &[&str]) -> Result<Vec<String>, String> {
    Ok(run_git(repo_root, args)?
        .lines()
        .map(|l| l.trim().replace('\\', "/"))
        .filter(|l| !l.is_empty())
        .collect())
}

fn walk_dir(dir: &Path, rel_base: &Path, out: &mut Vec<(PathBuf, String)>) -> Result<(), String> {
    walk_dir_skipping(dir, rel_base, SKIP_DIRS, out)
}

pub(crate) fn walk_dir_skipping(
    dir: &Path,
    rel_base: &Path,
    skip_dirs: &[&str],
    out: &mut Vec<(PathBuf, String)>,
) -> Result<(), String> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("failed to read {}: {e}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("failed to read entry in {}: {e}", dir.display()))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let ftype = entry
            .file_type()
            .map_err(|e| format!("failed to stat {}: {e}", path.display()))?;
        if ftype.is_dir() {
            if !skip_dirs.contains(&entry.file_name().to_string_lossy().as_ref()) {
                walk_dir_skipping(&path, rel_base, skip_dirs, out)?;
            }
        } else if ftype.is_file() {
            let rel = path
                .strip_prefix(rel_base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((path, rel));
        }
    }
    Ok(())
}

pub(crate) fn read_source_lossy(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("failed to read {}: {err}", path.display())),
    }
}

fn is_checked_code_ext(rel: &str) -> bool {
    Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "ts" | "tsx" | "mts" | "cts" | "mjs" | "js" | "cjs" | "rs" | "kt" | "swift"
            )
        })
}
