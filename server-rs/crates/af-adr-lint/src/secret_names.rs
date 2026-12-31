pub fn is_forbidden_secret_filename(name: &str) -> bool {
    let mut lower = name.to_ascii_lowercase();
    loop {
        if let Some(stripped) = lower.strip_suffix('~') {
            lower = stripped.to_string();
            continue;
        }
        let mut stripped_any = false;
        for suffix in [".bak", ".old", ".orig", ".tmp", ".backup", ".swp"] {
            if let Some(stripped) = lower.strip_suffix(suffix) {
                lower = stripped.to_string();
                stripped_any = true;
                break;
            }
        }
        if !stripped_any {
            break;
        }
    }

    for ext in [
        ".pem",
        ".p12",
        ".pfx",
        ".p8",
        ".key",
        ".keystore",
        ".jks",
        ".ppk",
        ".crt",
        ".cer",
        ".der",
        ".mobileprovision",
        ".provisionprofile",
    ] {
        if lower.ends_with(ext) {
            return true;
        }
    }

    if matches!(
        lower.as_str(),
        "key.properties"
            | "keystore.properties"
            | ".env"
            | ".envrc"
            | ".git-credentials"
            | ".netrc"
            | ".npmrc"
            | ".pypirc"
            | "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "id_dsa"
            | "google-services.json"
            | "googleservice-info.plist"
    ) {
        return true;
    }

    if lower.starts_with(".env.") {
        let allowed_template = [".example", ".sample", ".template", ".dist"]
            .iter()
            .any(|ok| lower.ends_with(ok));
        if !allowed_template {
            return true;
        }
    }

    lower.ends_with(".json")
        && (lower.starts_with("client_secret_")
            || lower.contains("auth")
            || lower.contains("credentials"))
}
