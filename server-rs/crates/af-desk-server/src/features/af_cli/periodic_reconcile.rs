use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeError, AfInvokeOptions, AfInvokeResult, invoke_af_with_options,
};
use crate::publish_credential::PublishCredentialHandle;

const RECONCILE_INTERVAL: Duration = Duration::from_secs(10);
const RECONCILE_ARGV: [&str; 4] = ["reconcile", "--all", "--timeout", "5"];
const EXIT_NOTHING_LEFT: i32 = 0;
const EXIT_WORK_REMAINS: i32 = 4;

#[cfg(any(test, feature = "test-support"))]
fn test_reconcile_interval_from_env() -> Option<Duration> {
    let raw = std::env::var("AFDESK_TEST_RECONCILE_INTERVAL_MS").ok()?;
    let ms = raw.trim().parse::<u64>().ok()?;
    Some(Duration::from_millis(ms.max(20)))
}

pub(crate) struct PeriodicReconcile {
    data_dir: PathBuf,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    interval: Duration,
    reported: BTreeSet<String>,
}

impl PeriodicReconcile {
    pub(crate) fn new(
        data_dir: PathBuf,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
    ) -> Self {
        #[cfg(any(test, feature = "test-support"))]
        let interval = test_reconcile_interval_from_env().unwrap_or(RECONCILE_INTERVAL);
        #[cfg(not(any(test, feature = "test-support")))]
        let interval = RECONCILE_INTERVAL;
        Self {
            data_dir,
            publish_credential,
            interval,
            reported: BTreeSet::new(),
        }
    }

    pub(crate) fn spawn(self, shutdown_rx: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(self.run(shutdown_rx))
    }

    async fn run(mut self, mut shutdown_rx: watch::Receiver<bool>) {
        loop {
            tokio::select! {
                _ = self.wait_then_reconcile() => {}
                _ = stop_requested(&mut shutdown_rx) => break,
            }
        }
    }

    async fn wait_then_reconcile(&mut self) {
        tokio::time::sleep(self.interval).await;
        let result = self.invoke().await;
        if let Some((kind, detail)) = failure(&result)
            && self.reported.insert(kind.clone())
        {
            eprintln!("af periodic reconcile failed ({kind}): {detail}");
        }
    }

    async fn invoke(&self) -> Result<AfInvokeResult, AfInvokeError> {
        let argv = RECONCILE_ARGV.map(str::to_string);
        invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.data_dir,
            cwd: &self.data_dir,
            argv: &argv,
            kind: AfCallKind::Write,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: self.publish_credential.as_deref(),
        })
        .await
    }
}

async fn stop_requested(shutdown_rx: &mut watch::Receiver<bool>) {
    let _ = shutdown_rx.wait_for(|stop| *stop).await;
}

fn failure(result: &Result<AfInvokeResult, AfInvokeError>) -> Option<(String, String)> {
    match result {
        Ok(out) if out.timed_out => Some(("timed_out".to_string(), out.stderr.clone())),
        Ok(out) => match out.code {
            Some(EXIT_NOTHING_LEFT | EXIT_WORK_REMAINS) => None,
            Some(code) => Some((format!("exit_{code}"), out.stderr.clone())),
            None => Some(("signalled".to_string(), out.stderr.clone())),
        },
        Err(err) if err.code == "tools_lock_missing" => None,
        Err(err) => Some((err.code.to_string(), err.message.clone())),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    struct FakeAf {
        dir: PathBuf,
    }

    impl Drop for FakeAf {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    impl FakeAf {
        fn new(tag: &str, reconcile_body: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("af-reconcile-{tag}-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).expect("mkdir");
            let exe = dir.join("af");
            let script = format!(
                "#!/bin/sh\nif [ \"$1\" = state-root ]; then\n  printf '{{\"resolved\":\"{dir}/state-root\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\ncd '{dir}' || exit 9\n[ \"$1\" = reconcile ] || exit 1\necho \"$*|${{AF_HUMAN_SURFACE:-none}}\" >> calls\n{reconcile_body}\n",
                dir = dir.display()
            );
            fs::write(&exe, script).expect("write fake af");
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod");
            fs::write(
                dir.join("tools.lock.json"),
                serde_json::json!({ "schema": 1, "af": { "path": exe } }).to_string(),
            )
            .expect("write tools.lock.json");
            Self { dir }
        }

        fn job(&self) -> PeriodicReconcile {
            PeriodicReconcile {
                interval: Duration::from_millis(10),
                ..PeriodicReconcile::new(self.dir.clone(), None)
            }
        }

        fn calls(&self) -> Vec<String> {
            fs::read_to_string(self.dir.join("calls"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        async fn wait_for_calls(&self, count: usize) {
            for _ in 0..600 {
                if self.calls().len() >= count {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("only {} calls", self.calls().len());
        }
    }

    #[tokio::test]
    async fn repeats_the_contract_call_without_overlapping_a_slow_one() {
        let af = FakeAf::new(
            "slow",
            "mkdir busy || echo overlap >> overlaps\nsleep 0.2\nrmdir busy\nexit 4",
        );
        let (stop, stopped) = watch::channel(false);
        let task = af.job().spawn(stopped);
        af.wait_for_calls(3).await;
        stop.send(true).expect("stop");
        task.await.expect("task ends on shutdown");
        assert!(!af.dir.join("overlaps").exists());
        let calls = af.calls();
        assert!(
            calls
                .iter()
                .all(|call| call == "reconcile --all --timeout 5|none"),
            "{calls:?}"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(af.calls().len(), calls.len());
    }

    #[tokio::test]
    async fn keeps_going_and_reports_each_failure_kind_once() {
        let af = FakeAf::new("failing", "echo \"at $$\" >&2\nexit 2");
        let mut job = af.job();
        for _ in 0..3 {
            job.wait_then_reconcile().await;
        }
        assert_eq!(af.calls().len(), 3);
        assert_eq!(job.reported, BTreeSet::from(["exit_2".to_string()]));

        fs::remove_file(af.dir.join("af")).expect("remove fake af");
        for _ in 0..3 {
            job.wait_then_reconcile().await;
        }
        assert_eq!(
            job.reported,
            BTreeSet::from(["exit_2".to_string(), "af_not_executable".to_string()])
        );
    }

    #[test]
    fn a_desk_without_af_and_remaining_work_are_not_failures() {
        let finished = |code| {
            Ok(AfInvokeResult {
                code: Some(code),
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                exe: String::new(),
            })
        };
        assert_eq!(failure(&finished(0)), None);
        assert_eq!(failure(&finished(4)), None);
        assert!(failure(&finished(1)).is_some());
        assert_eq!(
            failure(&Err(AfInvokeError {
                code: "tools_lock_missing",
                message: String::new(),
            })),
            None
        );
    }
}
