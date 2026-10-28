//! Checkout-relative gate output (#14·#131·#133, design §9·§12).
//!
//! Every occurrence of the checkout's absolute path is rewritten relative to
//! it — but only on path-segment boundaries: `<root>/x` → `x`, `<root>`
//! alone → `.`, while `<root>-sibling/x` (another directory sharing the
//! prefix) and paths outside the checkout stay as they are. The function
//! never fails: text without the root is returned unchanged.

fn path_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~' | b'+' | b'@' | b'/')
}

/// `text` with `root` (absolute, no trailing `/`) made relative.
pub fn relativize(text: &str, root: &str) -> String {
    let root = root.trim_end_matches('/');
    if root.is_empty() || !root.starts_with('/') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut from = 0;
    while let Some(found) = text[from..].find(root) {
        let at = from + found;
        let end = at + root.len();
        let before_ok = at == 0 || !path_byte(bytes[at - 1]);
        let next = bytes.get(end).copied();
        let (replacement, consumed) = match next {
            Some(b'/') => ("", end + 1),
            None => (".", end),
            Some(b) if !path_byte(b) => (".", end),
            Some(_) => {
                from = at + 1;
                continue;
            }
        };
        if !before_ok {
            from = at + 1;
            continue;
        }
        out.push_str(&text[last..at]);
        out.push_str(replacement);
        last = consumed;
        from = consumed;
        if from >= text.len() {
            break;
        }
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/rt/verify/co";

    #[test]
    fn checkout_paths_become_relative_on_segment_boundaries() {
        assert_eq!(
            relativize("/rt/verify/co/src/a.py:1: e", ROOT),
            "src/a.py:1: e"
        );
        assert_eq!(relativize("cwd /rt/verify/co\n", ROOT), "cwd .\n");
        assert_eq!(relativize("\"/rt/verify/co\"", ROOT), "\".\"");
        assert_eq!(
            relativize("/rt/verify/co-sibling/x /rt/verify/co/y", ROOT),
            "/rt/verify/co-sibling/x y"
        );
        assert_eq!(relativize("/rt/verify/cox", ROOT), "/rt/verify/cox");
    }

    #[test]
    fn other_paths_and_embedded_roots_stay() {
        assert_eq!(relativize("/usr/bin/python3", ROOT), "/usr/bin/python3");
        assert_eq!(relativize("/x/rt/verify/co/a", ROOT), "/x/rt/verify/co/a");
        assert_eq!(relativize("", ROOT), "");
        assert_eq!(relativize("abc", ""), "abc");
    }
}
