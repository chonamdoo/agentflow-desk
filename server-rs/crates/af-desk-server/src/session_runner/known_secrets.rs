use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use af_redact::{is_sensitive_key, is_sensitive_key_value, redacted_marker};
use af_vault::Zeroizing;
use af_vault::keychain_file::KeychainOnlyFile;
use af_vault::keystore::MasterKeyStore;
use serde_json::Value;

use crate::bot_shared::read_vault_secret_keys;
use crate::providers::TurnTransport;
use crate::session_state::SessionRuntimeState;

const SHORTEST_VALUE_BYTES: usize = 8;
const KEYCHAIN_WAIT: Duration = Duration::from_secs(5);
const OTHER_SECRET_FIELDS: [&str; 3] = ["access", "refresh", "webhookurl"];
const PLAIN_HEADERS: [&str; 4] = [
    "accept",
    "content-type",
    "mcp-protocol-version",
    "user-agent",
];
const AUTH_SCHEMES: [&str; 3] = ["Bearer ", "Basic ", "Token "];

#[derive(Default)]
pub(super) struct KnownSecrets {
    static_values: Vec<Zeroizing<String>>,
    live_values: Option<Arc<std::sync::Mutex<Vec<Zeroizing<String>>>>>,
}

impl KnownSecrets {
    #[cfg(test)]
    pub(super) fn holding(values: &[&str]) -> Self {
        let mut known = Self::default();
        for value in values {
            known.add(value);
        }
        known
    }

    pub(super) async fn for_turn(
        state: &SessionRuntimeState,
        data_dir: &Path,
        transport: &TurnTransport,
    ) -> Self {
        let mut known = Self::stored(state, data_dir).await;
        if let TurnTransport::AcpSession { plan, .. } = transport
            && let Some(mcp) = &plan.question_mcp
        {
            known.add(&mcp.token);
        }
        let (TurnTransport::OneShotCli { spawn, .. } | TurnTransport::AcpSession { spawn, .. }) =
            transport;
        for (name, value) in &spawn.env {
            known.add_env(name, value);
        }
        known
    }

    pub(crate) async fn for_bot_turn(
        state: &crate::bot_runtime_state::BotRuntimeState,
        data_dir: &Path,
        transport: &TurnTransport,
    ) -> Self {
        let mut known = Self {
            static_values: Vec::new(),
            live_values: Some(state.env.runtime_secrets_handle()),
        };
        for (name, value) in std::env::vars_os() {
            if let (Some(name), Some(value)) = (name.to_str(), value.to_str()) {
                known.add_env(name, value);
            }
        }
        for value in read_vault_secret_keys(data_dir).values() {
            known.add_fields(value, true);
        }
        if let Ok(guard) = state.env.vault.lock()
            && let Some(vault) = guard.as_ref()
        {
            for entry in vault.list_entries() {
                if let Some(stored) = vault.get_secret(&entry.key) {
                    known.add_stored(&stored);
                }
            }
        }
        let keys = direct_api_keys(
            data_dir,
            state.direct_api.keystore(),
            state.direct_api.keychain_read_lock(),
            KEYCHAIN_WAIT,
        );
        for key in keys.await {
            known.add(&key);
        }
        let (TurnTransport::OneShotCli { spawn, .. } | TurnTransport::AcpSession { spawn, .. }) =
            transport;
        for (name, value) in &spawn.env {
            known.add_env(name, value);
        }
        known
    }

    pub(super) async fn stored(state: &SessionRuntimeState, data_dir: &Path) -> Self {
        let mut known = Self {
            static_values: Vec::new(),
            live_values: Some(state.env.runtime_secrets_handle()),
        };
        for (name, value) in std::env::vars_os() {
            if let (Some(name), Some(value)) = (name.to_str(), value.to_str()) {
                known.add_env(name, value);
            }
        }
        for value in read_vault_secret_keys(data_dir).values() {
            known.add_fields(value, true);
        }
        if let Some(vault) = state.vault() {
            for entry in vault.list_entries() {
                if let Some(stored) = vault.get_secret(&entry.key) {
                    known.add_stored(&stored);
                }
            }
        }
        if let Some(token) = &state.server_token {
            known.add(token);
        }
        let keys = direct_api_keys(
            data_dir,
            state.bot.direct_api.keystore(),
            state.bot.direct_api.keychain_read_lock(),
            KEYCHAIN_WAIT,
        );
        for key in keys.await {
            known.add(&key);
        }
        known
    }

