//! Repository-relative glob matching for `test_paths[]`, `test_config_paths[]`
//! and plan `write_scope[]`: `*` and `?` stay inside one segment, `**`
//! matches any number of segments (including none), everything else is
//! literal. Paths and patterns are ledger strings (§9 escape form).

fn segment(p: &[u8], n: &[u8]) -> bool {
    match (p.first(), n.first()) {
        (None, None) => true,
        (Some(b'*'), _) => segment(&p[1..], n) || (!n.is_empty() && segment(p, &n[1..])),
        (Some(b'?'), Some(_)) => segment(&p[1..], &n[1..]),
        (Some(a), Some(b)) if a == b => segment(&p[1..], &n[1..]),
        _ => false,
    }
}

fn parts(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| parts(rest, &path[skip..])),
        Some((head, rest)) => path
            .split_first()
            .is_some_and(|(p, tail)| segment(head.as_bytes(), p.as_bytes()) && parts(rest, tail)),
    }
}

/// Whether `path` matches `pattern`. A pattern ending in `/` (or `/**`)
/// names everything below that directory.
pub fn matches(pattern: &str, path: &str) -> bool {
    let pattern = match pattern.strip_suffix('/') {
        Some(dir) => format!("{dir}/**"),
        None => pattern.to_owned(),
    };
    let pattern: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let path: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    parts(&pattern, &path)
}

/// Whether `path` matches any of `patterns`.
pub fn any(patterns: &[String], path: &str) -> bool {
    patterns.iter().any(|p| matches(p, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_stay_in_a_segment_and_double_stars_cross() {
        assert!(matches("tests/**", "tests/a/b.py"));
        assert!(matches("**/test_*.py", "test_x.py"));
        assert!(matches("**/test_*.py", "pkg/sub/test_x.py"));
        assert!(!matches("*.py", "pkg/a.py"));
        assert!(matches("src/?.rs", "src/a.rs"));
        assert!(matches("docs/", "docs/a/b.md"));
        assert!(!matches("tests/**", "testsx/a"));
        assert!(matches("**/conftest.py", "a/b/conftest.py"));
        assert!(matches(".agent-flow/spec.md", ".agent-flow/spec.md"));
    }
}
