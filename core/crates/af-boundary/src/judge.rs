//! The PreToolUse judge (design §7.2, §32.9): exactly two pre-block rules.
//!
//! - **protected path literal**: a path written in the command (a word's
//!   static prefix, an assignment or `--flag=` value, a redirection target,
//!   an absolute path embedded in a word, a Write/Edit tool path) that lands
//!   in a protected zone. For a bound session every literal counts and the
//!   shell cwd itself must be its int ws; for an unbound session during an
//!   active run only write positions count — reads, tests and lifecycle
//!   commands stay open (D-M4, G-P14).
//! - **destructive command reach**: a destructive command (`rm`, `git reset
//!   --hard`, `git clean`, `find -delete`, `chmod -R`, `mv` sources, …)
//!   whose targets or working directory reach into — or contain — a
//!   protected zone.
//!
//! What each rule sees is exact (v2.10.8):
//! - **undecidable is a decision**: a write position or destructive target
//!   whose path or cwd cannot be fixed statically (`$X`, `cd -`, `cd ""`, an
//!   unterminated quote, `eval "$X"`, a shell reading its script from stdin)
//!   is refused. Only an internal judge error is exit 0 (in `af-cli`).
//! - **expandable syntax is expanded**: `sh -c`, `eval` with static text,
//!   `bash <<< '…'`, `env -C`/`--chdir`, `nice`/`command`/`sudo`/`timeout`…
//!   wrappers (nested, with their cwd), process substitutions, ANSI-C quotes.
//! - **glob/brace components**: a pattern component that can match a
//!   protected path (or one of its ancestors) is treated as that path.
//! - **kernel-order resolution** (each component's symlink before `..`) for
//!   write positions, destructive targets and tool paths; references a
//!   bound session only reads keep their logical path (#146 node_modules).
//!
//! There is no per-command write-target table and no third rule. Lifecycle
//! commands (`status`·`continue`·`run`·`start` by the launcher) skip the cwd
//! and destructive checks; their checkout-naming options (`--worktree`,
//! `--run`, `--root`, `--run-dir`) are still path literals (#370).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::shell::{self, Command, Item, RedirectKind, Script, Word};
use crate::{LIFECYCLE_EXEMPT, PRE_BLOCK_RULES};

pub const RULE_LITERAL: &str = PRE_BLOCK_RULES[1];
pub const RULE_DESTRUCTIVE: &str = PRE_BLOCK_RULES[0];
/// The tag of a `guard-protected-branch` refusal (a separate v1 hook, #169).
pub const PROTECTED_BRANCH: &str = "protected_branch";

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
    /// The run's render dir `<common>/agent-flow/runs/<run>/render`, the one
    /// controller-state path a bound session may read (§32.9 M2).
    pub own_runtime: Option<PathBuf>,
    /// Controller state (`<common>/agent-flow`): ledger, lock, binding log,
    /// sidecars. Off-limits to any worker command, bound or not, except the
    /// render dir above (§32.9 self-runtime writes, binding integrity).
    pub controller: Vec<PathBuf>,
    pub protected: Vec<Protected>,
    pub active: Vec<ActiveWs>,
    /// The payload cwd (or the hook process cwd), canonical.
    pub cwd: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// `CDPATH` is present in the hook environment (H2a).
    pub cdpath: bool,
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
    Controller,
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

/// `text` against `base`, lexically: absolute as is, relative only with a base.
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

/// Kernel-order resolution: components left to right, each symlink
/// expanded before a following `..` is applied (§32.9). Missing components
/// are appended as written. `follow_final` resolves a final symlink too.
pub fn resolve(base: Option<&Path>, text: &str, follow_final: bool) -> Option<PathBuf> {
    if text.is_empty() {
        return None;
    }
    let path = Path::new(text);
    let mut cur = if path.is_absolute() {
        PathBuf::from("/")
    } else {
        let base = base?;
        std::fs::canonicalize(base).unwrap_or_else(|_| normalize(base))
    };
    let mut queue: VecDeque<OsString> = VecDeque::new();
    for comp in path.components() {
        match comp {
            Component::Normal(c) => queue.push_back(c.to_owned()),
            Component::ParentDir => queue.push_back("..".into()),
            _ => {}
        }
    }
    let mut budget = 40;
    let mut missing = false;
    while let Some(comp) = queue.pop_front() {
        if comp == ".." {
            cur.pop();
            continue;
        }
        if comp == "." {
            continue;
        }
        let candidate = cur.join(&comp);
        let last = queue.is_empty();
        if missing || (last && !follow_final) {
            cur = candidate;
            continue;
        }
        match std::fs::symlink_metadata(&candidate) {
            Ok(meta) if meta.file_type().is_symlink() && budget > 0 => {
                budget -= 1;
                let Ok(target) = std::fs::read_link(&candidate) else {
                    cur = candidate;
                    continue;
                };
                let mut front: Vec<OsString> = Vec::new();
                if target.is_absolute() {
                    cur = PathBuf::from("/");
                }
                for c in target.components() {
                    match c {
                        Component::Normal(c) => front.push(c.to_owned()),
                        Component::ParentDir => front.push("..".into()),
                        _ => {}
                    }
                }
                for c in front.into_iter().rev() {
                    queue.push_front(c);
                }
            }
            Ok(_) => cur = candidate,
            Err(_) => {
                missing = true;
                cur = candidate;
            }
        }
    }
    Some(cur)
}

/// What a target word denotes.
enum Eval {
    /// Logical and kernel-resolved forms.
    Path(PathBuf, PathBuf),
    /// A glob/brace/dynamic component: `parent` + a name prefix.
    Pattern { parent: PathBuf, partial: String },
    /// Cannot be fixed statically.
    Undecidable(String),
}

const WRAPPERS_SIMPLE: [&str; 7] = [
    "nohup", "setsid", "builtin", "exec", "command", "time", "unbuffer",
];
const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "mksh"];
const DESTRUCTIVE_WORDS: [&str; 12] = [
    "rm", "rmdir", "shred", "unlink", "mv", "chmod", "chown", "chgrp", "find", "git", "eval",
    "xargs",
];

