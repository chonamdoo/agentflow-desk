//! Property tests for the NO_PROXY validator and its JVM translation (D3 P1–P3, design §32.x proxy
//! forwarding). Fixed-seed generator, no new dependency: every run checks the same cases, and a
//! failure prints the seed index and the case.
//!
//! - P1: a NO_PROXY token containing `*` is refused (`proxy_invalid`) unless the whole list is the
//!   single wildcard `*`, wherever the token sits and whatever case and spacing the list uses.
//! - P2: when `java_options` succeeds, for every accepted token t and host h, the curl reading of
//!   (t, h) equals the JVM reading of the translated `http.nonProxyHosts` for (t, h), and the same
//!   holds for the whole list. The curl and JVM readers below are models, checked against real
//!   clients offline (curl 8.5.0, JDK 21; `decisions/tools/noproxy_diff.py`, Stage 3 D3):
//!   curl — `*` alone matches all; an IP token matches only the same address (a bracketed IPv6
//!   token matches nothing); a name token, without its leading and trailing dot, matches that name
//!   and its subdomains, case-insensitively. JVM — `|`-separated patterns that may start or end
//!   with `*`, case-insensitive; an IPv6 host matches its address with or without brackets.
//! - P3: `java_options` never drops a token: on success it emits at least one pattern per
//!   accepted token; a token it cannot translate is an error.
use af_evidence::env::proxy::Proxies;

const CASES: u64 = 4000;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).expect("small")
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

const LABELS: &[&str] = &["a", "b", "x", "ex-1", "corp", "test", "svc9"];
const V4: &[&str] = &["10.1.2.3", "192.0.2.7", "127.0.0.1", "198.51.100.20"];
const V6: &[&str] = &["::1", "::2", "2001:db8::1", "fe80::1"];

fn name(r: &mut Rng, min: usize) -> String {
    let n = min + r.below(3);
    (0..n).map(|_| r.pick(LABELS)).collect::<Vec<_>>().join(".")
}

fn recase(r: &mut Rng, s: &str) -> String {
    s.chars()
        .map(|c| {
            if r.chance(30) {
                c.to_ascii_uppercase()
            } else {
                c
            }
        })
        .collect()
}

fn pad(r: &mut Rng, s: &str) -> String {
    let sp = |r: &mut Rng| [" ", "", "  "][r.below(3)].to_owned();
    format!("{}{s}{}", sp(r), sp(r))
}

/// A token the validator may accept or refuse (no `*`).
fn token(r: &mut Rng) -> String {
    match r.below(8) {
        0 => r.pick(V4).to_owned(),
        1 => r.pick(V6).to_owned(),
        2 => format!("[{}]", r.pick(V6)),
        3 => format!("{}/{}", r.pick(V4), [8, 16, 24, 32][r.below(4)]),
        4 => format!("{}:{}", name(r, 1), [80, 443, 8080][r.below(3)]),
        5 => {
            let n = name(r, 1);
            format!(".{}", recase(r, &n))
        }
        6 => {
            let n = name(r, 1);
            format!("{}.", recase(r, &n))
        }
        _ => {
            let n = name(r, 1);
            recase(r, &n)
        }
    }
}

fn padded_token(r: &mut Rng) -> String {
    let t = token(r);
    pad(r, &t)
}

/// A token containing `*` that is not the sole-wildcard list.
fn star_token(r: &mut Rng) -> String {
    let n = name(r, 1);
    match r.below(6) {
        0 => format!("*.{n}"),
        1 => format!("*{n}"),
        2 => format!("{n}*"),
        3 => format!("{n}.*"),
        4 => format!("a*b.{n}"),
        _ => "*".to_owned(), // `*` next to other tokens
    }
}

fn host(r: &mut Rng) -> String {
    match r.below(6) {
        0 => r.pick(V4).to_owned(),
        1 => format!("[{}]", r.pick(V6)),
        _ => {
            let base = name(r, 1);
            let base = if r.chance(40) {
                format!("{}.{base}", r.pick(LABELS))
            } else {
                base
            };
            // The dotted (fully qualified) destination spelling (#113 review).
            if r.chance(30) {
                format!("{base}.")
            } else {
                base
            }
        }
    }
}

fn read(no_proxy: &str) -> Result<Proxies, &'static str> {
    Proxies::read(&[
        ("HTTPS_PROXY".to_owned(), "http://127.0.0.1:3128".to_owned()),
        ("NO_PROXY".to_owned(), no_proxy.to_owned()),
    ])
}

