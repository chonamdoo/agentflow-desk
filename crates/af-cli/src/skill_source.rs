//! Team skill sources (design §32.x `feat/1b-skill-sources`, §11 R14;
//! skill-sources r1 §2.1·§3.1·§3.3·§7.1): `af skill source add|remove|list`,
//! `af skill add <name>@<source> [<name>@<source> …]` (several subjects in
//! one transaction, skill-sources §16), `af skill sync [--refresh]`,
//! `af skill update <name>|--all [--to <ref>]`, `af skill search`, the TTY
//! picker (`af skill` alone) and `af skill completion bash|zsh`.
//!
//! Supply chain: a source is only what `team.yaml` `skill_sources[]`
//! declares (no default remote or registry exists). A git source is fetched
//! by the pinned git (`kit.json` `toolchain.git`) with the controller
//! environment plus the protocol allow-list, object checking and the user's
//! credential helper only; an `https://` tarball only by the explicitly
//! pinned curl (`--toolchain curl=<abs>`; TLS verification is curl's
//! default and is never turned off), a `file://` tarball and a path source
//! read directly. Nothing fetched runs: no checkout, no archive, no hook —
//! a git tree is read with `ls-tree`/`cat-file`, a tarball parsed here.
//! Everything goes through the safe set (`af_install::skill_source`), is
//! pinned in `team.yaml` (git `commit` + tree `digest`, tarball archive
//! `sha256` + `digest`, path `digest`) and is materialized under
//! `.agent-flow/team-skills/<name>/` in one `af_install::txn` transaction.
//! A digest that differs from the pin is never taken silently: `sync` and
//! `start` refuse, `af skill update` is the only verb that writes a new pin.
//!
//! The writing verbs are install grade (`skill_apply::ready`: leader cwd, no
//! CI principal, the install lease, no active run); `--dry-run` computes the
//! same change from the cache only — no network, no write. `source list`,
//! `search`, `completion` and the picker's reads are ordinary reads with no
//! network; the picker stages through the same staging path as `af skill
//! attach|detach`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use af_decl::edit;
use af_decl::staging::{self, Kind as StagingKind};
use af_install::fsutil::{self, Root};
use af_install::kitjson::KitRecord;
use af_install::skill_export::{BACKUPS, JOURNAL};
use af_install::skill_source::{self as ss, Entry, Tree};
use af_install::txn::{self, Change};
use serde_json::{Map, Value, json};

use crate::skill_apply::{self, TEAM};
use crate::skill_cmd::{self, Here};
use crate::skillset::Finding;
use crate::start::{self, Decls, Overrides};

type Outcome = Result<(String, u8), (String, u8)>;

const NET_TIMEOUT: Duration = Duration::from_secs(300);
const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);

// --- verbs ------------------------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
pub enum Verb {
    SourceAdd {
        id: String,
        kind: String,
        url: String,
        git_ref: Option<String>,
        sha256: Option<String>,
        dry_run: bool,
    },
    SourceRemove {
        id: String,
        dry_run: bool,
    },
    SourceList {
        json: bool,
    },
    /// `add <name>@<source> [<name>@<source> …]`: `(name, source)` in
    /// argument order, one name once; `path` only with one subject
    /// (skill-sources §16.3).
    AddFrom {
        subjects: Vec<(String, String)>,
        path: Option<String>,
        node: Option<String>,
        composition: Option<String>,
        dry_run: bool,
    },
    Sync {
        refresh: bool,
        dry_run: bool,
    },
    Update {
        name: Option<String>,
        to: Option<String>,
        dry_run: bool,
    },
    Search {
        term: Option<String>,
        names: bool,
        nodes: bool,
        json: bool,
    },
    Completion {
        shell: String,
    },
    Pick,
}

fn clean(what: &str, value: &str) -> Result<(), String> {
    match af_core::secret::secret_shaped(value) {
        Some(_) => Err(format!(
            "{what} is secret-shaped (value not shown); nothing was written"
        )),
        None => Ok(()),
    }
}

fn name_arg(value: &str) -> Result<String, String> {
    clean("the name", value)?;
    if af_decl::schema::is_name(value) {
        Ok(value.to_owned())
    } else {
        Err(format!(
            "a name must match [a-z0-9-]{{1,64}}, got {value:?}"
        ))
    }
}

/// `<name>@<source>` of `af skill add`, or `None` when `arg` is a path.
pub fn split_from(arg: &str) -> Option<(&str, &str)> {
    let (name, source) = arg.split_once('@')?;
    (!name.contains('/') && !source.contains('/')).then_some((name, source))
}

/// `af skill add <name>@<source> [<name>@<source> …] [--path <p>] [--node <n>]
/// [--composition <c>] [--dry-run]`: the subjects (the leading arguments not
/// starting with `-`) and then the options (skill-sources §16.3). A subject
/// that is a path, the same name twice, or `--path` with several subjects is
/// a usage error.
pub fn parse_add_from(subjects: &[String], rest: &[String]) -> Result<Verb, String> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for arg in subjects {
        let Some((name, source)) = split_from(arg) else {
            clean("the skill path", arg)?;
            return Err(format!(
                "add takes subjects of one form: {arg:?} is a skill directory among <name>@<source> — one `af skill add` per form"
            ));
        };
        let (name, source) = (name_arg(name)?, name_arg(source)?);
        if pairs.iter().any(|(n, _)| *n == name) {
            return Err(format!(
                "add names the skill {name:?} twice — each subject is a different skill"
            ));
        }
        pairs.push((name, source));
    }
    if pairs.is_empty() {
        return Err("add <name>@<source>".to_owned());
    }
    let (mut path, mut node, mut composition, mut dry_run) = (None, None, None, false);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--path" if path.is_none() => {
                let p = value()?;
                clean("--path", &p)?;
                if !af_decl::schema::is_rel_path(&p) {
                    return Err(format!(
                        "--path takes a normalized relative path inside the source, got {p:?}"
                    ));
                }
                path = Some(p);
            }
            "--node" if node.is_none() => {
                let n = value()?;
                clean("--node", &n)?;
                if !af_decl::skills::is_attach_target(&n) {
                    return Err(format!("--node takes a node path, got {n:?}"));
                }
                node = Some(n);
            }
            "--composition" if composition.is_none() => {
                let c = value()?;
                if !af_decl::skills::is_composition_key(&c) {
                    return Err(format!("--composition takes <id>@<version>, got {c:?}"));
                }
                composition = Some(c);
            }
            "--dry-run" if !dry_run => dry_run = true,
            other => return Err(format!("unexpected argument {other:?}")),
        }
    }
    if path.is_some() && pairs.len() > 1 {
        return Err(
            "--path names the directory of one <name>@<source>; give several subjects without it"
                .to_owned(),
        );
    }
    Ok(Verb::AddFrom {
        subjects: pairs,
        path,
        node,
        composition,
        dry_run,
    })
}

/// The verbs this module owns (`verb` is the first word after `skill`).
pub fn parse(verb: &str, rest: &[String]) -> Result<Verb, String> {
    let mut it = rest.iter();
    match verb {
        "source" => {
            let (sub, rest) = rest.split_first().ok_or("source add|remove|list")?;
            let mut it = rest.iter();
            match sub.as_str() {
                "add" => {
                    let id = match it.next() {
                        Some(n) if !n.starts_with('-') => name_arg(n)?,
                        _ => return Err("source add needs a source id".into()),
                    };
                    if matches!(id.as_str(), "kit" | "repo") {
                        return Err(format!("{id:?} is a reserved source id"));
                    }
                    let (mut kind, mut url, mut git_ref, mut sha256, mut dry_run) =
                        (None, None, None, None, false);
                    while let Some(a) = it.next() {
                        let mut value = || {
                            it.next()
                                .cloned()
                                .ok_or_else(|| format!("{a} needs a value"))
                        };
                        match a.as_str() {
                            "--kind" if kind.is_none() => {
                                let k = value()?;
                                if !matches!(k.as_str(), "git" | "tarball" | "path") {
                                    return Err(format!(
                                        "--kind is git, tarball or path, got {k:?}"
                                    ));
                                }
                                kind = Some(k);
                            }
                            "--url" if url.is_none() => {
                                let u = value()?;
                                clean("--url", &u)?;
                                url = Some(u);
                            }
                            "--ref" if git_ref.is_none() => {
                                let r = value()?;
                                if !af_decl::skills::is_ref(&r) {
                                    return Err(format!("--ref takes a git ref name, got {r:?}"));
                                }
                                git_ref = Some(r);
                            }
                            "--sha256" if sha256.is_none() => {
                                let h = value()?;
                                if !af_decl::schema::is_hex(&h, 64) {
                                    return Err("--sha256 takes 64 lowercase hex characters".into());
                                }
                                sha256 = Some(h);
                            }
                            "--dry-run" if !dry_run => dry_run = true,
                            other => return Err(format!("unexpected argument {other:?}")),
                        }
                    }
                    let kind = kind.ok_or("source add needs --kind git|tarball|path")?;
                    let url = url.ok_or("source add needs --url")?;
                    let problem = match kind.as_str() {
                        "git" => af_decl::skills::git_url_problem(&url),
                        "tarball" => af_decl::skills::tarball_url_problem(&url),
                        _ => (!af_decl::skills::is_source_path(&url)).then_some(
                            "a path source is a normalized relative path from the checkout (leading ../ allowed)",
                        ),
                    };
                    if let Some(p) = problem {
                        return Err(format!("--url {url:?}: {p}"));
                    }
                    match (kind.as_str(), &git_ref, &sha256) {
                        ("git", None, _) => return Err("a git source needs --ref".into()),
                        ("git", _, Some(_)) => {
                            return Err("--sha256 is for a tarball source".into());
                        }
                        ("tarball" | "path", Some(_), _) => {
                            return Err("--ref is for a git source".into());
                        }
                        ("path", _, Some(_)) => {
                            return Err("--sha256 is for a tarball source".into());
                        }
                        // §32.x feat/1b-freeze-defaults K3: a remote archive is
                        // never pinned from its first fetch — only `file://` and
                        // loopback `http://` bytes are.
                        ("tarball", _, None) if url.starts_with("https://") => {
                            return Err(format!(
                                "--url {url:?}: a remote https tarball source needs --sha256 <the archive's sha256> \
                                 (its first download is never pinned unchecked)"
                            ));
                        }
                        _ => {}
                    }
                    Ok(Verb::SourceAdd {
                        id,
                        kind,
                        url,
                        git_ref,
                        sha256,
                        dry_run,
                    })
                }
                "remove" => {
                    let id = match it.next() {
                        Some(n) if !n.starts_with('-') => name_arg(n)?,
                        _ => return Err("source remove needs a source id".into()),
                    };
                    let mut dry_run = false;
                    for a in it {
                        match a.as_str() {
                            "--dry-run" if !dry_run => dry_run = true,
                            other => return Err(format!("unexpected argument {other:?}")),
                        }
                    }
                    Ok(Verb::SourceRemove { id, dry_run })
                }
                "list" => match rest {
                    [] => Ok(Verb::SourceList { json: false }),
                    [j] if j == "--json" => Ok(Verb::SourceList { json: true }),
                    _ => Err("source list takes only --json".into()),
                },
                other => Err(format!("unknown source verb {other:?}")),
            }
        }
        "sync" => {
            let (mut refresh, mut dry_run) = (false, false);
            for a in it {
                match a.as_str() {
                    "--refresh" if !refresh => refresh = true,
                    "--dry-run" if !dry_run => dry_run = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::Sync { refresh, dry_run })
        }
        "update" => {
            let (mut name, mut all, mut to, mut dry_run) = (None, false, None, false);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--all" if !all && name.is_none() => all = true,
                    "--to" if to.is_none() => {
                        let r = it.next().ok_or("--to needs a ref")?;
                        if !af_decl::skills::is_ref(r) {
                            return Err(format!("--to takes a git ref name, got {r:?}"));
                        }
                        to = Some(r.clone());
                    }
                    "--dry-run" if !dry_run => dry_run = true,
                    n if !n.starts_with('-') && name.is_none() && !all => {
                        name = Some(name_arg(n)?);
                    }
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            if name.is_none() && !all {
                return Err("update needs a skill name or --all".into());
            }
            Ok(Verb::Update { name, to, dry_run })
        }
        "search" => {
            let (mut term, mut names, mut nodes, mut json) = (None, false, false, false);
            for a in it {
                match a.as_str() {
                    "--json" if !json => json = true,
                    "--names" if !names && !nodes => names = true,
                    "--nodes" if !nodes && !names => nodes = true,
                    t if !t.starts_with('-') && term.is_none() => term = Some(t.to_owned()),
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            if term.is_none() && !names && !nodes {
                return Err("search needs a term (or --names [<prefix>] / --nodes)".into());
            }
            Ok(Verb::Search {
                term,
                names,
                nodes,
                json,
            })
        }
        "completion" => match rest {
            [s] if s == "bash" || s == "zsh" => Ok(Verb::Completion { shell: s.clone() }),
            _ => Err("completion takes bash or zsh".into()),
        },
        other => Err(format!("unknown verb {other:?}")),
    }
}

pub fn run(verb: &Verb) -> Outcome {
    match verb {
        Verb::SourceAdd { .. } => source_add(verb),
        Verb::SourceRemove { id, dry_run } => source_remove(id, *dry_run),
        Verb::SourceList { json } => source_list(*json),
        Verb::AddFrom { .. } => add_from(verb),
        Verb::Sync { refresh, dry_run } => sync(*refresh, *dry_run),
        Verb::Update { name, to, dry_run } => update(name.as_deref(), to.as_deref(), *dry_run),
        Verb::Search {
            term,
            names,
            nodes,
            json,
        } => search(term.as_deref(), *names, *nodes, *json),
        Verb::Completion { shell } => Ok((completion(shell), 0)),
        Verb::Pick => pick(),
    }
}

fn line(v: &Value) -> String {
    skill_cmd::line(v)
}

fn finding(code: &'static str, message: impl Into<String>) -> Finding {
    Finding {
        code,
        message: message.into(),
        refusal: None,
        reason: None,
    }
}

// --- the declared model --------------------------------------------------------------------------

/// A declared `skill_sources[]` entry.
#[derive(Clone, Debug)]
pub(crate) struct Source {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) url: String,
    pub(crate) git_ref: Option<String>,
    pub(crate) sha256: Option<String>,
}

/// A `team.yaml` `skills[]` entry from a declared source (the pin).
#[derive(Clone, Debug)]
pub(crate) struct Pin {
    pub(crate) name: String,
    pub(crate) source: String,
    pub(crate) path: String,
    pub(crate) commit: Option<String>,
    pub(crate) digest: String,
}

pub(crate) fn sources(decls: &Decls) -> Vec<Source> {
    decls
        .team
        .as_ref()
        .and_then(|t| t.skills["skill_sources"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            Some(Source {
                id: s["id"].as_str()?.to_owned(),
                kind: s["kind"].as_str()?.to_owned(),
                url: s["url"].as_str()?.to_owned(),
                git_ref: s["ref"].as_str().map(str::to_owned),
                sha256: s["sha256"].as_str().map(str::to_owned),
            })
        })
        .collect()
}

pub(crate) fn pins(decls: &Decls) -> Vec<Pin> {
    decls
        .team
        .as_ref()
        .and_then(|t| t.skills["skills"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|s| !matches!(s["source"].as_str(), Some("kit" | "repo")))
        .filter_map(|s| {
            Some(Pin {
                name: s["name"].as_str()?.to_owned(),
                source: s["source"].as_str()?.to_owned(),
                path: s["path"].as_str()?.to_owned(),
                commit: s["commit"].as_str().map(str::to_owned),
                digest: s["digest"].as_str()?.to_owned(),
            })
        })
        .collect()
}

// --- tools -------------------------------------------------------------------------------------------

/// The pinned tools of an installation.
pub(crate) struct Tools {
    git: Option<PathBuf>,
    gitconfig: PathBuf,
    curl: Option<PathBuf>,
}

impl Tools {
    pub(crate) fn of(record: &KitRecord, common: &Path) -> Tools {
        Tools {
            git: record.toolchain_path("git"),
            gitconfig: common.join("agent-flow").join("gitconfig"),
            curl: record.toolchain_path("curl"),
        }
    }

    fn git(&self) -> Result<&Path, String> {
        self.git.as_deref().ok_or_else(|| {
            "git is not pinned in kit.json (toolchain.git); rerun `af install` with git on PATH"
                .to_owned()
        })
    }
}

const NET_ENV: [&str; 17] = [
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "CURL_CA_BUNDLE",
    "GIT_SSL_CAINFO",
    "GIT_SSL_CAPATH",
    "REQUESTS_CA_BUNDLE",
    "SSH_AUTH_SOCK",
    "XDG_CONFIG_HOME",
    "USER",
];

/// Run `program args` with `env`, feeding `input`, bounded in time; stdout
/// is capped at `cap` bytes (over = an error).
fn spawn(
    mut command: Command,
    what: &str,
    input: Option<Vec<u8>>,
    timeout: Duration,
    cap: usize,
) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("{what}: cannot run: {e}"))?;
    let writer = input.map(|bytes| {
        let mut stdin = child.stdin.take().expect("piped");
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        })
    });
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let out = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(cap as u64 + 1).read_to_end(&mut buf);
        buf
    });
    let err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.take(64 * 1024).read_to_end(&mut buf);
        buf
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{what}: timed out"));
            }
        }
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    if out.len() > cap {
        return Err(format!("{what}: output over {cap} bytes"));
    }
    Ok((status.code().unwrap_or(-1), out, err))
}