    fn all_values(&self) -> Vec<Zeroizing<String>> {
        let mut out = self.static_values.clone();
        if let Some(ref live) = self.live_values
            && let Ok(guard) = live.lock()
        {
            for value in guard.iter() {
                push_secret_forms(&mut out, value.as_str());
            }
        }
        out
    }

    pub(super) fn without_started_value<'a>(&self, text: &'a str) -> &'a str {
        let (joined, breaks) = without_line_breaks(text);
        let values = self.all_values();
        let held = values
            .iter()
            .filter_map(|secret| {
                secret
                    .char_indices()
                    .rev()
                    .map(|(end, _)| end)
                    .find(|end| *end > 0 && joined.ends_with(&secret[..*end]))
            })
            .max();
        match held {
            Some(held) => {
                let start = joined.len() - held;
                &text[..start + breaks.partition_point(|at| *at <= start)]
            }
            None => text,
        }
    }

    pub(super) fn hide<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let (joined, breaks) = without_line_breaks(text);
        let values = self.all_values();
        let hidden: Vec<(usize, usize)> = values
            .iter()
            .flat_map(|secret| {
                joined
                    .match_indices(secret.as_str())
                    .map(|(start, found)| (start, start + found.len()))
            })
            .map(|(start, end)| {
                (
                    start + breaks.partition_point(|at| *at <= start),
                    end + breaks.partition_point(|at| *at < end),
                )
            })
            .collect();
        if hidden.is_empty() {
            return Cow::Borrowed(text);
        }
        Cow::Owned(hide_ranges(text, hidden))
    }

    fn add_env(&mut self, name: &str, value: &str) {
        if is_sensitive_key_value(name, value) {
            self.add_stored(value);
        }
    }

    fn add_stored(&mut self, stored: &str) {
        self.add(stored);
        if let Ok(fields @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(stored) {
            self.add_fields(&fields, false);
        }
    }

    fn add_fields(&mut self, value: &Value, is_secret: bool) {
        match value {
            Value::String(text) if is_secret => self.add(text),
            Value::Number(number) if is_secret => self.add(&number.to_string()),
            Value::Array(items) => {
                for item in items {
                    self.add_fields(item, is_secret);
                }
            }
            Value::Object(fields) => {
                for (name, field) in fields {
                    let name = name.to_ascii_lowercase();
                    if name == "headers"
                        && let Value::Object(headers) = field
                    {
                        for (header, content) in headers {
                            let header = header.to_ascii_lowercase();
                            self.add_fields(content, !PLAIN_HEADERS.contains(&header.as_str()));
                        }
                    } else {
                        self.add_fields(
                            field,
                            is_secret
                                || is_sensitive_key(&name)
                                || OTHER_SECRET_FIELDS.contains(&name.as_str()),
                        );
                    }
                }
            }
            Value::String(_) | Value::Number(_) | Value::Bool(_) | Value::Null => {}
        }
    }

    fn add(&mut self, value: &str) {
        push_secret_forms(&mut self.static_values, value);
    }
}

fn push_secret_forms(out: &mut Vec<Zeroizing<String>>, value: &str) {
    let value = value.trim();
    push_exact_secret_form(out, value);
    for line in value.lines() {
        push_exact_secret_form(out, line.trim());
    }
    for scheme in AUTH_SCHEMES {
        if let Some((start, credential)) = value.split_at_checked(scheme.len())
            && start.eq_ignore_ascii_case(scheme)
        {
            push_exact_secret_form(out, credential.trim());
        }
    }
}

