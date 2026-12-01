use af_skill_bundle::store::keys::VerifyingKey;

const COMPILED_KEYS: &str = include_str!("../trusted_keys.txt");

#[derive(Debug, Clone)]
pub struct TrustAnchors {
    keys: Vec<VerifyingKey>,
    fault: Option<String>,
}

impl TrustAnchors {
    pub fn compiled() -> Self {
        Self::parse(COMPILED_KEYS)
    }

    fn parse(text: &str) -> Self {
        let mut keys = Vec::new();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            match VerifyingKey::parse(&format!("{line}\n")) {
                Ok(key) => keys.push(key),
                Err(err) => {
                    return Self {
                        keys: Vec::new(),
                        fault: Some(format!("compiled-in trusted key list is invalid: {err}")),
                    };
                }
            }
        }
        Self { keys, fault: None }
    }

    #[cfg(any(test, feature = "test-seams"))]
    pub fn from_keys(keys: Vec<VerifyingKey>) -> Self {
        Self { keys, fault: None }
    }

    pub fn keys(&self) -> &[VerifyingKey] {
        &self.keys
    }

    pub fn find(&self, key_id: &str) -> Option<&VerifyingKey> {
        self.keys.iter().find(|key| key.id() == key_id)
    }

    pub fn key_ids(&self) -> Vec<String> {
        self.keys.iter().map(VerifyingKey::id).collect()
    }

    pub fn refusal(&self) -> Option<String> {
        if let Some(fault) = &self.fault {
            return Some(fault.clone());
        }
        self.keys.is_empty().then(|| {
            "no trusted signing key is compiled into this build; every release is refused"
                .to_string()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_LINE: &str =
        "af-skill-key/1 ed25519 d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

    #[test]
    fn the_compiled_list_ships_empty_and_refuses_everything() {
        let anchors = TrustAnchors::compiled();
        assert!(anchors.keys().is_empty());
        assert!(
            anchors
                .refusal()
                .expect("refusal")
                .contains("no trusted signing key")
        );
    }

    #[test]
    fn a_valid_line_becomes_a_trusted_key() {
        let anchors = TrustAnchors::parse(&format!("{KEY_LINE}\n\n"));
        assert_eq!(anchors.keys().len(), 1);
        assert!(anchors.refusal().is_none());
        assert!(anchors.find(&anchors.key_ids()[0]).is_some());
    }

    #[test]
    fn an_invalid_line_empties_the_list_and_reports_the_fault() {
        let anchors = TrustAnchors::parse(&format!("{KEY_LINE}\nnot a key\n"));
        assert!(anchors.keys().is_empty());
        assert!(anchors.refusal().expect("refusal").contains("invalid"));
    }
}