fn tokens(list: &str) -> Vec<&str> {
    list.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

fn non_proxy_hosts(p: &Proxies) -> Result<Vec<String>, &'static str> {
    Ok(p.java_options()?
        .into_iter()
        .find_map(|o| o.strip_prefix("-Dhttp.nonProxyHosts=").map(str::to_owned))
        .map(|v| v.split('|').map(str::to_owned).collect())
        .unwrap_or_default())
}

fn unbracket(h: &str) -> &str {
    h.strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(h)
}

/// curl's reading of one NO_PROXY token for a host (see the module doc).
fn curl_match(token: &str, host: &str) -> bool {
    if token == "*" {
        return true;
    }
    let host = host.to_ascii_lowercase();
    if token.starts_with('[') {
        return false;
    }
    if token.parse::<std::net::IpAddr>().is_ok() {
        return token.parse::<std::net::IpAddr>().ok() == unbracket(&host).parse().ok();
    }
    let host = host.strip_suffix('.').unwrap_or(&host);
    let t = token.to_ascii_lowercase();
    let t = t.strip_prefix('.').unwrap_or(&t);
    let t = t.strip_suffix('.').unwrap_or(t);
    !t.is_empty() && (host == t || host.ends_with(&format!(".{t}")))
}

/// The one pre-existing gap the translation keeps: curl ignores a destination's trailing dot for
/// every name token, while an undotted token translates to undotted patterns only, so the JVM
/// proxies the dotted spelling (`a.test` vs `http://a.test./`). Emitting both spellings for every
/// name would double the patterns and pass the 1023 B `JAVA_TOOL_OPTIONS` bound for ordinary
/// NO_PROXY lists; that trade-off is a design decision (follow-up), so the gap is pinned here
/// rather than hidden: P2 expects exactly this and nothing else to differ.
fn known_gap(token: &str, host: &str) -> bool {
    host.ends_with('.')
        && token != "*"
        && !token.starts_with('[')
        && token.parse::<std::net::IpAddr>().is_err()
        && !token.ends_with('.')
}

fn expected_jvm(token: &str, host: &str) -> bool {
    curl_match(token, host) && !known_gap(token, host)
}

/// The JVM's reading of `http.nonProxyHosts` patterns for a host (see the module doc).
fn jvm_match(patterns: &[String], host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let candidates = [h.clone(), unbracket(&h).to_owned()];
    patterns.iter().any(|p| {
        let p = p.to_ascii_lowercase();
        let p = if p.starts_with('[') {
            unbracket(&p).to_owned()
        } else {
            p
        };
        candidates.iter().any(|h| {
            if p == "*" {
                true
            } else if let Some(suffix) = p.strip_prefix('*') {
                h.ends_with(suffix)
            } else if let Some(prefix) = p.strip_suffix('*') {
                h.starts_with(prefix)
            } else {
                *h == p
            }
        })
    })
}

#[test]
fn p1_a_star_token_is_refused_unless_it_is_the_whole_list() {
    let mut r = Rng(0x0D3_0001);
    for case in 0..CASES {
        let mut list: Vec<String> = (0..r.below(4)).map(|_| padded_token(&mut r)).collect();
        let at = r.below(list.len() + 1);
        let star = star_token(&mut r);
        let star = recase(&mut r, &star);
        let star = pad(&mut r, &star);
        list.insert(at, star);
        if list.len() == 1 && list[0].trim() == "*" {
            list.push({
                let n = name(&mut r, 1);
                pad(&mut r, &n)
            });
        }
        let value = list.join(",");
        assert_eq!(
            read(&value).err(),
            Some("proxy_invalid"),
            "case {case}: {value:?}"
        );
    }
    for value in ["*", " * ", "*,", ",*,", " , * , "] {
        assert!(read(value).is_ok(), "sole wildcard {value:?}");
    }
    // Control characters (a tab included) refuse the whole list, wildcard or not.
    for value in ["\t*", "*\t", "a.test,\t*.b.test"] {
        assert_eq!(read(value).err(), Some("proxy_invalid"), "{value:?}");
    }
}

