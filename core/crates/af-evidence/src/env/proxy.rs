//! Explicit, credential-free proxy inputs. Errors are static codes, never values.
use af_core::secret::secret_shaped;

#[derive(Clone)]
struct Endpoint {
    tls: bool,
    host: String,
    port: u16,
}
#[derive(Clone, Default)]
pub struct Proxies {
    env: Vec<(String, String)>,
    http: Option<Endpoint>,
    https: Option<Endpoint>,
    bypass: Option<String>,
}
fn host(value: &str) -> bool {
    if value.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let value = value.strip_suffix('.').unwrap_or(value);
    !value.is_empty()
        && value.len() <= 253
        && !value
            .rsplit('.')
            .next()
            .is_some_and(|part| part.bytes().all(|b| b.is_ascii_digit()))
        && value.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && part.as_bytes()[0].is_ascii_alphanumeric()
                && part.as_bytes()[part.len() - 1].is_ascii_alphanumeric()
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}
fn valid_port(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<u16>().is_ok_and(|p| p > 0)
}
fn bypass_token(value: &str) -> bool {
    use std::net::IpAddr;
    if value == "*" || value.parse::<IpAddr>().is_ok() {
        return true;
    }
    if let Some((ip, bits)) = value.split_once('/') {
        return ip.parse::<IpAddr>().is_ok_and(|ip| {
            !bits.is_empty()
                && bits.bytes().all(|b| b.is_ascii_digit())
                && bits
                    .parse::<u8>()
                    .is_ok_and(|n| n <= if ip.is_ipv4() { 32 } else { 128 })
        });
    }
    if let Some(rest) = value.strip_prefix('[') {
        return rest.split_once(']').is_some_and(|(ip, tail)| {
            ip.parse::<std::net::Ipv6Addr>().is_ok()
                && (tail.is_empty() || tail.strip_prefix(':').is_some_and(valid_port))
        });
    }
    let (name, port) = value
        .split_once(':')
        .map_or((value, None), |(h, p)| (h, Some(p)));
    host(name.strip_prefix('.').unwrap_or(name)) && port.is_none_or(valid_port)
}
fn endpoint(value: &str) -> Result<Endpoint, &'static str> {
    if value.len() > 1024
        || !value.is_ascii()
        || value
            .bytes()
            .any(|c| c.is_ascii_whitespace() || c.is_ascii_control())
        || secret_shaped(value).is_some()
    {
        return Err("proxy_invalid");
    }
    let (tls, address) = if let Some(address) = value.strip_prefix("http://") {
        (false, address)
    } else if let Some(address) = value.strip_prefix("https://") {
        (true, address)
    } else {
        return Err("proxy_transport_unsupported");
    };
    let address = address.strip_suffix('/').unwrap_or(address);
    if address.contains(['@', '?', '#', '/', '\\']) {
        return Err("proxy_invalid");
    }
    let (name, port) = if let Some(ip) = address.strip_prefix('[') {
        let (name, rest) = ip.split_once(']').ok_or("proxy_invalid")?;
        if name.parse::<std::net::Ipv6Addr>().is_err() {
            return Err("proxy_invalid");
        }
        (
            format!("[{name}]"),
            if rest.is_empty() {
                None
            } else {
                Some(rest.strip_prefix(':').ok_or("proxy_invalid")?)
            },
        )
    } else {
        let (name, port) = address
            .split_once(':')
            .map_or((address, None), |(h, p)| (h, Some(p)));
        if !host(name) {
            return Err("proxy_invalid");
        }
        (name.to_owned(), port)
    };
    let port = match port {
        Some(p) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => p
            .parse::<u16>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("proxy_invalid")?,
        Some(_) => return Err("proxy_invalid"),
        None => {
            if tls {
                443
            } else {
                80
            }
        }
    };
    Ok(Endpoint {
        tls,
        host: name,
        port,
    })
}
fn setting<'a>(
    input: &'a [(String, String)],
    upper: &str,
    lower: &str,
) -> Result<Option<&'a str>, &'static str> {
    let a = input
        .iter()
        .find(|(k, _)| k == upper)
        .map(|(_, v)| v.as_str());
    let b = input
        .iter()
        .find(|(k, _)| k == lower)
        .map(|(_, v)| v.as_str());
    if a.zip(b).is_some_and(|(a, b)| a != b) {
        return Err("proxy_case_conflict");
    }
    let value = a.or(b);
    if value.is_some_and(|v| v.len() > 8192 || secret_shaped(v).is_some()) {
        return Err("proxy_invalid");
    }
    Ok(value)
}
fn proxy_key(key: &str) -> bool {
    ["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "ALL_PROXY"]
        .iter()
        .any(|p| key.eq_ignore_ascii_case(p))
}
/// Collect usable Unicode inputs without ever formatting a failed value.
/// A non-Unicode proxy becomes non-ASCII and is refused by the parser;
/// unrelated non-Unicode variables have no allowlisted child representation.
pub fn inherited(
    input: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Vec<(String, String)> {
    input
        .into_iter()
        .filter_map(|(key, value)| {
            let key = key.into_string().ok()?;
            let value = match value.into_string() {
                Ok(value) => value,
                Err(value) if proxy_key(&key) => value.to_string_lossy().into_owned(),
                Err(_) => return None,
            };
            Some((key, value))
        })
        .collect()
}
impl Proxies {
    pub fn read(input: &[(String, String)]) -> Result<Self, &'static str> {
        if input.iter().any(|(k, v)| proxy_key(k) && !v.is_ascii()) {
            return Err("proxy_invalid");
        }
        if input
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("ALL_PROXY") && !v.is_empty())
        {
            return Err("proxy_transport_unsupported");
        }
        let mut out = Self::default();
        for (upper, lower, https) in [
            ("HTTP_PROXY", "http_proxy", false),
            ("HTTPS_PROXY", "https_proxy", true),
        ] {
            if let Some(value) = setting(input, upper, lower)? {
                let endpoint = if value.is_empty() {
                    None
                } else {
                    Some(endpoint(value)?)
                };
                out.env
                    .extend([(upper.into(), value.into()), (lower.into(), value.into())]);
                if https {
                    out.https = endpoint;
                } else {
                    out.http = endpoint;
                }
            }
        }
        if let Some(value) = setting(input, "NO_PROXY", "no_proxy")? {
            if !value.is_ascii()
                || value.bytes().any(|b| b.is_ascii_control())
                || !value
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .all(bypass_token)
            {
                return Err("proxy_invalid");
            }
            let tokens: Vec<_> = value
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if tokens.contains(&"*") && tokens.len() != 1 {
                return Err("proxy_invalid");
            }
            out.bypass = Some(value.into());
            out.env.extend([
                ("NO_PROXY".into(), value.into()),
                ("no_proxy".into(), value.into()),
            ]);
        }
        Ok(out)
    }
    /// Cache identity of the validated forwarded configuration, with no raw
    /// proxy values in the filename. Preserve the historical no-proxy marker.
    pub fn prefetch_marker(&self, base: &str) -> String {
        if !self.env.iter().any(|(_, value)| !value.is_empty()) {
            return format!("gradle-prefetch.{base}.done");
        }
        let mut bytes = b"af/proxy-config/1\0".to_vec();
        for (key, value) in &self.env {
            for field in [key, value] {
                bytes.extend_from_slice(
                    &u64::try_from(field.len())
                        .expect("bounded proxy field")
                        .to_be_bytes(),
                );
                bytes.extend_from_slice(field.as_bytes());
            }
        }
        format!(
            "gradle-prefetch.{base}.{}.done",
            af_core::ledger::sha256_hex(&bytes)
        )
    }
    pub fn env(&self) -> &[(String, String)] {
        &self.env
    }
    pub fn java_options(&self) -> Result<Vec<String>, &'static str> {
        let mut options = Vec::new();
        for (protocol, endpoint) in [("http", &self.http), ("https", &self.https)] {
            if let Some(endpoint) = endpoint {
                if endpoint.tls {
                    return Err("proxy_jvm_tls_transport_unsupported");
                }
                options.extend([
                    format!("-D{protocol}.proxyHost={}", endpoint.host),
                    format!("-D{protocol}.proxyPort={}", endpoint.port),
                ]);
            }
        }
        if options.is_empty() {
            return Ok(options);
        }
        if let Some(bypass) = &self.bypass {
            let mut names = Vec::new();
            // Each token keeps the meaning curl gives it (D3 P2, tests/proxy_props.rs): a
            // bracketed IPv6 token matches nothing in curl but would bypass in the JVM, so it
            // is not translatable; a name's trailing dot is dropped (curl ignores it, the JVM
            // pattern would not match the bare name).
            for entry in bypass.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if entry.starts_with('[') {
                    return Err("proxy_jvm_bypass_unsupported");
                }
                if entry.parse::<std::net::Ipv6Addr>().is_ok() {
                    names.push(format!("[{entry}]"));
                } else if entry == "*" || entry.parse::<std::net::Ipv4Addr>().is_ok() {
                    names.push(entry.to_owned());
                } else {
                    let name = entry.strip_prefix('.').unwrap_or(entry);
                    let (name, dotted) = name
                        .strip_suffix('.')
                        .map_or((name, false), |bare| (bare, true));
                    if !host(name) {
                        return Err("proxy_jvm_bypass_unsupported");
                    }
                    names.extend([name.to_owned(), format!("*.{name}")]);
                    // curl also bypasses the dotted destination spelling; a dotted token keeps
                    // the dotted patterns it had (#113 review). For an undotted token the dotted
                    // destination stays proxied in the JVM — a pre-existing limit pinned in
                    // tests/proxy_props.rs (doubling every name would pass the 1023 B bound).
                    if dotted {
                        names.extend([format!("{name}."), format!("*.{name}.")]);
                    }
                }
            }
            options.push(format!("-Dhttp.nonProxyHosts={}", names.join("|")));
        }
        Ok(options)
    }
    /// Generate the complete owned JVM option value, including its tmpdir.
    /// JDK 8 reads JAVA_TOOL_OPTIONS through a 1024-byte buffer; proxy support
    /// stays within that bound without changing the legacy no-proxy value.
    pub fn java_tool_options(&self, baseline: &str) -> Result<String, &'static str> {
        let options = self.java_options()?;
        if options.is_empty() {
            return Ok(baseline.to_owned());
        }
        let value = format!("{baseline} {}", options.join(" "));
        if value.len() > 1023 {
            Err("proxy_jvm_options_unsupported")
        } else {
            Ok(value)
        }
    }
    /// Mask only final diagnostics. Callers must preserve raw semantic bytes
    /// and relativize paths before applying this bounded set of echo formats.
    pub fn scrub(&self, text: &str) -> String {
        let mut patterns = std::collections::BTreeMap::new();
        for (_, value) in &self.env {
            if !value.is_empty() {
                patterns.insert(value.clone(), "<proxy>".to_owned());
            }
        }
        for endpoint in [&self.http, &self.https].into_iter().flatten() {
            let scheme = if endpoint.tls { "https" } else { "http" };
            let canonical = format!("{scheme}://{}:{}", endpoint.host, endpoint.port);
            patterns.insert(format!("{canonical}/"), "<proxy>".to_owned());
            patterns.insert(canonical, "<proxy>".to_owned());
        }
        for (_, value) in &self.env {
            if value.starts_with("http://") || value.starts_with("https://") {
                patterns.insert(value.trim_end_matches('/').to_owned(), "<proxy>".to_owned());
            }
        }
        if let Ok(options) = self.java_options() {
            for option in options {
                if let Some((key, value)) = option.split_once('=') {
                    let bare = key.strip_prefix("-D").unwrap_or(key);
                    for (pattern, replacement) in [
                        (option.clone(), format!("{key}=<proxy>")),
                        (format!("{bare}={value}"), format!("{bare}=<proxy>")),
                        (format!("{bare} = {value}"), format!("{bare} = <proxy>")),
                    ] {
                        patterns.insert(pattern, replacement);
                    }
                }
            }
        }
        let mut patterns: Vec<_> = patterns.into_iter().collect();
        af_core::sort::by(&mut patterns, &mut |a, b| {
            b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0))
        });
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        while at < text.len() {
            if let Some((pattern, replacement)) =
                patterns.iter().find(|(p, _)| text[at..].starts_with(p))
            {
                out.push_str(replacement);
                at += pattern.len();
            } else {
                let c = text[at..].chars().next().expect("character boundary");
                out.push(c);
                at += c.len_utf8();
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    #[test]
    fn plain_http_connect_generates_only_safe_java_properties_and_aliases_agree() {
        let p = Proxies::read(&input(&[
            ("https_proxy", "http://proxy.example:3128/"),
            ("HTTP_PROXY", "http://[::1]"),
            ("NO_PROXY", "localhost,.example.org,127.0.0.1,::1"),
        ]))
        .unwrap();
        assert!(
            p.env()
                .contains(&("HTTPS_PROXY".into(), "http://proxy.example:3128/".into()))
        );
        assert_eq!(
            p.java_options().unwrap(),
            vec![
                "-Dhttp.proxyHost=[::1]",
                "-Dhttp.proxyPort=80",
                "-Dhttps.proxyHost=proxy.example",
                "-Dhttps.proxyPort=3128",
                "-Dhttp.nonProxyHosts=localhost|*.localhost|example.org|*.example.org|127.0.0.1|[::1]"
            ]
        );
    }
    #[test]
    fn unsupported_jvm_tls_and_bypass_are_errors_without_the_values() {
        let tls = Proxies::read(&input(&[("HTTPS_PROXY", "https://proxy.example:443")])).unwrap();
        assert_eq!(
            tls.java_options().unwrap_err(),
            "proxy_jvm_tls_transport_unsupported"
        );
        for bypass in ["10.0.0.0/8", "example.org:443"] {
            let p = Proxies::read(&input(&[
                ("HTTPS_PROXY", "http://proxy.example:3128"),
                ("NO_PROXY", bypass),
            ]))
            .unwrap();
            assert_eq!(
                p.java_options().unwrap_err(),
                "proxy_jvm_bypass_unsupported"
            );
        }
    }
    #[test]
    fn conflicting_or_invalid_settings_never_select_a_direct_fallback() {
        for entries in [
            vec![
                ("HTTP_PROXY", "http://one:80"),
                ("http_proxy", "http://two:80"),
            ],
            vec![("ALL_PROXY", "socks5://localhost:1080")],
            vec![("HTTPS_PROXY", "http://user:password@proxy:80")],
            vec![("NO_PROXY", "example.org\nJAVA_TOOL_OPTIONS=evil")],
        ] {
            assert!(Proxies::read(&input(&entries)).is_err());
        }
    }
    #[test]
    fn malformed_bypass_tokens_do_not_silently_disable_the_proxy() {
        for bypass in [
            "/",
            "bad host",
            "host:0",
            "host:99999",
            "10.0.0.0/33",
            "[::1",
            "host/path",
            "localhost\n",
        ] {
            assert!(
                Proxies::read(&input(&[
                    ("HTTPS_PROXY", "http://proxy.example:3128"),
                    ("NO_PROXY", bypass)
                ]))
                .is_err(),
                "invalid bypass accepted"
            );
        }
    }
    #[test]
    fn prefetch_identity_changes_with_validated_proxy_configuration_not_case_aliases() {
        let base = "a".repeat(40);
        let marker = Proxies::default().prefetch_marker(&base);
        assert_eq!(marker, format!("gradle-prefetch.{base}.done"));
        assert_eq!(
            Proxies::read(&input(&[("HTTP_PROXY", "")]))
                .unwrap()
                .prefetch_marker(&base),
            marker
        );
        let upper = Proxies::read(&input(&[("HTTPS_PROXY", "http://proxy.example:3128")]))
            .unwrap()
            .prefetch_marker(&base);
        let lower = Proxies::read(&input(&[("https_proxy", "http://proxy.example:3128")]))
            .unwrap()
            .prefetch_marker(&base);
        let changed = Proxies::read(&input(&[("HTTPS_PROXY", "http://proxy.example:3129")]))
            .unwrap()
            .prefetch_marker(&base);
        assert_eq!(upper, lower);
        assert_ne!(upper, marker);
        assert_ne!(upper, changed);
        assert!(!upper.contains("proxy.example"));
    }
    #[test]
    fn generated_jvm_options_respect_the_source_backed_jdk8_input_bound() {
        let p = Proxies::read(&input(&[("HTTPS_PROXY", "http://proxy.example:3128")])).unwrap();
        let suffix = p.java_options().unwrap().join(" ");
        let prefix = format!(
            "-Djava.io.tmpdir={}",
            "x".repeat(1023 - suffix.len() - 1 - "-Djava.io.tmpdir=".len())
        );
        assert_eq!(p.java_tool_options(&prefix).unwrap().len(), 1023);
        assert_eq!(
            p.java_tool_options(&(prefix + "x")).err(),
            Some("proxy_jvm_options_unsupported")
        );
        let legacy = "x".repeat(2048);
        assert_eq!(
            Proxies::default().java_tool_options(&legacy).unwrap(),
            legacy
        );
    }
    #[test]
    fn non_unicode_proxy_values_are_refused_and_unrelated_values_are_omitted() {
        use std::os::unix::ffi::OsStringExt;
        let raw = inherited([
            (
                "HTTPS_PROXY".into(),
                std::ffi::OsString::from_vec(b"http://user:pw\xff@host".to_vec()),
            ),
            (
                "AF_UNRELATED".into(),
                std::ffi::OsString::from_vec(vec![0xff]),
            ),
        ]);
        assert_eq!(raw.len(), 1);
        assert_eq!(Proxies::read(&raw).err(), Some("proxy_invalid"));
    }
    #[test]
    fn ambiguous_numeric_hosts_are_not_valid_proxy_or_bypass_addresses() {
        for value in ["256.1.1.1", "1.2.3", "1.2.3.4.5"] {
            assert!(
                Proxies::read(&input(&[("HTTP_PROXY", &format!("http://{value}:3128"))])).is_err()
            );
            assert!(Proxies::read(&input(&[("NO_PROXY", value)])).is_err());
        }
        for value in ["127.0.0.1", "host1.example"] {
            assert!(Proxies::read(&input(&[("NO_PROXY", value)])).is_ok());
        }
    }
    #[test]
    fn wildcard_bypass_is_only_supported_as_the_sole_nonempty_token() {
        for value in ["*", " * "] {
            assert!(Proxies::read(&input(&[("NO_PROXY", value)])).is_ok());
        }
        for value in ["*,internal", "internal,*"] {
            assert_eq!(
                Proxies::read(&input(&[("NO_PROXY", value)])).err(),
                Some("proxy_invalid")
            );
        }
    }
    #[test]
    fn bare_ipv6_uses_the_bracketed_java_selector_and_a_bracketed_token_is_unsupported() {
        // curl matches a bare IPv6 token against the host and ignores a bracketed one, while the
        // JVM would honour both: only the bare form keeps its meaning (D3 P2, tests/proxy_props.rs).
        let read = |value| {
            Proxies::read(&input(&[
                ("HTTPS_PROXY", "http://proxy.example:3128"),
                ("NO_PROXY", value),
            ]))
            .unwrap()
        };
        assert!(
            read("2001:db8::1")
                .java_options()
                .unwrap()
                .contains(&"-Dhttp.nonProxyHosts=[2001:db8::1]".to_owned())
        );
        for value in ["[2001:db8::1]", "a.example,[::1]"] {
            assert_eq!(
                read(value).java_options().err(),
                Some("proxy_jvm_bypass_unsupported")
            );
        }
        assert!(
            read("[::1]")
                .env()
                .iter()
                .any(|(k, v)| k == "NO_PROXY" && v == "[::1]")
        );
    }
    #[test]
    fn a_trailing_dot_name_translates_to_both_destination_spellings_curl_matches() {
        let p = Proxies::read(&input(&[
            ("HTTPS_PROXY", "http://proxy.example:3128"),
            ("NO_PROXY", "trail.example.,.lead.example."),
        ]))
        .unwrap();
        assert!(
            p.java_options().unwrap().contains(
                &("-Dhttp.nonProxyHosts=trail.example|*.trail.example|trail.example.|*.trail.example.|"
                    .to_owned()
                    + "lead.example|*.lead.example|lead.example.|*.lead.example.")
            )
        );
    }
    #[test]
    fn diagnostic_scrub_covers_normalized_urls_overlap_and_property_forms() {
        let p = Proxies::read(&input(&[
            ("HTTP_PROXY", "http://a"),
            ("HTTPS_PROXY", "http://a:3128/"),
        ]))
        .unwrap();
        let text = "http://a:3128 http://a:3128/ https.proxyHost=a https.proxyHost = a https.proxyPort=3128 https.proxyPort = 3128";
        let scrubbed = p.scrub(text);
        assert!(
            !scrubbed.contains("3128"),
            "canonical URL or property value remains"
        );
        assert!(!scrubbed.contains("proxyHost=a") && !scrubbed.contains("proxyHost = a"));
    }
    #[test]
    fn echoed_environment_and_generated_java_options_are_scrubbed() {
        let p = Proxies::read(&input(&[("HTTPS_PROXY", "http://proxy.example:3128")])).unwrap();
        let text = "HTTPS_PROXY=http://proxy.example:3128\nPicked up JAVA_TOOL_OPTIONS: -Dhttps.proxyHost=proxy.example -Dhttps.proxyPort=3128\n";
        let scrubbed = p.scrub(text);
        assert!(!scrubbed.contains("http://proxy.example:3128"));
        assert!(
            !scrubbed.contains("proxyHost=proxy.example") && !scrubbed.contains("proxyPort=3128")
        );
    }
}
