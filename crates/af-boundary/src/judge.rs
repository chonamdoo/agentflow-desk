//! The PreToolUse judge (design §7.2): exactly two pre-block rules.
//!
//! - **protected path literal**: a path written in the command (a word's
//!   static prefix, an assignment or `--flag=` value, a redirection target,
//!   an absolute path embedded in a word, a Write/Edit tool path) that lands
//!   in a protected zone. For a bound session every literal counts and the
//!   shell cwd itself must be its int ws; for an unbound session during an
//!   active run only write positions (redirection targets, Write/Edit tool
//!   paths) count — reads, tests and lifecycle commands stay open (D-M4,
//!   G-P14).
//! - **destructive command reach**: a destructive command (`rm`, `git reset
//!   --hard`, `git clean`, `find -delete`, `chmod -R`, `mv` sources, …, also
//!   behind `env`/`nohup`/`sudo`/`sh -c` wrappers) whose targets or working
//!   directory reach into — or contain — a protected zone, symlinks
//!   resolved: tripwire cannot undo those after the fact.
//!
//! There is no per-command write-target table and no third rule. Lifecycle
//! commands (`status`·`continue`·`run`·`start` by the launcher) skip the cwd
//! and destructive checks; their checkout-naming options (`--worktree`,
//! `--run`, `--root`, `--run-dir`) are still path literals (#370). The judge
//! reads only the normalized event, the zones and the launcher judgement.

use std::path::{Component, Path, PathBuf};

use crate::shell::{self, Command, Item, RedirectKind, Script, Word};
use crate::{LIFECYCLE_EXEMPT, PRE_BLOCK_RULES};

pub const RULE_LITERAL: &str = PRE_BLOCK_RULES[1];
pub const RULE_DESTRUCTIVE: &str = PRE_BLOCK_RULES[0];

#[derive(Clone, Debug)]
pub struct Protected {
    pub root: PathBuf,
    /// What the zone is, for messages (`the leader checkout`, `int-…`).
    pub what: String,
}

#[derive(Clone, Debug)]
pub struct ActiveWs {
    pub run: String,
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub enum Mode {
    Bound {
        run: String,
        ws_name: String,
        ws: PathBuf,
    },
    Unbound,
}

pub struct Ctx<'a> {
    pub mode: Mode,
    /// Bound: the int ws. Unbound: the session's own idle checkout, if any.
    pub own: Option<PathBuf>,
    /// Bound: `<common>/agent-flow/runs/<run>` (readable, not writable).
    pub own_runtime: Option<PathBuf>,
    pub protected: Vec<Protected>,
    pub active: Vec<ActiveWs>,
    /// The payload cwd, canonical.
    pub cwd: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// `_launcher_as_bare(word, cwd)`.
    pub launcher: &'a dyn Fn(&str, Option<&Path>) -> bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub rule: &'static str,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Own,
    OwnRuntime,
    Protected(usize),
    Free,
}

/// Lexical normalisation (`.`/`..`, no filesystem access).
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::RootDir => out.push("/"),
            Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(c) => out.push(c),
        }
    }
    if out.as_os_str().is_empty() {
        out.push("/");
    }
    out
}

/// `text` against `base`: absolute as is, relative only with a base.
pub fn lexical(base: Option<&Path>, text: &str) -> Option<PathBuf> {
    if text.is_empty() {
        return None;
    }
    let path = Path::new(text);
    if path.is_absolute() {
        Some(normalize(path))
    } else {
        base.map(|b| normalize(&b.join(path)))
    }
}

/// The longest existing prefix canonicalised, the rest appended; with
/// `follow_final` an existing final symlink is resolved too.
pub fn real(path: &Path, follow_final: bool) -> PathBuf {
    if follow_final && let Ok(c) = std::fs::canonicalize(path) {
        return c;
    }
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut current = path.to_path_buf();
    if !follow_final && let Some(name) = current.file_name() {
        rest.push(name.to_owned());
        current.pop();
    }
    loop {
        if let Ok(c) = std::fs::canonicalize(&current) {
            let mut out = c;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return normalize(&out);
        }
        match current.file_name() {
            Some(name) => {
                rest.push(name.to_owned());
                current.pop();
            }
            None => return path.to_path_buf(),
        }
    }
}