fn push_exact_secret_form(out: &mut Vec<Zeroizing<String>>, value: &str) {
    let (joined, _) = without_line_breaks(value);
    if joined.len() < SHORTEST_VALUE_BYTES {
        return;
    }
    let plain = Zeroizing::new(joined.into_owned());
    let quoted = Zeroizing::new(plain.replace('\\', "\\\\").replace('"', "\\\""));
    let slashed = Zeroizing::new(quoted.replace('/', "\\/"));
    for form in [plain, quoted, slashed] {
        if !out.iter().any(|known| known.as_str() == form.as_str()) {
            out.push(form);
        }
    }
}

pub(super) fn hide_ranges(text: &str, mut ranges: Vec<(usize, usize)>) -> String {
    ranges.sort_unstable();
    let mut shown = String::with_capacity(text.len());
    let mut copied = 0;
    let mut ranges = ranges.into_iter().peekable();
    while let Some((start, mut end)) = ranges.next() {
        while let Some((_, next_end)) = ranges.next_if(|(next, _)| *next < end) {
            end = end.max(next_end);
        }
        shown.push_str(&text[copied..start]);
        shown.push_str(&redacted_marker(&text[start..end]));
        copied = end;
    }
    shown.push_str(&text[copied..]);
    shown
}

async fn direct_api_keys(
    data_dir: &Path,
    keystore: Arc<dyn MasterKeyStore>,
    read_lock: Arc<tokio::sync::Mutex<()>>,
    wait: Duration,
) -> Vec<Zeroizing<String>> {
    let file = KeychainOnlyFile::new(data_dir, keystore);
    let failure = match tokio::time::timeout(wait, read_on_own_thread(file, read_lock)).await {
        Ok(Ok(keys)) => return keys,
        Ok(Err(error)) => error,
        Err(elapsed) => elapsed.to_string(),
    };
    eprintln!("Direct API keys are not hidden by value in this turn's tool records: {failure}");
    Vec::new()
}

async fn read_on_own_thread(
    file: KeychainOnlyFile,
    read_lock: Arc<tokio::sync::Mutex<()>>,
) -> Result<Vec<Zeroizing<String>>, String> {
    let reading = read_lock.lock_owned().await;
    let (sent, received) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("direct-api-keys".to_string())
        .spawn(move || {
            let keys = file.values().map_err(|error| error.to_string());
            drop(reading);
            let _ = sent.send(keys);
        })
        .map_err(|error| error.to_string())?;
    received.await.map_err(|error| error.to_string())?
}

