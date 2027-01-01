use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::login_dirs::LoginDenyRun;

const PROFILE_NAME: &str = "afdesk_login_guard";
const READ_ONLY_MODE: &str = "sandbox_mode=\"read-only\"";
const WORKSPACE_WRITE_MODE: &str = "sandbox_mode=\"workspace-write\"";

#[derive(Debug, Default, PartialEq, Eq)]
struct UserSandbox {
    network_access: bool,
    exclude_tmpdir: bool,
    exclude_slash_tmp: bool,
    writable_roots: Vec<String>,
}

fn quoted(value: &str) -> String {
    serde_json::Value::from(value).to_string()
}

fn closing_quote(text: &str) -> Option<usize> {
    let delimiter = ["\"\"\"", "'''", "\"", "'"]
        .into_iter()
        .find(|quote| text.starts_with(quote))?;
    let mut index = delimiter.len();
    while index < text.len() {
        let rest = &text[index..];
        if delimiter.starts_with('"') && rest.starts_with('\\') {
            index += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
        } else if rest.starts_with(delimiter) {
            return Some(index + delimiter.len());
        } else {
            index += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    Some(text.len())
}

fn split_top_level(text: &str, separators: &[char]) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut depth = 0usize;
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let Some(ch) = rest.chars().next() else { break };
        let len = match ch {
            '"' | '\'' => closing_quote(rest).unwrap_or(1),
            '#' => rest.find('\n').unwrap_or(rest.len()),
            _ => ch.len_utf8(),
        };
        match ch {
            '[' | '{' => depth += 1,
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && separators.contains(&ch) {
            parts.push(String::new());
        } else if ch != '#'
            && let Some(part) = parts.last_mut()
        {
            part.push_str(&rest[..len]);
        }
        index += len;
    }
    parts
}

fn plain_key(raw: &str) -> String {
    split_top_level(raw, &['.'])
        .iter()
        .map(|part| unquoted(part).unwrap_or_else(|| part.trim().to_string()))
        .collect::<Vec<_>>()
        .join(".")
}

fn key_and_value(statement: &str) -> Option<(String, &str)> {
    let key_len = split_top_level(statement, &['=']).first()?.len();
    let value = statement.get(key_len..)?.strip_prefix('=')?;
    Some((plain_key(&statement[..key_len]), value.trim()))
}

fn unquoted(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if let Some(literal) = raw
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return Some(literal.to_string());
    }
    serde_json::from_str(raw).ok()
}

fn config_values(raw: &str) -> BTreeMap<String, String> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut values = BTreeMap::new();
    let mut section = String::new();
    for statement in split_top_level(raw, &['\n']) {
        let statement = statement.trim();
        if let Some(header) = statement
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = format!("{}.", plain_key(header));
            continue;
        }
        let Some((key, value)) = key_and_value(statement) else {
            continue;
        };
        let key = format!("{section}{key}");
        if let Some(table) = value
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            for entry in split_top_level(table, &[',', '\n']) {
                if let Some((name, inner)) = key_and_value(&entry) {
                    values.insert(format!("{key}.{name}"), inner.to_string());
                }
            }
        } else {
            values.insert(key, value.to_string());
        }
    }
    values
}

fn absolute_root(root: &str, config_dir: &Path, home: Option<&Path>) -> Option<String> {
    let path = match (root.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home.to_path_buf(),
        (Some(rest), Some(home)) if rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => config_dir.join(root),
    };
    path.is_absolute().then(|| path.display().to_string())
}

pub(super) fn main_checkout(repo: &Path) -> Option<PathBuf> {
    let link = std::fs::read_to_string(repo.join(".git")).ok()?;
    let git_dir = Path::new(link.trim().strip_prefix("gitdir:")?.trim());
    let worktrees = git_dir.parent()?;
    let shared = worktrees.parent()?;
    (worktrees.ends_with("worktrees") && shared.ends_with(".git"))
        .then(|| shared.parent().map(Path::to_path_buf))
        .flatten()
}

fn trusted_project_dirs(user: &BTreeMap<String, String>, cwd: &Path) -> Vec<PathBuf> {
    let cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let repo = cwd
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(&cwd);
    let main = main_checkout(repo);
    let trust = |dir: &Path| {
        user.get(&format!("projects.{}.trust_level", dir.display()))
            .and_then(|level| unquoted(level))
    };
    let mut dirs: Vec<PathBuf> = cwd
        .ancestors()
        .take_while(|dir| dir.starts_with(repo))
        .filter(|dir| {
            [Some(*dir), Some(repo), main.as_deref()]
                .into_iter()
                .flatten()
                .find_map(trust)
                .is_some_and(|level| level == "trusted")
        })
        .map(Path::to_path_buf)
        .collect();
    dirs.reverse();
    dirs
}