impl Ctx<'_> {
    fn classify(&self, path: &Path) -> Class {
        let mut best: (usize, Class) = (0, Class::Free);
        let mut consider = |root: &Path, class: Class| {
            if path.starts_with(root) {
                let len = root.components().count();
                if len >= best.0 {
                    best = (len, class);
                }
            }
        };
        for (i, p) in self.protected.iter().enumerate() {
            consider(&p.root, Class::Protected(i));
        }
        if let Some(own) = &self.own {
            consider(own, Class::Own);
        }
        if let Some(rt) = &self.own_runtime {
            consider(rt, Class::OwnRuntime);
        }
        best.1
    }

    fn bound(&self) -> bool {
        matches!(self.mode, Mode::Bound { .. })
    }

    fn describe(&self, class: Class) -> String {
        match class {
            Class::Protected(i) => self.protected[i].what.clone(),
            Class::OwnRuntime => "this run's controller state".to_owned(),
            _ => String::new(),
        }
    }

    fn literal_block(&self, path: &Path, class: Class) -> Block {
        let detail = match &self.mode {
            Mode::Bound { ws, .. } => format!(
                "{} ({}) is outside the bound worktree {}",
                path.display(),
                self.describe(class),
                ws.display()
            ),
            Mode::Unbound => format!(
                "{} ({}) is protected while a run is active",
                path.display(),
                self.describe(class)
            ),
        };
        Block {
            rule: RULE_LITERAL,
            detail,
        }
    }

    /// A non-write path reference (any literal for a bound session).
    fn check_ref(&self, path: &Path) -> Option<Block> {
        if !self.bound() {
            return None;
        }
        match self.classify(path) {
            c @ Class::Protected(_) => Some(self.literal_block(path, c)),
            _ => None,
        }
    }

    /// A write position.
    fn check_write(&self, path: &Path) -> Option<Block> {
        match self.classify(path) {
            c @ (Class::Protected(_) | Class::OwnRuntime) => Some(self.literal_block(path, c)),
            _ => None,
        }
    }

    /// Destructive reach: into or containing a protected zone.
    fn check_reach(&self, what: &str, path: &Path) -> Option<Block> {
        for form in [path.to_path_buf(), real(path, true)] {
            let class = self.classify(&form);
            let contains = self
                .protected
                .iter()
                .position(|p| p.root != form && p.root.starts_with(&form));
            let hit = match class {
                Class::Protected(_) | Class::OwnRuntime => Some(class),
                _ => contains.map(Class::Protected),
            };
            if let Some(hit) = hit {
                let allowed = match (&self.mode, &self.own) {
                    (Mode::Bound { ws, .. }, _) => {
                        format!("inside the bound worktree {}", ws.display())
                    }
                    (Mode::Unbound, Some(own)) => format!("inside {}", own.display()),
                    (Mode::Unbound, None) => "outside the protected checkouts".to_owned(),
                };
                return Some(Block {
                    rule: RULE_DESTRUCTIVE,
                    detail: format!(
                        "`{what}` reaches {} ({}) — a destructive command there cannot be detected after the fact; run it only {allowed}",
                        form.display(),
                        self.describe(hit)
                    ),
                });
            }
        }
        None
    }

    fn word_path(&self, cwd: Option<&Path>, w: &Word) -> Option<PathBuf> {
        if w.value.is_empty() {
            return None;
        }
        lexical(cwd, &w.value)
    }

    /// Absolute paths embedded in a word's text (`-c` code, URLs aside).
    fn embedded(&self, text: &str) -> Option<Block> {
        if !self.bound() {
            return None;
        }
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let starts = chars[i] == '/'
                && (i == 0 || " \t\n'\"=(:,;<>|&`{[".contains(chars[i - 1]))
                && !(i > 0 && chars[i - 1] == ':' && chars.get(i + 1) == Some(&'/'));
            if starts {
                let mut j = i;
                while j < chars.len() && !" \t\n'\"`;|&()<>,".contains(chars[j]) {
                    j += 1;
                }
                let token: String = chars[i..j].iter().collect();
                if let Some(block) = self.check_ref(&normalize(Path::new(&token))) {
                    return Some(block);
                }
                i = j;
            } else {
                i += 1;
            }
        }
        None
    }

    fn check_word(&self, cwd: Option<&Path>, w: &Word) -> Option<Block> {
        if !self.bound() {
            return None;
        }
        if let Some(path) = self.word_path(cwd, w)
            && let Some(block) = self.check_ref(&path)
        {
            return Some(block);
        }
        if let Some(value) = shell::flag_value(w)
            && let Some(path) = self.word_path(cwd, &value)
            && let Some(block) = self.check_ref(&path)
        {
            return Some(block);
        }
        self.embedded(&w.value)
    }

    fn ws_named(&self, name: &str) -> Option<&ActiveWs> {
        self.active.iter().find(|a| a.name == name)
    }

    fn ws_of_run(&self, run: &str) -> Option<&ActiveWs> {
        self.active.iter().find(|a| a.run == run)
    }
}

