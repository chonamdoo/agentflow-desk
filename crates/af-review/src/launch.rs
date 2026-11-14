//! The `multi_review` launcher constants and the reviewer pool (design §9,
//! §13 (iv), §16.2; ledger #179·#232·#282·#344, product-gaps G-P2·G-P20).
//!
//! A reviewer is a provider CLI the installation pinned (path + version +
//! digest, §13 (iv)) that has a launcher here: 1a knows `claude` and
//! `codex` (OMP·Pi are outside the pool). Each launcher fixes the isolation
//! flags — Claude `--safe-mode` (project and user hooks and extensions off;
//! **managed policy hooks still run**, G-P20), plan permission mode, no
//! session persistence; Codex `--ephemeral`, `--ignore-user-config`, no
//! checkout project docs and no skill instructions (#344), its own sandbox
//! off inside the Landlock reviewer profile (the enforced boundary, §21), `--cd <checkout>` — and never passes a fallback-model or a
//! sandbox-bypass flag (G-P2). A declared model or effort decorates the
//! assigned provider's argv; it never switches the provider (#282: the
//! shipped profiles pin none, only a project declaration does).

/// The providers that have a reviewer launcher, in pool order.
pub const PROVIDERS: [&str; 2] = ["claude", "codex"];

/// Flags no launcher ever passes (G-P2 fallback; sandbox bypass).
pub const FORBIDDEN_FLAGS: [&str; 6] = [
    "--fallback-model",
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--dangerously-bypass-approvals-and-sandbox",
    "--yolo",
    "--full-auto",
];

const CLAUDE_ISOLATION: [&str; 7] = [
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

const CODEX_ISOLATION: [&str; 10] = [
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
    // Codex's own sandbox (bubblewrap, a user namespace) cannot start inside
    // the Landlock reviewer profile (`uid map: Permission denied`, 2026-10-29
    // smoke), so Codex runs unsandboxed *inside* that profile: the outer
    // Landlock (`/` read, scratch and provider home write — the Claude
    // reviewer's boundary) is the enforced one, and no reviewer launches
    // without it (§21, user decision 2026-10-29).
    "--sandbox",
    "danger-full-access",
];

/// The G-P20 sentence: what the isolation does and does not switch off.
pub const ISOLATION_NOTE: &str = "This reviewer runs without project or user hooks and extensions (Claude `--safe-mode`, Codex without project instructions); managed policy hooks set by an organisation administrator still run and are outside this isolation.";

/// One reviewer of the pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reviewer {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// One `execution.reviewers[]` rule of the pinned profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    pub phase: Option<String>,
    pub angle: Option<String>,
    pub candidates: Vec<Reviewer>,
}

fn matches(rule: &Rule, phase: &str, angle: &str) -> bool {
    rule.phase.as_deref().is_none_or(|p| p == phase)
        && rule.angle.as_deref().is_none_or(|a| a == angle)
}

/// The pool for `(phase, angle)`: the launcher providers that are `pinned`,
/// narrowed to the providers the matching rules name. Without any rule the
/// pool is every pinned launcher; a declaration is never widened (#179): one
/// that names no pinned provider, names none (`candidates: []`), or has no
/// rule matching `(phase, angle)` (a mistyped `match` — 1a dispatches one
/// angle) is an empty pool, never "every provider". The first matching
/// candidate of a provider decorates it with its model and effort.
pub fn pool(pinned: &[&str], rules: &[Rule], phase: &str, angle: &str) -> Vec<Reviewer> {
    let matching: Vec<&Rule> = rules.iter().filter(|r| matches(r, phase, angle)).collect();
    let declared: Vec<&Reviewer> = matching.iter().flat_map(|r| r.candidates.iter()).collect();
    PROVIDERS
        .iter()
        .filter(|p| pinned.contains(p))
        .filter(|p| rules.is_empty() || declared.iter().any(|c| c.provider == **p))
        .map(|p| {
            let decl = declared.iter().find(|c| c.provider == *p);
            Reviewer {
                provider: (*p).to_owned(),
                model: decl.and_then(|c| c.model.clone()),
                effort: decl.and_then(|c| c.effort.clone()),
            }
        })
        .collect()
}

