//! The command-line form of a provider CLI as data (design §8.4): one value
//! per provider, read by the managed worker launch and the reviewer pool.

pub const CLAUDE_ISOLATION: [&str; 7] = [
    "-p",
    "--safe-mode",
    "--permission-mode",
    "plan",
    "--no-session-persistence",
    "--output-format",
    // The result envelope carries the cost (§21 2026-10-29); the verdict
    // parser reads its `result` string (`usage::claude_json`).
    "json",
];

pub const CODEX_BASE_ISOLATION: [&str; 8] = [
    "exec",
    // The checkout is a metadata-free extraction (no `.git`): without this
    // codex refuses to run in it (PR 12 GitHub review P1).
    "--skip-git-repo-check",
    "--ephemeral",
    "--ignore-user-config",
    "-c",
    "project_doc_max_bytes=0",
    "-c",
    "skills.include_instructions=false",
];

pub const CODEX_TELEMETRY_OFF: [&str; 6] = [
    "-c",
    "analytics.enabled=false",
    "-c",
    "otel.metrics_exporter=\"none\"",
    "-c",
    "feedback.enabled=false",
];

pub const CODEX_TELEMETRY_ENV: [(&str, &str); 2] =
    [("DO_NOT_TRACK", "1"), ("CODEX_DISABLE_TELEMETRY", "1")];

pub const CLAUDE_AUTH_ENV: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

pub const CODEX_AUTH_ENV: [&str; 2] = ["OPENAI_API_KEY", "CODEX_API_KEY"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffortArg {
    /// `<flag> <level>`.
    Flag(&'static str),
    /// `<flag> <key>="<level>"`.
    Config {
        flag: &'static str,
        key: &'static str,
    },
}

/// How the stable render prefix reaches the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefixChannel {
    /// The CLI takes the prefix file as its system layer.
    SystemFile(&'static str),
    /// The first message asks the model to read the prefix file.
    ReadRequest,
}

/// `(placement, delivery, channel)` of `render.emitted`.
pub type Delivery = (&'static str, &'static str, &'static str);

impl PrefixChannel {
    pub const fn delivery(self) -> Delivery {
        match self {
            Self::SystemFile(_) => ("system_append", "guaranteed", "argv"),
            Self::ReadRequest => ("user_message", "offered", "requested_file_read"),
        }
    }
}

/// Where the finished process reports what it spent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliUsage {
    ClaudeResultJson,
    CodexTotalTokens,
    Unreported,
}

/// Provider rules on the finished argv, checked before a launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgvRules {
    CodexExec,
    Unrestricted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CliWorker {
    pub fixed: &'static [&'static [&'static str]],
    /// `(flag, value)`: replaces the value after `flag` in `fixed`.
    pub overrides: &'static [(&'static str, &'static str)],
    pub checkout_flag: Option<&'static str>,
    pub model_flag: &'static str,
    pub effort: EffortArg,
    pub prefix: PrefixChannel,
    /// An advisory USD cap flag of the provider itself.
    pub budget_flag: Option<&'static str>,
    pub auth_env: &'static [&'static str],
    pub env: &'static [(&'static str, &'static str)],
    pub usage: CliUsage,
    pub argv_rules: ArgvRules,
}

/// The values of one worker launch. `model: None` leaves the choice to the
/// provider's default model.
#[derive(Clone, Copy, Debug)]
pub struct CliLaunch<'a> {
    pub checkout: &'a str,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub prefix_file: &'a str,
    pub message: &'a str,
    pub budget_usd: Option<f64>,
}

impl CliWorker {
    fn fixed_args(&self) -> Vec<String> {
        let mut args: Vec<String> = self
            .fixed
            .iter()
            .flat_map(|part| part.iter())
            .map(|word| (*word).to_owned())
            .collect();
        for (flag, value) in self.overrides {
            if let Some(slot) = args
                .iter()
                .position(|word| word == flag)
                .and_then(|at| args.get_mut(at + 1))
            {
                *slot = (*value).to_owned();
            }
        }
        args
    }

    /// The argv after the program.
    pub fn argv(&self, launch: &CliLaunch<'_>) -> Vec<String> {
        let mut args = Vec::new();
        if let (Some(flag), Some(cap)) = (self.budget_flag, launch.budget_usd) {
            args.extend([flag.to_owned(), format!("{cap:.6}")]);
        }
        args.extend(self.fixed_args());
        if let Some(flag) = self.checkout_flag {
            args.extend([flag.to_owned(), launch.checkout.to_owned()]);
        }
        if let Some(model) = launch.model {
            args.extend([self.model_flag.to_owned(), model.to_owned()]);
        }
        if let Some(level) = launch.effort {
            args.extend(match self.effort {
                EffortArg::Flag(flag) => [flag.to_owned(), level.to_owned()],
                EffortArg::Config { flag, key } => [flag.to_owned(), format!("{key}=\"{level}\"")],
            });
        }
        match self.prefix {
            PrefixChannel::SystemFile(flag) => args.extend([
                flag.to_owned(),
                launch.prefix_file.to_owned(),
                launch.message.to_owned(),
            ]),
            PrefixChannel::ReadRequest => args.push(format!(
                "Read and follow the stable instructions in {} before working.\n{}",
                launch.prefix_file, launch.message
            )),
        }
        args
    }
}
