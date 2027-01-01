type CoreTokenPrefix = (&'static str, fn(u8) -> bool, usize);

const CORE_TOKEN_PREFIXES: [CoreTokenPrefix; 26] = [
    ("sk-ant-", alnum_dash_underscore, 10),
    ("sk-proj-", alnum_dash_underscore, 20),
    ("sk-", alnum, 20),
    ("ghp_", alnum, 30),
    ("gho_", alnum, 30),
    ("ghu_", alnum, 30),
    ("ghs_", alnum, 30),
    ("ghr_", alnum, 30),
    ("github_pat_", alnum_dash_underscore, 30),
    ("glpat-", alnum_dash_underscore, 20),
    ("npm_", alnum, 36),
    ("xoxb-", alnum_dash_underscore, 10),
    ("xoxp-", alnum_dash_underscore, 10),
    ("xoxa-", alnum_dash_underscore, 10),
    ("xapp-", alnum_dash_underscore, 10),
    ("xoxe.xapp-", alnum_dash_underscore, 10),
    ("ya29.", alnum_dash_dot_underscore, 16),
    ("lin_api_", alnum_dash_underscore, 16),
    ("ntn_", alnum_dash_underscore, 16),
    ("sb_secret_", alnum_dash_underscore, 16),
    ("tskey-auth-", alnum_dash_underscore, 10),
    ("tskey-api-", alnum_dash_underscore, 10),
    ("tskey-client-", alnum_dash_underscore, 10),
    ("tskey-scim-", alnum_dash_underscore, 10),
    ("tskey-webhook-", alnum_dash_underscore, 10),
    ("ops_eyJ", alnum_dash_dot_underscore_eq, 13),
];

const CORE_CLOUD_KEY_PREFIXES: [&str; 2] = ["AKIA", "ASIA"];
const CORE_API_KEY_PREFIX: &str = "AIza";
const CORE_JWT_PREFIX: &str = "eyJ";

fn alnum(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn alnum_dash_underscore(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn alnum_dash_dot_underscore(b: u8) -> bool {
    alnum_dash_underscore(b) || b == b'.'
}

fn alnum_dash_dot_underscore_eq(b: u8) -> bool {
    alnum_dash_dot_underscore(b) || b == b'='
}

fn base64_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')
}

fn doppler_slug_byte(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
}

fn upper_or_digit(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit()
}

fn run_len(bytes: &[u8], start: usize, ok: fn(u8) -> bool) -> usize {
    bytes
        .get(start..)
        .map_or(0, |rest| rest.iter().take_while(|b| ok(**b)).count())
}

fn xai_token_at(bytes: &[u8], start: usize, failed_run_end: &mut usize) -> bool {
    let prefix = b"xai-";
    if start < *failed_run_end || !bytes.get(start..).is_some_and(|r| r.starts_with(prefix)) {
        return false;
    }
    let body_start = start + prefix.len();
    let len = run_len(bytes, body_start, alnum_dash_underscore);
    let end = body_start + len;
    if len >= 16 && bytes[body_start..end].iter().any(|b| upper_or_digit(*b)) {
        return true;
    }
    *failed_run_end = end;
    false
}

fn sentry_org_token_at(bytes: &[u8], start: usize) -> bool {
    let prefix = b"sntrys_";
    if !bytes.get(start..).is_some_and(|r| r.starts_with(prefix)) {
        return false;
    }
    let payload_start = start + prefix.len();
    let payload_len = run_len(bytes, payload_start, |b| base64_byte(b) || b == b'=');
    if payload_len == 0 {
        return false;
    }
    let sep = payload_start + payload_len;
    if bytes.get(sep) != Some(&b'_') {
        return false;
    }
    let secret_start = sep + 1;
    let secret_len = run_len(bytes, secret_start, |b| base64_byte(b) || b == b'=');
    secret_len >= 43
}

fn doppler_token_at(bytes: &[u8], start: usize) -> bool {
    let Some(rest) = bytes.get(start..) else {
        return false;
    };
    let (after_prefix, allow_slug) = if rest.starts_with(b"dp.pt.") || rest.starts_with(b"dp.ct.") {
        (start + 6, false)
    } else if rest.starts_with(b"dp.st.") {
        (start + 6, true)
    } else {
        return false;
    };
    let mut body_start = after_prefix;
    if allow_slug {
        let slug_len = run_len(bytes, body_start, doppler_slug_byte);
        if (2..=35).contains(&slug_len) && bytes.get(body_start + slug_len) == Some(&b'.') {
            body_start += slug_len + 1;
        }
    }
    let body_len = run_len(bytes, body_start, alnum);
    body_len >= 40
        && !bytes
            .get(body_start + body_len)
            .is_some_and(|b| alnum_dash_underscore(*b))
}

fn jwt_shaped_at(bytes: &[u8], start: usize) -> bool {
    let first = run_len(bytes, start, alnum_dash_underscore);
    if first < 10 {
        return false;
    }
    let mut at = start + first;
    for _ in 0..2 {
        if bytes.get(at) != Some(&b'.') {
            return false;
        }
        let n = run_len(bytes, at + 1, alnum_dash_underscore);
        if n < 10 {
            return false;
        }
        at += 1 + n;
    }
    true
}

pub fn core_token_pattern(text: &str) -> bool {
    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        return true;
    }
    let bytes = text.as_bytes();
    let mut xai_failed_end = 0usize;
    text.char_indices().any(|(start, _)| {
        if start > 0 && alnum(bytes[start - 1]) {
            return false;
        }
        let rest = &bytes[start..];
        let prefixed = CORE_TOKEN_PREFIXES.iter().any(|(prefix, ok, min)| {
            rest.starts_with(prefix.as_bytes()) && run_len(bytes, start + prefix.len(), *ok) >= *min
        });
        let cloud_key = CORE_CLOUD_KEY_PREFIXES.iter().any(|prefix| {
            rest.starts_with(prefix.as_bytes())
                && run_len(bytes, start + prefix.len(), upper_or_digit) >= 16
        });
        let api_key = rest.starts_with(CORE_API_KEY_PREFIX.as_bytes())
            && run_len(
                bytes,
                start + CORE_API_KEY_PREFIX.len(),
                alnum_dash_underscore,
            ) >= 35;
        let jwt = rest.starts_with(CORE_JWT_PREFIX.as_bytes()) && jwt_shaped_at(bytes, start);
        prefixed
            || cloud_key
            || api_key
            || jwt
            || xai_token_at(bytes, start, &mut xai_failed_end)
            || sentry_org_token_at(bytes, start)
            || doppler_token_at(bytes, start)
    })
}

#[cfg(test)]
mod tests {
    use super::core_token_pattern;

    #[test]
    fn matches_each_core_token_rule_at_its_minimum_length() {
        for shaped in [
            format!("sk-ant-{}", "a".repeat(10)),
            format!("sk-proj-{}", "a".repeat(20)),
            format!("sk-{}", "a".repeat(20)),
            format!("ghp_{}", "a".repeat(30)),
            format!("gho_{}", "a".repeat(30)),
            format!("ghu_{}", "a".repeat(30)),
            format!("ghs_{}", "a".repeat(30)),
            format!("ghr_{}", "a".repeat(30)),
            format!("github_pat_{}", "a".repeat(30)),
            format!("glpat-{}", "a".repeat(20)),
            format!("npm_{}", "a".repeat(36)),
            format!("xoxb-{}", "a".repeat(10)),
            format!("xoxp-{}", "a".repeat(10)),
            format!("xoxa-{}", "a".repeat(10)),
            format!("xapp-{}", "a".repeat(10)),
            format!("xoxe.xapp-{}", "a".repeat(10)),
            format!("ya29.{}", "a1".repeat(8)),
            format!("lin_api_{}", "a1".repeat(8)),
            format!("xai-{}", "a1".repeat(8)),
            format!("ntn_{}", "a1".repeat(8)),
            format!("sb_secret_{}", "a1".repeat(8)),
            format!("tskey-auth-{}", "a".repeat(10)),
            format!("tskey-api-{}", "a".repeat(10)),
            format!("tskey-client-{}", "a".repeat(10)),
            format!("tskey-scim-{}", "a".repeat(10)),
            format!("tskey-webhook-{}", "a".repeat(10)),
            format!("ops_eyJ{}", "a1".repeat(10)),
            format!("sntrys_{}_{}", "a".repeat(12), "B".repeat(43)),
            format!("dp.pt.{}", "a1".repeat(20)),
            format!("dp.ct.{}", "a1".repeat(20)),
            format!("dp.st.prd.{}", "a1".repeat(20)),
            format!("AKIA{}", "A1".repeat(8)),
            format!("ASIA{}", "Z9".repeat(8)),
            format!("AIza{}", "a".repeat(35)),
            format!("eyJ{}.{}.{}", "a".repeat(7), "b".repeat(10), "c".repeat(10)),
            format!("m-1-sk-{}", "a".repeat(20)),
            "-----BEGIN RSA PRIVATE KEY-----".to_string(),
        ] {
            assert!(core_token_pattern(&shaped), "{shaped}");
        }
    }

    #[test]
    fn ignores_short_bodies_non_boundary_starts_and_plain_model_names() {
        for plain in [
            format!("sk-{}", "a".repeat(19)),
            format!("sk-ant-{}", "a".repeat(9)),
            format!("xsk-{}", "a".repeat(20)),
            format!("AKIA{}", "a".repeat(16)),
            format!("AKIA{}", "A".repeat(15)),
            format!("AIza{}", "a".repeat(34)),
            format!("ya29.{}", "a1".repeat(7)),
            format!("xapp-{}", "a".repeat(9)),
            format!("lin_api_{}", "a1".repeat(7)),
            "xai-subscription-token".to_string(),
            format!("ntn_{}", "a1".repeat(7)),
            format!("sb_secret_{}", "a1".repeat(7)),
            format!("tskey-auth-{}", "a".repeat(9)),
            format!("ops_eyJ{}", "a".repeat(12)),
            format!("sntrys_{}_{}", "a".repeat(12), "B".repeat(42)),
            format!("dp.pt.{}", "a1".repeat(19)),
            format!("dp.st.prd.{}", "a1".repeat(19)),
            format!("eyJ{}.{}", "a".repeat(7), "b".repeat(10)),
            format!("eyJ{}.{}.{}", "a".repeat(7), "b".repeat(10), "c".repeat(9)),
            "claude-fable-5-2".to_string(),
            "gpt-5.4".to_string(),
        ] {
            assert!(!core_token_pattern(&plain), "{plain}");
        }
    }
}