/// How [`argv`] carries the two prompt layers to a provider, as
/// `render.emitted` records it (§9 기록, #102 P2): `(placement, channel,
/// delivery, suffix_delivery)`. Only a Claude prefix enters the model input
/// by the controller's own argv (`--append-system-prompt-file`); every layer
/// that the request merely names is `offered` — the model has to read it.
/// An unknown provider never reads as delivered.
pub fn delivery(provider: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match provider {
        "claude" => ("system_append", "argv", "guaranteed", "offered"),
        _ => ("user_message", "requested_file_read", "offered", "offered"),
    }
}

/// The argv after the program for one reviewer: the isolation flags, the
/// declared identity and the prompt layers — Claude takes the `prefix` file
/// as its system layer and the request naming the `suffix` file as the user
/// message; Codex (no system-file flag) gets the request naming both
/// ([`delivery`] records which layer is carried and which is only offered).
pub fn argv(r: &Reviewer, checkout: &str, prefix: &str, suffix: &str) -> Vec<String> {
    let own = |s: &[&str]| s.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    let ask = format!(
        "Review the commit described in {suffix} following the instructions in {prefix}. Both files are complete; read them first."
    );
    match r.provider.as_str() {
        "claude" => {
            let mut out = own(&CLAUDE_ISOLATION);
            if let Some(m) = &r.model {
                out.extend(["--model".to_owned(), m.clone()]);
            }
            if let Some(e) = &r.effort {
                out.extend(["--effort".to_owned(), e.clone()]);
            }
            out.extend([
                "--append-system-prompt-file".to_owned(),
                prefix.to_owned(),
                ask,
            ]);
            out
        }
        "codex" => {
            let mut out = own(&CODEX_ISOLATION);
            out.extend(["--cd".to_owned(), checkout.to_owned()]);
            if let Some(m) = &r.model {
                out.extend(["--model".to_owned(), m.clone()]);
            }
            if let Some(e) = &r.effort {
                out.extend(["-c".to_owned(), format!("model_reasoning_effort=\"{e}\"")]);
            }
            out.push(ask);
            out
        }
        _ => Vec::new(),
    }
}

/// The env keys a provider authenticates from inside the reviewer's
/// isolated HOME (§21 2026-10-29: no login files there; credentials come
/// from the environment `continue` runs in).
pub fn auth_env(provider: &str) -> &'static [&'static str] {
    match provider {
        // The reviewer inherits nothing of `continue`'s environment
        // (#111 P1); these keys are handed to it by name when set, so a
        // bearer token still reaches it (#76 r1, #83).
        "claude" => &[
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ],
        "codex" => &["OPENAI_API_KEY", "CODEX_API_KEY"],
        _ => &[],
    }
}

/// A host-managed Claude Code session (Stage 3 D2 follow-up): the variables a
/// Claude reviewer gets **by name** when `CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST`
/// is set and no [`auth_env`] key is. None of them holds the credential — the
/// CLI reads it from the file `CLAUDE_SESSION_INGRESS_TOKEN_FILE` names, and
/// that file alone joins the reviewer's read set.
pub const CLAUDE_HOST_SESSION_ENV: [&str; 5] = [
    "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST",
    "CLAUDE_SESSION_INGRESS_TOKEN_FILE",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_ORGANIZATION_UUID",
    "CLAUDE_CODE_ACCOUNT_UUID",
];

/// The Claude argv words that deny the reviewer's own file tools the
/// directory holding the session token (an absolute-path permission rule,
/// `//` prefix). The CLI's own authentication read is not a tool call.
pub fn claude_session_deny(token_dir: &str) -> [String; 2] {
    [
        "--disallowedTools".to_owned(),
        format!("Read(/{token_dir}/**)"),
    ]
}