fn basename(text: &str) -> &str {
    text.rsplit('/').next().unwrap_or(text)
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
        for c in &self.controller {
            consider(c, Class::Controller);
        }
        if let Some(own) = &self.own {
            consider(own, Class::Own);
        }
        if let Some(rt) = &self.own_runtime {
            consider(rt, Class::OwnRuntime);
        }
        best.1
    }

    /// A reference (any position, any mode) into controller state that is not
    /// the readable render dir (§32.9). `None` = not controller state.
    fn controller_ref(&self, cwd: Option<&Path>, w: &Word) -> Option<Block> {
        let check = |text: &str| -> Option<Block> {
            let path = lexical(cwd, text)?;
            matches!(self.classify(&path), Class::Controller)
                .then(|| self.literal_block(&path.display().to_string(), Class::Controller))
        };
        let direct = if let Some(t) = self.tilde(w) {
            check(&t)
        } else if w.complete {
            check(&w.value)
        } else {
            None
        };
        direct.or_else(|| shell::flag_value(w).and_then(|v| self.controller_ref(cwd, &v)))
    }

    /// A pattern component under `parent` that can name a protected path or
    /// one of its ancestors.
    fn pattern_hit(&self, parent: &Path, partial: &str) -> Option<Class> {
        match self.classify(parent) {
            c @ (Class::Protected(_) | Class::OwnRuntime | Class::Controller) => return Some(c),
            Class::Own => return None,
            Class::Free => {}
        }
        for (i, p) in self.protected.iter().enumerate() {
            if let Ok(rest) = p.root.strip_prefix(parent)
                && let Some(Component::Normal(first)) = rest.components().next()
                && first.to_string_lossy().starts_with(partial)
            {
                return Some(Class::Protected(i));
            }
        }
        None
    }

    fn bound(&self) -> bool {
        matches!(self.mode, Mode::Bound { .. })
    }

    fn describe(&self, class: Class) -> String {
        match class {
            Class::Protected(i) => self.protected[i].what.clone(),
            Class::OwnRuntime => "this run's render output".to_owned(),
            Class::Controller => "this run's controller state (ledger, lock, binding)".to_owned(),
            _ => String::new(),
        }
    }

    fn literal_block(&self, shown: &str, class: Class) -> Block {
        let detail = match &self.mode {
            Mode::Bound { ws, .. } => format!(
                "{shown} ({}) is outside the bound worktree {}",
                self.describe(class),
                ws.display()
            ),
            Mode::Unbound => format!(
                "{shown} ({}) is protected while a run is active",
                self.describe(class)
            ),
        };
        Block {
            rule: RULE_LITERAL,
            detail,
        }
    }

    fn undecidable(&self, rule: &'static str, why: &str) -> Block {
        Block {
            rule,
            detail: format!(
                "cannot be judged statically: {why} — write the target as a literal path"
            ),
        }
    }

    /// `~` / `~/…` words resolve against HOME.
    fn tilde(&self, w: &Word) -> Option<String> {
        let rest = w.raw.strip_prefix('~')?;
        if !(rest.is_empty() || rest.starts_with('/')) {
            return None;
        }
        let home = self.home.as_ref()?;
        let tail = shell::lex_word(rest, 0).ok()?;
        tail.complete
            .then(|| format!("{}{}", home.display(), tail.value))
    }

    fn eval(&self, cwd: Option<&Path>, w: &Word, follow_final: bool) -> Eval {
        if w.undecidable {
            return Eval::Undecidable("a NUL-truncated or obfuscated word".into());
        }
        let text = match self.tilde(w) {
            Some(t) => t,
            None if w.complete => w.value.clone(),
            None => {
                let prefix = &w.value;
                if prefix.is_empty() {
                    return Eval::Undecidable(format!("`{}` is computed at run time", w.raw));
                }
                let (parent, partial) = match prefix.rfind('/') {
                    Some(i) => (&prefix[..=i], &prefix[i + 1..]),
                    None => ("", prefix.as_str()),
                };
                let parent = if parent.is_empty() {
                    match cwd {
                        Some(c) => c.to_path_buf(),
                        None => return Eval::Undecidable("the shell cwd is unknown".into()),
                    }
                } else {
                    match resolve(cwd, parent, true) {
                        Some(p) => p,
                        None => return Eval::Undecidable("the shell cwd is unknown".into()),
                    }
                };
                return Eval::Pattern {
                    parent,
                    partial: partial.to_owned(),
                };
            }
        };
        if text.is_empty() {
            return Eval::Undecidable("an empty path".into());
        }
        match (lexical(cwd, &text), resolve(cwd, &text, follow_final)) {
            (Some(l), Some(r)) => Eval::Path(l, r),
            _ => Eval::Undecidable(format!("`{text}` is relative and the shell cwd is unknown")),
        }
    }

    /// A non-write reference (any literal for a bound session; logical path).
    fn check_ref(&self, cwd: Option<&Path>, w: &Word) -> Option<Block> {
        if !self.bound() {
            return None;
        }
        if w.complete || self.tilde(w).is_some() {
            let text = self.tilde(w).unwrap_or_else(|| w.value.clone());
            let path = lexical(cwd, &text)?;
            return match self.classify(&path) {
                c @ Class::Protected(_) => Some(self.literal_block(&path.display().to_string(), c)),
                _ => None,
            };
        }
        if w.value.is_empty() {
            return None;
        }
        let i = w.value.rfind('/')?;
        let (parent, partial) = (&w.value[..=i], &w.value[i + 1..]);
        let parent = lexical(cwd, parent)?;
        match self.pattern_hit(&parent, partial) {
            Some(c @ Class::Protected(_)) => Some(self.literal_block(&w.value, c)),
            _ => None,
        }
    }

    fn check_ref_path(&self, path: &Path) -> Option<Block> {
        if !self.bound() {
            return None;
        }
        match self.classify(path) {
            c @ Class::Protected(_) => Some(self.literal_block(&path.display().to_string(), c)),
            _ => None,
        }
    }

    /// A write position.
    fn check_write(&self, cwd: Option<&Path>, w: &Word) -> Option<Block> {
        match self.eval(cwd, w, false) {
            Eval::Path(l, r) => [l, r].into_iter().find_map(|p| match self.classify(&p) {
                c @ (Class::Protected(_) | Class::OwnRuntime | Class::Controller) => {
                    Some(self.literal_block(&p.display().to_string(), c))
                }
                _ => None,
            }),
            Eval::Pattern { parent, partial } => self
                .pattern_hit(&parent, &partial)
                .map(|c| self.literal_block(&format!("{}/{partial}…", parent.display()), c)),
            Eval::Undecidable(why) => {
                Some(self.undecidable(RULE_LITERAL, &format!("write target {why}")))
            }
        }
    }

    fn reach_block(&self, what: &str, shown: &str, class: Class) -> Block {
        let allowed = match (&self.mode, &self.own) {
            (Mode::Bound { ws, .. }, _) => format!("inside the bound worktree {}", ws.display()),
            (Mode::Unbound, Some(own)) => format!("inside {}", own.display()),
            (Mode::Unbound, None) => "outside the protected checkouts".to_owned(),
        };
        Block {
            rule: RULE_DESTRUCTIVE,
            detail: format!(
                "`{what}` reaches {shown} ({}) — a destructive command there cannot be detected after the fact; run it only {allowed}",
                self.describe(class)
            ),
        }
    }

    fn reach_path(&self, what: &str, path: &Path) -> Option<Block> {
        let class = self.classify(path);
        let contains = self
            .protected
            .iter()
            .position(|p| p.root.as_path() != path && p.root.starts_with(path));
        let hit = match class {
            Class::Protected(_) | Class::OwnRuntime | Class::Controller => Some(class),
            _ => contains.map(Class::Protected),
        };
        hit.map(|c| self.reach_block(what, &path.display().to_string(), c))
    }

    /// Destructive reach of one target.
    fn check_reach(&self, what: &str, target: &Eval) -> Option<Block> {
        match target {
            Eval::Path(l, r) => {
                let full = std::fs::canonicalize(r).unwrap_or_else(|_| r.clone());
                [l, r, &full]
                    .into_iter()
                    .find_map(|p| self.reach_path(what, p))
            }
            Eval::Pattern { parent, partial } => {
                let hit = self.pattern_hit(parent, partial).or_else(|| {
                    // a pattern directly in an ancestor of a protected root
                    self.protected
                        .iter()
                        .position(|p| {
                            p.root.starts_with(parent) && p.root.as_path() != parent.as_path()
                        })
                        .filter(|_| partial.is_empty())
                        .map(Class::Protected)
                });
                hit.map(|c| self.reach_block(what, &format!("{}/{partial}…", parent.display()), c))
            }
            Eval::Undecidable(why) => {
                Some(self.undecidable(RULE_DESTRUCTIVE, &format!("`{what}` target {why}")))
            }
        }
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
                if let Some(block) = self.check_ref_path(&normalize(Path::new(&token))) {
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
        if let Some(block) = self.check_ref(cwd, w) {
            return Some(block);
        }
        if let Some(value) = shell::flag_value(w)
            && let Some(block) = self.check_ref(cwd, &value)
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

/// The command behind its wrappers.
#[derive(Default)]
struct Head {
    index: usize,
    /// `env -C`/`--chdir` values, applied in order.
    chdirs: Vec<Word>,
    /// `NAME=value` given to `env`.
    env: Vec<(String, Word)>,
    /// `sh -c '<script>'`: the script word index and text.
    script: Option<(usize, String)>,
    /// A shell reading its script from stdin.
    stdin_shell: bool,
    /// The command was reached through `xargs`: its targets come (also) from
    /// stdin, so a destructive command behind it is undecidable (M1).
    from_xargs: bool,
}

fn word_of(text: &str) -> Word {
    shell::lex_word(text, 0).unwrap_or_default()
}

fn unwrap(words: &[Word]) -> Head {
    let mut head = Head::default();
    let text = |i: usize| words.get(i).and_then(|w| w.text()).unwrap_or("");
    let mut i = 0;
    let mut guard = 0;
    while i < words.len() && guard < 64 {
        guard += 1;
        let name = text(i);
        let base = basename(name);
        match base {
            "env" => {
                i += 1;
                while i < words.len() {
                    let t = text(i);
                    if t == "-C" || t == "--chdir" {
                        if let Some(w) = words.get(i + 1) {
                            head.chdirs.push(w.clone());
                        }
                        i += 2;
                    } else if let Some(v) = t.strip_prefix("--chdir=") {
                        head.chdirs.push(word_of(v));
                        i += 1;
                    } else if t.starts_with("-C") && t.len() > 2 {
                        head.chdirs.push(word_of(&t[2..]));
                        i += 1;
                    } else if t == "-S" || t == "--split-string" {
                        // `env -S '<string>'`: the string is a command line.
                        if let Some(w) = words.get(i + 1) {
                            head.script = w.text().map(|t| (i + 1, t.to_owned()));
                            if head.script.is_none() {
                                head.stdin_shell = true;
                            }
                        }
                        head.index = i;
                        return head;
                    } else if let Some(v) = t.strip_prefix("-S") {
                        head.script = Some((i, v.to_owned()));
                        head.index = i;
                        return head;
                    } else if t == "-u" || t == "--unset" {
                        i += 2;
                    } else if t.starts_with('-') {
                        i += 1;
                    } else if let Some((n, v)) = words[i].raw.split_once('=')
                        && !n.is_empty()
                        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        head.env.push((n.to_owned(), word_of(v)));
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            "exec" => {
                i += 1;
                while text(i).starts_with('-') {
                    // `exec -a NAME` takes a value.
                    i += if text(i) == "-a" { 2 } else { 1 };
                }
            }
            "busybox" | "toybox" => {
                // `busybox <applet> …`: the applet is the real command.
                i += 1;
            }
            "flock" => {
                i += 1;
                let mut saw_file = false;
                while i < words.len() {
                    let t = text(i);
                    if t == "-c" || t == "--command" {
                        head.script = words
                            .get(i + 1)
                            .and_then(|w| w.text())
                            .map(|t| (i + 1, t.to_owned()));
                        if head.script.is_none() {
                            head.stdin_shell = true;
                        }
                        head.index = i;
                        return head;
                    }
                    if matches!(t, "-w" | "--timeout" | "-E" | "--conflict-exit-code") {
                        i += 2;
                    } else if t.starts_with('-') {
                        i += 1;
                    } else if !saw_file {
                        // the lock file or fd operand
                        saw_file = true;
                        i += 1;
                    } else {
                        break; // the command follows
                    }
                }
            }
            "su" | "runuser" | "script" => {
                let mut j = i + 1;
                while j < words.len() {
                    let t = text(j);
                    if t == "-c"
                        || t == "--command"
                        || (t.starts_with('-') && !t.starts_with("--") && t.contains('c'))
                    {
                        head.script = words
                            .get(j + 1)
                            .and_then(|w| w.text())
                            .map(|t| (j + 1, t.to_owned()));
                        if head.script.is_none() {
                            head.stdin_shell = true;
                        }
                        break;
                    }
                    j += 1;
                }
                head.index = i;
                return head;
            }
            b if WRAPPERS_SIMPLE.contains(&b) => {
                i += 1;
                while text(i).starts_with('-') {
                    i += 1;
                }
            }
            "nice" | "ionice" | "chrt" | "stdbuf" | "taskset" => {
                i += 1;
                while text(i).starts_with('-') {
                    let t = text(i);
                    i += if matches!(t, "-n" | "-c" | "-p" | "-i" | "-o" | "-e" | "--adjustment") {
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
                head.from_xargs = true;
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
            b if SHELLS.contains(&b) => {
                head.index = i;
                let mut j = i + 1;
                while j < words.len() {
                    let t = text(j);
                    // Options that take a value, before `-c` (`bash -o pipefail -c …`).
                    if matches!(t, "-o" | "+o" | "-O" | "+O" | "--rcfile" | "--init-file") {
                        j += 2;
                        continue;
                    }
                    if t.starts_with('-') && !t.starts_with("--") && t.contains('c') {
                        head.script = words
                            .get(j + 1)
                            .and_then(|w| w.text())
                            .map(|t| (j + 1, t.to_owned()));
                        if head.script.is_none() {
                            head.stdin_shell = true; // `-c` with a computed script
                        }
                        return head;
                    }
                    if let Some(rest) = t.strip_prefix("--command=") {
                        head.script = Some((j, rest.to_owned()));
                        return head;
                    }
                    if !t.starts_with('-') || t == "-s" {
                        if t == "-s" {
                            head.stdin_shell = true;
                        }
                        return head;
                    }
                    j += 1;
                }
                head.stdin_shell = true;
                return head;
            }
            _ => {
                head.index = i;
                return head;
            }
        }
    }
    head.index = i.min(words.len());
    head
}

enum Target<'a> {
    Word(&'a Word),
    Owned(Word),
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

/// git's targets: global options (`-C`, `--work-tree[=]`, `--git-dir[=]`)
/// and the `GIT_WORK_TREE`/`GIT_DIR` env.
struct GitCall<'a> {
    chdirs: Vec<Word>,
    work_tree: Option<Word>,
    git_dir: Option<Word>,
    sub: String,
    rest: &'a [Word],
}

fn git_call<'a>(words: &'a [Word], env: &[(String, Word)]) -> GitCall<'a> {
    let text = |w: &Word| w.text().unwrap_or("").to_owned();
    let mut call = GitCall {
        chdirs: Vec::new(),
        work_tree: env
            .iter()
            .rev()
            .find(|(n, _)| n == "GIT_WORK_TREE")
            .map(|(_, w)| w.clone()),
        git_dir: env
            .iter()
            .rev()
            .find(|(n, _)| n == "GIT_DIR")
            .map(|(_, w)| w.clone()),
        sub: String::new(),
        rest: &[],
    };
    let args = &words[1.min(words.len())..];
    let mut idx = 0;
    while idx < args.len() {
        let t = text(&args[idx]);
        let (opt, inline) = match t.split_once('=') {
            Some((o, v)) if o.starts_with("--") => (o.to_owned(), Some(word_of(v))),
            _ => (t.clone(), None),
        };
        match opt.as_str() {
            "-C" => {
                if let Some(w) = args.get(idx + 1) {
                    call.chdirs.push(w.clone());
                }
                idx += 2;
            }
            "--work-tree" | "--git-dir" => {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        idx += 1;
                        args.get(idx).cloned().unwrap_or_default()
                    }
                };
                if opt == "--work-tree" {
                    call.work_tree = Some(value);
                } else {
                    call.git_dir = Some(value);
                }
                idx += 1;
            }
            "-c" | "--namespace" | "--exec-path" | "--config-env" if inline.is_none() => idx += 2,
            _ if t.starts_with('-') => idx += 1,
            _ => break,
        }
    }
    call.sub = args.get(idx).map(text).unwrap_or_default();
    call.rest = &args[(idx + 1).min(args.len())..];
    call
}

/// `(label, targets, git chdirs)` of a destructive command (from its name).
fn destructive<'a>(
    words: &'a [Word],
    env: &[(String, Word)],
) -> Option<(String, Vec<Target<'a>>, Vec<Word>)> {
    let name = basename(words.first()?.text()?);
    let args = &words[1..];
    let text = |w: &Word| w.text().unwrap_or("").to_owned();
    match name {
        "rm" | "rmdir" | "shred" | "unlink" => {
            let targets: Vec<Target> = non_options(args).into_iter().map(Target::Word).collect();
            (!targets.is_empty()).then(|| (name.to_owned(), targets, Vec::new()))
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
            (!sources.is_empty()).then(|| ("mv".to_owned(), sources, Vec::new()))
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
            let targets: Vec<Target> = non_options(args)
                .into_iter()
                .skip(1)
                .map(Target::Word)
                .collect();
            (!targets.is_empty()).then(|| (format!("{name} -R"), targets, Vec::new()))
        }
        "find" => {
            let mut starts = Vec::new();
            let mut idx = 0;
            while idx < args.len() {
                let t = text(&args[idx]);
                if args[idx].complete && (t.starts_with('-') || t == "(" || t == "!") {
                    break;
                }
                starts.push(Target::Word(&args[idx]));
                idx += 1;
            }
            let expr = &args[idx..];
            // `-delete`, or any `-exec*`/`-ok*` whose command (until `;`/`+`,
            // through wrappers and `sh -c`) names a destructive command.
            let deletes = expr.iter().enumerate().any(|(k, w)| {
                let t = text(w);
                if t == "-delete" {
                    return true;
                }
                if !matches!(t.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
                    return false;
                }
                let run: Vec<Word> = expr[k + 1..]
                    .iter()
                    .take_while(|c| {
                        let s = text(c);
                        s != ";" && s != "+"
                    })
                    .cloned()
                    .collect();
                exec_runs_destructive(&run)
            });
            if !deletes {
                return None;
            }
            if starts.is_empty() {
                starts.push(Target::Cwd);
            }
            Some(("find -delete".to_owned(), starts, Vec::new()))
        }
        "git" => {
            let call = git_call(words, env);
            let flags: Vec<String> = call.rest.iter().map(text).collect();
            let has = |f: &str| flags.iter().any(|x| x == f);
            let label = format!("git {}", call.sub);
            let mut tree: Vec<Target> = match &call.work_tree {
                Some(w) => vec![Target::Owned(w.clone())],
                None => vec![Target::Cwd],
            };
            if let Some(g) = &call.git_dir {
                tree.push(Target::Owned(g.clone()));
            }
            let pathspecs = |tree: Vec<Target<'a>>| -> Vec<Target<'a>> {
                let mut out: Vec<Target> = match flags.iter().position(|f| f == "--") {
                    Some(k) => call.rest[k + 1..].iter().map(Target::Word).collect(),
                    None => Vec::new(),
                };
                if out.is_empty() {
                    out = tree;
                }
                out
            };
            let out = match call.sub.as_str() {
                "reset" if has("--hard") || has("--merge") || has("--keep") => tree,
                "clean" => tree,
                "checkout" if has("--") || has("-f") || has("--force") || has(".") => {
                    pathspecs(tree)
                }
                "restore" if !(has("--staged") && !has("--worktree") && !has("-W")) => {
                    pathspecs(tree)
                }
                "worktree" => match flags.first().map(String::as_str) {
                    Some("remove" | "move") => {
                        let targets: Vec<Target> = non_options(&call.rest[1..])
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
            Some((label, out, call.chdirs))
        }
        _ => None,
    }
}

/// The destructive-command label a command carries by verb and flags, ignoring
/// whether its file targets are present as literal arguments. Used for the
/// `xargs <cmd>` case, where the targets come from stdin (M1).
fn destructive_label(words: &[Word]) -> Option<String> {
    let name = basename(words.first()?.text()?);
    let text = |w: &Word| w.text().unwrap_or("").to_owned();
    let args = &words[1..];
    match name {
        "rm" | "rmdir" | "shred" | "unlink" => Some(name.to_owned()),
        "mv" => Some("mv".to_owned()),
        "chmod" | "chown" | "chgrp" => {
            let recursive = args.iter().any(|w| {
                let t = text(w);
                t == "--recursive"
                    || (t.starts_with('-') && !t.starts_with("--") && t.contains('R'))
            });
            recursive.then(|| format!("{name} -R"))
        }
        _ => None,
    }
}

/// The command run by `find -exec`/`-execdir` (through wrappers and `sh -c`,
/// one nesting level at a time) names a destructive command (M1).
fn exec_runs_destructive(words: &[Word]) -> bool {
    if words.is_empty() {
        return false;
    }
    let head = unwrap(words);
    if let Some((_, script)) = &head.script {
        return script_runs_destructive(script, 0);
    }
    let name = words.get(head.index).and_then(|w| w.text()).unwrap_or("");
    matches!(basename(name), "rm" | "rmdir" | "shred" | "unlink")
}

/// A shell script (an `-exec sh -c '…'` body) runs a destructive command. An
/// unparseable body is treated as destructive (undecidable = deny).
fn script_runs_destructive(src: &str, depth: usize) -> bool {
    if depth >= 8 {
        return true;
    }
    match shell::parse(src) {
        Ok(script) => script.commands().any(|cmd| {
            let head = unwrap(&cmd.words);
            if let Some((_, inner)) = &head.script {
                return script_runs_destructive(inner, depth + 1);
            }
            let name = cmd
                .words
                .get(head.index)
                .and_then(|w| w.text())
                .unwrap_or("");
            matches!(basename(name), "rm" | "rmdir" | "shred" | "unlink")
        }),
        Err(_) => true,
    }
}

/// What a walk judges.
pub enum Purpose<'f> {
    /// The two pre-block rules.
    Boundary,
    /// `git commit|push` on a protected branch: `branch_of(work dir, git dir)`.
    Branch(&'f dyn Fn(&Path, Option<&Path>) -> Option<String>),
}

struct Walk<'c, 'a, 'f> {
    ctx: &'c Ctx<'a>,
    purpose: &'c Purpose<'f>,
    /// `CDPATH` is set in the hook env or somewhere in this command — a
    /// relative `cd` target may resolve under it, so it is undecidable (H2a).
    cdpath: bool,
    /// `shopt -s extglob` appears in this command — its `@(…)` patterns are
    /// not reproduced, so a risky command is undecidable (M4).
    extglob: bool,
}

/// Does the parsed script set `CDPATH` (`export`/`declare -x`/a standalone
/// assignment)? A prefix assignment on the `cd` itself is handled per command.
fn script_sets_cdpath(script: &Script) -> bool {
    script.commands().any(|cmd| {
        let names = || cmd.assignment_names.iter().any(|n| n == "CDPATH");
        let exported = cmd
            .words
            .first()
            .and_then(|w| w.text())
            .is_some_and(|w| matches!(basename(w), "export" | "declare" | "typeset" | "local"))
            && cmd.words.iter().any(|w| w.raw.starts_with("CDPATH="));
        // A standalone `CDPATH=…` (no command word) persists for the shell.
        (cmd.words.is_empty() && names()) || exported
    })
}

fn script_sets_extglob(script: &Script) -> bool {
    script.commands().any(|cmd| {
        cmd.words.first().and_then(|w| w.text()).map(basename) == Some("shopt")
            && cmd.words.iter().any(|w| w.text() == Some("extglob"))
    })
}

impl Walk<'_, '_, '_> {
    /// The cwd after `cd`/`pushd` (`popd` keeps it — the pushd stack is not
    /// tracked, which only narrows, never widens). `Some(None)` = unknown.
    /// `cd` is bash-default logical (`-L`): the target is normalised
    /// lexically before symlinks, unless `-P` is given (§32.9, H2b).
    fn cd_target(&self, cmd: &Command, head: &Head, cwd: Option<&Path>) -> Option<PathBuf> {
        let args = &cmd.words[(head.index + 1).min(cmd.words.len())..];
        let verb = cmd
            .words
            .get(head.index)
            .and_then(|w| w.text())
            .unwrap_or("");
        if verb == "popd" {
            return cwd.map(Path::to_path_buf);
        }
        let physical = args
            .iter()
            .take_while(|w| w.text() != Some("--"))
            .any(|w| w.text() == Some("-P"));
        let target = args
            .iter()
            .find(|w| !(w.complete && w.value.starts_with('-') && w.value.len() > 1));
        let ctx = self.ctx;
        match target {
            None if verb == "cd" => ctx.home.clone(),
            None => None,
            Some(w) => {
                if let Some(t) = ctx.tilde(w) {
                    return resolve(cwd, &t, !physical);
                }
                if !w.complete || w.value.is_empty() || w.value == "-" {
                    return None;
                }
                // CDPATH + a relative target: the real cwd is undecidable.
                let rel = !matches!(w.value.as_str(), s if s.starts_with('/') || s.starts_with("./") || s.starts_with("../") || s == "." || s == "..");
                let cdpath = self.cdpath || cmd.assignment_names.iter().any(|n| n == "CDPATH");
                if cdpath && rel {
                    return None;
                }
                if physical {
                    return resolve(cwd, &w.value, true);
                }
                // bash -L: normalise `..` lexically, then make it real.
                let joined = if Path::new(&w.value).is_absolute() {
                    PathBuf::from(&w.value)
                } else {
                    cwd?.join(&w.value)
                };
                let lexical = normalize(&joined);
                Some(std::fs::canonicalize(&lexical).unwrap_or(lexical))
            }
        }
    }

    fn boundary_undecidable(&self, cmd: &Command) -> bool {
        // A risky command (write redirection or a destructive word) whose
        // meaning we deliberately do not reproduce.
        self.boundary()
            && (cmd.redirects.iter().any(|r| r.kind == RedirectKind::Write)
                || cmd
                    .words
                    .iter()
                    .filter_map(|w| w.text())
                    .any(|w| DESTRUCTIVE_WORDS.contains(&basename(w))))
    }

    fn boundary(&self) -> bool {
        matches!(self.purpose, Purpose::Boundary)
    }

    fn script(&self, script: &Script, cwd: Option<PathBuf>, depth: usize) -> Result<(), Block> {
        if depth > shell::MAX_DEPTH {
            return Ok(());
        }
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
                    if let Some(next) = self.command(cmd, cwd.as_deref(), depth)? {
                        *stack.last_mut().expect("non-empty") = next;
                    }
                }
            }
        }
        Ok(())
    }

    fn nested_text(&self, text: &str, cwd: Option<&Path>, depth: usize) -> Result<(), Block> {
        match shell::parse_nested(text, depth + 1) {
            Ok(inner) => self.script(&inner, cwd.map(Path::to_path_buf), depth + 1),
            Err(_) => match unparsable(self.ctx, self.purpose, text) {
                Some(block) => Err(block),
                None => Ok(()),
            },
        }
    }

    /// Judge one command; `Ok(Some(cwd))` when it changes the cwd.
    fn command(
        &self,
        cmd: &Command,
        cwd: Option<&Path>,
        depth: usize,
    ) -> Result<Option<Option<PathBuf>>, Block> {
        let ctx = self.ctx;
        // Substitutions execute first, in a subshell of this cwd.
        for w in cmd
            .assignments
            .iter()
            .chain(cmd.words.iter())
            .chain(cmd.redirects.iter().map(|r| &r.target))
        {
            for sub in &w.subs {
                self.script(sub, cwd.map(Path::to_path_buf), depth + 1)?;
            }
        }
        let head = if cmd.keyword || cmd.words.is_empty() {
            Head::default()
        } else {
            unwrap(&cmd.words)
        };
        // cd / pushd / popd, recognised after builtin/command and regardless
        // of quoting (`"cd"`, `builtin cd`, `command cd`) — it is the command,
        // not a reserved word (H1).
        if head.script.is_none()
            && cmd
                .words
                .get(head.index)
                .and_then(|w| w.text())
                .is_some_and(|n| matches!(n, "cd" | "pushd" | "popd"))
        {
            return Ok(Some(self.cd_target(cmd, &head, cwd)));
        }
        if self.extglob && self.boundary_undecidable(cmd) {
            return Err(ctx.undecidable(
                RULE_LITERAL,
                "`shopt -s extglob` makes the targets undecidable",
            ));
        }
        // The cwd the command really runs in (`env -C`, nested).
        let mut run_cwd = cwd.map(Path::to_path_buf);
        for dir in &head.chdirs {
            run_cwd = match ctx.tilde(dir).or_else(|| dir.text().map(str::to_owned)) {
                Some(t) if !t.is_empty() => resolve(run_cwd.as_deref(), &t, true),
                _ => None,
            };
        }
        let run_cwd = run_cwd.as_deref();
        // Controller state is off-limits to any worker command, bound or not
        // (every position, not only write positions) — §32.9.
        for w in cmd
            .words
            .iter()
            .chain(cmd.assignments.iter())
            .chain(cmd.redirects.iter().map(|r| &r.target))
        {
            if let Some(block) = self.ctx.controller_ref(run_cwd, w) {
                return Err(block);
            }
        }
        let mut env: Vec<(String, Word)> = cmd
            .assignment_names
            .iter()
            .cloned()
            .zip(cmd.assignments.iter().cloned())
            .collect();
        env.extend(head.env.iter().cloned());

        if let Purpose::Branch(branch_of) = self.purpose {
            if let Some(words) = cmd.words.get(head.index..)
                && words.first().and_then(|w| w.text()).map(basename) == Some("git")
            {
                let call = git_call(words, &env);
                if matches!(call.sub.as_str(), "commit" | "push") {
                    let mut dir = run_cwd.map(Path::to_path_buf);
                    for c in &call.chdirs {
                        dir = c.text().and_then(|t| resolve(dir.as_deref(), t, true));
                    }
                    if let Some(w) = &call.work_tree {
                        dir = w.text().and_then(|t| resolve(dir.as_deref(), t, true));
                    }
                    let git_dir = call
                        .git_dir
                        .as_ref()
                        .and_then(|w| w.text())
                        .and_then(|t| resolve(dir.as_deref(), t, true));
                    if let Some(dir) = dir
                        && let Some(branch) = branch_of(&dir, git_dir.as_deref())
                    {
                        return Err(Block {
                            rule: PROTECTED_BRANCH,
                            detail: branch,
                        });
                    }
                }
            }
            return self.expand(cmd, &head, run_cwd, depth).map(|()| None);
        }

        for r in &cmd.redirects {
            if r.kind == RedirectKind::Write
                && let Some(block) = ctx.check_write(cwd, &r.target)
            {
                return Err(block);
            }
            if r.kind == RedirectKind::Read
                && let Some(block) = ctx.check_word(cwd, &r.target)
            {
                return Err(block);
            }
        }
        for value in &cmd.assignments {
            if let Some(block) = ctx.check_word(cwd, value) {
                return Err(block);
            }
        }
        if cmd.keyword {
            // data words (`for … in`, a `case` subject, `[[ … ]]`)
            for w in cmd.words.iter().filter(|w| w.value.contains('/')) {
                if let Some(block) = ctx.check_word(cwd, w) {
                    return Err(block);
                }
            }
            return Ok(None);
        }
        let Some(head_word) = cmd.words.get(head.index) else {
            return Ok(None);
        };
        let name = head_word.text().unwrap_or("");
        let is_launcher = (ctx.launcher)(name, run_cwd);
        let verb = cmd
            .words
            .get(head.index + 1)
            .and_then(|w| w.text())
            .unwrap_or("");
        let lifecycle = is_launcher && LIFECYCLE_EXEMPT.contains(&verb);

        // A destructive command fed by xargs takes its targets from stdin, so
        // reach is undecidable even when no target is spelled in the argv (M1).
        if !lifecycle
            && head.from_xargs
            && let Some(label) = destructive_label(&cmd.words[head.index..])
        {
            return Err(ctx.undecidable(
                RULE_DESTRUCTIVE,
                &format!("`{label}` reads its targets from xargs stdin"),
            ));
        }

        // Rule 2: destructive reach (lifecycle commands never are).
        if !lifecycle
            && let Some((label, targets, chdirs)) = destructive(&cmd.words[head.index..], &env)
        {
            let mut base = run_cwd.map(Path::to_path_buf);
            let mut undecidable_base = false;
            for c in &chdirs {
                match ctx.eval(base.as_deref(), c, true) {
                    Eval::Path(_, r) => base = Some(r),
                    Eval::Pattern { parent, partial } => {
                        if let Some(block) =
                            ctx.check_reach(&label, &Eval::Pattern { parent, partial })
                        {
                            return Err(block);
                        }
                        undecidable_base = true;
                    }
                    Eval::Undecidable(why) => {
                        return Err(ctx
                            .undecidable(RULE_DESTRUCTIVE, &format!("`{label}` directory {why}")));
                    }
                }
            }
            for target in targets {
                let eval = match &target {
                    Target::Cwd => match &base {
                        Some(b) if !undecidable_base => Eval::Path(b.clone(), b.clone()),
                        _ if undecidable_base => continue,
                        _ => Eval::Undecidable("the shell cwd is unknown".into()),
                    },
                    Target::Word(w) => ctx.eval(base.as_deref(), w, true),
                    Target::Owned(w) => ctx.eval(base.as_deref(), w, true),
                };
                if let Some(block) = ctx.check_reach(&label, &eval) {
                    return Err(block);
                }
            }
        }

        // Rule 1: protected path literals of a bound session.
        if let Mode::Bound { ws, .. } = &ctx.mode {
            if !lifecycle {
                match run_cwd {
                    Some(c) if ctx.classify(c) == Class::Own => {}
                    Some(c) => {
                        return Err(Block {
                            rule: RULE_LITERAL,
                            detail: format!(
                                "shell cwd {} is outside the bound worktree {}; run the command from it (or `cd {}` first)",
                                c.display(),
                                ws.display(),
                                ws.display()
                            ),
                        });
                    }
                    None => {
                        return Err(ctx.undecidable(
                            RULE_LITERAL,
                            &format!(
                                "the shell cwd is unknown — it must be the bound worktree {}",
                                ws.display()
                            ),
                        ));
                    }
                }
            }
            let mut skip = vec![lifecycle; cmd.words.len()];
            if let Some((k, _)) = &head.script
                && *k < skip.len()
            {
                skip[*k] = true;
            }
            if is_launcher {
                skip[head.index] = true;
                let mut k = head.index + 1;
                while k < cmd.words.len() {
                    let t = cmd.words[k].text().unwrap_or("");
                    let (opt, inline) = match t.split_once('=') {
                        Some((o, v)) if o.starts_with("--") => (o, Some(v.to_owned())),
                        _ => (t, None),
                    };
                    let value = inline.clone().or_else(|| {
                        cmd.words
                            .get(k + 1)
                            .and_then(|w| w.text())
                            .map(str::to_owned)
                    });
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
                    let value_index = if inline.is_some() { k } else { k + 1 };
                    if let Some(path) = mapped {
                        if let Some(block) = ctx.check_ref_path(&path) {
                            return Err(block);
                        }
                        if value_index < skip.len() {
                            skip[value_index] = true;
                        }
                    } else if matches!(
                        opt,
                        "--provision-root" | "--root" | "--run-dir" | "--worktree"
                    ) && value_index < skip.len()
                    {
                        skip[value_index] = false;
                    }
                    k += 1;
                }
            }
            for (k, w) in cmd.words.iter().enumerate() {
                if !skip[k]
                    && let Some(block) = ctx.check_word(run_cwd, w)
                {
                    return Err(block);
                }
            }
        }
        self.expand(cmd, &head, run_cwd, depth).map(|()| None)
    }

    /// Scripts a command runs from text: `sh -c`, `eval`, `bash <<< '…'`.
    fn expand(
        &self,
        cmd: &Command,
        head: &Head,
        cwd: Option<&Path>,
        depth: usize,
    ) -> Result<(), Block> {
        let name = cmd
            .words
            .get(head.index)
            .and_then(|w| w.text())
            .map(basename);
        if name == Some("eval") {
            let args = &cmd.words[head.index + 1..];
            if args.iter().all(|w| w.complete) {
                let text: Vec<&str> = args.iter().map(|w| w.value.as_str()).collect();
                return self.nested_text(&text.join(" "), cwd, depth);
            }
            return self.refuse_execution("`eval` of text computed at run time");
        }
        // `git -c alias.x='!cmd'` / `-c core.pager='!cmd'`: git runs the `!`
        // value through the shell, so expand it (M1).
        if name == Some("git") {
            for w in &cmd.words[head.index + 1..] {
                let Some(t) = w.text() else { continue };
                if let Some(value) = t.strip_prefix("-c").filter(|v| !v.is_empty()).or(Some(t))
                    && let Some((_key, val)) = value.split_once('=')
                    && let Some(script) = val.strip_prefix('!')
                    && !script.is_empty()
                {
                    self.nested_text(script, cwd, depth)?;
                }
            }
        }
        if let Some((_, text)) = &head.script {
            return self.nested_text(text, cwd, depth);
        }
        if head.stdin_shell {
            let herestring = cmd
                .redirects
                .iter()
                .find(|r| r.kind == RedirectKind::HereString);
            return match herestring {
                Some(r) if r.target.complete => self.nested_text(&r.target.value, cwd, depth),
                _ => {
                    self.refuse_execution("a shell reading its script from stdin cannot be judged")
                }
            };
        }
        Ok(())
    }

    fn refuse_execution(&self, why: &str) -> Result<(), Block> {
        if !self.boundary() {
            return Ok(());
        }
        if !self.ctx.bound() && self.ctx.active.is_empty() {
            return Ok(());
        }
        Err(self.ctx.undecidable(RULE_LITERAL, why))
    }
}

