use std::path::Path;

pub trait AfAttachNotifier: Send + Sync {
    fn notify_start(&self, cwd: Option<&Path>, host_id: Option<&str>);
}