fn first_error(err: &[u8]) -> String {
    String::from_utf8_lossy(err)
        .lines()
        .find(|l| !l.starts_with("hint:") && !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_owned()
}

/// The user's own `credential.helper` values (the one user setting the
/// application layer's git takes, skill-sources r1 §7.1): read, never run here.
fn credential_helpers(
    git: &Path,
    env_var: &impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<String> {
    let mut command = Command::new(git);
    command
        .args(["config", "--global", "--get-all", "credential.helper"])
        .current_dir("/")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    for key in ["HOME", "XDG_CONFIG_HOME"] {
        if let Some(v) = env_var(key) {
            command.env(key, v);
        }
    }
    match spawn(command, "git config", None, LOCAL_TIMEOUT, 64 * 1024) {
        Ok((0, out, _)) => String::from_utf8_lossy(&out)
            .lines()
            .map(str::to_owned)
            .filter(|l| !l.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// The pinned git with the controller environment (`crate::gitctl`); a
/// network call adds the protocol allow-list, object checking, TLS
/// verification, batch ssh and the user's credential helper.
fn git(
    tools: &Tools,
    args: &[&str],
    input: Option<Vec<u8>>,
    net: bool,
) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    let (command, what) = build_git_command(tools, args, net, &|k| std::env::var_os(k))?;
    spawn(
        command,
        &what,
        input,
        if net { NET_TIMEOUT } else { LOCAL_TIMEOUT },
        ss::MAX_ARCHIVE,
    )
}

fn build_git_command(
    tools: &Tools,
    args: &[&str],
    net: bool,
    env_var: &impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<(Command, String), String> {
    let path = tools.git()?;
    let mut command = Command::new(path);
    command.args(crate::gitctl::CONFIG);
    let helpers = if net {
        credential_helpers(path, env_var)
    } else {
        Vec::new()
    };
    if net {
        for c in [
            "protocol.allow=never",
            "protocol.https.allow=always",
            "protocol.ssh.allow=always",
            "protocol.file.allow=always",
            "http.sslVerify=true",
            "transfer.fsckObjects=true",
            "fetch.fsckObjects=true",
            "submodule.recurse=false",
            "core.sshCommand=ssh -o BatchMode=yes",
            "credential.helper=",
        ] {
            command.args(["-c", c]);
        }
        for h in &helpers {
            command.arg("-c").arg(format!("credential.helper={h}"));
        }
    }
    command
        .args(args)
        .current_dir("/")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(
            "GIT_CONFIG_GLOBAL",
            if tools.gitconfig.is_file() {
                tools.gitconfig.as_os_str()
            } else {
                std::ffi::OsStr::new("/dev/null")
            },
        );
    if let Some(home) = env_var("HOME") {
        command.env("HOME", home);
    }
    if net {
        for key in NET_ENV {
            if let Some(v) = env_var(key) {
                command.env(key, v);
            }
        }
    }
    let what = format!(
        "git {}",
        args.iter().find(|a| !a.starts_with('-')).unwrap_or(&"")
    );
    Ok((command, what))
}

fn git_ok(
    tools: &Tools,
    args: &[&str],
    input: Option<Vec<u8>>,
    net: bool,
) -> Result<Vec<u8>, String> {
    let (code, out, err) = git(tools, args, input, net)?;
    if code == 0 {
        Ok(out)
    } else {
        Err(format!(
            "git {} exited {code}: {}",
            args.iter().find(|a| !a.starts_with('-')).unwrap_or(&""),
            first_error(&err)
        ))
    }
}

// --- the cache ---------------------------------------------------------------------------------------

/// `<state root>/skill-cache/` (0700; a symlinked, foreign or group/other
/// writable directory is refused, #161). `create` makes it; otherwise an
/// absent cache is `Ok(None)`.
pub(crate) fn cache_dir(create: bool) -> Result<Option<PathBuf>, String> {
    let state = af_install::state_root::state_root(&af_install::state_root::Env::from_process())?;
    let cache = state.join("skill-cache");
    let dirs = [
        state.clone(),
        cache.clone(),
        cache.join("git"),
        cache.join("tarball"),
    ];
    if create {
        if let Some(parent) = state.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("state root: {e}"))?;
        }
        for d in &dirs {
            if std::fs::symlink_metadata(d).is_err() {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new()
                    .mode(0o700)
                    .create(d)
                    .map_err(|e| format!("{}: {e}", d.display()))?;
            }
        }
    }
    for d in &dirs {
        if std::fs::symlink_metadata(d).is_err() {
            return if create {
                Err(format!("{}: could not be made", d.display()))
            } else {
                Ok(None)
            };
        }
        if let Some(why) = start::unsafe_dir(d) {
            return Err(format!("unsafe skill cache: {why}"));
        }
    }
    Ok(Some(cache))
}

fn key(text: &str, n: usize) -> String {
    fsutil::sha256_hex(text.as_bytes())[..n].to_owned()
}

/// The bare repository caching a git source URL (keyed by the URL, never
/// by the team-local id: two sources with one id never share objects).
fn git_cache(cache: &Path, url: &str) -> PathBuf {
    cache.join("git").join(format!("{}.git", key(url, 32)))
}

fn ref_name(r: &str) -> String {
    format!("refs/af/r/{}", key(r, 16))
}

/// Hold the cache lock of `repo` for `f` (concurrent fetches from several
/// repositories of one user serialize per URL).
const CACHE_BUSY_PREFIX: &str = "busy: ";

fn cache_busy_err(why: &str) -> Option<(String, u8)> {
    why.starts_with(CACHE_BUSY_PREFIX)
        .then(|| (why.to_owned(), 3))
}

fn locked<T>(repo: &Path, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let path = repo.with_extension("lock");
    let deadline =
        std::time::Instant::now() + crate::seams::lock_deadline(std::time::Duration::from_secs(60));
    let lock = crate::control::TimedLock::acquire_until(
        &path,
        "skill-source",
        deadline,
        crate::control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        crate::control::LockError::Busy(m) => format!("{CACHE_BUSY_PREFIX}{m}"),
        crate::control::LockError::Io(ioe) => format!("{}: {ioe}", path.display()),
    })?;
    lock.verify_lock_inode()
        .map_err(|ioe| format!("{}: {ioe}", path.display()))?;
    f()
}

fn ensure_repo(tools: &Tools, repo: &Path) -> Result<(), String> {
    if repo.join("HEAD").is_file() {
        return Ok(());
    }
    let dir = repo.to_string_lossy().into_owned();
    git_ok(tools, &["init", "--bare", "--quiet", &dir], None, false).map(drop)
}

fn has_commit(tools: &Tools, repo: &Path, commit: &str) -> bool {
    let dir = format!("--git-dir={}", repo.display());
    let spec = format!("{commit}^{{commit}}");
    matches!(
        git(tools, &[&dir, "cat-file", "-e", &spec], None, false),
        Ok((0, _, _))
    )
}

fn rev(tools: &Tools, repo: &Path, name: &str) -> Option<String> {
    let dir = format!("--git-dir={}", repo.display());
    let spec = format!("{name}^{{commit}}");
    match git(
        tools,
        &[
            &dir,
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &spec,
        ],
        None,
        false,
    ) {
        Ok((0, out, _)) => Some(String::from_utf8_lossy(&out).trim().to_owned()),
        _ => None,
    }
}

/// Fetch `r` of `url` into the cache; the commit it names.
fn fetch_ref(tools: &Tools, cache: &Path, url: &str, r: &str) -> Result<String, String> {
    let repo = git_cache(cache, url);
    locked(&repo, || {
        ensure_repo(tools, &repo)?;
        let dir = format!("--git-dir={}", repo.display());
        let spec = format!("+{r}:{}", ref_name(r));
        git_ok(
            tools,
            &[
                &dir,
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--end-of-options",
                url,
                &spec,
            ],
            None,
            true,
        )
        .map_err(|e| format!("fetching {r} of {url}: {e}"))?;
        let commit = rev(tools, &repo, &ref_name(r))
            .ok_or_else(|| format!("{r} of {url} does not name a commit"))?;
        let keep = format!("refs/af/c/{commit}");
        git_ok(tools, &[&dir, "update-ref", &keep, &commit], None, false)?;
        Ok(commit)
    })
}

/// Make the pinned `commit` of `url` present: by its id, else through `r`.
fn fetch_commit(
    tools: &Tools,
    cache: &Path,
    url: &str,
    commit: &str,
    r: Option<&str>,
) -> Result<(), String> {
    let repo = git_cache(cache, url);
    let by_id = locked(&repo, || {
        ensure_repo(tools, &repo)?;
        let dir = format!("--git-dir={}", repo.display());
        let spec = format!("+{commit}:refs/af/c/{commit}");
        git_ok(
            tools,
            &[
                &dir,
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--end-of-options",
                url,
                &spec,
            ],
            None,
            true,
        )
        .map(drop)
    });
    if let Err(ref e) = by_id
        && e.starts_with(CACHE_BUSY_PREFIX)
    {
        return Err(e.clone());
    }
    if has_commit(tools, &repo, commit) {
        return Ok(());
    }
    if let Some(r) = r {
        fetch_ref(tools, cache, url, r)?;
        if has_commit(tools, &repo, commit) {
            return Ok(());
        }
    }
    Err(match by_id {
        Err(e) => format!("the pinned commit {commit} could not be fetched from {url}: {e}"),
        Ok(()) => format!("the pinned commit {commit} is not at {url}"),
    })
}

/// The entries of `commit:path` (a tree), read with `ls-tree`/`cat-file` —
/// never a checkout: no attribute, filter, hook or submodule runs.
fn git_entries(tools: &Tools, repo: &Path, commit: &str, path: &str) -> Result<Vec<Entry>, String> {
    let dir = format!("--git-dir={}", repo.display());
    let treeish = if path == "." {
        format!("{commit}^{{tree}}")
    } else {
        format!("{commit}:{path}")
    };
    let kind = git_ok(tools, &[&dir, "cat-file", "-t", &treeish], None, false)
        .map_err(|_| format!("{path:?} is not in commit {commit}"))?;
    if String::from_utf8_lossy(&kind).trim() != "tree" {
        return Err(format!("{path:?} in commit {commit} is not a directory"));
    }
    let listing = git_ok(
        tools,
        &[&dir, "ls-tree", "-r", "-z", "-l", &treeish],
        None,
        false,
    )?;
    let mut entries = Vec::new();
    let mut wanted: Vec<(usize, String)> = Vec::new();
    let (mut total, mut files) = (0usize, 0usize);
    for record in listing.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let text = String::from_utf8(record.to_vec()).map_err(|_| "a path that is not UTF-8")?;
        let (meta, name) = text.split_once('\t').ok_or("unexpected ls-tree output")?;
        let fields: Vec<&str> = meta.split_whitespace().collect();
        let [mode, _, oid, size] = fields.as_slice() else {
            return Err("unexpected ls-tree output".into());
        };
        let kind = match *mode {
            "100644" | "100755" => ss::Kind::File,
            "120000" => ss::Kind::Symlink,
            "160000" => ss::Kind::Submodule,
            "040000" => ss::Kind::Dir,
            other => ss::Kind::Other(format!("git mode {other}")),
        };
        if kind == ss::Kind::File {
            let size: usize = size.parse().map_err(|_| "unexpected ls-tree size")?;
            if size > ss::MAX_FILE {
                return Err(format!(
                    "{name}: {size} bytes is over the {}-byte file cap",
                    ss::MAX_FILE
                ));
            }
            total += size;
            files += 1;
            if total > ss::MAX_SKILL || files > ss::MAX_FILES {
                return Err("the skill is over the size or file-count cap".into());
            }
            wanted.push((entries.len(), (*oid).to_owned()));
        }
        entries.push(Entry {
            path: name.to_owned(),
            kind,
            bytes: Vec::new(),
        });
    }
    if !wanted.is_empty() {
        let input: Vec<u8> = wanted
            .iter()
            .flat_map(|(_, oid)| format!("{oid}\n").into_bytes())
            .collect();
        let out = git_ok(tools, &[&dir, "cat-file", "--batch"], Some(input), false)?;
        let mut at = 0usize;
        for (index, oid) in &wanted {
            let nl = out[at..]
                .iter()
                .position(|b| *b == b'\n')
                .ok_or("unexpected cat-file output")?;
            let header = String::from_utf8_lossy(&out[at..at + nl]).into_owned();
            let parts: Vec<&str> = header.split(' ').collect();
            let [got, "blob", size] = parts.as_slice() else {
                return Err(format!("cat-file: {oid}: {header}"));
            };
            if got != oid {
                return Err("cat-file answered another object".into());
            }
            let size: usize = size.parse().map_err(|_| "cat-file size")?;
            let body = out
                .get(at + nl + 1..at + nl + 1 + size)
                .ok_or("cat-file output ends early")?;
            entries[*index].bytes = body.to_vec();
            at += nl + 1 + size + 1;
        }
    }
    Ok(entries)
}

/// The skill directories of a cached commit (search, `add` without `--path`).
fn git_skill_dirs(tools: &Tools, repo: &Path, commit: &str) -> Result<Vec<String>, String> {
    let dir = format!("--git-dir={}", repo.display());
    let out = git_ok(
        tools,
        &[&dir, "ls-tree", "-r", "-z", "--name-only", commit],
        None,
        false,
    )?;
    let entries: Vec<Entry> = out
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .map(|r| Entry {
            path: String::from_utf8_lossy(r).into_owned(),
            kind: ss::Kind::File,
            bytes: Vec::new(),
        })
        .collect();
    Ok(ss::skill_dirs(&entries))
}

/// `git ls-remote <url> <ref>` — the commit the remote ref names now, read
/// without writing anything (`doctor --refresh`).
pub(crate) fn remote_commit(tools: &Tools, url: &str, r: &str) -> Result<Option<String>, String> {
    let out = git_ok(
        tools,
        &["ls-remote", "--end-of-options", url, r],
        None,
        true,
    )?;
    let text = String::from_utf8_lossy(&out);
    // A tag lists `<oid> refs/tags/x` and its peeled `<oid> refs/tags/x^{}`.
    let mut best: Option<String> = None;
    for row in text.lines() {
        let mut parts = row.split('\t');
        let (Some(oid), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        if name.ends_with("^{}") || best.is_none() {
            best = Some(oid.to_owned());
        }
    }
    Ok(best)
}

// --- tarballs ----------------------------------------------------------------------------------------

/// The archive bytes at `url`: `file://` read directly, `https://` (and
/// loopback `http://`) through the pinned curl — no curlrc, the proxy and CA
/// bundle of the environment, redirects to `https://` only, TLS verified.
pub(crate) fn download(tools: &Tools, url: &str) -> Result<Vec<u8>, String> {
    if let Some(path) = url.strip_prefix("file://") {
        let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{url}: {e}"))?;
        if !meta.is_file() {
            return Err(format!("{url}: not a regular file"));
        }
        if meta.len() as usize > ss::MAX_ARCHIVE {
            return Err(format!(
                "{url}: over the {}-byte archive cap",
                ss::MAX_ARCHIVE
            ));
        }
        return std::fs::read(path).map_err(|e| format!("{url}: {e}"));
    }
    let command = build_curl_command(tools, url, &|k| std::env::var_os(k))?;
    let (code, out, err) = spawn(command, "curl", None, NET_TIMEOUT, ss::MAX_ARCHIVE)?;
    if code != 0 {
        return Err(format!("{url}: curl exited {code}: {}", first_error(&err)));
    }
    Ok(out)
}

fn build_curl_command(
    tools: &Tools,
    url: &str,
    env_var: &impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Command, String> {
    let curl = tools.curl.as_deref().ok_or_else(|| {
        format!(
            "{url}: an https tarball is fetched by a pinned curl — run `af install --toolchain curl=<abs path>` (nothing searches PATH for it)"
        )
    })?;
    let proto = if url.starts_with("http://") {
        "=http"
    } else {
        "=https"
    };
    let mut command = Command::new(curl);
    command
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            proto,
            "--proto-redir",
            "=https",
            "--max-redirs",
            "5",
            "--max-filesize",
            &ss::MAX_ARCHIVE.to_string(),
            "--max-time",
            "300",
            "--output",
            "-",
            "--url",
            url,
        ])
        .current_dir("/")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C");
    for k in NET_ENV {
        if let Some(v) = env_var(k) {
            command.env(k, v);
        }
    }
    Ok(command)
}

fn tarball_cache(cache: &Path, sha: &str) -> PathBuf {
    cache.join("tarball").join(sha)
}

/// The archive of a tarball source: from the cache by its pinned sha256,
/// else fetched (when `fetch`) and checked against the pin — a different
/// digest is never taken (only `af skill update` writes a new pin).
fn tarball(
    tools: &Tools,
    cache: Option<&Path>,
    src: &Source,
    fetch: bool,
) -> Result<(Vec<u8>, Option<Value>), String> {
    let pinned = src.sha256.as_deref().unwrap_or("");
    if let Some(c) = cache
        && let Ok(Some(bytes)) = fsutil::read_regular(&tarball_cache(c, pinned))
        && fsutil::sha256_hex(&bytes) == pinned
    {
        return Ok((bytes, None));
    }
    if !fetch {
        return Err(format!(
            "source {:?}: the archive {} is not in the skill cache (`af skill sync` fetches it from {})",
            src.id,
            &pinned[..12.min(pinned.len())],
            src.url
        ));
    }
    let bytes = download(tools, &src.url)?;
    let got = fsutil::sha256_hex(&bytes);
    if got != pinned {
        return Err(format!(
            "source {:?}: the archive at {} has sha256 {} but team.yaml pins {} — a changed archive is never taken silently; `af skill update --all` records a new pin",
            src.id,
            src.url,
            &got[..12],
            &pinned[..12.min(pinned.len())]
        ));
    }
    if let Some(c) = cache {
        store_tarball(c, &got, &bytes)?;
    }
    Ok((
        bytes,
        Some(json!({"source": src.id, "kind": "tarball", "url": src.url, "sha256": got})),
    ))
}

fn store_tarball(cache: &Path, sha: &str, bytes: &[u8]) -> Result<(), String> {
    let root = Root::open(cache).map_err(|e| format!("skill cache: {e}"))?;
    let rel = format!("tarball/{sha}");
    match root.read(Path::new(&rel)) {
        Ok(Some(b)) if b == bytes => Ok(()),
        Ok(existing) => {
            let expect = existing.as_deref().map(fsutil::sha256_hex);
            root.write_checked(Path::new(&rel), bytes, 0o600, Some(expect.as_deref()))
                .map_err(|e| format!("skill cache: {e}"))
        }
        Err(e) => Err(format!("skill cache: {e}")),
    }
}

// --- path sources ------------------------------------------------------------------------------------

/// The directory of a path source (`url` relative to the leader, `..`
/// resolved lexically).
fn path_base(leader: &Path, url: &str) -> PathBuf {
    let mut out = leader.to_path_buf();
    for c in Path::new(url).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
            _ => {}
        }
    }
    out
}