/// A command the parser cannot read (unterminated quote, nesting too deep):
/// refused when it may write or destroy, else judged on its raw text.
fn unparsable(ctx: &Ctx, purpose: &Purpose, text: &str) -> Option<Block> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || ";|&()`$\"'".contains(c))
        .collect();
    match purpose {
        Purpose::Boundary => {
            let risky = text.contains('>')
                || words
                    .iter()
                    .any(|w| DESTRUCTIVE_WORDS.contains(&basename(w)));
            if risky {
                return Some(ctx.undecidable(
                    RULE_LITERAL,
                    "the command does not parse (unterminated quote or nesting)",
                ));
            }
            ctx.embedded(text)
        }
        Purpose::Branch(_) => (words.contains(&"git")
            && (words.contains(&"commit") || words.contains(&"push")))
        .then(|| Block {
            rule: PROTECTED_BRANCH,
            detail: "(undecidable)".to_owned(),
        }),
    }
}

fn walk(ctx: &Ctx, purpose: &Purpose, command: &str) -> Option<Block> {
    match shell::parse(command) {
        Ok(script) => {
            let cdpath = ctx.cdpath || script_sets_cdpath(&script);
            let extglob = script_sets_extglob(&script);
            Walk {
                ctx,
                purpose,
                cdpath,
                extglob,
            }
            .script(&script, ctx.cwd.clone(), 0)
            .err()
        }
        Err(_) => unparsable(ctx, purpose, command),
    }
}

