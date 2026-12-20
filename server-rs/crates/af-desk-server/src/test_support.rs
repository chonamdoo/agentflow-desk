use std::sync::Arc;
use std::time::Duration;

use crate::capability::State as CapabilityState;
use crate::provider_update::{LookupCacheConfig, LookupClock, TestRegistryOverride};
use crate::server::RunningServer;

pub fn set_test_provider_update_timeout(server: &RunningServer, timeout: Option<Duration>) {
    server.set_test_provider_update_timeout(timeout);
}

pub fn set_test_cli_auto_update_capability(server: &RunningServer, state: Option<CapabilityState>) {
    server.set_test_cli_auto_update_capability(state);
}

pub fn set_test_provider_update_registry(server: &RunningServer, ov: Option<TestRegistryOverride>) {
    server.set_test_provider_update_registry(ov);
}

pub fn set_test_provider_update_lookup_cache_config(
    server: &RunningServer,
    config: LookupCacheConfig,
) {
    server.set_test_provider_update_lookup_cache_config(config);
}

pub fn set_test_provider_update_lookup_clock(server: &RunningServer, clock: Arc<dyn LookupClock>) {
    server.set_test_provider_update_lookup_clock(clock);
}

pub fn set_test_material_ref_guard_disabled(server: &RunningServer, disabled: bool) {
    server.set_test_material_ref_guard_disabled(disabled);
}