fn path_entries(leader: &Path, src: &Source, path: &str) -> Result<Vec<Entry>, String> {
    let base = path_base(leader, &src.url);
    let rel = if path == "." { "" } else { path };
    ss::dir_entries(&base, rel)
        .map_err(|e| format!("source {:?}: {e}", src.id))?
        .ok_or_else(|| {
            format!(
                "source {:?}: {path:?} does not exist below {}",
                src.id, src.url
            )
        })
}

// --- one pin's tree ----------------------------------------------------------------------------------

/// The checked tree of `path` in source `src` at `commit` (git), with what
/// was fetched for it. `fetch` = absent pinned objects may be fetched from
/// the declared URL; otherwise the cache only.
fn pin_tree(
    tools: &Tools,
    cache: Option<&Path>,
    leader: &Path,
    src: &Source,
    path: &str,
    commit: Option<&str>,
    fetch: bool,
) -> Result<(Tree, Vec<Value>), String> {
    let mut fetched = Vec::new();
    let entries = match src.kind.as_str() {
        "git" => {
            let commit = commit.ok_or("a git pin without a commit")?;
            let cache = cache.ok_or_else(|| {
                format!(
                    "source {:?}: commit {} is not in the skill cache (there is none yet; `af skill sync` fetches it from {})",
                    src.id,
                    &commit[..12.min(commit.len())],
                    src.url
                )
            })?;
            let repo = git_cache(cache, &src.url);
            if !has_commit(tools, &repo, commit) {
                if !fetch {
                    return Err(format!(
                        "source {:?}: commit {} is not in the skill cache (`af skill sync` fetches it from {})",
                        src.id,
                        &commit[..12],
                        src.url
                    ));
                }
                fetch_commit(tools, cache, &src.url, commit, src.git_ref.as_deref())?;
                fetched.push(
                    json!({"source": src.id, "kind": "git", "url": src.url, "commit": commit}),
                );
            }
            git_entries(tools, &repo, commit, path)
                .map_err(|e| format!("source {:?}: {e}", src.id))?
        }
        "tarball" => {
            let (bytes, row) = tarball(tools, cache, src, fetch)?;
            fetched.extend(row);
            let all = ss::tar_entries(&bytes).map_err(|e| format!("source {:?}: {e}", src.id))?;
            let prefix = if path == "." { "" } else { path };
            let below = ss::below(&all, prefix);
            if below.is_empty() {
                return Err(format!(
                    "source {:?}: {path:?} is not in the archive",
                    src.id
                ));
            }
            below
        }
        _ => path_entries(leader, src, path)?,
    };
    let tree = ss::safe_tree(entries)
        .map_err(|e| format!("source {:?} {path}: refused by the safe set: {e}", src.id))?;
    Ok((tree, fetched))
}

// --- materialization ---------------------------------------------------------------------------------

/// A copy on disk: its regular files and its directories.
type Disk = (BTreeMap<String, Vec<u8>>, Vec<String>);

