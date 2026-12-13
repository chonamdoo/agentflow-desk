use std::time::Duration;

use crate::server::RunningServer;

pub fn set_test_provider_update_timeout(server: &RunningServer, timeout: Option<Duration>) {
    server.set_test_provider_update_timeout(timeout);
}
