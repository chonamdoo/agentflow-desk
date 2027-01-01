//! The Gradle wrapper's naming of an installed distribution (design §32.x
//! `feat/1a-gradle-home-provision`): which `wrapper/dists/<dist>/<hash>/`
//! a checkout's `gradle/wrapper/gradle-wrapper.properties` will look for,
//! computed the way Gradle's `PathAssembler` does (`<dist>` = the URL's last
//! path segment without its extension, `<hash>` = MD5 of the URL, unsigned,
//! base 36). Pure functions; the verify does the file system work.

/// `(dist, hash)` of the distribution the properties name, when the
/// wrapper would look for it below `GRADLE_USER_HOME/wrapper/dists` and the
/// URL is `http(s)://` — `None` otherwise (not checked).
pub fn wrapper_dist(properties: &str) -> Option<(String, String)> {
    let props = parse_properties(properties);
    let get = |key: &str| {
        props
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    for (key, default) in [
        ("distributionBase", "GRADLE_USER_HOME"),
        ("zipStoreBase", "GRADLE_USER_HOME"),
        ("distributionPath", "wrapper/dists"),
        ("zipStorePath", "wrapper/dists"),
    ] {
        if get(key).unwrap_or(default) != default {
            return None;
        }
    }
    let url = get("distributionUrl")?;
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let scheme = &url[..url.len() - rest.len()];
    // `Download.safeUri`: the user info never enters the hash.
    let (authority, tail) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let safe = format!("{scheme}{authority}{tail}");
    let path = tail.split(['?', '#']).next().unwrap_or("");
    let base = path.rsplit('/').next().unwrap_or(path);
    let dist = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
    if dist.is_empty() || dist.contains(['/', '\\']) || dist == "." || dist == ".." {
        return None;
    }
    Some((dist.to_owned(), base36(&md5(safe.as_bytes()))))
}

/// Java `.properties` lines → `(key, value)` (comments, continuation
/// lines, `=`/`:`/whitespace separators and backslash escapes).
fn parse_properties(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut logical = String::new();
    for raw in text.lines() {
        let line = if logical.is_empty() {
            raw.trim_start()
        } else {
            raw.trim_start_matches([' ', '\t', '\x0c'])
        };
        if logical.is_empty() && (line.is_empty() || line.starts_with(['#', '!'])) {
            continue;
        }
        let trailing = line.len() - line.trim_end_matches('\\').len();
        if trailing % 2 == 1 {
            logical.push_str(&line[..line.len() - 1]);
            continue;
        }
        logical.push_str(line);
        out.push(split_entry(&logical));
        logical.clear();
    }
    if !logical.is_empty() {
        out.push(split_entry(&logical));
    }
    out
}

fn split_entry(line: &str) -> (String, String) {
    let mut key = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    key.push(unescape(next, &mut chars));
                }
            }
            '=' | ':' => break,
            ' ' | '\t' | '\x0c' => {
                while chars
                    .peek()
                    .is_some_and(|c| matches!(c, ' ' | '\t' | '\x0c'))
                {
                    chars.next();
                }
                if chars.peek().is_some_and(|c| matches!(c, '=' | ':')) {
                    chars.next();
                }
                break;
            }
            c => key.push(c),
        }
    }
    while chars
        .peek()
        .is_some_and(|c| matches!(c, ' ' | '\t' | '\x0c'))
    {
        chars.next();
    }
    let mut value = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                value.push(unescape(next, &mut chars));
            }
        } else {
            value.push(c);
        }
    }
    (key, value)
}

fn unescape(c: char, rest: &mut std::iter::Peekable<std::str::Chars<'_>>) -> char {
    match c {
        't' => '\t',
        'n' => '\n',
        'r' => '\r',
        'f' => '\x0c',
        'u' => {
            let hex: String = (0..4).filter_map(|_| rest.next()).collect();
            u32::from_str_radix(&hex, 16)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or('\u{fffd}')
        }
        other => other,
    }
}

/// `new BigInteger(1, digest).toString(36)`.
fn base36(bytes: &[u8]) -> String {
    let mut n: Vec<u8> = bytes.to_vec();
    let mut digits = Vec::new();
    while n.iter().any(|&b| b != 0) {
        let mut rem: u32 = 0;
        for b in &mut n {
            let cur = (rem << 8) | u32::from(*b);
            *b = (cur / 36) as u8;
            rem = cur % 36;
        }
        digits.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[rem as usize]);
    }
    if digits.is_empty() {
        digits.push(b'0');
    }
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

/// MD5 (RFC 1321) — only for the wrapper's directory name, never for integrity.
fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32)
        .collect();
    let mut state: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut msg = input.to_vec();
    let bits = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn md5_matches_the_rfc_1321_vectors() {
        assert_eq!(hex(&md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(&md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(&md5(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            )),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn the_wrapper_names_its_distribution_like_gradle() {
        // Measured: Gradle 9.0.0's wrapper installed this URL at
        // `wrapper/dists/gradle-9.0.0-bin/d6wjpkvcgsg3oed0qlfss3wgl`.
        let props = "distributionBase=GRADLE_USER_HOME\ndistributionPath=wrapper/dists\n\
                     distributionUrl=https\\://services.gradle.org/distributions/gradle-9.0.0-bin.zip\n\
                     networkTimeout=10000\nzipStoreBase=GRADLE_USER_HOME\nzipStorePath=wrapper/dists\n";
        assert_eq!(
            wrapper_dist(props),
            Some((
                "gradle-9.0.0-bin".to_owned(),
                "d6wjpkvcgsg3oed0qlfss3wgl".to_owned()
            ))
        );
        // User info never enters the hash; defaults apply when keys are absent.
        assert_eq!(
            wrapper_dist(
                "distributionUrl=https://u:p@services.gradle.org/distributions/gradle-9.0.0-bin.zip"
            ),
            wrapper_dist(props)
        );
        for other in [
            "distributionUrl=gradle-9.0.0-bin.zip",
            "distributionBase=PROJECT\ndistributionUrl=https\\://h/gradle-9.0.0-bin.zip",
            "zipStorePath=elsewhere\ndistributionUrl=https\\://h/gradle-9.0.0-bin.zip",
            "networkTimeout=1",
        ] {
            assert_eq!(wrapper_dist(other), None, "{other}");
        }
    }

    #[test]
    fn properties_follow_java_syntax() {
        let p = parse_properties("# c\n! c\n a = b \\\n   c\nk:v\nx y\nu=\\u0041\\:\n");
        assert_eq!(
            p,
            vec![
                ("a".to_owned(), "b c".to_owned()),
                ("k".to_owned(), "v".to_owned()),
                ("x".to_owned(), "y".to_owned()),
                ("u".to_owned(), "A:".to_owned()),
            ]
        );
    }
}