struct Plan {
    changes: Vec<Change>,
    prune: Vec<String>,
    rows: Vec<Value>,
}

fn record_of(root: &Root) -> (Option<Vec<u8>>, Map<String, Value>) {
    let bytes = root.read(Path::new(ss::RECORD)).ok().flatten();
    let skills = bytes
        .as_deref()
        .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        .filter(|v| v["schema"] == 1)
        .and_then(|v| v["skills"].as_object().cloned())
        .unwrap_or_default();
    (bytes, skills)
}

/// The changes that make `.agent-flow/team-skills/<name>/` hold exactly
/// `desired[name]` (files 0644; a replaced or removed file is backed up
/// byte for byte first), drop the recorded copies of `remove`, and update
/// the record. A non-regular entry inside a copy is refused (it is never
/// followed or replaced).
fn plan_materialize(
    root: &Root,
    leader: &Path,
    desired: &[(String, (Tree, Value))],
    remove: &BTreeSet<String>,
) -> Result<Plan, String> {
    let (record_bytes, mut record) = record_of(root);
    let mut plan = Plan {
        changes: Vec::new(),
        prune: Vec::new(),
        rows: Vec::new(),
    };
    let disk = |name: &str| -> Result<Disk, String> {
        let rel = format!("{}/{name}", ss::MATERIAL_DIR);
        let mut files = BTreeMap::new();
        let mut dirs = vec![rel.clone()];
        for e in ss::dir_entries(leader, &rel)?.unwrap_or_default() {
            match e.kind {
                ss::Kind::File => {
                    files.insert(e.path, e.bytes);
                }
                ss::Kind::Dir => dirs.push(format!("{rel}/{}", e.path)),
                _ => {
                    return Err(format!(
                        "{rel}/{}: not a regular file — it is never followed or replaced; move it out of {rel}/ and run the verb again",
                        e.path
                    ));
                }
            }
        }
        Ok((files, dirs))
    };
    for (name, (tree, rec)) in desired {
        let rel = format!("{}/{name}", ss::MATERIAL_DIR);
        let (files, dirs) = disk(name)?;
        let mut changed = false;
        for (p, bytes) in tree {
            if files.get(p) != Some(bytes) {
                let before = files.get(p).cloned();
                plan.changes.push(Change {
                    path: format!("{rel}/{p}"),
                    backup: before.is_some(),
                    before,
                    after: Some(bytes.clone()),
                    mode: 0o644,
                });
                changed = true;
            }
        }
        for (p, bytes) in &files {
            if !tree.contains_key(p) {
                plan.changes.push(Change {
                    path: format!("{rel}/{p}"),
                    before: Some(bytes.clone()),
                    after: None,
                    mode: 0o644,
                    backup: true,
                });
                changed = true;
            }
        }
        let mut dirs = dirs;
        dirs.retain(|d| d != &rel);
        af_core::sort::by_depth_desc(&mut dirs);
        plan.prune.extend(dirs);
        plan.rows.push(json!({
            "name": name, "path": rel, "digest": rec["digest"], "files": tree.len(),
            "status": if !changed { "same" } else if files.is_empty() { "created" } else { "updated" },
        }));
        record.insert(name.clone(), rec.clone());
    }
    for name in remove {
        if desired.iter().any(|(k, _)| k == name) || !record.contains_key(name) {
            continue;
        }
        let rel = format!("{}/{name}", ss::MATERIAL_DIR);
        let (files, mut dirs) = disk(name)?;
        for (p, bytes) in files {
            plan.changes.push(Change {
                path: format!("{rel}/{p}"),
                before: Some(bytes),
                after: None,
                mode: 0o644,
                backup: true,
            });
        }
        af_core::sort::by_depth_desc(&mut dirs);
        plan.prune.extend(dirs);
        plan.rows
            .push(json!({"name": name, "path": rel, "digest": null, "status": "removed"}));
        record.remove(name);
    }
    let after = if record.is_empty() && record_bytes.is_none() {
        None
    } else {
        Some(fsutil::json_bytes(&json!({"schema": 1, "skills": record})))
    };
    if after != record_bytes {
        plan.changes.push(Change {
            path: ss::RECORD.to_owned(),
            before: record_bytes,
            after,
            mode: 0o600,
            backup: false,
        });
    }
    Ok(plan)
}

fn record_entry(src: &Source, pin_path: &str, commit: Option<&str>, tree: &Tree) -> Value {
    json!({
        "source": src.id, "kind": src.kind, "url": src.url, "path": pin_path,
        "commit": commit, "digest": ss::tree_digest(tree), "files": ss::file_rows(tree),
    })
}

/// The recorded team-skill copies (`doctor`, `skill_apply` remove).
pub(crate) fn recorded(leader: &Path) -> Map<String, Value> {
    match Root::open(leader) {
        Ok(root) => record_of(&root).1,
        Err(_) => Map::new(),
    }
}

/// The materialization changes of `af skill remove <name>` for a team-source
/// skill (its recorded copy, backed up first), or nothing.
pub(crate) fn removal(
    root: &Root,
    leader: &Path,
    name: &str,
) -> Result<(Vec<Change>, Vec<String>), String> {
    let remove: BTreeSet<String> = af_core::sort::btree_set([name.to_owned()]);
    let plan = plan_materialize(root, leader, &[], &remove)?;
    Ok((plan.changes, plan.prune))
}

// --- the shared write path --------------------------------------------------------------------------

fn push_tree(trees: &mut Vec<(String, (Tree, Value))>, name: String, tree: Tree, rec: Value) {
    if let Some((_, slot)) = trees.iter_mut().find(|(k, _)| *k == name) {
        *slot = (tree, rec);
    } else {
        trees.push((name, (tree, rec)));
    }
}

struct Job<'a> {
    verb: &'static str,
    dry_run: bool,
    r: &'a skill_apply::Ready,
    team_before: Option<Vec<u8>>,
    team_after: Option<String>,
    trees: Vec<(String, (Tree, Value))>,
    remove: BTreeSet<String>,
    ops: Vec<Value>,
    fetched: Vec<Value>,
    warnings: Vec<Finding>,
    errors: Vec<Finding>,
    composition: Option<String>,
    extra: Map<String, Value>,
    /// `add` with several subjects: edit the declaration for the subjects
    /// that resolved although another has an error, so the end set is judged
    /// and its errors reported too (nothing is written; skill-sources §16.3).
    collect: bool,
}

impl<'a> Job<'a> {
    fn new(
        verb: &'static str,
        dry_run: bool,
        r: &'a skill_apply::Ready,
    ) -> Result<Self, (String, u8)> {
        let team_before = skill_apply::read_decl(&r.root, TEAM)?;
        Ok(Job {
            verb,
            dry_run,
            r,
            team_after: None,
            team_before,
            trees: Vec::new(),
            remove: BTreeSet::new(),
            ops: Vec::new(),
            fetched: Vec::new(),
            warnings: Vec::new(),
            errors: Vec::new(),
            composition: None,
            extra: Map::new(),
            collect: false,
        })
    }

    fn team_text(&mut self) -> Result<String, Finding> {
        if let Some(t) = &self.team_after {
            return Ok(t.clone());
        }
        match &self.team_before {
            None => Ok("schema: 1\n".to_owned()),
            Some(b) => String::from_utf8(b.clone())
                .map_err(|_| skill_apply::edit_refusal(TEAM, "not UTF-8")),
        }
    }

    fn edit(&mut self, f: impl FnOnce(&str) -> Result<String, String>) {
        if !self.errors.is_empty() && !self.collect {
            return;
        }
        match self.team_text() {
            Ok(text) => match f(&text) {
                Ok(new) => self.team_after = Some(new),
                Err(why) => self.errors.push(skill_apply::edit_refusal(TEAM, &why)),
            },
            Err(f) => self.errors.push(f),
        }
    }

    /// Check (the next start's resolution, with the planned team.yaml and
    /// copies) and commit; one line of JSON. For `add`, `warnings` also
    /// carries what that resolution adds and W-S8 (skill-sources §16.3); the
    /// other verbs' output is unchanged.
    fn finish(mut self, decls: &Decls) -> Outcome {
        let h = &self.r.h;
        let staged = decls.skills_staging.clone();
        let mut resolved = json!({"before": null, "after": null});
        let mut treatment = json!({"before": null, "after": null});
        // `add` judges the end set of the subjects that did resolve even when
        // another subject has its own error, so every error is reported
        // (skill-sources §16.3); such a refusal says nothing else of it.
        let refused_early = !self.errors.is_empty();
        if self.errors.is_empty() || (self.verb == "add" && !self.trees.is_empty()) {
            let team = self
                .team_after
                .as_ref()
                .map(|t| t.clone().into_bytes())
                .or_else(|| self.team_before.clone());
            let over = Overrides {
                team,
                skills_local: decls.skills_local_bytes.clone(),
                skills_staging: staged.clone(),
                team_trees: af_core::sort::btree_map(
                    self.trees.iter().map(|(n, (t, _))| (n.clone(), t.clone())),
                ),
                stacks: None,
            };
            match start::declarations_with(&h.leader, &h.common, Some(&over)) {
                Err(e) => self.errors.push(finding(
                    "declaration",
                    format!("the edited team.yaml does not read: {e}"),
                )),
                Ok(new) => match skill_cmd::target(&new, self.composition.as_deref()) {
                    // `add_from` already said it for the same composition (once,
                    // whatever the number of subjects; skill-sources §16.4 B4·B8).
                    Err((why, _)) => {
                        let f = finding("V25", why);
                        if !self.errors.contains(&f) {
                            self.errors.push(f);
                        }
                    }
                    Ok(t) => {
                        let before = skill_cmd::full(h, decls, &t, &staged);
                        let after = skill_cmd::full(h, &new, &t, &staged);
                        // A copy this verb writes must resolve; any other new error refuses.
                        for f in skill_apply::new_errors(&before, &after) {
                            self.errors.push(f);
                        }
                        for f in &after.errors {
                            if f.refusal == Some("skills_out_of_sync")
                                && self
                                    .trees
                                    .iter()
                                    .any(|(n, _)| f.message.contains(&format!("{n:?}")))
                                && !self.errors.contains(f)
                            {
                                self.errors.push(f.clone());
                            }
                        }
                        if self.verb == "add" && self.errors.is_empty() {
                            // skill-sources §16.3: the warnings of the
                            // resolution this change adds (code + message,
                            // as the staging layer — a node it does not
                            // touch is not said again; `check` says it),
                            // then W-S8 for each subject it attaches, on
                            // the final set.
                            for f in &after.warnings {
                                if !before.warnings.contains(f) && !self.warnings.contains(f) {
                                    self.warnings.push(f.clone());
                                }
                            }
                            for op in &self.ops {
                                if let (Some(name), Some(node)) =
                                    (op["name"].as_str(), op["node"].as_str())
                                    && let Some(f) =
                                        crate::skillset::frontmatter_requires(&after, name, node)
                                {
                                    self.warnings.push(f);
                                }
                            }
                        }
                        if !refused_early {
                            resolved = json!({"before": before.rows(), "after": after.rows()});
                            treatment = json!({
                                "before": skill_cmd::treatment(&t, decls, &before),
                                "after": skill_cmd::treatment(&t, &new, &after),
                            });
                        }
                        self.composition = Some(t.key.clone());
                    }
                },
            }
        }
        let mut changes: Vec<Change> = Vec::new();
        let mut materialized: Vec<Value> = Vec::new();
        let mut prune = Vec::new();
        if self.errors.is_empty() {
            if let Some(after) = &self.team_after
                && Some(after.as_bytes()) != self.team_before.as_deref()
            {
                changes.push(Change {
                    path: TEAM.to_owned(),
                    before: self.team_before.clone(),
                    after: Some(after.clone().into_bytes()),
                    mode: 0o644,
                    backup: false,
                });
            }
            af_core::sort::by(&mut self.trees, &mut |a, b| a.0.cmp(&b.0));
            match plan_materialize(&self.r.root, &h.leader, &self.trees, &self.remove) {
                Ok(plan) => {
                    changes.extend(plan.changes);
                    materialized = plan.rows;
                    prune = plan.prune;
                }
                Err(why) => self.errors.push(finding("materialize", why)),
            }
        }
        let preview = if let Some(e) = self.errors.first() {
            format!("거부: {}", e.message)
        } else if changes.is_empty() {
            "변경 없음".to_owned()
        } else {
            format!(
                "{}: team.yaml {} · 사본 {} — {}",
                self.verb,
                if changes.iter().any(|c| c.path == TEAM) {
                    "변경"
                } else {
                    "그대로"
                },
                materialized
                    .iter()
                    .filter(|m| m["status"] != "same")
                    .count(),
                if self.dry_run {
                    "preview (네트워크·쓰기 0)"
                } else {
                    "applied (team.yaml 변경은 commit·PR로 공유)"
                }
            )
        };
        let journal =
            txn::journal(&self.r.root, JOURNAL).map_err(|e| (format!("skill: {e}"), 1))?;
        let mut out = json!({
            "change": "skill",
            "verb": self.verb,
            "dry_run": self.dry_run,
            "applies": if self.dry_run { "preview" } else { "now" },
            "composition": self.composition,
            // A refused `add` applies nothing: no ops (as the path form).
            "ops": if self.verb == "add" && !self.errors.is_empty() { json!([]) } else { json!(self.ops) },
            "fetched": self.fetched,
            "materialized": materialized,
            "resolved": resolved,
            "treatment": treatment,
            "files": changes.iter().filter(|c| c.path == TEAM).map(|c| json!({
                "path": c.path, "before": c.before_digest(), "after": c.after_digest()})).collect::<Vec<_>>(),
            "warnings": skill_cmd::values(&self.warnings),
            "errors": skill_cmd::values(&self.errors),
            "journal": {"txn": null, "resumed": journal.open},
            "note": "설치 등급 — 활성 run 0일 때만; 다음 `af start`부터 이 pin이 쓰인다",
            "preview": preview,
        });
        for (k, v) in std::mem::take(&mut self.extra) {
            out[k] = v;
        }
        if !self.errors.is_empty() {
            return Ok((line(&out), 2));
        }
        if self.dry_run || (changes.is_empty() && journal.open.is_none()) {
            return Ok((line(&out), 0));
        }
        // The staging lock: an `attach` meanwhile waits and then sees the new
        // team.yaml in its CAS (the same order `af skill apply` keeps).
        let stag_dl = std::time::Instant::now()
            + crate::seams::lock_deadline(std::time::Duration::from_secs(60));
        let staging_timed = crate::control::TimedLock::acquire_until(
            &staging::lock_path(&h.common, StagingKind::Skills),
            "skill-staging",
            stag_dl,
            crate::control::HolderKillPolicy::AfterOwnerAge,
        )
        .map_err(|e| match e {
            crate::control::LockError::Busy(m) => (format!("busy: skill: staging lock: {m}"), 3),
            crate::control::LockError::Io(ioe) => (format!("skill: staging lock: {ioe}"), 1),
        })?;
        staging_timed
            .verify_lock_inode()
            .map_err(|ioe| (format!("skill: staging lock: {ioe}"), 1))?;
        let _staging =
            staging::lock_prelocked_in(staging_timed.dir_fd(), &h.common, StagingKind::Skills)
                .map_err(|e| (format!("skill: staging lock: {e}"), 1))?;
        let mut fields = Map::new();
        fields.insert(
            "warnings".into(),
            json!(af_core::sort::btree_set(
                self.warnings.iter().map(|w| w.code)
            )),
        );
        fields.insert("fetched".into(), json!(self.fetched));
        let by = json!({"principal": self.r.principal.kind(), "channel": "cli", "run": null, "session_id": null});
        match txn::commit(
            &self.r.root,
            JOURNAL,
            &journal,
            BACKUPS,
            self.verb,
            by,
            fields,
            &changes,
            &prune,
        ) {
            Ok(done) => {
                out["journal"] = json!({"txn": done.txn, "resumed": done.resumed});
                Ok((line(&out), 0))
            }
            Err(e) => Err((
                format!(
                    "skill: {e} — the previous team.yaml and copies are in place (nothing applied; the skill cache may hold what was fetched)"
                ),
                1,
            )),
        }
    }
}

