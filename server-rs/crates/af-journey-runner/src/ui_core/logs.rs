use std::collections::VecDeque;

use serde::Serialize;

const MAX_LINES: usize = 5_000;
const MAX_LINE_BYTES: usize = 2_000;

#[derive(Clone, Debug, Serialize)]
pub struct LogLine {
    pub seq: u64,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct LogPage<'a> {
    pub lines: Vec<&'a LogLine>,
    pub cursor: u64,
    pub more: bool,
    pub dropped: u64,
}

#[derive(Default)]
pub struct LogRing {
    entries: VecDeque<LogLine>,
    seq: u64,
}

impl LogRing {
    pub fn append(&mut self, text: &str) {
        let safe = af_redact::RedactedText::redact(text);
        for line in safe.as_str().split_terminator('\n') {
            let end = line.floor_char_boundary(MAX_LINE_BYTES.min(line.len()));
            if self.entries.len() == MAX_LINES {
                self.entries.pop_front();
            }
            self.seq += 1;
            self.entries.push_back(LogLine {
                seq: self.seq,
                text: line[..end].to_owned(),
            });
        }
    }

    pub fn select(&self, since: u64, filter: Option<&str>, max_lines: usize) -> LogPage<'_> {
        let earliest = self.entries.front().map_or(0, |entry| entry.seq - 1);
        let mut matches = self.entries.iter().filter(|entry| {
            entry.seq > since && filter.is_none_or(|needle| entry.text.contains(needle))
        });
        let lines: Vec<_> = matches.by_ref().take(max_lines).collect();
        let more = matches.next().is_some();
        let cursor = if more {
            lines.last().map_or(since.max(earliest), |entry| entry.seq)
        } else {
            self.seq.max(since)
        };
        LogPage {
            lines,
            cursor,
            more,
            dropped: earliest.saturating_sub(since),
        }
    }
}