/// Whether `out` holds the session credential `token`, or a 16-byte prefix
/// or suffix of it (a partial copy is still a leak).
pub fn holds_secret(out: &[u8], token: &[u8]) -> bool {
    if token.is_empty() {
        return false;
    }
    let found = |needle: &[u8]| out.windows(needle.len()).any(|w| w == needle);
    if found(token) {
        return true;
    }
    token.len() > 16 && (found(&token[..16]) || found(&token[token.len() - 16..]))
}

/// Whether a reviewer that did not end cleanly failed to authenticate — a
/// display-only classification (the fact stays `unavailable`). The Claude
/// phrases are `[추정]` (not reproducible in the development container).
pub fn unauthenticated(provider: &str, stdout: &[u8], stderr: &[u8]) -> bool {
    let signatures: &[&str] = match provider {
        "codex" => &["401 Unauthorized", "Missing bearer", "Not logged in"],
        "claude" => &[
            "Invalid API key",
            "Please run /login",
            "Not logged in",
            "authentication_error",
        ],
        _ => &[],
    };
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let (out, err) = (text(stdout), text(stderr));
    signatures
        .iter()
        .any(|s| out.contains(s) || err.contains(s))
}

/// The stderr line a Codex outage was decided from, and the signature that
/// matched it (§35 14, 18): the evidence the classification excerpt keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutageLine {
    pub category: af_core::taxonomy::ProviderCategory,
    /// `unexpected_status` | `too_many_requests` | `overloaded`.
    pub class: &'static str,
    pub line: String,
}

/// The line of `text` holding byte `at` (CR of a CRLF cut).
fn line_at(text: &str, at: usize) -> &str {
    let from = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let to = text[at..].find('\n').map_or(text.len(), |i| at + i);
    text[from..to].trim_end_matches('\r')
}

/// The one decision rule of a Codex outage on stderr: the first `unexpected
/// status <n>` whose number parses decides when it is 429 or 5xx; any other
/// number goes on to `too many requests`, then `overloaded`. Both
/// [`codex_outage`] and the excerpt read it, so the line kept is the line the
/// category came from.
pub fn codex_outage_line(stderr: &[u8]) -> Option<OutageLine> {
    use af_core::taxonomy::ProviderCategory as C;
    let text = String::from_utf8_lossy(stderr);
    // ASCII lowercase keeps every byte offset.
    let lower = text.to_ascii_lowercase();
    const STATUS: &str = "unexpected status ";
    let status = lower.match_indices(STATUS).find_map(|(at, _)| {
        let rest = &lower[at + STATUS.len()..];
        let code: String = rest.chars().take_while(char::is_ascii_digit).collect();
        code.parse::<u16>().ok().map(|n| (at, n))
    });
    let (category, class, at) = match status {
        Some((at, 429)) => (C::RateLimit, "unexpected_status", at),
        Some((at, 500..=599)) => (C::ServerError, "unexpected_status", at),
        _ => match (lower.find("too many requests"), lower.find("overloaded")) {
            (Some(at), _) => (C::RateLimit, "too_many_requests", at),
            (None, Some(at)) => (C::Overloaded, "overloaded", at),
            (None, None) => return None,
        },
    };
    Some(OutageLine {
        category,
        class,
        line: line_at(&text, at).to_owned(),
    })
}