fn without_line_breaks(text: &str) -> (Cow<'_, str>, Vec<usize>) {
    if !text.contains(['\n', '\r']) {
        return (Cow::Borrowed(text), Vec::new());
    }
    let mut joined = String::with_capacity(text.len());
    let mut breaks = Vec::new();
    for piece in text.split_inclusive(['\n', '\r']) {
        let line = piece.strip_suffix(['\n', '\r']);
        joined.push_str(line.unwrap_or(piece));
        if line.is_some() {
            breaks.push(joined.len());
        }
    }
    (Cow::Owned(joined), breaks)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, mpsc};

    use af_vault::VaultMasterKey;
    use af_vault::keystore::{KeyStoreBackendKind, KeyStoreError};
    use serde_json::json;

    use super::*;
    use crate::providers::{ProcessSpec, StartupTimeout, StreamDialect};
    use crate::runtime_state::{BotRuntimeState, ExecEnvState};
    use crate::vault::{PersistenceMode, ServerVault};

    fn test_session_state() -> SessionRuntimeState {
        SessionRuntimeState::new(Arc::new(BotRuntimeState::new(Arc::new(
            ExecEnvState::default(),
        ))))
    }

    fn cli_turn(env: &[(&str, &str)]) -> TurnTransport {
        TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                input: None,
                args: Vec::new(),
                env: env
                    .iter()
                    .map(|(name, value)| (name.to_string(), value.to_string()))
                    .collect(),
                env_remove: Vec::new(),
                login_guard: Default::default(),
                settings_at: None,
                write_boundary: Default::default(),
            },
            dialect: StreamDialect::CodexJsonl,
            startup_timeout: StartupTimeout::Standard,
            interactive_control: None,
        }
    }

    fn data_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-known-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn register_direct_api_key(state: &SessionRuntimeState, dir: &Path, key: &str) {
        KeychainOnlyFile::new(dir, state.bot.direct_api.keystore())
            .put("provider.account-1.apiKey", key, "registration-1")
            .expect("register key");
    }

    #[derive(Default)]
    struct RefusingKeyStore(AtomicUsize);

    impl MasterKeyStore for RefusingKeyStore {
        fn load_master_key(
            &self,
            _: &str,
            _: &str,
        ) -> Result<Option<VaultMasterKey>, KeyStoreError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(KeyStoreError::AccessFailed("refused".to_string()))
        }

        fn store_master_key(
            &self,
            _: &str,
            _: &str,
            _: &VaultMasterKey,
        ) -> Result<(), KeyStoreError> {
            Err(KeyStoreError::AccessFailed("refused".to_string()))
        }

        fn delete_master_key(&self, _: &str, _: &str) -> Result<(), KeyStoreError> {
            Err(KeyStoreError::AccessFailed("refused".to_string()))
        }

        fn backend_kind(&self) -> KeyStoreBackendKind {
            KeyStoreBackendKind::InMemoryFake
        }
    }

    fn assert_hidden(known: &KnownSecrets, secret: &str) {
        let shown = known.hide(&format!("앞 {secret} 뒤")).into_owned();
        assert!(!shown.contains(secret), "{shown}");
        assert!(shown.starts_with("앞 [REDACTED sha256:"), "{shown}");
        assert!(shown.ends_with("] 뒤"), "{shown}");
    }

    #[tokio::test]
    async fn a_secret_from_every_place_the_server_keeps_one_is_found_by_its_value() {
        let vault = ServerVault::new_for_runtime(None);
        for (key, stored) in [
            ("mcp.install.FIELD", "plain-violet-lantern".to_string()),
            (
                "connector.mail",
                json!({
                    "password": "mail-violet-lantern",
                    "webhookUrl": "https://hook.invalid/violet-lantern",
                    "imapHost": "imap.visible.invalid",
                })
                .to_string(),
            ),
            (
                "mcp.bot.remote",
                json!({
                    "serverId": "visible-server",
                    "url": "https://visible.invalid/mcp",
                    "headers": {
                        "Authorization": "Bearer bearer-violet-lantern",
                        "X-Custom": "header-violet-lantern",
                        "Accept": "visible/accepted",
                    },
                })
                .to_string(),
            ),
            (
                "personal.me",
                json!({
                    "kind": "visible-kind",
                    "client": "visible-client",
                    "secret": "client-violet-lantern",
                    "access": "access-violet-lantern",
                    "refresh": "refresh-violet-lantern",
                })
                .to_string(),
            ),
        ] {
            vault
                .set_secret(key, &stored, PersistenceMode::MemoryOnly)
                .expect("store secret");
        }
        let mut state = test_session_state();
        state.server_token = Some("install-violet-lantern".to_string());
        state.env.set_vault(Some(Arc::new(vault)));
        let dir = data_dir();
        std::fs::write(
            dir.join("secrets.json"),
            json!({ "account-1": "file-violet-lantern" }).to_string(),
        )
        .expect("write secrets");
        let transport = cli_turn(&[
            ("ANY_SERVICE_TOKEN", "env-violet-lantern"),
            ("ANY_MODE", "visible-mode"),
        ]);
        let known = KnownSecrets::for_turn(&state, &dir, &transport).await;
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
        for secret in [
            "env-violet-lantern",
            "file-violet-lantern",
            "plain-violet-lantern",
            "mail-violet-lantern",
            "https://hook.invalid/violet-lantern",
            "bearer-violet-lantern",
            "header-violet-lantern",
            "client-violet-lantern",
            "access-violet-lantern",
            "refresh-violet-lantern",
            "install-violet-lantern",
        ] {
            assert_hidden(&known, secret);
        }
        for visible in [
            "visible-mode",
            "imap.visible.invalid",
            "visible-server",
            "https://visible.invalid/mcp",
            "visible/accepted",
            "visible-kind",
            "visible-client",
        ] {
            assert_eq!(known.hide(visible), visible);
        }
    }

    #[tokio::test]
    async fn a_registered_direct_api_key_is_found_by_its_value() {
        let state = test_session_state();
        let dir = data_dir();
        register_direct_api_key(&state, &dir, "violetharborlanternbreeze");
        let known = KnownSecrets::for_turn(&state, &dir, &cli_turn(&[])).await;
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
        assert_hidden(&known, "violetharborlanternbreeze");
    }

    #[tokio::test]
    async fn the_keychain_is_not_asked_without_a_registered_key() {
        let state = test_session_state();
        let keystore = Arc::new(RefusingKeyStore::default());
        state.bot.direct_api.set_keystore(keystore.clone());
        let dir = data_dir();
        KnownSecrets::for_turn(&state, &dir, &cli_turn(&[])).await;
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
        assert_eq!(keystore.0.load(Ordering::SeqCst), 0);
    }

    struct SilentKeyStore {
        prompt: Mutex<mpsc::Receiver<()>>,
        asked: AtomicUsize,
    }

    impl SilentKeyStore {
        fn unanswered() -> (mpsc::Sender<()>, Arc<Self>) {
            let (answer, prompt) = mpsc::channel();
            let keystore = Self {
                prompt: Mutex::new(prompt),
                asked: AtomicUsize::new(0),
            };
            (answer, Arc::new(keystore))
        }
    }

    impl MasterKeyStore for SilentKeyStore {
        fn load_master_key(
            &self,
            _: &str,
            _: &str,
        ) -> Result<Option<VaultMasterKey>, KeyStoreError> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let _ = self.prompt.lock().map(|prompt| prompt.recv());
            Ok(None)
        }

        fn store_master_key(
            &self,
            _: &str,
            _: &str,
            _: &VaultMasterKey,
        ) -> Result<(), KeyStoreError> {
            Ok(())
        }

        fn delete_master_key(&self, _: &str, _: &str) -> Result<(), KeyStoreError> {
            Ok(())
        }

        fn backend_kind(&self) -> KeyStoreBackendKind {
            KeyStoreBackendKind::InMemoryFake
        }
    }

    #[tokio::test]
    async fn a_keychain_that_never_answers_does_not_hold_the_turn() {
        let state = test_session_state();
        let dir = data_dir();
        register_direct_api_key(&state, &dir, "violetharborlanternbreeze");
        let (answer, keystore) = SilentKeyStore::unanswered();
        let wait = Duration::from_millis(50);
        let keys = direct_api_keys(&dir, keystore, Arc::default(), wait).await;
        drop(answer);
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
        assert!(keys.is_empty());
    }

    #[tokio::test]
    async fn an_unfinished_keychain_read_is_not_started_again() {
        let state = test_session_state();
        let dir = data_dir();
        register_direct_api_key(&state, &dir, "violetharborlanternbreeze");
        let (answer, keystore) = SilentKeyStore::unanswered();
        let read_lock: Arc<tokio::sync::Mutex<()>> = Arc::default();
        for _ in 0..3 {
            let wait = Duration::from_millis(50);
            let lock = Arc::clone(&read_lock);
            let keys = direct_api_keys(&dir, keystore.clone(), lock, wait).await;
            assert!(keys.is_empty());
        }
        assert_eq!(keystore.asked.load(Ordering::SeqCst), 1);
        drop(answer);
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
    }

    #[test]
    fn a_keychain_that_never_answers_does_not_hold_the_shutdown() {
        let state = test_session_state();
        let dir = data_dir();
        register_direct_api_key(&state, &dir, "violetharborlanternbreeze");
        let (answer, keystore) = SilentKeyStore::unanswered();
        let (stopped, shutdown) = mpsc::channel();
        let read_dir = dir.clone();
        let server = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .expect("build runtime");
            let wait = Duration::from_millis(50);
            runtime.block_on(direct_api_keys(&read_dir, keystore, Arc::default(), wait));
            drop(runtime);
            let _ = stopped.send(());
        });
        let shutdown = shutdown.recv_timeout(Duration::from_secs(10));
        drop(answer);
        server.join().expect("join runtime thread");
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
        assert!(shutdown.is_ok());
    }

    #[tokio::test]
    async fn an_unreadable_keychain_leaves_the_other_secrets_hidden() {
        let state = test_session_state();
        let dir = data_dir();
        register_direct_api_key(&state, &dir, "violetharborlanternbreeze");
        let keystore = Arc::new(RefusingKeyStore::default());
        state.bot.direct_api.set_keystore(keystore.clone());
        let transport = cli_turn(&[("ANY_SERVICE_TOKEN", "env-violet-lantern")]);
        let known = KnownSecrets::for_turn(&state, &dir, &transport).await;
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
        assert_eq!(keystore.0.load(Ordering::SeqCst), 1);
        assert_hidden(&known, "env-violet-lantern");
    }

    #[test]
    fn a_known_value_cut_by_a_line_break_is_still_found() {
        let known = KnownSecrets::holding(&["violet-harbor-lantern"]);
        let shown = known
            .hide("가\nviolet-har\nbor-lantern 나\r\nviolet-harbor-\r\nlantern\n다\n")
            .into_owned();
        for piece in ["violet", "harbor", "bor-lantern", "lantern"] {
            assert!(!shown.contains(piece), "{shown}");
        }
        assert_eq!(shown.matches("[REDACTED sha256:").count(), 2, "{shown}");
        assert!(shown.starts_with("가\n[REDACTED sha256:"), "{shown}");
        assert!(shown.contains("] 나\r\n[REDACTED sha256:"), "{shown}");
        assert!(shown.ends_with("]\n다\n"), "{shown}");
    }

    #[test]
    fn a_known_value_is_found_as_json_writes_it() {
        let known = KnownSecrets::holding(&["violet/harbor/lantern", "violet\"harbor\\lantern"]);
        for written in [
            "violet/harbor/lantern",
            r"violet\/harbor\/lantern",
            r#"violet\"harbor\\lantern"#,
        ] {
            assert_hidden(&known, written);
        }
    }

    #[test]
    fn each_line_of_a_known_value_is_found_before_the_rest_arrives() {
        let known = KnownSecrets::holding(&["first-violet-line\nsecond-violet-line\n"]);
        assert_hidden(&known, "first-violet-line");
        assert_hidden(&known, "second-violet-line");
        assert_hidden(&known, "first-violet-line\nsecond-violet-line");
    }

    #[test]
    fn known_values_that_overlap_leave_nothing_behind() {
        let known = KnownSecrets::holding(&["violet-harbor", "harbor-lantern"]);
        let shown = known.hide("앞 violet-harbor-lantern 뒤").into_owned();
        assert_eq!(shown.matches("[REDACTED sha256:").count(), 1, "{shown}");
        assert!(!shown.contains("violet") && !shown.contains("lantern"));
        assert!(
            shown.starts_with("앞 [") && shown.ends_with("] 뒤"),
            "{shown}"
        );
    }

    #[test]
    fn a_value_too_short_to_tell_from_a_word_is_left_alone() {
        let known = KnownSecrets::holding(&["", "1234567"]);
        assert_eq!(known.hide("1234567 rows"), "1234567 rows");
        assert_hidden(&KnownSecrets::holding(&["12345678"]), "12345678");
    }

    #[test]
    fn runtime_secrets_normalize_multiline_pem_and_json_escapes_and_enforce_min_len() {
        let state = test_session_state();
        let pem =
            "-----BEGIN PRIVATE KEY-----\nMIIEvgIBADANBgkqhkiG9w0BAQEF\n-----END PRIVATE KEY-----";
        let special = r#"tok"with\slash/and-secret"#;
        state.env.register_runtime_secret("1234567");
        state.env.register_runtime_secret(pem);
        state.env.register_runtime_secret(special);
        let known = KnownSecrets {
            static_values: Vec::new(),
            live_values: Some(state.env.runtime_secrets_handle()),
        };
        assert_eq!(known.hide("1234567 rows"), "1234567 rows");
        assert_hidden(&known, "MIIEvgIBADANBgkqhkiG9w0BAQEF");
        assert_hidden(&known, pem);
        let escaped = special
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('/', "\\/");
        assert_hidden(&known, special);
        assert_hidden(&known, &escaped);
    }
}