#[test]
fn p2_translated_jvm_bypass_agrees_with_curl_for_every_accepted_token() {
    let mut r = Rng(0x0D3_0002);
    let mut checked = 0usize;
    for case in 0..CASES {
        let list: Vec<String> = (0..1 + r.below(4)).map(|_| padded_token(&mut r)).collect();
        let value = list.join(",");
        let Ok(p) = read(&value) else { continue };
        let Ok(patterns) = non_proxy_hosts(&p) else {
            continue;
        };
        let hosts: Vec<String> = (0..8).map(|_| host(&mut r)).collect();
        for t in tokens(&value) {
            let one = non_proxy_hosts(&read(t).expect("a token of an accepted list is accepted"))
                .expect("a token of a translatable list is translatable");
            for h in &hosts {
                assert_eq!(
                    expected_jvm(t, h),
                    jvm_match(&one, h),
                    "case {case}: token {t:?} host {h:?} -> nonProxyHosts {one:?}"
                );
                checked += 1;
            }
        }
        for h in &hosts {
            let expected = tokens(&value).iter().any(|t| expected_jvm(t, h));
            assert_eq!(
                expected,
                jvm_match(&patterns, h),
                "case {case}: list {value:?} host {h:?} -> {patterns:?}"
            );
        }
    }
    assert!(
        checked > 10_000,
        "the generator must reach translatable lists ({checked} checks)"
    );
}

#[test]
fn p2_models_match_the_offline_client_observations() {
    // The curl 8.5.0 / JDK 21 rows the models were checked against (D3 differential runs).
    let curl: &[(&str, &str, bool)] = &[
        (".dot.test", "a.dot.test", true),
        (".dot.test", "dot.test", true),
        ("plain.test", "sub.plain.test", true),
        ("plain.test", "notplain.test", false),
        ("192.0.2.7", "192.0.2.7", true),
        ("::1", "[::1]", true),
        ("[::2]", "[::2]", false),
        ("trail.test.", "trail.test", true),
        ("trail.test.", "a.trail.test", true),
        ("UPPER.test", "upper.test", true),
        ("*.star.test", "a.star.test", false),
    ];
    for (t, h, want) in curl {
        assert_eq!(curl_match(t, h), *want, "curl {t:?} {h:?}");
    }
    let jvm: &[(&str, &str, bool)] = &[
        ("*.dot.test", "a.dot.test", true),
        ("*.dot.test", "dot.test", false),
        ("[::2]", "[::2]", true),
        ("::1", "[::1]", true),
        ("trail.test.", "trail.test", false),
        ("*.trail.test.", "a.trail.test", false),
        ("UPPER.test", "upper.test", true),
        ("plain.test", "notplain.test", false),
        ("trail.test", "trail.test.", false),
        ("*.trail.test", "a.trail.test.", false),
        ("trail.test.", "trail.test.", true),
        ("*.trail.test.", "a.trail.test.", true),
    ];
    for (p, h, want) in jvm {
        assert_eq!(jvm_match(&[(*p).to_owned()], h), *want, "jvm {p:?} {h:?}");
    }
}

#[test]
fn p3_java_options_never_drops_an_accepted_token() {
    let mut r = Rng(0x0D3_0003);
    let mut ok = 0usize;
    for case in 0..CASES {
        let list: Vec<String> = (0..1 + r.below(6)).map(|_| padded_token(&mut r)).collect();
        let value = list.join(",");
        let Ok(p) = read(&value) else { continue };
        if let Ok(patterns) = non_proxy_hosts(&p) {
            assert!(
                patterns.len() >= tokens(&value).len(),
                "case {case}: {value:?} -> {patterns:?}"
            );
            for t in tokens(&value) {
                let one = non_proxy_hosts(&read(t).unwrap()).expect("translatable alone");
                assert!(
                    !one.is_empty() && one.iter().all(|x| patterns.contains(x)),
                    "case {case}: token {t:?} lost: {one:?} not all in {patterns:?}"
                );
            }
            ok += 1;
        }
    }
    assert!(
        ok > 500,
        "the generator must reach translatable lists ({ok})"
    );
}

#[test]
fn p2_known_gap_is_only_an_undotted_name_token_with_a_dotted_destination() {
    let one = |t: &str| non_proxy_hosts(&read(t).unwrap()).unwrap();
    // The gap, as observed offline (curl 8.5.0 bypasses, JDK 21 proxies).
    assert!(
        curl_match("plain.test", "plain.test.") && !jvm_match(&one("plain.test"), "plain.test.")
    );
    // A dotted token covers both destination spellings (the #113 review regression).
    for h in ["trail.test", "trail.test.", "a.trail.test", "a.trail.test."] {
        assert!(jvm_match(&one("trail.test."), h), "{h}");
    }
    // IP and wildcard tokens are not part of the gap.
    assert!(!known_gap("192.0.2.7", "x.") && !known_gap("*", "x.") && !known_gap("::1", "x."));
}