/// A Codex reviewer outage read from its stderr (§35 14): `(category,
/// retry_after_s)`. The caller asks only when the call did not end cleanly
/// and gave no verdict, after the auth signatures (`review_auth`) — a clean
/// call's stderr (the usage lines) is never read here. The signatures are
/// `[추정]`; anything else stays an `unavailable` verdict.
pub fn codex_outage(stderr: &[u8]) -> Option<(af_core::taxonomy::ProviderCategory, Option<u64>)> {
    let category = codex_outage_line(stderr)?.category;
    let lower = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    let retry_after = lower.split("try again in ").skip(1).find_map(|rest| {
        let n: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let tail = &rest[n.len()..];
        (tail.starts_with('s') || tail.starts_with(" s"))
            .then(|| n.parse::<u64>().ok())
            .flatten()
    });
    Some((category, retry_after))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_session_token_is_found_whole_or_by_a_16_byte_prefix_or_suffix() {
        let token = b"fake-session-token-0123456789abcdef";
        assert!(holds_secret(
            b"x fake-session-token-0123456789abcdef y",
            token
        ));
        assert!(holds_secret(b"prefix fake-session-tok", token));
        assert!(holds_secret(b"suffix 0123456789abcdef.", token));
        assert!(!holds_secret(b"fake-session-to 3456789abcdef", token));
        assert!(!holds_secret(b"anything", b""));
        assert!(holds_secret(b"short tok", b"tok"));
    }

    #[test]
    fn the_session_deny_rule_is_an_absolute_read_rule_for_the_token_directory() {
        assert_eq!(
            claude_session_deny("/home/claude/.claude/remote"),
            [
                "--disallowedTools".to_owned(),
                "Read(//home/claude/.claude/remote/**)".to_owned()
            ]
        );
    }

    use super::*;

    fn r(provider: &str, model: Option<&str>) -> Reviewer {
        Reviewer {
            provider: provider.to_owned(),
            model: model.map(str::to_owned),
            effort: None,
        }
    }

    #[test]
    fn codex_outages_are_read_from_known_stderr_signatures_only() {
        use af_core::taxonomy::ProviderCategory as C;
        assert_eq!(
            codex_outage(b"ERROR: unexpected status 429 Too Many Requests: try again in 20s"),
            Some((C::RateLimit, Some(20)))
        );
        assert_eq!(
            codex_outage(b"ERROR: unexpected status 503 Service Unavailable"),
            Some((C::ServerError, None))
        );
        assert_eq!(
            codex_outage(b"the model is overloaded"),
            Some((C::Overloaded, None))
        );
        assert_eq!(codex_outage(b"tokens used\n1,798\n"), None);
        assert_eq!(
            codex_outage(b"ERROR: unexpected status 400 Bad Request"),
            None
        );
    }

    #[test]
    fn the_outage_line_is_the_line_the_category_was_decided_from() {
        use af_core::taxonomy::ProviderCategory as C;
        let at = |stderr: &[u8]| codex_outage_line(stderr).map(|o| (o.category, o.class, o.line));
        let to_s = |s: &str| s.to_owned();
        // A 400 decides nothing: the later `too many requests` line does.
        assert_eq!(
            at(b"ERROR: unexpected status 400 Bad Request\r\nslow: Too Many Requests\n"),
            Some((
                C::RateLimit,
                "too_many_requests",
                to_s("slow: Too Many Requests")
            ))
        );
        // The first status that parses decides, with its own line.
        assert_eq!(
            at(b"x\nunexpected status abc\nERROR: unexpected status 503 Service Unavailable\nunexpected status 429\n"),
            Some((
                C::ServerError,
                "unexpected_status",
                to_s("ERROR: unexpected status 503 Service Unavailable")
            ))
        );
        // A deciding status wins over a later `too many requests`.
        assert_eq!(
            at(b"unexpected status 500\nToo Many Requests\n"),
            Some((
                C::ServerError,
                "unexpected_status",
                to_s("unexpected status 500")
            ))
        );
        assert_eq!(
            at(b"the model is Overloaded now"),
            Some((
                C::Overloaded,
                "overloaded",
                to_s("the model is Overloaded now")
            ))
        );
        assert_eq!(at(b"unexpected status 400\ntokens used\n"), None);
    }

    #[test]
    fn no_launcher_passes_a_forbidden_flag() {
        for provider in PROVIDERS {
            let full = Reviewer {
                provider: provider.to_owned(),
                model: Some("m".into()),
                effort: Some("high".into()),
            };
            for args in [
                argv(&full, "/c", "/p", "/s"),
                argv(&r(provider, None), "/c", "/p", "/s"),
            ] {
                assert!(!args.is_empty());
                for word in &args {
                    let flag = word.split('=').next().unwrap_or("");
                    assert!(!FORBIDDEN_FLAGS.contains(&flag), "{provider}: {word}");
                    assert!(
                        !FORBIDDEN_FLAGS.contains(&word.as_str()),
                        "{provider}: {word}"
                    );
                }
            }
        }
    }

    #[test]
    fn codex_disables_project_instructions_once_and_runs_in_the_checkout() {
        let args = argv(&r("codex", None), "/c", "/p", "/s");
        let overrides: Vec<&String> = args
            .windows(2)
            .filter(|w| w[0] == "-c")
            .map(|w| &w[1])
            .collect();
        assert_eq!(
            overrides
                .iter()
                .filter(|o| **o == "project_doc_max_bytes=0")
                .count(),
            1
        );
        assert_eq!(
            overrides
                .iter()
                .filter(|o| **o == "skills.include_instructions=false")
                .count(),
            1
        );
        let cd = args.iter().position(|a| a == "--cd").expect("--cd");
        assert_eq!(args[cd + 1], "/c");
        // The checkout carries no `.git` (PR 12 GitHub review P1): codex
        // must not refuse it; its own sandbox is off inside the Landlock
        // reviewer profile (§21 2026-10-29).
        assert_eq!(
            args.iter()
                .filter(|a| *a == "--skip-git-repo-check")
                .count(),
            1
        );
        let sb = args
            .iter()
            .position(|a| a == "--sandbox")
            .expect("--sandbox");
        assert_eq!(args[sb + 1], "danger-full-access");
        let ask = args.len() - 1;
        assert!(
            args.iter()
                .position(|a| a == "--skip-git-repo-check")
                .unwrap()
                < ask
        );
    }

    #[test]
    fn a_declaration_narrows_the_pool_and_never_expands_it() {
        let both = ["claude", "codex"];
        assert_eq!(pool(&both, &[], "review", "correctness").len(), 2);
        let codex_only = Rule {
            candidates: vec![r("codex", Some("gpt"))],
            ..Rule::default()
        };
        assert_eq!(
            pool(
                &["claude"],
                std::slice::from_ref(&codex_only),
                "review",
                "correctness"
            ),
            Vec::new()
        );
        assert_eq!(
            pool(
                &both,
                std::slice::from_ref(&codex_only),
                "review",
                "correctness"
            ),
            vec![r("codex", Some("gpt"))]
        );
        // A matching rule with no candidate is an empty pool.
        let empty = Rule::default();
        assert_eq!(pool(&both, &[empty], "review", "correctness"), Vec::new());
        // A declaration with no rule for this (phase, angle) — a mistyped
        // `match` — is an empty pool, not "no declaration".
        for (phase, angle) in [(Some("code-review"), None), (None, Some("security"))] {
            let other = Rule {
                phase: phase.map(str::to_owned),
                angle: angle.map(str::to_owned),
                candidates: vec![r("codex", None)],
            };
            assert_eq!(pool(&both, &[other], "review", "correctness"), Vec::new());
        }
        // The first candidate of a provider decorates it.
        let ordered = Rule {
            candidates: vec![r("claude", Some("a")), r("claude", Some("b"))],
            ..Rule::default()
        };
        assert_eq!(
            pool(&both, &[ordered], "review", "correctness"),
            vec![r("claude", Some("a"))]
        );
    }

    #[test]
    fn an_authentication_failure_is_told_apart_and_names_its_env_keys() {
        let codex =
            b"ERROR: unexpected status 401 Unauthorized: Missing bearer or basic authentication";
        assert!(unauthenticated("codex", b"", codex));
        assert!(unauthenticated(
            "claude",
            b"Invalid API key \xc2\xb7 Please run /login",
            b""
        ));
        assert!(!unauthenticated(
            "codex",
            b"verdict: approve",
            b"rate limit"
        ));
        assert!(
            !unauthenticated("claude", b"", codex),
            "signatures are per provider"
        );
        assert_eq!(auth_env("codex"), ["OPENAI_API_KEY", "CODEX_API_KEY"]);
        assert!(auth_env("omp").is_empty());
    }
}
