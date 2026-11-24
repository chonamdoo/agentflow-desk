//! The verify environment (design §9 G-P8, §13(c)).
//!
//! `env = worker_env_allowlist ∩ 비밀 제외 + HOME=<scratch> + XDG_*=<scratch>`,
//! no provider API key. The allowlist is a kit constant (locale, timezone,
//! terminal, reproducibility); stage 1 has no profile key for it. An
//! allowlisted variable whose `NAME=value` is secret-shaped is dropped
//! too. The child environment is exactly this list — nothing is inherited.

use af_core::secret::secret_shaped;
pub mod proxy;

/// Inherited variables verify may pass on (`[추정]` kit constant).
pub const ALLOWLIST: [&str; 13] = [
    "LANG",
    "LANGUAGE",
    "LC_ADDRESS",
    "LC_ALL",
    "LC_COLLATE",
    "LC_CTYPE",
    "LC_MESSAGES",
    "LC_MONETARY",
    "LC_NUMERIC",
    "LC_TIME",
    "NO_COLOR",
    "SOURCE_DATE_EPOCH",
    "TZ",
];

/// The directories verify points HOME-like variables at (all below scratch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scratch {
    pub home: String,
    pub tmp: String,
}

/// The base environment of every verify child: the filtered allowlist,
/// the scratch HOME family, `PATH` and the git switches (§7.2: verify
/// carries `GIT_OPTIONAL_LOCKS=0`; §9 (f): `GIT_CONFIG_NOSYSTEM=1`).
pub fn base(
    inherited: &[(String, String)],
    scratch: &Scratch,
    path: &str,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = inherited
        .iter()
        .filter(|(k, v)| {
            ALLOWLIST.contains(&k.as_str()) && secret_shaped(&format!("{k}={v}")).is_none()
        })
        .cloned()
        .collect();
    // Actual verify validates this before any child is launched. Legacy base
    // callers still never forward an invalid/secret proxy value.
    if let Ok(proxies) = proxy::Proxies::read(inherited) {
        out.extend_from_slice(proxies.env());
    }
    let home = scratch.home.trim_end_matches('/');
    let set = [
        ("HOME", home.to_owned()),
        ("XDG_CONFIG_HOME", format!("{home}/.config")),
        ("XDG_CACHE_HOME", format!("{home}/.cache")),
        ("XDG_DATA_HOME", format!("{home}/.local/share")),
        ("XDG_STATE_HOME", format!("{home}/.local/state")),
        ("TMPDIR", scratch.tmp.clone()),
        ("PATH", path.to_owned()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
        ("GIT_OPTIONAL_LOCKS", "0".to_owned()),
        ("GIT_TERMINAL_PROMPT", "0".to_owned()),
    ];
    for (key, value) in set {
        put(&mut out, key, value);
    }
    af_core::sort::ord(&mut out);
    out
}

/// Set `key` (replacing an earlier value).
pub fn put(env: &mut Vec<(String, String)>, key: &str, value: String) {
    env.retain(|(k, _)| k != key);
    env.push((key.to_owned(), value));
    af_core::sort::ord(env);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    #[test]
    fn only_allowlisted_non_secret_variables_pass_and_home_is_scratch() {
        let inherited = vec![
            kv(
                "ANTHROPIC_API_KEY",
                "sk-ant-api03-aaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            ),
            kv("OPENAI_API_KEY", "sk-proj-bbbb"),
            kv("HOME", "/root"),
            kv("PATH", "/evil:/usr/bin"),
            kv("LANG", "C.UTF-8"),
            kv("TZ", "token=ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            kv("PYTHONPATH", "/leader"),
        ];
        let scratch = Scratch {
            home: "/rt/s".into(),
            tmp: "/rt/s/tmp".into(),
        };
        let env = base(&inherited, &scratch, "/usr/bin");
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert!(!keys.contains(&"ANTHROPIC_API_KEY") && !keys.contains(&"OPENAI_API_KEY"));
        assert!(!keys.contains(&"PYTHONPATH") && !keys.contains(&"TZ"));
        let get = |k: &str| {
            env.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("HOME"), Some("/rt/s"));
        assert_eq!(get("PATH"), Some("/usr/bin"));
        assert_eq!(get("LANG"), Some("C.UTF-8"));
        assert_eq!(get("XDG_CACHE_HOME"), Some("/rt/s/.cache"));
        assert_eq!(get("GIT_OPTIONAL_LOCKS"), Some("0"));
    }
}

#[cfg(test)]
mod proxy_tests {
    use super::*;

    #[test]
    fn credential_free_proxy_is_forwarded_but_secrets_and_malformed_urls_are_not() {
        let scratch = Scratch {
            home: "/rt/s".into(),
            tmp: "/rt/s/tmp".into(),
        };
        let valid = base(
            &[("HTTPS_PROXY".into(), "http://proxy.example:3128".into())],
            &scratch,
            "/usr/bin",
        );
        assert!(
            valid
                .iter()
                .any(|(k, v)| k == "HTTPS_PROXY" && v == "http://proxy.example:3128")
        );
        for value in [
            "http://user:password@proxy.example:3128",
            "http://user@proxy.example",
            "http://proxy.example:0",
            "http://proxy.example:70000",
            "http://proxy.example/extra",
            "http://proxy.example:3128 -javaagent:evil",
            "file:///tmp/socket",
            "http://proxy.example?token=secret",
        ] {
            let env = base(
                &[("HTTPS_PROXY".into(), value.into())],
                &scratch,
                "/usr/bin",
            );
            assert!(
                !env.iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("https_proxy")),
                "unsafe proxy value accepted"
            );
        }
    }
}