/// Judge a shell command against the two rules.
pub fn judge_command(ctx: &Ctx, command: &str) -> Option<Block> {
    walk(ctx, &Purpose::Boundary, command)
}

/// The protected branch a `git commit|push` in `command` would land on
/// (same wrapper and `cd` reading as the boundary judge).
pub fn protected_branch(
    ctx: &Ctx,
    command: &str,
    branch_of: &dyn Fn(&Path, Option<&Path>) -> Option<String>,
) -> Option<String> {
    walk(ctx, &Purpose::Branch(branch_of), command).map(|b| b.detail)
}

/// Judge Write/Edit tool paths (write positions, kernel-order resolution).
pub fn judge_paths(ctx: &Ctx, paths: &[String]) -> Option<Block> {
    for text in paths {
        let (Some(logical), Some(real)) = (
            lexical(ctx.cwd.as_deref(), text),
            resolve(ctx.cwd.as_deref(), text, true),
        ) else {
            if ctx.bound() || !ctx.active.is_empty() {
                return Some(Block {
                    rule: RULE_LITERAL,
                    detail: format!(
                        "relative path {text:?} has no trusted cwd — it may be outside the bound worktree"
                    ),
                });
            }
            continue;
        };
        for form in [logical, real] {
            if let c @ (Class::Protected(_) | Class::OwnRuntime | Class::Controller) =
                ctx.classify(&form)
            {
                return Some(ctx.literal_block(&form.display().to_string(), c));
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
            own_runtime: Some(PathBuf::from("/l/.git/agent-flow/runs/r1/render")),
            controller: vec![PathBuf::from("/l/.git/agent-flow")],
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
            home: Some(PathBuf::from("/home/u")),
            cdpath: false,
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
            "env -C /l rm -rf src",
            "rm -rf /w/int-r?",
            "git --work-tree=/l --git-dir=/l/.git reset --hard",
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
            "rm -rf build/*",
        ] {
            assert_eq!(judge_command(&c, cmd), None, "{cmd}");
        }
    }

    #[test]
    fn undecidable_targets_are_refused() {
        let c = ctx(&launcher);
        for cmd in [
            "rm -rf $X",
            "printf x > $OUT",
            "cd -; ls",
            "cd \"\"; ls",
            "eval \"$X\"",
            "echo x | sh",
            "echo \"x > f",
        ] {
            assert!(judge_command(&c, cmd).is_some(), "{cmd}");
        }
        for cmd in [
            "cat $X",
            "eval 'echo hi'",
            "bash <<< 'echo hi'",
            "echo $(true)",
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

    fn norm(text: &str) -> String {
        normalize(Path::new(text)).to_string_lossy().into_owned()
    }

    #[test]
    fn normalize_folds_dot_dotdot_and_repeated_separators_lexically() {
        for (input, want) in [
            ("/a/b/c", "/a/b/c"),
            ("/a/./b", "/a/b"),
            ("/a/b/../c", "/a/c"),
            ("/a/b/..", "/a"),
            ("/a//b///c", "/a/b/c"),
            ("/a/b/", "/a/b"),
            ("/./a/./b/.", "/a/b"),
            ("/a/b/../../c", "/c"),
            ("/a/../b/../c", "/c"),
            ("/", "/"),
            ("/.", "/"),
            ("a/b/../c", "a/c"),
            ("a/./b", "a/b"),
            ("./a/b", "a/b"),
            ("././a", "a"),
        ] {
            assert_eq!(norm(input), want, "normalize({input:?})");
        }
    }

    #[test]
    fn normalize_never_climbs_above_the_root() {
        for (input, want) in [
            ("/..", "/"),
            ("/../..", "/"),
            ("/a/../..", "/"),
            ("/a/../../b", "/b"),
            ("/../a", "/a"),
            ("/a/b/../../../../c", "/c"),
        ] {
            assert_eq!(norm(input), want, "normalize({input:?})");
        }
    }

    // What this proves: the RESULT of `normalize` is purely lexical, i.e. it is
    // the same whether or not the path exists and a symlink is never resolved.
    // What it cannot prove: that `normalize` makes no filesystem call at all.
    // A stray `let _ = std::fs::metadata(path);` whose result is discarded
    // leaves the output unchanged, and a unit test has no portable way to
    // observe a syscall (no seccomp/ptrace/mount hook without product changes),
    // so "no filesystem access" itself is only the doc comment's promise.
    #[test]
    fn normalize_is_lexical_and_never_resolves_symlinks() {
        // A path that does not exist normalises like any other.
        assert_eq!(
            norm("/af-no-such-dir-4d1c/x/../y/./z"),
            "/af-no-such-dir-4d1c/y/z"
        );
        // A symlink is not resolved: `link/..` is the link's lexical parent
        // (the scratch dir), not the parent of its target (`real`).
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("canonical temp dir");
        let dir = root.join(format!("af-judge-normalize-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("real/sub")).expect("scratch dirs");
        std::os::unix::fs::symlink(dir.join("real/sub"), dir.join("link")).expect("symlink");
        assert_eq!(normalize(&dir.join("link")), dir.join("link"));
        assert_eq!(normalize(&dir.join("link").join(".")), dir.join("link"));
        let through_link = dir.join("link").join("..").join("x");
        assert_eq!(normalize(&through_link), dir.join("x"));
        assert_ne!(
            std::fs::canonicalize(dir.join("link").join(".."))
                .expect("the filesystem resolves the link")
                .join("x"),
            dir.join("x"),
            "the filesystem would have resolved it differently"
        );
        // The same holds when the symlink dangles.
        std::os::unix::fs::symlink(dir.join("gone"), dir.join("dangling")).expect("symlink");
        assert_eq!(
            normalize(&dir.join("dangling").join("..").join("y")),
            dir.join("y")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