/// The index of the command name behind wrappers, and a `sh -c` script
/// (its word index and text).
fn unwrap(words: &[Word]) -> (usize, Option<(usize, String)>) {
    let mut i = 0;
    let text = |i: usize| words.get(i).and_then(|w| w.text()).unwrap_or("");
    let mut guard = 0;
    while i < words.len() && guard < 64 {
        guard += 1;
        let name = text(i);
        let base = name.rsplit('/').next().unwrap_or(name);
        match base {
            "env" => {
                i += 1;
                while i < words.len() {
                    let t = text(i);
                    if t == "-u" || t == "--unset" || t == "-C" || t == "--chdir" || t == "-S" {
                        i += 2;
                    } else if t.starts_with('-') || (t.contains('=') && !t.starts_with('=')) {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            "nohup" | "setsid" | "builtin" | "exec" | "command" | "time" | "unbuffer" => {
                i += 1;
                while text(i).starts_with('-') {
                    i += 1;
                }
            }
            "nice" | "ionice" | "chrt" | "stdbuf" | "taskset" => {
                i += 1;
                while text(i).starts_with('-') {
                    let t = text(i);
                    i += if matches!(t, "-n" | "-c" | "-p" | "-i" | "-o" | "-e") {
                        2
                    } else {
                        1
                    };
                }
                if base == "chrt" || base == "taskset" {
                    i += 1;
                }
            }
            "sudo" | "doas" => {
                i += 1;
                while text(i).starts_with('-') {
                    let t = text(i);
                    i += if matches!(
                        t,
                        "-u" | "-g" | "-C" | "-h" | "-p" | "-r" | "-t" | "-U" | "-D"
                    ) {
                        2
                    } else {
                        1
                    };
                }
            }
            "timeout" => {
                i += 1;
                while text(i).starts_with('-') {
                    let t = text(i);
                    i += if matches!(t, "-s" | "-k" | "--signal" | "--kill-after") {
                        2
                    } else {
                        1
                    };
                }
                i += 1;
            }
            "xargs" => {
                i += 1;
                while text(i).starts_with('-') {
                    let t = text(i);
                    i += if matches!(t, "-I" | "-n" | "-P" | "-L" | "-s" | "-E" | "-d" | "-a") {
                        2
                    } else {
                        1
                    };
                }
            }
            "sh" | "bash" | "zsh" | "dash" | "ksh" => {
                let mut j = i + 1;
                while j < words.len() {
                    let t = text(j);
                    if t.starts_with('-') && !t.starts_with("--") && t.contains('c') {
                        return (
                            i,
                            words
                                .get(j + 1)
                                .and_then(|w| w.text())
                                .map(|t| (j + 1, t.to_owned())),
                        );
                    }
                    if !t.starts_with('-') {
                        break;
                    }
                    j += 1;
                }
                return (i, None);
            }
            _ => return (i, None),
        }
    }
    (i.min(words.len()), None)
}

fn basename(text: &str) -> &str {
    text.rsplit('/').next().unwrap_or(text)
}

/// Destructive targets of a command (from its name onwards): the label and
/// the target words; `cwd` stands for "the working tree it runs in".
enum Target<'a> {
    Word(&'a Word),
    Cwd,
}

fn non_options(words: &[Word]) -> Vec<&Word> {
    let mut out = Vec::new();
    let mut after_dashdash = false;
    for w in words {
        let t = w.text().unwrap_or("");
        if !after_dashdash && t == "--" {
            after_dashdash = true;
            continue;
        }
        if !after_dashdash && w.complete && t.starts_with('-') && t.len() > 1 {
            continue;
        }
        out.push(w);
    }
    out
}

/// `(label, effective cwd change for git, targets)`.
fn destructive<'a>(words: &'a [Word]) -> Option<(String, Vec<Target<'a>>, Option<&'a Word>)> {
    let name = basename(words.first()?.text()?);
    let args = &words[1..];
    let text = |w: &Word| w.text().unwrap_or("").to_owned();
    match name {
        "rm" | "rmdir" | "shred" | "unlink" => {
            let targets: Vec<Target> = non_options(args).into_iter().map(Target::Word).collect();
            (!targets.is_empty()).then(|| (name.to_owned(), targets, None))
        }
        "mv" => {
            let rest = non_options(args);
            let explicit_target = args
                .iter()
                .any(|w| text(w) == "-t" || text(w).starts_with("--target-directory"));
            let sources: Vec<Target> = if explicit_target {
                rest.into_iter().map(Target::Word).collect()
            } else if rest.len() >= 2 {
                rest[..rest.len() - 1]
                    .iter()
                    .copied()
                    .map(Target::Word)
                    .collect()
            } else {
                Vec::new()
            };
            (!sources.is_empty()).then(|| ("mv".to_owned(), sources, None))
        }
        "chmod" | "chown" | "chgrp" => {
            let recursive = args.iter().any(|w| {
                let t = text(w);
                t == "--recursive"
                    || (t.starts_with('-') && !t.starts_with("--") && t.contains('R'))
            });
            if !recursive {
                return None;
            }
            let rest = non_options(args);
            let targets: Vec<Target> = rest.into_iter().skip(1).map(Target::Word).collect();
            (!targets.is_empty()).then(|| (format!("{name} -R"), targets, None))
        }
        "find" => {
            let mut starts = Vec::new();
            let mut idx = 0;
            while idx < args.len() {
                let t = text(&args[idx]);
                if t.starts_with('-') || t == "(" || t == "!" {
                    break;
                }
                starts.push(Target::Word(&args[idx]));
                idx += 1;
            }
            let expr: Vec<String> = args[idx..].iter().map(text).collect();
            let deletes = expr.iter().enumerate().any(|(k, t)| {
                t == "-delete"
                    || (matches!(t.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir")
                        && expr.get(k + 1).is_some_and(|c| {
                            matches!(basename(c), "rm" | "rmdir" | "shred" | "unlink")
                        }))
            });
            if !deletes {
                return None;
            }
            if starts.is_empty() {
                starts.push(Target::Cwd);
            }
            Some(("find -delete".to_owned(), starts, None))
        }
        "git" => {
            let mut idx = 0;
            let mut chdir: Option<&Word> = None;
            let mut work_tree: Option<&Word> = None;
            while idx < args.len() {
                let t = text(&args[idx]);
                if t == "-C" {
                    chdir = args.get(idx + 1);
                    idx += 2;
                } else if t == "--work-tree" || t == "--git-dir" || t == "-c" || t == "--namespace"
                {
                    if t == "--work-tree" {
                        work_tree = args.get(idx + 1);
                    }
                    idx += 2;
                } else if t.starts_with('-') {
                    idx += 1;
                } else {
                    break;
                }
            }
            let sub = args.get(idx).map(text).unwrap_or_default();
            let rest = &args[(idx + 1).min(args.len())..];
            let flags: Vec<String> = rest.iter().map(text).collect();
            let has = |f: &str| flags.iter().any(|x| x == f);
            let label = format!("git {sub}");
            let tree = || match work_tree {
                Some(w) => vec![Target::Word(w)],
                None => vec![Target::Cwd],
            };
            let pathspecs = || {
                let mut out: Vec<Target> = match flags.iter().position(|f| f == "--") {
                    Some(k) => rest[k + 1..].iter().map(Target::Word).collect(),
                    None => Vec::new(),
                };
                if out.is_empty() {
                    out = tree();
                }
                out
            };
            let out = match sub.as_str() {
                "reset" if has("--hard") || has("--merge") || has("--keep") => tree(),
                "clean" => tree(),
                "checkout" if has("--") || has("-f") || has("--force") || has(".") => pathspecs(),
                "restore" if !(has("--staged") && !has("--worktree") && !has("-W")) => pathspecs(),
                "worktree" => match flags.first().map(String::as_str) {
                    Some("remove" | "move") => {
                        let targets: Vec<Target> = non_options(&rest[1..])
                            .into_iter()
                            .map(Target::Word)
                            .collect();
                        if targets.is_empty() {
                            return None;
                        }
                        targets
                    }
                    _ => return None,
                },
                _ => return None,
            };
            Some((label, out, chdir))
        }
        _ => None,
    }
}

/// One step of the walk.
struct Walk<'c, 'a> {
    ctx: &'c Ctx<'a>,
}

impl Walk<'_, '_> {
    fn script(&self, script: &Script, cwd: Option<PathBuf>, depth: usize) -> Result<(), Block> {
        let mut stack = vec![cwd];
        for item in &script.items {
            match item {
                Item::Push => {
                    let top = stack.last().cloned().flatten();
                    stack.push(top);
                }
                Item::Pop => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                }
                Item::Cmd(cmd) => {
                    let cwd = stack.last().cloned().flatten();
                    if let Some(next) = self.command_inner(cmd, cwd.as_deref(), depth)? {
                        *stack.last_mut().expect("non-empty") = next;
                    }
                }
            }
        }
        Ok(())
    }

    fn command_inner(
        &self,
        cmd: &Command,
        cwd: Option<&Path>,
        depth: usize,
    ) -> Result<Option<Option<PathBuf>>, Block> {
        let ctx = self.ctx;
        let owned_cwd = cwd.map(Path::to_path_buf);
        // Substitutions execute first, in a subshell of this cwd.
        let all_words = cmd
            .assignments
            .iter()
            .chain(cmd.words.iter())
            .chain(cmd.redirects.iter().map(|r| &r.target));
        for w in all_words {
            for sub in &w.subs {
                self.nested(sub, owned_cwd.clone(), depth)?;
            }
        }
        for r in &cmd.redirects {
            match r.kind {
                RedirectKind::Write => {
                    if let Some(path) = ctx.word_path(cwd, &r.target)
                        && let Some(block) = ctx.check_write(&path)
                    {
                        return Err(block);
                    }
                }
                RedirectKind::Read => {
                    if let Some(block) = ctx.check_word(cwd, &r.target) {
                        return Err(block);
                    }
                }
                _ => {}
            }
        }
        for value in &cmd.assignments {
            if let Some(block) = ctx.check_word(cwd, value) {
                return Err(block);
            }
        }
        if cmd.keyword {
            // data words (`for … in`, a `case` subject, `[[ … ]]`): path
            // text only when it looks like a path
            for w in cmd.words.iter().filter(|w| w.value.contains('/')) {
                if let Some(block) = ctx.check_word(cwd, w) {
                    return Err(block);
                }
            }
            return Ok(None);
        }
        if cmd.words.is_empty() {
            return Ok(None);
        }
        let (head, script) = unwrap(&cmd.words);
        let Some(head_word) = cmd.words.get(head) else {
            return Ok(None);
        };
        let name = head_word.text().unwrap_or("");
        // `cd`/`pushd`/`popd` change the cwd of what follows.
        if matches!(name, "cd" | "pushd" | "popd") && head == 0 {
            let target = cmd.words[1..]
                .iter()
                .find(|w| !w.text().is_some_and(|t| t.starts_with('-') && t.len() > 1));
            let next = match (name, target) {
                ("popd", _) => None,
                (_, None) => ctx.home.clone(),
                (_, Some(w)) if w.complete && w.value != "-" => {
                    lexical(cwd, &w.value).map(|p| real(&p, true))
                }
                _ => None,
            };
            return Ok(Some(next));
        }
        let is_launcher = (ctx.launcher)(name, cwd);
        let verb = cmd.words.get(head + 1).and_then(|w| w.text()).unwrap_or("");
        let lifecycle = is_launcher && LIFECYCLE_EXEMPT.contains(&verb);

        // Rule 2: destructive reach (lifecycle commands never are).
        if !lifecycle && let Some((label, targets, chdir)) = destructive(&cmd.words[head..]) {
            let base = match chdir {
                Some(w) if w.complete => lexical(cwd, &w.value),
                Some(_) => None,
                None => owned_cwd.clone(),
            };
            for target in targets {
                let path = match target {
                    Target::Cwd => base.clone(),
                    Target::Word(w) => ctx.word_path(base.as_deref(), w),
                };
                if let Some(path) = path
                    && let Some(block) = ctx.check_reach(&label, &path)
                {
                    return Err(block);
                }
            }
        }

        // Rule 1: protected path literals.
        if let Mode::Bound { ws, .. } = &ctx.mode {
            if !lifecycle
                && let Some(cwd) = cwd
                && ctx.classify(cwd) != Class::Own
            {
                return Err(Block {
                    rule: RULE_LITERAL,
                    detail: format!(
                        "shell cwd {} is outside the bound worktree {}; run the command from it (or `cd {}` first)",
                        cwd.display(),
                        ws.display(),
                        ws.display()
                    ),
                });
            }
            let mut skip = vec![lifecycle; cmd.words.len()];
            if let Some((k, _)) = &script
                && *k < skip.len()
            {
                skip[*k] = true;
            }
            if is_launcher {
                skip[head] = true;
                let mut k = head + 1;
                while k < cmd.words.len() {
                    let t = cmd.words[k].text().unwrap_or("");
                    let (opt, value_word) = match t.split_once('=') {
                        Some((o, _)) if o.starts_with("--") => (o, None),
                        _ => (t, cmd.words.get(k + 1)),
                    };
                    let inline = t.split_once('=').map(|(_, v)| v.to_owned());
                    let value =
                        inline.or_else(|| value_word.and_then(|w| w.text()).map(str::to_owned));
                    let mapped = match opt {
                        "--worktree" => value
                            .as_deref()
                            .and_then(|v| ctx.ws_named(v))
                            .map(|a| a.path.clone()),
                        "--run" => value
                            .as_deref()
                            .and_then(|v| ctx.ws_of_run(v))
                            .map(|a| a.path.clone()),
                        _ => None,
                    };
                    if let Some(path) = mapped {
                        if let Some(block) = ctx.check_ref(&path) {
                            return Err(block);
                        }
                        if t.contains('=') {
                            skip[k] = true;
                        } else if k + 1 < skip.len() {
                            skip[k + 1] = true;
                        }
                    } else if matches!(opt, "--root" | "--run-dir" | "--worktree") {
                        // a path-valued checkout option: judged as a path even
                        // on a lifecycle command (#370)
                        let target = if t.contains('=') {
                            Some(k)
                        } else {
                            Some(k + 1)
                        };
                        if let Some(idx) = target.filter(|i| *i < skip.len()) {
                            skip[idx] = false;
                        }
                    }
                    k += 1;
                }
            }
            for (k, w) in cmd.words.iter().enumerate() {
                if skip[k] {
                    continue;
                }
                if let Some(block) = ctx.check_word(cwd, w) {
                    return Err(block);
                }
            }
        }
        if let Some((_, text)) = script {
            match shell::parse_nested(&text, depth + 1) {
                Ok(inner) => self.nested(&inner, owned_cwd.clone(), depth)?,
                Err(_) => {
                    if let Some(block) = ctx.embedded(&text) {
                        return Err(block);
                    }
                }
            }
        }
        Ok(None)
    }

    fn nested(&self, script: &Script, cwd: Option<PathBuf>, depth: usize) -> Result<(), Block> {
        if depth > shell::MAX_DEPTH {
            return Ok(());
        }
        self.script(script, cwd, depth + 1)
    }
}

/// Judge a shell command.
pub fn judge_command(ctx: &Ctx, command: &str) -> Option<Block> {
    match shell::parse(command) {
        Ok(script) => Walk { ctx }.script(&script, ctx.cwd.clone(), 0).err(),
        // Cannot judge the words: only absolute literals in the raw text.
        Err(_) => ctx.embedded(command),
    }
}

/// Judge Write/Edit tool paths (write positions, symlinks resolved).
pub fn judge_paths(ctx: &Ctx, paths: &[String]) -> Option<Block> {
    for text in paths {
        let Some(path) = lexical(ctx.cwd.as_deref(), text) else {
            if ctx.bound() || !ctx.active.is_empty() {
                return Some(Block {
                    rule: RULE_LITERAL,
                    detail: format!(
                        "relative path {text:?} has no trusted host cwd — it may be outside the bound worktree"
                    ),
                });
            }
            continue;
        };
        for form in [path.clone(), real(&path, true)] {
            if let Some(block) = ctx.check_write(&form) {
                return Some(block);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(launcher: &'a dyn Fn(&str, Option<&Path>) -> bool) -> Ctx<'a> {
        Ctx {
            mode: Mode::Bound {
                run: "r1".into(),
                ws_name: "int-r1".into(),
                ws: PathBuf::from("/w/int-r1"),
            },
            own: Some(PathBuf::from("/w/int-r1")),
            own_runtime: Some(PathBuf::from("/l/.git/agent-flow/runs/r1")),
            protected: vec![
                Protected {
                    root: PathBuf::from("/l"),
                    what: "the leader checkout".into(),
                },
                Protected {
                    root: PathBuf::from("/w/int-r2"),
                    what: "int-r2".into(),
                },
            ],
            active: vec![
                ActiveWs {
                    run: "r1".into(),
                    name: "int-r1".into(),
                    path: PathBuf::from("/w/int-r1"),
                },
                ActiveWs {
                    run: "r2".into(),
                    name: "int-r2".into(),
                    path: PathBuf::from("/w/int-r2"),
                },
            ],
            cwd: Some(PathBuf::from("/w/int-r1")),
            home: None,
            launcher,
        }
    }

    fn launcher(word: &str, _cwd: Option<&Path>) -> bool {
        word == "af"
    }

    #[test]
    fn destructive_detection_sees_wrappers_and_flags() {
        let c = ctx(&launcher);
        for cmd in [
            "env rm -rf /l/x",
            "FOO=1 nohup rm -rf /w",
            "echo hi && rm -rf /l/src",
            "git -C /l checkout -- .",
            "git -C /l clean -fd",
            "git worktree remove /w/int-r2",
            "find /l -name x -delete",
            "find /l -exec rm {} +",
            "chmod -R 755 /l",
            "sudo -u root rm -r /l",
            "bash -c 'rm -rf /l'",
            "mv /w/int-r2/a /tmp/b",
        ] {
            let block = judge_command(&c, cmd).unwrap_or_else(|| panic!("{cmd}"));
            assert_eq!(block.rule, RULE_DESTRUCTIVE, "{cmd}: {block:?}");
        }
        for cmd in [
            "rm -rf build",
            "git reset --hard HEAD",
            "git clean -fdx",
            "find . -delete",
            "git worktree list",
            "chmod +x a.sh",
            "chmod -r f",
            "cp a b",
            "git commit -m 'rm -rf /'",
            "find . -name '*.kt' -exec grep -l x {} +",
        ] {
            assert_eq!(judge_command(&c, cmd), None, "{cmd}");
        }
    }

    #[test]
    fn lifecycle_commands_skip_cwd_but_not_checkout_options() {
        let mut c = ctx(&launcher);
        c.cwd = Some(PathBuf::from("/l"));
        assert_eq!(judge_command(&c, "af status"), None);
        assert_eq!(judge_command(&c, "af continue --worktree int-r1"), None);
        assert!(judge_command(&c, "af continue --worktree int-r2").is_some());
        assert!(judge_command(&c, "af continue --run r2").is_some());
        assert!(judge_command(&c, "echo hi").is_some());
    }
}
