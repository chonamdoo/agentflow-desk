use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BenchReport {
    pub pid: u32,
    pub auto_discovered: bool,
    pub window_open_ms: Option<f64>,
    pub task_list_ready_ms: Option<f64>,
    pub thread_loaded_ms: Option<f64>,
    pub thread_item_count: usize,
    pub inbox_open_count: usize,
    pub pty_attached_ms: Option<f64>,
    pub pty_id: Option<String>,
    pub pty_pid: Option<i64>,
    pub pty_attached: Option<bool>,
    pub first_pty_output_ms: Option<f64>,
    pub pty_marker_seen: bool,
    pub terminal_tab_count: usize,
    pub diff_loaded_ms: Option<f64>,
    pub diff_file_count: usize,
    pub diff_line_count: usize,
    pub snapshot_seq: Option<u64>,
}

pub struct BenchTracker {
    started_at: Instant,
    output_path: Option<PathBuf>,
    marker_needle: String,
    pub report: BenchReport,
}

impl BenchTracker {
    pub fn new(output_path: Option<PathBuf>, marker_needle: Option<String>) -> Self {
        Self {
            started_at: Instant::now(),
            output_path,
            marker_needle: marker_needle.unwrap_or_else(|| "AF_BENCH_MARKER_".to_string()),
            report: BenchReport {
                pid: std::process::id(),
                ..Default::default()
            },
        }
    }

    pub fn elapsed_ms(&self) -> f64 {
        self.started_at.elapsed().as_secs_f64() * 1000.0
    }

    pub fn mark_auto_discovered(&mut self, discovered: bool) {
        self.report.auto_discovered = discovered;
    }

    pub fn mark_window_open(&mut self) {
        if self.report.window_open_ms.is_none() {
            self.report.window_open_ms = Some(self.elapsed_ms());
            self.flush();
        }
    }

    pub fn mark_task_list_ready(&mut self, seq: u64) {
        self.report.snapshot_seq = Some(seq);
        if self.report.task_list_ready_ms.is_none() {
            self.report.task_list_ready_ms = Some(self.elapsed_ms());
        }
        self.flush();
    }

    pub fn update_seq(&mut self, seq: u64) {
        self.report.snapshot_seq = Some(seq);
    }

    pub fn mark_thread_loaded(&mut self, item_count: usize) {
        if self.report.thread_loaded_ms.is_none() {
            self.report.thread_loaded_ms = Some(self.elapsed_ms());
        }
        self.report.thread_item_count = item_count;
        self.flush();
    }

    pub fn set_inbox_open_count(&mut self, count: usize) {
        self.report.inbox_open_count = count;
        self.flush();
    }

    pub fn set_terminal_tab_count(&mut self, count: usize) {
        self.report.terminal_tab_count = count;
        self.flush();
    }

    pub fn mark_pty_attached(&mut self, pty_id: &str, pty_pid: i64, attached: bool) {
        if self.report.pty_attached_ms.is_none() {
            self.report.pty_attached_ms = Some(self.elapsed_ms());
        }
        self.report.pty_id = Some(pty_id.to_string());
        self.report.pty_pid = Some(pty_pid);
        self.report.pty_attached = Some(attached);
        self.flush();
    }

    pub fn mark_pty_output(&mut self, screen_or_chunk_has_marker: bool) {
        if self.report.first_pty_output_ms.is_none() {
            self.report.first_pty_output_ms = Some(self.elapsed_ms());
        }
        if screen_or_chunk_has_marker {
            self.report.pty_marker_seen = true;
        }
        self.flush();
    }

    pub fn check_marker_in_text(&mut self, text: &str) -> bool {
        if text.contains(&self.marker_needle) {
            self.report.pty_marker_seen = true;
            true
        } else {
            false
        }
    }

    pub fn mark_diff_loaded(&mut self, file_count: usize, line_count: usize) {
        if self.report.diff_loaded_ms.is_none() {
            self.report.diff_loaded_ms = Some(self.elapsed_ms());
        }
        self.report.diff_file_count = file_count;
        self.report.diff_line_count = line_count;
        self.flush();
    }

    pub fn flush(&self) {
        let Some(path) = &self.output_path else {
            return;
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(&self.report) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json.as_bytes()).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_complete_bench_report_json() {
        let dir = std::env::temp_dir().join(format!("desk-gpui-bench-{}", std::process::id()));
        let path = dir.join("report.json");
        let mut tracker = BenchTracker::new(Some(path.clone()), None);
        tracker.mark_auto_discovered(true);
        tracker.mark_window_open();
        tracker.mark_task_list_ready(12);
        tracker.mark_thread_loaded(4);
        tracker.set_inbox_open_count(2);
        tracker.set_terminal_tab_count(2);
        tracker.mark_pty_attached("pty-1", 4321, true);
        let found = tracker.check_marker_in_text("hello AF_BENCH_MARKER_abc");
        tracker.mark_pty_output(found);
        tracker.mark_diff_loaded(20, 10500);

        let raw = std::fs::read_to_string(&path).expect("read bench report");
        let parsed: BenchReport = serde_json::from_str(&raw).expect("parse bench report");
        assert_eq!(parsed.pid, std::process::id());
        assert!(parsed.auto_discovered);
        assert!(parsed.thread_loaded_ms.is_some());
        assert_eq!(parsed.thread_item_count, 4);
        assert_eq!(parsed.inbox_open_count, 2);
        assert_eq!(parsed.terminal_tab_count, 2);
        assert_eq!(parsed.pty_id.as_deref(), Some("pty-1"));
        assert_eq!(parsed.pty_pid, Some(4321));
        assert_eq!(parsed.pty_attached, Some(true));
        assert!(parsed.pty_marker_seen);
        assert_eq!(parsed.diff_file_count, 20);
        assert_eq!(parsed.diff_line_count, 10500);
        assert_eq!(parsed.snapshot_seq, Some(12));
        let _ = std::fs::remove_dir_all(dir);
    }
}