impl UserSandbox {
    fn overlay(
        &mut self,
        values: &BTreeMap<String, String>,
        config_dir: &Path,
        home: Option<&Path>,
    ) {
        let setting = |key: &str| values.get(&format!("sandbox_workspace_write.{key}"));
        for (key, flag) in [
            ("network_access", &mut self.network_access),
            ("exclude_tmpdir_env_var", &mut self.exclude_tmpdir),
            ("exclude_slash_tmp", &mut self.exclude_slash_tmp),
        ] {
            if let Some(value) = setting(key) {
                *flag = value == "true";
            }
        }
        if let Some(items) =
            setting("writable_roots").and_then(|value| value.strip_prefix('[')?.strip_suffix(']'))
        {
            self.writable_roots = split_top_level(items, &[',', '\n'])
                .iter()
                .filter_map(|item| unquoted(item))
                .filter_map(|root| absolute_root(&root, config_dir, home))
                .collect();
        }
    }

    fn load(args: &[String], run: &LoginDenyRun<'_>) -> Self {
        let options = args.split_last().map_or(args, |(_, options)| options);
        if options.iter().any(|arg| arg == "--ignore-user-config") {
            return Self::default();
        }
        let home = run.env_value("HOME").map(PathBuf::from);
        let Some(config_dir) = run
            .env_value("CODEX_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".codex")))
        else {
            return Self::default();
        };
        let read = |dir: &Path| {
            std::fs::read_to_string(dir.join("config.toml")).map(|raw| config_values(&raw))
        };
        let mut sandbox = Self::default();
        let user = read(&config_dir).unwrap_or_default();
        sandbox.overlay(&user, &config_dir, home.as_deref());
        for project in trusted_project_dirs(&user, run.cwd) {
            let dir = project.join(".codex");
            if let Ok(values) = read(&dir) {
                sandbox.overlay(&values, &dir, home.as_deref());
            }
        }
        sandbox
    }
}

pub(super) fn deny_login_dirs(args: &mut Vec<String>, run: &LoginDenyRun<'_>) -> bool {
    let Some(mode_at) = args.windows(2).position(|pair| {
        (pair[0] == "--sandbox" && pair[1] == "read-only")
            || (pair[0] == "-c" && [READ_ONLY_MODE, WORKSPACE_WRITE_MODE].contains(&&*pair[1]))
    }) else {
        return false;
    };
    let writable = args[mode_at + 1] == WORKSPACE_WRITE_MODE;
    let mut filesystem: BTreeMap<String, &str> = run
        .dirs
        .own()
        .iter()
        .map(|own| (own.display().to_string(), "read"))
        .collect();
    let mut network = "";
    let (mode, base) = if writable {
        let user = UserSandbox::load(args, run);
        for (excluded, name) in [
            (user.exclude_tmpdir, ":tmpdir"),
            (user.exclude_slash_tmp, ":slash_tmp"),
        ] {
            if excluded {
                filesystem.insert(name.to_string(), "read");
            }
        }
        for root in user.writable_roots {
            if !run.dirs.blocks(Path::new(&root)) {
                filesystem.insert(root, "write");
            }
        }
        if user.network_access {
            network = ",network={enabled=true}";
        }
        (WORKSPACE_WRITE_MODE, ":workspace")
    } else {
        (READ_ONLY_MODE, ":read-only")
    };
    for root in run.dirs.roots() {
        filesystem.insert(root.display().to_string(), "deny");
    }
    let filesystem: Vec<String> = filesystem
        .iter()
        .map(|(path, access)| format!("{}=\"{access}\"", quoted(path)))
        .collect();
    args.splice(
        mode_at..mode_at + 2,
        [
            "-c".to_string(),
            mode.to_string(),
            "-c".to_string(),
            format!("default_permissions=\"{PROFILE_NAME}\""),
            "-c".to_string(),
            format!(
                "permissions.{PROFILE_NAME}={{extends=\"{base}\",filesystem={{{}}}{network}}}",
                filesystem.join(",")
            ),
        ],
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(raw: &str) -> UserSandbox {
        let mut sandbox = UserSandbox::default();
        sandbox.overlay(
            &config_values(raw),
            Path::new("/config"),
            Some(Path::new("/home/me")),
        );
        sandbox
    }

    #[test]
    fn user_sandbox_reads_sections_inline_tables_and_ignores_lookalikes() {
        let section = r#"
model = "x" # [sandbox_workspace_write]
notes = """
[sandbox_workspace_write]
network_access = true
"""
[sandbox_workspace_write]
exclude_slash_tmp = true
writable_roots = [
  "/a b", # network_access = true
  '/c',
  "relative",
  "~/cache",
  "~",
  "~other",
]
[other]
network_access = true
"#;
        assert_eq!(
            parsed(section),
            UserSandbox {
                exclude_slash_tmp: true,
                writable_roots: [
                    "/a b",
                    "/c",
                    "/config/relative",
                    "/home/me/cache",
                    "/home/me",
                    "/config/~other",
                ]
                .map(str::to_string)
                .to_vec(),
                ..UserSandbox::default()
            }
        );
        let inline =
            "sandbox_workspace_write = { network_access = true, exclude_tmpdir_env_var = true }\n";
        assert_eq!(
            parsed(inline),
            UserSandbox {
                network_access: true,
                exclude_tmpdir: true,
                ..UserSandbox::default()
            }
        );
        assert_eq!(
            parsed("sandbox_workspace_write.network_access = true"),
            UserSandbox {
                network_access: true,
                ..UserSandbox::default()
            }
        );
        assert_eq!(parsed("a = \"unterminated\n["), UserSandbox::default());
        let quoted_keys = config_values(
            "[projects.\"/a b.c=d\"]\ntrust_level = \"trusted\"\n[ projects . '/e' ]\nx = 1\n",
        );
        assert_eq!(
            quoted_keys.keys().collect::<Vec<_>>(),
            ["projects./a b.c=d.trust_level", "projects./e.x"]
        );
    }

    #[test]
    fn project_sandbox_choices_count_only_in_trusted_projects() {
        let root = std::env::temp_dir().join(format!("af-codex-trust-{}", uuid::Uuid::new_v4()));
        let repo = root.join("repo");
        let nested = repo.join("nested");
        let linked = root.join("linked");
        for dir in [&repo.join(".git/worktrees/linked"), &nested, &linked] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        let repo = std::fs::canonicalize(&repo).expect("repo");
        let nested = std::fs::canonicalize(&nested).expect("nested");
        let linked = std::fs::canonicalize(&linked).expect("linked");
        std::fs::write(
            linked.join(".git"),
            format!("gitdir: {}\n", repo.join(".git/worktrees/linked").display()),
        )
        .expect("git link");
        let config = |dir: &Path, level: &str| {
            config_values(&format!(
                "[projects.\"{}\"]\ntrust_level = \"{level}\"\n",
                dir.display()
            ))
        };
        let trusted = config(&repo, "trusted");
        assert_eq!(
            trusted_project_dirs(&trusted, &nested),
            [repo.clone(), nested.clone()]
        );
        assert_eq!(
            trusted_project_dirs(&trusted, &linked),
            std::slice::from_ref(&linked)
        );
        assert_eq!(
            trusted_project_dirs(&config(&nested, "trusted"), &nested),
            std::slice::from_ref(&nested)
        );
        for untrusted in [
            BTreeMap::new(),
            config(&repo, "untrusted"),
            config(&root, "trusted"),
        ] {
            assert!(trusted_project_dirs(&untrusted, &nested).is_empty());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn deny_login_dirs_ignores_leading_utf8_bom_in_config_toml() {
        let root = std::env::temp_dir().join(format!("af-codex-bom-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let codex_home = data_dir.join("profiles").join("acc-a");
        let cwd = root.join("project");
        for dir in [&codex_home, &cwd] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        let body = "[sandbox_workspace_write]\nexclude_slash_tmp = true\n";
        let env = BTreeMap::from([("CODEX_HOME".to_string(), codex_home.display().to_string())]);
        let dirs = super::super::login_dirs::LoginDirs::for_turn(&data_dir, &env);
        let run = LoginDenyRun {
            dirs: &dirs,
            settings_at: None,
            env: &env,
            env_remove: &[],
            inherits_env: false,
            cwd: &cwd,
            write_boundary: Default::default(),
        };
        let build_args = |content: &str| {
            std::fs::write(codex_home.join("config.toml"), content).expect("write config");
            let mut args = vec!["-c".to_string(), WORKSPACE_WRITE_MODE.to_string()];
            assert!(deny_login_dirs(&mut args, &run));
            args
        };
        let plain_args = build_args(body);
        let bom_args = build_args(&format!("\u{feff}{body}"));
        assert!(
            plain_args
                .iter()
                .any(|arg| arg.contains("\":slash_tmp\"=\"read\"")),
            "{plain_args:?}"
        );
        assert_eq!(bom_args, plain_args);
        let _ = std::fs::remove_dir_all(root);
    }
}
