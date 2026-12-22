#[cfg(any(test, feature = "test-support"))]
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_policy::HostMode;
use af_vault::keychain_file::KeychainOnlyFile;
use af_vault::keystore::MasterKeyStore;

use super::executor::{
    DirectApiCallExecutor, DirectApiCapabilityGate, DirectApiExecutor, DirectApiExecutorConfig,
    DirectApiKeyProvider, VaultDirectApiKeyProvider,
};
use super::pricing::{DirectApiPricingCatalog, StaticDirectApiPricingCatalog};
use super::transport::{DirectApiTransport, DirectApiTransportBuilder, ReqwestDirectApiTransport};
use super::types::{DirectApiError, DirectApiRuntime};
use crate::capability::{Capability, DirectApiCapabilityProbe, ProbeCtx, Reason, State};

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) const ANTHROPIC_MESSAGES_APPROVED: bool = false;
pub(crate) const OPENAI_RESPONSES_APPROVED: bool = false;
pub(crate) const GOOGLE_GENERATE_CONTENT_APPROVED: bool = false;

pub struct DirectApiRuntimeState {
    boot_reconciled: AtomicBool,
    schema_ready: AtomicBool,
    vault_accessible: AtomicBool,
    vault_probed: AtomicBool,
    transport: Mutex<Option<Arc<dyn DirectApiTransport>>>,
    pricing: Mutex<Arc<dyn DirectApiPricingCatalog>>,
    account_lock: Arc<tokio::sync::Mutex<()>>,
    keystore: Mutex<Option<Arc<dyn MasterKeyStore>>>,
    #[cfg(any(test, feature = "test-support"))]
    key_provider_override: Mutex<Option<Arc<dyn DirectApiKeyProvider>>>,
    #[cfg(any(test, feature = "test-support"))]
    approved_runtimes: Mutex<HashSet<DirectApiRuntime>>,
    #[cfg(any(test, feature = "test-support"))]
    vault_accessible_override: Mutex<Option<bool>>,
    #[cfg(any(test, feature = "test-support"))]
    schema_ready_override: Mutex<Option<bool>>,
}

impl Default for DirectApiRuntimeState {
    fn default() -> Self {
        let transport = ReqwestDirectApiTransport::with_timeouts(
            DEFAULT_CONNECT_TIMEOUT,
            DEFAULT_REQUEST_TIMEOUT,
        )
        .ok()
        .map(|t| Arc::new(t) as Arc<dyn DirectApiTransport>);
        #[cfg(any(test, feature = "test-support"))]
        let approved_runtimes = {
            let mut set = HashSet::new();
            if ANTHROPIC_MESSAGES_APPROVED {
                set.insert(DirectApiRuntime::AnthropicMessages);
            }
            if OPENAI_RESPONSES_APPROVED {
                set.insert(DirectApiRuntime::OpenaiResponses);
            }
            if GOOGLE_GENERATE_CONTENT_APPROVED {
                set.insert(DirectApiRuntime::GoogleGenerateContent);
            }
            set
        };
        Self {
            boot_reconciled: AtomicBool::new(false),
            schema_ready: AtomicBool::new(false),
            vault_accessible: AtomicBool::new(false),
            vault_probed: AtomicBool::new(false),
            transport: Mutex::new(transport),
            pricing: Mutex::new(Arc::new(StaticDirectApiPricingCatalog::default_verified())),
            account_lock: Arc::new(tokio::sync::Mutex::new(())),
            keystore: Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            key_provider_override: Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            approved_runtimes: Mutex::new(approved_runtimes),
            #[cfg(any(test, feature = "test-support"))]
            vault_accessible_override: Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            schema_ready_override: Mutex::new(None),
        }
    }
}

impl DirectApiRuntimeState {
    pub fn mark_boot_reconciled(&self, reconciled: bool) {
        self.boot_reconciled.store(reconciled, Ordering::SeqCst);
    }

