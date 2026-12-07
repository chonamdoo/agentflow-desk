use std::net::IpAddr;

use url::{Host, Url};

use super::{QaError, QaResult};

pub(crate) const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

pub(super) fn browser_url(raw: &str) -> QaResult<Url> {
    let (scheme, rest) = raw
        .split_once("://")
        .ok_or_else(|| QaError::invalid("Expected an HTTP or HTTPS URL"))?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || raw.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(QaError::invalid("Expected an HTTP or HTTPS URL"));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains(['@', '\\']) {
        return Err(QaError::invalid(
            "Invalid URL authority or embedded credentials",
        ));
    }
    let url = Url::parse(raw).map_err(|_| QaError::invalid("Invalid URL"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(QaError::invalid("URL credentials are not allowed"));
    }
    let allowed = match url.host() {
        Some(Host::Domain(host)) => allowed_hostname(host),
        Some(Host::Ipv4(ip)) => allowed_ip(ip.into()),
        Some(Host::Ipv6(ip)) => allowed_ip(ip.into()),
        None => false,
    };
    if !allowed {
        return Err(QaError::blocked());
    }
    Ok(url)
}

pub(super) fn allowed_hostname(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    !host.is_empty() && !matches!(host.as_str(), "metadata.google.internal" | "metadata.goog")
}

pub(super) fn allowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !ip.is_link_local() && !ip.is_unspecified() && ip.octets() != [100, 100, 100, 200]
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return allowed_ip(mapped.into());
            }
            !ip.is_unspecified()
                && !ip.is_unicast_link_local()
                && ip.segments() != [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254]
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub dpr: u32,
    pub mobile: bool,
    pub user_agent: Option<&'static str>,
}

impl Viewport {
    pub fn parse(name: &str) -> QaResult<Self> {
        let (name, width, height, user_agent) = match name {
            "desktop" => ("desktop", 1280, 800, None),
            "iphone" => ("iphone", 393, 852, Some(IPHONE_UA)),
            "android" => ("android", 360, 800, Some(ANDROID_UA)),
            "tablet" => ("tablet", 768, 1024, None),
            _ => return Err(QaError::invalid("Unknown browser viewport preset")),
        };
        let mobile = name != "desktop";
        Ok(Self {
            name,
            width,
            height,
            dpr: if mobile { 2 } else { 1 },
            mobile,
            user_agent,
        })
    }
}

const IPHONE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";
const ANDROID_UA: &str = "Mozilla/5.0 (Linux; Android 14; Mobile) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";

pub(crate) fn decode_base64(encoded: &str) -> Option<Vec<u8>> {
    let groups = encoded.as_bytes().chunks_exact(4);
    if !groups.remainder().is_empty() {
        return None;
    }
    let mut decoded = Vec::with_capacity(encoded.len() / 4 * 3);
    let mut groups = groups.peekable();
    while let Some(group) = groups.next() {
        let first = base64_digit(group[0])?;
        let second = base64_digit(group[1])?;
        decoded.push(first << 2 | second >> 4);
        if group[2] == b'=' {
            return (group[3] == b'=' && second & 15 == 0 && groups.peek().is_none())
                .then_some(decoded);
        }
        let third = base64_digit(group[2])?;
        decoded.push(second << 4 | third >> 2);
        if group[3] == b'=' {
            return (third & 3 == 0 && groups.peek().is_none()).then_some(decoded);
        }
        decoded.push(third << 6 | base64_digit(group[3])?);
    }
    Some(decoded)
}

fn base64_digit(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_policy_keeps_loopback_and_rejects_unsafe_destinations() {
        for raw in [
            "http://localhost:3000",
            "http://127.0.0.1",
            "http://[::1]",
            "https://example.com",
        ] {
            assert!(browser_url(raw).is_ok(), "{raw}");
        }
        for raw in [
            "file:///etc/hosts",
            "chrome://settings",
            "javascript:alert(1)",
            "data:text/plain,test",
            "http:///example.com",
            "http://user:password@example.com",
            "http://@example.com",
            "http://169.254.169.254",
            "http://2852039166",
            "http://[::ffff:a9fe:a9fe]",
            "http://[fe80::1]",
            "http://[fd00:ec2::254]",
            "http://metadata.GOOGLE.internal.",
            "http://100.100.100.200",
        ] {
            assert!(browser_url(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn viewport_dimensions_and_mobile_flags_are_fixed() {
        for (name, width, height, dpr, mobile) in [
            ("desktop", 1280, 800, 1, false),
            ("iphone", 393, 852, 2, true),
            ("android", 360, 800, 2, true),
            ("tablet", 768, 1024, 2, true),
        ] {
            let preset = Viewport::parse(name).unwrap();
            assert_eq!(
                (preset.width, preset.height, preset.dpr, preset.mobile),
                (width, height, dpr, mobile)
            );
        }
        assert!(Viewport::parse("watch").is_err());
    }

    #[test]
    fn rfc4648_vectors_and_invalid_padding() {
        for (encoded, decoded) in [
            ("", ""),
            ("Zg==", "f"),
            ("Zm8=", "fo"),
            ("Zm9v", "foo"),
            ("Zm9vYg==", "foob"),
            ("Zm9vYmE=", "fooba"),
            ("Zm9vYmFy", "foobar"),
        ] {
            assert_eq!(decode_base64(encoded).as_deref(), Some(decoded.as_bytes()));
        }
        assert_eq!(decode_base64("+/8=").as_deref(), Some(&[251, 255][..]));
        for invalid in ["Zg", "Zg=A", "Zm9=", "Zh==", "Zg==AAAA", "Zg=\n", "____"] {
            assert_eq!(decode_base64(invalid), None, "{invalid}");
        }
    }
}