fn source_of(decls: &Decls, id: &str) -> Option<Source> {
    sources(decls).into_iter().find(|s| s.id == id)
}

fn decls_of(h: &Here) -> Result<Decls, (String, u8)> {
    skill_cmd::declarations(h)
}

fn writing_cache(dry_run: bool) -> Result<Option<PathBuf>, (String, u8)> {
    cache_dir(!dry_run).map_err(|e| (format!("skill: {e}"), 2))
}

// --- source add / remove / list ----------------------------------------------------------------------

fn source_add(verb: &Verb) -> Outcome {
    let Verb::SourceAdd {
        id,
        kind,
        url,
        git_ref,
        sha256,
        dry_run,
    } = verb
    else {
        unreachable!()
    };
    let r = skill_apply::ready(*dry_run)?;
    let decls = decls_of(&r.h)?;
    let tools = Tools::of(&r.record, &r.h.common);
    let mut w = Job::new("source-add", *dry_run, &r)?;
    if source_of(&decls, id).is_some() {
        w.errors.push(finding(
            "V28",
            format!("source {id:?} is already declared in {TEAM}"),
        ));
    }
    let mut pinned_sha = sha256.clone();
    let mut probe = Value::Null;
    if w.errors.is_empty() && !*dry_run {
        let result: Result<(), String> = (|| {
            match kind.as_str() {
                "git" => {
                    let cache = cache_dir(true)?.ok_or("skill cache")?;
                    let r = git_ref.as_deref().unwrap_or("");
                    let commit = fetch_ref(&tools, &cache, url, r)?;
                    probe = json!({"ref": r, "commit": commit});
                    w.fetched
                        .push(json!({"source": id, "kind": "git", "url": url, "commit": commit}));
                }
                "tarball" => {
                    let bytes = download(&tools, url)?;
                    let got = fsutil::sha256_hex(&bytes);
                    if let Some(want) = sha256
                        && *want != got
                    {
                        return Err(format!(
                            "the archive at {url} has sha256 {got}, not the --sha256 given"
                        ));
                    }
                    ss::tar_entries(&bytes).map_err(|e| format!("{url}: {e}"))?;
                    let cache = cache_dir(true)?.ok_or("skill cache")?;
                    store_tarball(&cache, &got, &bytes)?;
                    w.fetched
                        .push(json!({"source": id, "kind": "tarball", "url": url, "sha256": got}));
                    probe = json!({"sha256": got, "trust": if sha256.is_some() { "given" } else { "first fetch (shown here; check it before sharing team.yaml)" }});
                    pinned_sha = Some(got);
                }
                _ => {
                    let base = path_base(&r.h.leader, url);
                    if !base.is_dir() {
                        return Err(format!("{url}: no such directory ({})", base.display()));
                    }
                    probe = json!({"directory": base.display().to_string()});
                }
            }
            Ok(())
        })();
        if let Err(why) = result {
            if let Some(busy) = cache_busy_err(&why) {
                return Err(busy);
            }
            w.errors.push(finding("fetch", why));
        }
    }
    if *dry_run && kind == "tarball" && sha256.is_none() {
        w.warnings.push(finding(
            "W-S5",
            "--dry-run does not fetch: the archive sha256 is pinned when the command runs without --dry-run",
        ));
    }
    let mut fields: Vec<(&str, String)> = vec![
        ("id", id.clone()),
        ("kind", kind.clone()),
        ("url", url.clone()),
    ];
    if let Some(r) = git_ref {
        fields.push(("ref", r.clone()));
    }
    if let Some(s) = &pinned_sha {
        fields.push(("sha256", s.clone()));
    } else if kind == "tarball" {
        // The preview pins a placeholder-free declaration only after the fetch.
        fields.push(("sha256", "0".repeat(64)));
    }
    let borrowed: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    w.edit(|t| edit::seq_push(t, "skill_sources", &borrowed));
    w.ops.push(json!({"op": "source_add", "id": id, "kind": kind, "url": url, "ref": git_ref, "sha256": pinned_sha}));
    w.extra.insert("source".into(), probe);
    w.finish(&decls)
}

fn source_remove(id: &str, dry_run: bool) -> Outcome {
    let r = skill_apply::ready(dry_run)?;
    let decls = decls_of(&r.h)?;
    let mut w = Job::new("source-remove", dry_run, &r)?;
    if source_of(&decls, id).is_none() {
        w.errors
            .push(finding("V28", format!("no source {id:?} is declared")));
    }
    let users: Vec<String> = pins(&decls)
        .into_iter()
        .filter(|p| p.source == id)
        .map(|p| p.name)
        .collect();
    if !users.is_empty() {
        w.errors.push(finding(
            "V25",
            format!(
                "source {id:?} still pins {} — `af skill remove <name> --detach` them first",
                users.join(", ")
            ),
        ));
    }
    w.edit(|t| edit::seq_remove_by(t, "skill_sources", "id", id));
    w.ops.push(json!({"op": "source_remove", "id": id}));
    w.finish(&decls)
}

/// The state of one pin's copy (`list`, `doctor`): `ok` · `missing` · `drift`
/// · `unsafe`.
pub(crate) fn copy_state(leader: &Path, pin: &Pin) -> (&'static str, Option<String>) {
    match ss::materialized(leader, &pin.name) {
        Ok(None) => ("missing", None),
        Ok(Some(t)) => {
            let d = ss::tree_digest(&t);
            if d == pin.digest {
                ("ok", Some(d))
            } else {
                ("drift", Some(d))
            }
        }
        Err(why) => ("unsafe", Some(why)),
    }
}

/// Whether the cache holds the pinned object of `pin` (no network).
pub(crate) fn cached(tools: &Tools, cache: Option<&Path>, src: &Source, pin: &Pin) -> bool {
    let Some(cache) = cache else {
        return src.kind == "path";
    };
    match src.kind.as_str() {
        "git" => pin
            .commit
            .as_deref()
            .is_some_and(|c| has_commit(tools, &git_cache(cache, &src.url), c)),
        "tarball" => src.sha256.as_deref().is_some_and(|s| {
            fsutil::read_regular(&tarball_cache(cache, s))
                .ok()
                .flatten()
                .is_some_and(|b| fsutil::sha256_hex(&b) == s)
        }),
        _ => true,
    }
}

fn tools_here(h: &Here) -> Tools {
    let layout = af_install::kitjson::Layout::new(&h.leader, &h.common);
    match af_install::kitjson::read(&layout) {
        af_install::kitjson::Installed::Present(record) => Tools::of(&record, &h.common),
        _ => Tools {
            git: None,
            gitconfig: h.common.join("agent-flow").join("gitconfig"),
            curl: None,
        },
    }
}

fn source_list(as_json: bool) -> Outcome {
    let h = skill_cmd::here()?;
    let decls = decls_of(&h)?;
    let tools = tools_here(&h);
    let cache = cache_dir(false).ok().flatten();
    let all_pins = pins(&decls);
    let rows: Vec<Value> = sources(&decls)
        .iter()
        .map(|s| {
            let skills: Vec<Value> = all_pins
                .iter()
                .filter(|p| p.source == s.id)
                .map(|p| {
                    let (state, _) = copy_state(&h.leader, p);
                    json!({"name": p.name, "path": p.path, "commit": p.commit, "digest": p.digest,
                           "materialized": state, "cached": cached(&tools, cache.as_deref(), s, p)})
                })
                .collect();
            let last = (s.kind == "git")
                .then(|| {
                    cache.as_deref().and_then(|c| {
                        rev(
                            &tools,
                            &git_cache(c, &s.url),
                            &ref_name(s.git_ref.as_deref()?),
                        )
                    })
                })
                .flatten();
            json!({"id": s.id, "kind": s.kind, "url": s.url, "ref": s.git_ref, "sha256": s.sha256,
                   "last_fetched": last, "skills": skills})
        })
        .collect();
    let out = json!({"sources": rows, "network": "none"});
    if as_json {
        return Ok((line(&out), 0));
    }
    let mut text = String::from("team skill sources (team.yaml):\n");
    for s in out["sources"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            "  {} {} {}\n",
            s["id"].as_str().unwrap_or(""),
            s["kind"].as_str().unwrap_or(""),
            s["url"].as_str().unwrap_or("")
        ));
        for p in s["skills"].as_array().into_iter().flatten() {
            text.push_str(&format!(
                "    {} {}@{} {}\n",
                p["name"].as_str().unwrap_or(""),
                p["path"].as_str().unwrap_or(""),
                &p["digest"].as_str().unwrap_or("")[..12],
                p["materialized"].as_str().unwrap_or("")
            ));
        }
    }
    Ok((text, 0))
}

// --- add <name>@<source> -------------------------------------------------------------------------------

/// What one source holds for `add`, read once per source in a command
/// (skill-sources §16.4 B2): the commit (git), the skill directories and —
/// tarball, path — every entry.
type Listing = (Option<String>, Vec<String>, Option<Vec<Entry>>);

/// Read `src` for `add`: git — the source ref fetched into the cache (from
/// the cache only under `--dry-run`); tarball — the archive (cache, else
/// fetched); path — the directory. A fetch is recorded in `fetched`.
fn source_listing(
    tools: &Tools,
    cache: Option<&Path>,
    leader: &Path,
    src: &Source,
    dry_run: bool,
    fetched: &mut Vec<Value>,
) -> Result<Listing, String> {
    match src.kind.as_str() {
        "git" => {
            let r_name = src.git_ref.as_deref().unwrap_or("");
            let commit = if dry_run {
                cache
                    .and_then(|c| rev(tools, &git_cache(c, &src.url), &ref_name(r_name)))
                    .ok_or_else(|| {
                        format!(
                            "--dry-run does not fetch and the cache has no {r_name} of {} — run without --dry-run",
                            src.url
                        )
                    })?
            } else {
                let c = cache.ok_or("skill cache")?;
                let commit = fetch_ref(tools, c, &src.url, r_name)?;
                fetched.push(
                    json!({"source": src.id, "kind": "git", "url": src.url, "commit": commit}),
                );
                commit
            };
            let repo = git_cache(cache.ok_or("skill cache")?, &src.url);
            let dirs = git_skill_dirs(tools, &repo, &commit)?;
            Ok((Some(commit), dirs, None))
        }
        "tarball" => {
            let (bytes, row) = tarball(tools, cache, src, !dry_run)?;
            fetched.extend(row);
            let all = ss::tar_entries(&bytes)?;
            Ok((None, ss::skill_dirs(&all), Some(all)))
        }
        _ => {
            let all = path_entries(leader, src, ".")?;
            Ok((None, ss::skill_dirs(&all), Some(all)))
        }
    }
}

