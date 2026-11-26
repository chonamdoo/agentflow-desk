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
    marker_tail: String,
    pub report: BenchReport,
}

impl BenchTracker {
    pub fn start_from(
        started_at: Instant,
        output_path: Option<PathBuf>,
        marker_needle: Option<String>,
    ) -> Self {
        Self {
            started_at,
            output_path,
            marker_needle: marker_needle.unwrap_or_else(|| "AF_BENCH_MARKER_".to_string()),
            marker_tail: String::new(),
            report: BenchReport {
                pid: std::process::id(),
                ..Default::default()
            },
        }
    }

    #[cfg(test)]
    pub fn new(output_path: Option<PathBuf>, marker_needle: Option<String>) -> Self {
        Self::start_from(Instant::now(), output_path, marker_needle)
    }

    pub fn has_output_path(&self) -> bool {
        self.output_path.is_some()
    }

    pub fn is_marker_seen(&self) -> bool {
        self.report.pty_marker_seen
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

    pub fn mark_pty_output(&mut self, chunk_has_marker: bool) {
        let was_first = self.report.first_pty_output_ms.is_none();
        if was_first {
            self.report.first_pty_output_ms = Some(self.elapsed_ms());
        }
        let was_marker_seen = self.report.pty_marker_seen;
        if chunk_has_marker {
            self.report.pty_marker_seen = true;
        }
        if was_first || (!was_marker_seen && self.report.pty_marker_seen) {
            self.flush();
        }
    }

    pub fn check_marker_in_text(&mut self, text: &str) -> bool {
        if self.report.pty_marker_seen || self.marker_needle.is_empty() {
            return self.report.pty_marker_seen;
        }
        let found = if text.contains(&self.marker_needle) {
            true
        } else if !self.marker_tail.is_empty() {
            let mut joined =
                String::with_capacity(self.marker_tail.len() + text.len());
            joined.push_str(&self.marker_tail);
            joined.push_str(text);
            joined.contains(&self.marker_needle)
        } else {
            false
        };

        let keep = self.marker_needle.len().saturating_sub(1);
        if keep == 0 || found {
            self.marker_tail.clear();
        } else {
            let mut combined =
                String::with_capacity(self.marker_tail.len() + text.len());
            combined.push_str(&self.marker_tail);
            combined.push_str(text);
            let tail_start = combined
                .char_indices()
                .rev()
                .take(keep)
                .last()
                .map(|(ix, _)| ix)
                .unwrap_or(0);
            self.marker_tail = combined[tail_start..].to_string();
        }
        found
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

    #[test]
    fn flushes_marker_when_seen_on_later_or_split_output_chunk() {
        let dir = std::env::temp_dir().join(format!(
            "desk-gpui-bench-split-{}",
            std::process::id()
        ));
        let path = dir.join("report.json");
        let mut tracker = BenchTracker::new(Some(path.clone()), None);

        let f1 = tracker.check_marker_in_text("prompt$ ");
        tracker.mark_pty_output(f1);
        let parsed1: BenchReport =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("r1")).expect("p1");
        assert!(parsed1.first_pty_output_ms.is_some());
        assert!(!parsed1.pty_marker_seen);

        let f2 = tracker.check_marker_in_text("echo AF_BENCH_");
        tracker.mark_pty_output(f2);
        assert!(!tracker.is_marker_seen());

        let f3 = tracker.check_marker_in_text("MARKER_split_ok\n");
        tracker.mark_pty_output(f3);
        let parsed3: BenchReport =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("r3")).expect("p3");
        assert!(parsed3.pty_marker_seen);

        let _ = std::fs::remove_dir_all(dir);
    }
}