    pub fn account_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.account_lock)
    }

    pub(crate) fn pricing_catalog(&self) -> Arc<dyn DirectApiPricingCatalog> {
        Arc::clone(&self.pricing.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub(crate) fn verified_rates(
        &self,
        runtime: DirectApiRuntime,
        model: &str,
    ) -> Result<af_desk_db::DirectApiTokenRates, DirectApiError> {
        let pricing = self.pricing_catalog();
        super::pricing::lookup_verified_rates(pricing.as_ref(), runtime, model)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_keystore(&self, keystore: Arc<dyn MasterKeyStore>) {
        *self.keystore.lock().unwrap_or_else(|e| e.into_inner()) = Some(keystore);
    }

    pub fn keystore(&self) -> Arc<dyn MasterKeyStore> {
        let mut slot = self.keystore.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(slot.get_or_insert_with(default_keystore))
    }

    pub fn refresh_schema_ready(&self, db: &DeskDb) -> bool {
        let ready = db_has_direct_api_schema(db);
        self.schema_ready.store(ready, Ordering::SeqCst);
        ready
    }

    pub fn refresh_vault_accessible(
        &self,
        data_dir: Option<&Path>,
        keystore: Option<Arc<dyn MasterKeyStore>>,
    ) -> bool {
        let ok = match data_dir {
            Some(dir) => {
                let store = keystore.unwrap_or_else(|| self.keystore());
                KeychainOnlyFile::new(dir, store).registrations().is_ok()
            }
            None => false,
        };
        self.vault_accessible.store(ok, Ordering::SeqCst);
        self.vault_probed.store(true, Ordering::SeqCst);
        ok
    }

    pub fn mark_vault_accessible(&self, accessible: bool) {
        self.vault_accessible.store(accessible, Ordering::SeqCst);
        self.vault_probed.store(true, Ordering::SeqCst);
    }

    #[cfg(any(test, feature = "test-support"))]
    fn forced_schema_ready(&self) -> Option<bool> {
        *self
            .schema_ready_override
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(not(any(test, feature = "test-support")))]
    fn forced_schema_ready(&self) -> Option<bool> {
        None
    }

    #[cfg(any(test, feature = "test-support"))]
    fn forced_vault_accessible(&self) -> Option<bool> {
        *self
            .vault_accessible_override
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(not(any(test, feature = "test-support")))]
    fn forced_vault_accessible(&self) -> Option<bool> {
        None
    }

    pub(crate) fn probe_snapshot(
        &self,
        db: Option<&DeskDb>,
        data_dir: Option<&Path>,
        keystore: Option<Arc<dyn MasterKeyStore>>,
    ) -> DirectApiCapabilityProbe {
        let transport_ready = self
            .transport
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        let (anthropic_pricing_ready, openai_pricing_ready, google_pricing_ready) = {
            let pricing = self.pricing.lock().unwrap_or_else(|e| e.into_inner());
            (
                pricing.has_verified_rates(DirectApiRuntime::AnthropicMessages),
                pricing.has_verified_rates(DirectApiRuntime::OpenaiResponses),
                pricing.has_verified_rates(DirectApiRuntime::GoogleGenerateContent),
            )
        };
        let schema_ready = self.forced_schema_ready().unwrap_or_else(|| {
            db.map(db_has_direct_api_schema)
                .unwrap_or_else(|| self.schema_ready.load(Ordering::SeqCst))
        });
        let boot_reconciled = self.boot_reconciled.load(Ordering::SeqCst);
        let vault_accessible = self.forced_vault_accessible().unwrap_or_else(|| {
            if self.vault_probed.load(Ordering::SeqCst) {
                self.vault_accessible.load(Ordering::SeqCst)
            } else {
                self.refresh_vault_accessible(data_dir, keystore)
            }
        });
        #[cfg(any(test, feature = "test-support"))]
        let (anthropic_approved, openai_approved, google_approved) = {
            let approved = self
                .approved_runtimes
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (
                approved.contains(&DirectApiRuntime::AnthropicMessages),
                approved.contains(&DirectApiRuntime::OpenaiResponses),
                approved.contains(&DirectApiRuntime::GoogleGenerateContent),
            )
        };
        #[cfg(not(any(test, feature = "test-support")))]
        let (anthropic_approved, openai_approved, google_approved) = (
            ANTHROPIC_MESSAGES_APPROVED,
            OPENAI_RESPONSES_APPROVED,
            GOOGLE_GENERATE_CONTENT_APPROVED,
        );

        DirectApiCapabilityProbe {
            anthropic_impl_ready: transport_ready,
            openai_impl_ready: transport_ready,
            google_impl_ready: transport_ready,
            anthropic_pricing_ready,
            openai_pricing_ready,
            google_pricing_ready,
            schema_ready,
            boot_reconciled,
            vault_accessible,
            anthropic_approved,
            openai_approved,
            google_approved,
        }
    }

    pub(crate) fn runtime_unavailable(
        &self,
        raw: &str,
        db: Option<&DeskDb>,
        data_dir: Option<&Path>,
        keystore: Option<Arc<dyn MasterKeyStore>>,
    ) -> Option<(Capability, Reason)> {
        let probe_data = self.probe_snapshot(db, data_dir, keystore);
        let probe = ProbeCtx::default().with_direct_api(probe_data);
        crate::capability::direct_api_runtime_unavailable_with_probe(raw, &probe)
    }

    pub(crate) fn is_account_ready(
        &self,
        db: &DeskDb,
        data_dir: &Path,
        runtime_id: &str,
        account_id: Option<&str>,
        keystore: Arc<dyn MasterKeyStore>,
    ) -> bool {
        let Some(account_id) = account_id.map(str::trim).filter(|id| !id.is_empty()) else {
            return false;
        };
        let Ok(account) = db.get_provider_account(account_id) else {
            return false;
        };
        if account.get("enabled").and_then(serde_json::Value::as_bool) != Some(true) {
            return false;
        }
        let kind = account
            .get("providerKind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if af_desk_db::direct_api_binding::canonical_direct_api_harness(kind) != Some(runtime_id) {
            return false;
        }
        let expected_ref = af_desk_db::direct_api_binding::direct_api_vault_ref(account_id);
        if account
            .get("vaultSecretRef")
            .and_then(serde_json::Value::as_str)
            != Some(expected_ref.as_str())
        {
            return false;
        }
        let Ok(registrations) = db.provider_account_key_registrations() else {
            return false;
        };
        let Some(expected_reg) = registrations
            .into_iter()
            .find(|(id, _)| id == account_id)
            .map(|(_, reg)| reg)
        else {
            return false;
        };
        let key_name = format!("provider.{account_id}.apiKey");
        KeychainOnlyFile::new(data_dir, keystore)
            .registrations()
            .ok()
            .and_then(|stored| stored.get(&key_name).cloned())
            .as_deref()
            == Some(expected_reg.as_str())
    }

    pub(crate) fn build_executor(
        &self,
        db: Arc<DeskDb>,
        data_dir: PathBuf,
        host_mode: HostMode,
        keystore: Arc<dyn MasterKeyStore>,
        account_lock: Arc<tokio::sync::Mutex<()>>,
        self_arc: Arc<DirectApiRuntimeState>,
    ) -> Result<DirectApiCallExecutor, DirectApiError> {
        let transport = self
            .transport
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| {
                DirectApiError::new(
                    "capability_unavailable",
                    503,
                    "Direct API transport is unavailable",
                )
            })?;
        let pricing = Arc::clone(&self.pricing.lock().unwrap_or_else(|e| e.into_inner()));
        let keys: Arc<dyn DirectApiKeyProvider> = {
            #[cfg(any(test, feature = "test-support"))]
            {
                self.key_provider_override
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .unwrap_or_else(|| {
                        Arc::new(VaultDirectApiKeyProvider {
                            db: Arc::clone(&db),
                            data_dir: data_dir.clone(),
                            keystore: Arc::clone(&keystore),
                        })
                    })
            }
            #[cfg(not(any(test, feature = "test-support")))]
            {
                Arc::new(VaultDirectApiKeyProvider {
                    db: Arc::clone(&db),
                    data_dir: data_dir.clone(),
                    keystore: Arc::clone(&keystore),
                })
            }
        };
        let capability_gate: Arc<dyn DirectApiCapabilityGate> =
            Arc::new(RuntimeStateCapabilityGate {
                runtime_state: self_arc,
                db: Arc::clone(&db),
                data_dir: data_dir.clone(),
                keystore,
            });
        Ok(DirectApiCallExecutor::from_config(
            DirectApiExecutorConfig {
                db,
                data_dir,
                transport,
                pricing,
                keys,
                account_lock,
                host_mode,
                capability_gate,
            },
        ))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_transport(&self, transport: Arc<dyn DirectApiTransport>) {
        *self.transport.lock().unwrap_or_else(|e| e.into_inner()) = Some(transport);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_pricing(&self, pricing: Arc<dyn DirectApiPricingCatalog>) {
        *self.pricing.lock().unwrap_or_else(|e| e.into_inner()) = pricing;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_key_provider(&self, keys: Option<Arc<dyn DirectApiKeyProvider>>) {
        *self
            .key_provider_override
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = keys;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_runtime_enabled(&self, runtime: DirectApiRuntime, enabled: bool) {
        let mut guard = self
            .approved_runtimes
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if enabled {
            guard.insert(runtime);
        } else {
            guard.remove(&runtime);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_vault_accessible(&self, accessible: Option<bool>) {
        *self
            .vault_accessible_override
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = accessible;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_schema_ready(&self, ready: Option<bool>) {
        *self
            .schema_ready_override
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = ready;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_boot_reconciled(&self, reconciled: bool) {
        self.boot_reconciled.store(reconciled, Ordering::SeqCst);
    }
}

struct RuntimeStateCapabilityGate {
    runtime_state: Arc<DirectApiRuntimeState>,
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    keystore: Arc<dyn MasterKeyStore>,
}

impl DirectApiCapabilityGate for RuntimeStateCapabilityGate {
    fn is_runtime_available(&self, runtime: DirectApiRuntime) -> bool {
        let probe_data = self.runtime_state.probe_snapshot(
            Some(self.db.as_ref()),
            Some(self.data_dir.as_path()),
            Some(Arc::clone(&self.keystore)),
        );
        let probe = ProbeCtx::default().with_direct_api(probe_data);
        matches!(
            crate::capability::capability_state(runtime.capability(), &probe),
            State::Available
        )
    }
}

pub(crate) fn db_has_direct_api_schema(db: &DeskDb) -> bool {
    db.with_conn(|conn| {
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name IN ('direct_api_budgets', 'direct_api_call_reservations')",
            [],
            |row| row.get(0),
        )?;
        Ok(count == 2)
    })
    .unwrap_or(false)
}

#[cfg(any(test, feature = "test-support"))]
fn default_keystore() -> Arc<dyn MasterKeyStore> {
    Arc::new(af_vault::keystore::InMemoryKeyStore::new())
}

#[cfg(not(any(test, feature = "test-support")))]
fn default_keystore() -> Arc<dyn MasterKeyStore> {
    Arc::new(af_vault::os_keystore::OsKeyringMasterKeyStore::new())
}