/// The directory of `name` in what `src` holds (`--path`, else the one skill
/// directory whose last component is `name`, else `.` when the source's top
/// is its only skill) and its tree through the safe set.
fn pick_dir(
    tools: &Tools,
    cache: Option<&Path>,
    src: &Source,
    listing: &Listing,
    name: &str,
    path: Option<&str>,
) -> Result<(Tree, String), String> {
    let (commit, dirs, entries) = listing;
    let chosen = match path {
        Some(p) => p.to_owned(),
        None => {
            let matching: Vec<&String> = dirs
                .iter()
                .filter(|d| d.rsplit('/').next() == Some(name))
                .collect();
            match matching.as_slice() {
                [one] => (*one).clone(),
                [] if *dirs == [String::new()] => ".".to_owned(),
                _ => {
                    return Err(format!(
                        "name the directory with --path: {} skill directories match {name:?} in source {:?} ({})",
                        matching.len(),
                        src.id,
                        if dirs.is_empty() {
                            "none".to_owned()
                        } else {
                            dirs.join(", ")
                        }
                    ));
                }
            }
        }
    };
    let tree = match (src.kind.as_str(), entries) {
        ("git", _) => {
            let repo = git_cache(cache.ok_or("skill cache")?, &src.url);
            let e = git_entries(tools, &repo, commit.as_deref().unwrap_or(""), &chosen)?;
            ss::safe_tree(e)
        }
        (_, Some(all)) => {
            let prefix = if chosen == "." { "" } else { chosen.as_str() };
            ss::safe_tree(ss::below(all, prefix))
        }
        _ => unreachable!(),
    }
    .map_err(|e| format!("source {:?} {chosen}: refused by the safe set: {e}", src.id))?;
    Ok((tree, chosen))
}

/// One subject of `add` whose source read: the planned declaration.
struct Picked {
    name: String,
    src: Source,
    chosen: String,
    commit: Option<String>,
    tree: Tree,
}

/// `af skill add <name>@<source> [<name>@<source> …]` (skill-sources §16):
/// every subject is checked in argument order and each error kept (no stop
/// at the first); each source is read once; the declarations and attaches
/// are edited in argument order and `Job::finish` commits them with the
/// copies in one transaction — or nothing, on any error.
fn add_from(verb: &Verb) -> Outcome {
    let Verb::AddFrom {
        subjects,
        path,
        node,
        composition,
        dry_run,
    } = verb
    else {
        unreachable!()
    };
    let r = skill_apply::ready(*dry_run)?;
    let decls = decls_of(&r.h)?;
    let tools = Tools::of(&r.record, &r.h.common);
    let mut w = Job::new("add", *dry_run, &r)?;
    w.composition = composition.clone();
    let declared = |name: &str| -> bool {
        decls
            .team
            .as_ref()
            .and_then(|t| t.skills["skills"].as_array())
            .is_some_and(|a| a.iter().any(|s| s["name"] == name))
    };
    let leader = r.h.leader.clone();
    // The cache, opened when the first subject needs it (`no_cache`: it
    // could not be, which is said once).
    let mut cache: Option<Option<PathBuf>> = None;
    let mut no_cache = false;
    let mut listings: Vec<(String, Result<Listing, String>)> = Vec::new();
    let mut picked: Vec<Picked> = Vec::new();
    for (name, source) in subjects {
        let Some(src) = source_of(&decls, source) else {
            w.errors.push(finding(
                "V28",
                format!("no source {source:?} is declared — `af skill source add {source} --kind … --url …` first"),
            ));
            continue;
        };
        if declared(name.as_str()) {
            w.errors.push(finding(
                "V28",
                format!("skill {name:?} is already declared in {TEAM} — `af skill update {name}` moves its pin"),
            ));
            continue;
        }
        if no_cache {
            continue;
        }
        if cache.is_none() {
            match writing_cache(*dry_run) {
                Ok(c) => cache = Some(c),
                Err((why, _)) => {
                    w.errors.push(finding("fetch", why));
                    no_cache = true;
                    continue;
                }
            }
        }
        let dir: Option<&Path> = cache.as_ref().and_then(|c| c.as_deref());
        let idx = if let Some(i) = listings.iter().position(|(id, _)| id == &src.id) {
            i
        } else {
            let res = source_listing(&tools, dir, &leader, &src, *dry_run, &mut w.fetched);
            listings.push((src.id.clone(), res));
            listings.len() - 1
        };
        let listing = &listings[idx].1;
        match listing {
            // A source that cannot be read is said once, whatever the
            // number of its subjects.
            Err(why) => {
                if let Some(busy) = cache_busy_err(why) {
                    return Err(busy);
                }
                let f = finding("fetch", why.clone());
                if !w.errors.contains(&f) {
                    w.errors.push(f);
                }
            }
            Ok(l) => match pick_dir(&tools, dir, &src, l, name, path.as_deref()) {
                Err(why) => w.errors.push(finding("fetch", why)),
                Ok((tree, chosen)) => picked.push(Picked {
                    name: name.clone(),
                    src: src.clone(),
                    chosen,
                    commit: l.0.clone(),
                    tree,
                }),
            },
        }
    }
    // The attach target of `--node` (one composition for every subject).
    let comp = match node {
        Some(_) if !picked.is_empty() => match skill_cmd::target(&decls, composition.as_deref()) {
            Ok(t) => Some(t.key.clone()),
            Err((why, _)) => {
                w.errors.push(finding("V25", why));
                None
            }
        },
        _ => None,
    };
    w.collect = true;
    // In argument order: the declaration, then the attach — the same edits
    // the single commands make one after the other (§16.4 B3).
    for Picked {
        name,
        src,
        chosen,
        commit,
        tree,
    } in picked
    {
        let digest = ss::tree_digest(&tree);
        let mut fields: Vec<(&str, String)> = vec![
            ("name", name.clone()),
            ("source", src.id.clone()),
            ("path", chosen.clone()),
        ];
        if let Some(c) = &commit {
            fields.push(("commit", c.clone()));
        }
        fields.push(("digest", digest.clone()));
        let borrowed: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        w.edit(|t| edit::seq_push(t, "skills", &borrowed));
        if let (Some(node), Some(comp)) = (node, &comp) {
            w.edit(|t| edit::list_push(t, &["attach", comp.as_str(), node.as_str()], &name));
        }
        w.ops.push(
            json!({"op": "add", "name": name, "source": src.id, "path": chosen,
                          "commit": commit, "digest": digest, "node": node}),
        );
        let rec = record_entry(&src, &chosen, commit.as_deref(), &tree);
        push_tree(&mut w.trees, name, tree, rec);
    }
    w.finish(&decls)
}

// --- sync -------------------------------------------------------------------------------------------------

fn sync(refresh: bool, dry_run: bool) -> Outcome {
    let r = skill_apply::ready(dry_run)?;
    let decls = decls_of(&r.h)?;
    let tools = Tools::of(&r.record, &r.h.common);
    let mut w = Job::new("sync", dry_run, &r)?;
    let cache = match writing_cache(dry_run) {
        Ok(c) => c,
        Err((why, _)) => {
            w.errors.push(finding("fetch", why));
            return w.finish(&decls);
        }
    };
    let all = sources(&decls);
    let declared: BTreeSet<String> =
        af_core::sort::btree_set(pins(&decls).into_iter().map(|p| p.name));
    for pin in pins(&decls) {
        let Some(src) = all.iter().find(|s| s.id == pin.source) else {
            continue;
        };
        match pin_tree(
            &tools,
            cache.as_deref(),
            &r.h.leader,
            src,
            &pin.path,
            pin.commit.as_deref(),
            !dry_run,
        ) {
            Err(why) => {
                if let Some(busy) = cache_busy_err(&why) {
                    return Err(busy);
                }
                w.errors.push(finding("fetch", why));
            }
            Ok((tree, fetched)) => {
                w.fetched.extend(fetched);
                let got = ss::tree_digest(&tree);
                if got != pin.digest {
                    w.errors.push(finding(
                        "pin_drift",
                        format!(
                            "skill {:?}: source {:?} {} has digest {} but team.yaml pins {} — never taken silently; `af skill update {}` records a new pin",
                            pin.name,
                            src.id,
                            pin.path,
                            &got[..12],
                            &pin.digest[..12],
                            pin.name
                        ),
                    ));
                    continue;
                }
                let rec = record_entry(src, &pin.path, pin.commit.as_deref(), &tree);
                w.ops.push(json!({"op": "materialize", "name": pin.name, "source": src.id, "digest": pin.digest}));
                push_tree(&mut w.trees, pin.name.clone(), tree, rec);
            }
        }
    }
    // What the record holds and no declaration pins any more.
    for name in recorded(&r.h.leader).keys() {
        if !declared.contains(name) {
            w.remove.insert(name.clone());
            w.ops.push(json!({"op": "drop_copy", "name": name}));
        }
    }
    if refresh && !dry_run && w.errors.is_empty() {
        let refreshed = refresh_findings_inner(&tools, cache.as_deref(), &r.h.leader, &decls, true)
            .map_err(|why| cache_busy_err(&why).unwrap_or((why, 1)))?;
        w.warnings.extend(refreshed);
    } else if refresh && dry_run {
        w.warnings.push(finding(
            "W-S5",
            "--dry-run does not fetch: `--refresh` looks for new upstream commits only when it runs",
        ));
    }
    w.finish(&decls)
}

/// W-S5 — what a declared source holds now that its pins do not (git: the
/// source ref's commit; tarball: the archive's sha256; path: the tree
/// digest). `fetch` = git refs are fetched into the cache (`sync
/// --refresh`); otherwise `ls-remote` (`doctor --refresh`, write-free).
/// A path source is read either way (local); git and tarball need `net`.
pub(crate) fn refresh_findings(
    tools: &Tools,
    cache: Option<&Path>,
    leader: &Path,
    decls: &Decls,
    fetch: bool,
) -> Vec<Finding> {
    refresh_findings_inner(tools, cache, leader, decls, fetch).unwrap_or_default()
}

fn refresh_findings_inner(
    tools: &Tools,
    cache: Option<&Path>,
    leader: &Path,
    decls: &Decls,
    fetch: bool,
) -> Result<Vec<Finding>, String> {
    let mut out = Vec::new();
    let all = pins(decls);
    for src in sources(decls) {
        let mine: Vec<&Pin> = all.iter().filter(|p| p.source == src.id).collect();
        if mine.is_empty() {
            continue;
        }
        match src.kind.as_str() {
            "git" => {
                let r = src.git_ref.as_deref().unwrap_or("");
                let now = match (fetch, cache) {
                    (true, Some(c)) => fetch_ref(tools, c, &src.url, r).map(Some),
                    _ => remote_commit(tools, &src.url, r),
                };
                match now {
                    Ok(Some(commit)) => {
                        let behind: Vec<String> = mine
                            .iter()
                            .filter(|p| p.commit.as_deref() != Some(commit.as_str()))
                            .map(|p| p.name.clone())
                            .collect();
                        if !behind.is_empty() {
                            out.push(finding(
                                "W-S5",
                                format!(
                                    "source {:?}: {r} is at {} — {} pinned elsewhere; `af skill update <name>` moves a pin (never automatic)",
                                    src.id,
                                    &commit[..12],
                                    behind.join(", ")
                                ),
                            ));
                        }
                    }
                    Ok(None) => out.push(finding(
                        "W-S5",
                        format!("source {:?}: {r} is not at {} any more", src.id, src.url),
                    )),
                    Err(why) => {
                        if fetch && why.starts_with(CACHE_BUSY_PREFIX) {
                            return Err(why);
                        }
                        out.push(finding(
                            "fetch",
                            format!("source {:?}: could not be refreshed: {why}", src.id),
                        ));
                    }
                }
            }
            "tarball" => match download(tools, &src.url) {
                Ok(bytes) => {
                    let got = fsutil::sha256_hex(&bytes);
                    if Some(got.as_str()) != src.sha256.as_deref() {
                        out.push(finding(
                            "W-S5",
                            format!(
                                "source {:?}: the archive at {} is now {} (team.yaml pins {}) — `af skill update --all` records it (never automatic)",
                                src.id,
                                src.url,
                                &got[..12],
                                &src.sha256.as_deref().unwrap_or("")[..12]
                            ),
                        ));
                    }
                }
                Err(why) => out.push(finding(
                    "fetch",
                    format!("source {:?}: could not be refreshed: {why}", src.id),
                )),
            },
            _ => out.extend(path_drift(leader, &src, &mine)),
        }
    }
    Ok(out)
}

/// Path-source pins whose directory no longer has the pinned digest.
pub(crate) fn path_drift(leader: &Path, src: &Source, mine: &[&Pin]) -> Vec<Finding> {
    let mut out = Vec::new();
    for p in mine {
        let now = path_entries(leader, src, &p.path).and_then(ss::safe_tree);
        match now {
            Ok(t) if ss::tree_digest(&t) == p.digest => {}
            Ok(t) => out.push(finding(
                "W-S5",
                format!(
                    "skill {:?}: path source {:?} now has digest {} (pinned {}) — `af skill update {}` records it",
                    p.name,
                    src.id,
                    &ss::tree_digest(&t)[..12],
                    &p.digest[..12],
                    p.name
                ),
            )),
            Err(why) => out.push(finding(
                "W-S5",
                format!("skill {:?}: path source {:?}: {why}", p.name, src.id),
            )),
        }
    }
    out
}

// --- update ---------------------------------------------------------------------------------------------

fn update(name: Option<&str>, to: Option<&str>, dry_run: bool) -> Outcome {
    let r = skill_apply::ready(dry_run)?;
    let decls = decls_of(&r.h)?;
    let tools = Tools::of(&r.record, &r.h.common);
    let mut w = Job::new("update", dry_run, &r)?;
    let cache = match writing_cache(dry_run) {
        Ok(c) => c,
        Err((why, _)) => {
            w.errors.push(finding("fetch", why));
            return w.finish(&decls);
        }
    };
    let all_pins = pins(&decls);
    let selected: Vec<Pin> = match name {
        Some(n) => match all_pins.iter().find(|p| p.name == n) {
            Some(p) => vec![p.clone()],
            None => {
                w.errors.push(finding(
                    "V22",
                    format!("skill {n:?} is not a team-source skill of {TEAM} (kit and repo skills have no source pin)"),
                ));
                return w.finish(&decls);
            }
        },
        None => all_pins.clone(),
    };
    let srcs = sources(&decls);
    let by_source: BTreeSet<String> =
        af_core::sort::btree_set(selected.iter().map(|p| p.source.clone()));
    for id in by_source {
        let Some(src) = srcs.iter().find(|s| s.id == id) else {
            continue;
        };
        if to.is_some() && src.kind != "git" {
            w.errors.push(finding(
                "V28",
                format!("--to is for a git source; {id:?} is {}", src.kind),
            ));
            continue;
        }
        let result: Result<(), String> = (|| {
            match src.kind.as_str() {
                "git" => {
                    let r_name = to.or(src.git_ref.as_deref()).unwrap_or("");
                    let c = cache.as_deref().ok_or_else(|| {
                        "--dry-run does not fetch and the skill cache is empty — run without --dry-run".to_owned()
                    })?;
                    let commit = if dry_run {
                        rev(&tools, &git_cache(c, &src.url), &ref_name(r_name)).ok_or_else(|| {
                            format!("--dry-run does not fetch and the cache has no {r_name} of {} — run without --dry-run", src.url)
                        })?
                    } else {
                        let commit = fetch_ref(&tools, c, &src.url, r_name)?;
                        w.fetched.push(json!({"source": src.id, "kind": "git", "url": src.url, "commit": commit}));
                        commit
                    };
                    for p in selected.iter().filter(|p| p.source == id) {
                        let (tree, _) = pin_tree(
                            &tools,
                            Some(c),
                            &r.h.leader,
                            src,
                            &p.path,
                            Some(&commit),
                            false,
                        )?;
                        let digest = ss::tree_digest(&tree);
                        if p.commit.as_deref() == Some(commit.as_str()) && digest == p.digest {
                            continue;
                        }
                        w.edit(|t| {
                            edit::seq_update(
                                t,
                                "skills",
                                "name",
                                &p.name,
                                &[("commit", &commit), ("digest", &digest)],
                            )
                        });
                        w.ops.push(
                            json!({"op": "update", "name": p.name, "source": id, "ref": r_name,
                                          "commit": {"before": p.commit, "after": commit},
                                          "digest": {"before": p.digest, "after": digest}}),
                        );
                        let rec = record_entry(src, &p.path, Some(&commit), &tree);
                        push_tree(&mut w.trees, p.name.clone(), tree, rec);
                    }
                }
                "tarball" => {
                    let bytes = if dry_run {
                        return Err(format!(
                            "--dry-run does not fetch: source {id:?} ({}) is previewed only when the command runs",
                            src.url
                        ));
                    } else {
                        download(&tools, &src.url)?
                    };
                    let got = fsutil::sha256_hex(&bytes);
                    w.fetched.push(
                        json!({"source": id, "kind": "tarball", "url": src.url, "sha256": got}),
                    );
                    if let Some(c) = cache.as_deref() {
                        store_tarball(c, &got, &bytes)?;
                    }
                    let mut moved = src.clone();
                    moved.sha256 = Some(got.clone());
                    if src.sha256.as_deref() != Some(got.as_str()) {
                        w.edit(|t| {
                            edit::seq_update(t, "skill_sources", "id", &id, &[("sha256", &got)])
                        });
                        w.ops.push(json!({"op": "update_source", "id": id,
                                          "sha256": {"before": src.sha256, "after": got}}));
                    }
                    // Every pin of the source moves with its archive.
                    for p in all_pins.iter().filter(|p| p.source == id) {
                        let (tree, _) = pin_tree(
                            &tools,
                            cache.as_deref(),
                            &r.h.leader,
                            &moved,
                            &p.path,
                            None,
                            false,
                        )?;
                        let digest = ss::tree_digest(&tree);
                        if digest != p.digest {
                            w.edit(|t| {
                                edit::seq_update(
                                    t,
                                    "skills",
                                    "name",
                                    &p.name,
                                    &[("digest", &digest)],
                                )
                            });
                            w.ops
                                .push(json!({"op": "update", "name": p.name, "source": id,
                                              "digest": {"before": p.digest, "after": digest}}));
                        }
                        let rec = record_entry(&moved, &p.path, None, &tree);
                        push_tree(&mut w.trees, p.name.clone(), tree, rec);
                    }
                    if name.is_some() && all_pins.iter().filter(|p| p.source == id).count() > 1 {
                        w.warnings.push(finding(
                            "W-S5",
                            format!("source {id:?} is one archive: every skill pinned from it follows its sha256"),
                        ));
                    }
                }
                _ => {
                    for p in selected.iter().filter(|p| p.source == id) {
                        let (tree, _) =
                            pin_tree(&tools, None, &r.h.leader, src, &p.path, None, false)?;
                        let digest = ss::tree_digest(&tree);
                        if digest == p.digest {
                            continue;
                        }
                        w.edit(|t| {
                            edit::seq_update(t, "skills", "name", &p.name, &[("digest", &digest)])
                        });
                        w.ops
                            .push(json!({"op": "update", "name": p.name, "source": id,
                                          "digest": {"before": p.digest, "after": digest}}));
                        let rec = record_entry(src, &p.path, None, &tree);
                        push_tree(&mut w.trees, p.name.clone(), tree, rec);
                    }
                }
            }
            Ok(())
        })();
        if let Err(why) = result {
            if let Some(busy) = cache_busy_err(&why) {
                return Err(busy);
            }
            w.errors.push(finding("fetch", why));
        }
    }
    w.finish(&decls)
}

// --- search · completion · picker ---------------------------------------------------------------------

fn description(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let fm = af_install::frontmatter::parse_frontmatter(text).ok()??;
    fm.get("description").map(str::to_owned)
}

fn kit_names() -> Vec<String> {
    let mut out: Vec<String> = af_install::asset_paths()
        .iter()
        .filter_map(|p| {
            let rest = p.strip_prefix("skills/")?.strip_suffix("/SKILL.md")?;
            (!rest.contains('/')).then(|| rest.to_owned())
        })
        .collect();
    af_core::sort::ord(&mut out);
    out
}

/// Every name the local index knows: registered (any tier), kit, and the
/// skill directories of the declared sources' cached copies (no network).
fn index_rows(h: &Here, decls: &Decls) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (name, tier, path) in crate::skillset::registered(&h.leader, decls, &decls.skills_staging) {
        let body = path.as_deref().and_then(|p| {
            crate::skillset::read_under(&h.leader, &format!("{p}/SKILL.md"))
                .ok()
                .flatten()
        });
        rows.push(json!({"name": name, "tier": tier, "where": path, "description": body.as_deref().and_then(description), "declared": true}));
        seen.insert(name);
    }
    for name in kit_names() {
        if seen.insert(name.clone()) {
            let body = af_install::asset_bytes(&format!("skills/{name}/SKILL.md"));
            rows.push(json!({"name": name, "tier": "kit", "where": null, "description": body.and_then(description), "declared": false}));
        }
    }
    let tools = tools_here(h);
    let cache = cache_dir(false).ok().flatten();
    for src in sources(decls) {
        let dirs: Vec<String> = match src.kind.as_str() {
            "git" => cache
                .as_deref()
                .and_then(|c| {
                    let repo = git_cache(c, &src.url);
                    let commit = rev(&tools, &repo, &ref_name(src.git_ref.as_deref()?))?;
                    git_skill_dirs(&tools, &repo, &commit).ok()
                })
                .unwrap_or_default(),
            "tarball" => cache
                .as_deref()
                .and_then(|c| tarball(&tools, Some(c), &src, false).ok())
                .and_then(|(b, _)| ss::tar_entries(&b).ok())
                .map(|e| ss::skill_dirs(&e))
                .unwrap_or_default(),
            _ => path_entries(&h.leader, &src, ".")
                .map(|e| ss::skill_dirs(&e))
                .unwrap_or_default(),
        };
        for d in dirs {
            let name = d.rsplit('/').next().unwrap_or(&d).to_owned();
            if !af_decl::schema::is_name(&name) || seen.contains(&name) {
                continue;
            }
            rows.push(json!({"name": name, "tier": "available", "where": format!("{}@{}:{}", name, src.id, if d.is_empty() { "." } else { &d }),
                             "description": null, "declared": false,
                             "add": format!("af skill add {name}@{} --path {}", src.id, if d.is_empty() { "." } else { &d })}));
        }
    }
    rows
}

fn search(term: Option<&str>, names: bool, nodes: bool, as_json: bool) -> Outcome {
    let h = skill_cmd::here()?;
    let mut decls = decls_of(&h)?;
    if nodes {
        let t = skill_cmd::target(&decls, None)?;
        let list = skill_cmd::attachable_nodes(&t);
        return Ok((list.iter().map(|n| format!("{n}\n")).collect(), 0));
    }
    let rows = crate::start::settle_user_skills(&mut decls, |d| index_rows(&h, d))
        .map_err(|message| (message, 2))?;
    if names {
        let prefix = term.unwrap_or("");
        let mut out: Vec<String> = rows
            .iter()
            .filter_map(|r| r["name"].as_str())
            .filter(|n| n.starts_with(prefix))
            .map(str::to_owned)
            .collect();
        af_core::sort::ord(&mut out);
        out.dedup();
        return Ok((out.iter().map(|n| format!("{n}\n")).collect(), 0));
    }
    let needle = term.unwrap_or("").to_lowercase();
    let hits: Vec<Value> = rows
        .into_iter()
        .filter(|r| {
            r["name"].as_str().is_some_and(|n| n.contains(&needle))
                || r["description"]
                    .as_str()
                    .is_some_and(|d| d.to_lowercase().contains(&needle))
        })
        .collect();
    let out = json!({"search": term, "results": hits, "network": "none", "index": "local"});
    if as_json {
        return Ok((line(&out), 0));
    }
    let mut text = String::new();
    for r in out["results"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            "{}  {}  {}{}\n",
            r["name"].as_str().unwrap_or(""),
            r["tier"].as_str().unwrap_or(""),
            r["description"].as_str().unwrap_or(""),
            r["add"]
                .as_str()
                .map_or_else(String::new, |a| format!("  ({a})")),
        ));
    }
    if text.is_empty() {
        text.push_str("no local match (search reads only the local index and the skill cache)\n");
    }
    Ok((text, 0))
}

fn completion(shell: &str) -> String {
    let verbs =
        "attach detach add apply remove list show check source sync update search completion";
    let bash = format!(
        r#"# af skill completion (bash) — `source <(af skill completion bash)`
_af_skill() {{
  local cur prev
  cur="${{COMP_WORDS[COMP_CWORD]}}"
  prev="${{COMP_WORDS[COMP_CWORD-1]}}"
  if [ "${{COMP_WORDS[1]}}" != "skill" ]; then
    [ "$COMP_CWORD" -eq 1 ] && COMPREPLY=( $(compgen -W "skill start status continue abort doctor install stack" -- "$cur") )
    return 0
  fi
  if [ "$COMP_CWORD" -eq 2 ]; then
    COMPREPLY=( $(compgen -W "{verbs}" -- "$cur") ); return 0
  fi
  case "$prev" in
    --node) COMPREPLY=( $(compgen -W "$(af skill search --nodes 2>/dev/null)" -- "$cur") ); return 0 ;;
    --kind) COMPREPLY=( $(compgen -W "git tarball path" -- "$cur") ); return 0 ;;
    source) COMPREPLY=( $(compgen -W "add remove list" -- "$cur") ); return 0 ;;
    completion) COMPREPLY=( $(compgen -W "bash zsh" -- "$cur") ); return 0 ;;
    attach|detach|show|remove|update) COMPREPLY=( $(compgen -W "$(af skill search --names 2>/dev/null)" -- "$cur") ); return 0 ;;
  esac
  COMPREPLY=( $(compgen -W "--node --composition --local --dry-run --json --all --refresh --to --path" -- "$cur") )
}}
complete -F _af_skill af
"#
    );
    if shell == "bash" {
        bash
    } else {
        format!(
            "# af skill completion (zsh) — `source <(af skill completion zsh)`\nautoload -U +X bashcompinit && bashcompinit\n{}",
            bash.lines().skip(1).collect::<Vec<_>>().join("\n") + "\n"
        )
    }
}

/// The TTY picker (r1 §3.3): choose a node, then a skill; attach it (or
/// detach it when it is attached) through the same staging path as `af
/// skill attach|detach` — the same `SkillChange`, CAS and entry. It uses the
/// generic terminal picker (`crate::picker`, §32.x `feat/1b-stack-apply`):
/// without a person at a terminal (stdin and stderr terminals, `CI` unset)
/// it refuses (rc 2, nothing read or written) — a picker never guesses.
fn pick() -> Outcome {
    if !crate::picker::available() {
        return Err((
            "skill: the picker needs a terminal (stdin and stderr, CI unset) — use `af skill attach|detach <name> --node <path>` (nothing was written)".to_owned(),
            2,
        ));
    }
    let h = skill_cmd::here()?;
    let decls = decls_of(&h)?;
    let t = skill_cmd::target(&decls, None)?;
    let set = skill_cmd::full(&h, &decls, &t, &decls.skills_staging);
    let nodes = skill_cmd::attachable_nodes(&t);
    let one = |title: &str, rows: &[String]| -> Result<usize, (String, u8)> {
        match crate::picker::choose(title, rows) {
            Ok(v) if v.len() == 1 => Ok(v[0]),
            Ok(_) => Err((
                "skill: choose exactly one (nothing was written)".to_owned(),
                2,
            )),
            Err(why) => Err((format!("skill: {why} (nothing was written)"), 2)),
        }
    };
    let rows: Vec<String> = nodes
        .iter()
        .map(|n| {
            let on: Vec<String> = set
                .nodes
                .get(n)
                .map(|l| l.iter().map(|(name, _)| name.clone()).collect())
                .unwrap_or_default();
            format!("{n}  [{}]", on.join(", "))
        })
        .collect();
    let node = nodes[one(&format!("nodes of {}:", t.key), &rows)?].clone();
    let mut names: Vec<String> =
        crate::skillset::registered(&h.leader, &decls, &decls.skills_staging)
            .into_iter()
            .map(|(n, _, _)| n)
            .chain(kit_names())
            .collect();
    af_core::sort::ord(&mut names);
    names.dedup();
    let attached: Vec<String> = set
        .nodes
        .get(&node)
        .map(|l| l.iter().map(|(n, _)| n.clone()).collect())
        .unwrap_or_default();
    let rows: Vec<String> = names
        .iter()
        .map(|n| format!("[{}] {n}", if attached.contains(n) { "x" } else { " " }))
        .collect();
    let name = names[one(
        &format!("skills for {node} (an attached one is detached):"),
        &rows,
    )?]
    .clone();
    skill_cmd::staging_verb(&skill_cmd::Verb::Attach {
        detach: attached.contains(&name),
        name,
        node,
        composition: Some(t.key.clone()),
        local: false,
        dry_run: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn source_options_are_exact_and_urls_are_checked() {
        assert!(matches!(
            parse(
                "source",
                &words(&[
                    "add",
                    "sec",
                    "--kind",
                    "git",
                    "--url",
                    "file:///srv/s.git",
                    "--ref",
                    "main"
                ])
            ),
            Ok(Verb::SourceAdd { .. })
        ));
        for bad in [
            &[
                "add",
                "sec",
                "--kind",
                "git",
                "--url",
                "http://example.com/s.git",
                "--ref",
                "main",
            ][..],
            &[
                "add",
                "sec",
                "--kind",
                "git",
                "--url",
                "https://u:p@example.com/s.git",
                "--ref",
                "main",
            ],
            &[
                "add",
                "sec",
                "--kind",
                "git",
                "--url",
                "ext::sh -c x",
                "--ref",
                "main",
            ],
            &["add", "sec", "--kind", "git", "--url", "file:///s.git"],
            &[
                "add",
                "sec",
                "--kind",
                "tarball",
                "--url",
                "http://example.com/x.tgz",
            ],
            &["add", "sec", "--kind", "path", "--url", "/abs"],
            &["add", "kit", "--kind", "path", "--url", "x"],
            // §32.x feat/1b-freeze-defaults K3: a remote archive needs its pin.
            &[
                "add",
                "s",
                "--kind",
                "tarball",
                "--url",
                "https://example.com/x.tgz",
            ],
        ] {
            assert!(parse("source", &words(bad)).is_err(), "{bad:?}");
        }
        assert!(
            parse(
                "source",
                &words(&[
                    "add",
                    "s",
                    "--kind",
                    "tarball",
                    "--url",
                    "http://127.0.0.1:8/x.tgz"
                ])
            )
            .is_ok()
        );
        assert!(
            parse(
                "source",
                &words(&[
                    "add",
                    "s",
                    "--kind",
                    "tarball",
                    "--url",
                    "https://example.com/x.tgz",
                    "--sha256",
                    &"a".repeat(64),
                ])
            )
            .is_ok()
        );
        assert!(parse("update", &words(&[])).is_err());
        assert!(parse("update", &words(&["a", "--all"])).is_err());
        assert_eq!(split_from("sec-review@sec"), Some(("sec-review", "sec")));
        assert_eq!(split_from("a/b@c"), None);
    }

    #[test]
    fn a_path_source_resolves_lexically() {
        assert_eq!(
            path_base(Path::new("/w/repo"), "../shared/skills"),
            PathBuf::from("/w/shared/skills")
        );
    }

    #[test]
    fn cache_busy_prefix_maps_to_exit_code_3() {
        assert_eq!(cache_busy_err("busy: lock held").map(|(_, c)| c), Some(3));
        assert_eq!(cache_busy_err("network timeout"), None);
    }

    #[test]
    fn net_env_and_builders_forward_exact_allowed_keys_only() {
        use std::collections::{BTreeMap, BTreeSet};
        use std::ffi::OsString;

        let mut env: BTreeMap<&str, &str> = BTreeMap::new();
        for key in NET_ENV {
            env.insert(key, "val");
        }
        env.insert("HOME", "/nonexistent-home-for-test");
        for leak in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_CONFIG_PARAMETERS",
            "GIT_SSH_COMMAND",
            "CURL_HOME",
            "AF_TEST_LEAK",
        ] {
            env.insert(leak, "leak");
        }
        let lookup = |k: &str| env.get(k).map(OsString::from);

        let tools = Tools {
            git: Some(PathBuf::from("/usr/bin/git")),
            gitconfig: PathBuf::from("/nonexistent-gitconfig"),
            curl: Some(PathBuf::from("/usr/bin/curl")),
        };
        let net_env: BTreeSet<&str> = NET_ENV.into_iter().collect();
        assert_eq!(net_env.len(), 17);

        let (git_net_cmd, _) = build_git_command(&tools, &["ls-remote"], true, &lookup).unwrap();
        let git_net_keys: BTreeSet<String> = git_net_cmd
            .get_envs()
            .filter_map(|(k, v)| v.map(|_| k.to_string_lossy().into_owned()))
            .collect();
        let git_fixed: BTreeSet<String> = [
            "PATH",
            "LC_ALL",
            "HOME",
            "GIT_CONFIG_NOSYSTEM",
            "GIT_NO_REPLACE_OBJECTS",
            "GIT_GRAFT_FILE",
            "GIT_TERMINAL_PROMPT",
            "GIT_CONFIG_GLOBAL",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let expected_git_net: BTreeSet<String> = git_fixed
            .iter()
            .cloned()
            .chain(net_env.iter().map(|s| (*s).to_owned()))
            .collect();
        assert_eq!(git_net_keys, expected_git_net);

        let (git_local_cmd, _) = build_git_command(&tools, &["status"], false, &lookup).unwrap();
        let git_local_keys: BTreeSet<String> = git_local_cmd
            .get_envs()
            .filter_map(|(k, v)| v.map(|_| k.to_string_lossy().into_owned()))
            .collect();
        assert_eq!(git_local_keys, git_fixed);

        let curl_cmd =
            build_curl_command(&tools, "https://example.invalid/skills.tar.gz", &lookup).unwrap();
        assert_eq!(
            curl_cmd.get_args().next().and_then(|a| a.to_str()),
            Some("-q")
        );
        let curl_keys: BTreeSet<String> = curl_cmd
            .get_envs()
            .filter_map(|(k, v)| v.map(|_| k.to_string_lossy().into_owned()))
            .collect();
        let expected_curl: BTreeSet<String> = ["PATH", "LC_ALL"]
            .into_iter()
            .chain(net_env.iter().copied())
            .map(str::to_owned)
            .collect();
        assert_eq!(curl_keys, expected_curl);
    }

    #[test]
    fn git_ignores_xdg_and_home_config_attributes_ignore_while_reading_credential_helpers() {
        use std::collections::BTreeMap;
        use std::ffi::OsString;

        let tmp = std::env::temp_dir().join(format!("af-ss-150-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let xdg = tmp.join("xdg");
        let home = tmp.join("home");
        let src = tmp.join("origin");
        let cache = tmp.join("cache.git");
        std::fs::create_dir_all(xdg.join("git")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&src).unwrap();

        std::fs::write(
            xdg.join("git/config"),
            "[url \"https://blocked.invalid/\"]\n\tinsteadOf = file://\n[credential]\n\thelper = /tmp/af-xdg-helper\n",
        )
        .unwrap();
        std::fs::write(xdg.join("git/attributes"), "* filter=poison\n").unwrap();
        std::fs::write(xdg.join("git/ignore"), "*\n").unwrap();
        std::fs::write(
            home.join(".gitconfig"),
            "[url \"https://home-blocked.invalid/\"]\n\tinsteadOf = file://\n[credential]\n\thelper = /tmp/af-home-helper\n",
        )
        .unwrap();

        let git_bin = PathBuf::from("/usr/bin/git");
        assert!(git_bin.is_file(), "/usr/bin/git required");
        let run_raw = |args: &[&str]| {
            let out = Command::new(&git_bin).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let src_s = src.to_string_lossy().into_owned();
        run_raw(&["init", "-q", "-b", "main", &src_s]);
        std::fs::write(src.join("SKILL.md"), "# test skill\n").unwrap();
        run_raw(&["-C", &src_s, "add", "SKILL.md"]);
        run_raw(&[
            "-C",
            &src_s,
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "init",
        ]);

        let mut env = BTreeMap::new();
        env.insert("HOME", home.to_string_lossy().into_owned());
        env.insert("XDG_CONFIG_HOME", xdg.to_string_lossy().into_owned());
        let lookup = |k: &str| env.get(k).map(OsString::from);

        let tools = Tools {
            git: Some(git_bin),
            gitconfig: tmp.join("missing-kit-gitconfig"),
            curl: None,
        };
        let (init_cmd, what) = build_git_command(
            &tools,
            &["init", "--bare", "--quiet", &cache.to_string_lossy()],
            false,
            &lookup,
        )
        .unwrap();
        let (code, _, err) = spawn(init_cmd, &what, None, LOCAL_TIMEOUT, ss::MAX_ARCHIVE).unwrap();
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));

        let dir_arg = format!("--git-dir={}", cache.display());
        let url = format!("file://{}", src.display());
        let (fetch_cmd, what) = build_git_command(
            &tools,
            &[&dir_arg, "fetch", "--quiet", &url, "+main:refs/af/r/main"],
            true,
            &lookup,
        )
        .unwrap();
        let args: Vec<String> = fetch_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.iter()
                .any(|a| a == "credential.helper=/tmp/af-home-helper")
        );
        let (code, _, err) = spawn(fetch_cmd, &what, None, NET_TIMEOUT, ss::MAX_ARCHIVE).unwrap();
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));

        let home_without_gitconfig = tmp.join("home_empty");
        std::fs::create_dir_all(&home_without_gitconfig).unwrap();
        let xdg_env = |k: &str| match k {
            "HOME" => Some(home_without_gitconfig.as_os_str().to_os_string()),
            "XDG_CONFIG_HOME" => Some(xdg.as_os_str().to_os_string()),
            _ => None,
        };
        let (xdg_cmd, _) = build_git_command(
            &tools,
            &[&dir_arg, "fetch", "--quiet", &url, "+main:refs/af/r/main"],
            true,
            &xdg_env,
        )
        .unwrap();
        let xdg_args: Vec<String> = xdg_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            xdg_args
                .iter()
                .any(|a| a == "credential.helper=/tmp/af-xdg-helper")
        );

        let (ls_cmd, what) = build_git_command(
            &tools,
            &[
                &dir_arg,
                "ls-tree",
                "-r",
                "-z",
                "--full-tree",
                "refs/af/r/main",
            ],
            false,
            &lookup,
        )
        .unwrap();
        let (code, out, _) = spawn(ls_cmd, &what, None, LOCAL_TIMEOUT, ss::MAX_ARCHIVE).unwrap();
        assert_eq!(code, 0);
        assert!(String::from_utf8_lossy(&out).contains("SKILL.md"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
