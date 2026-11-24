use std::io;
use std::time::{Duration, Instant};

use af_core::ledger::Record;
use serde_json::Value;

use crate::store::{LedgerStamp, RunDir};

type Fail = (String, u8);

pub const WAIT_MAX_DEFAULT_S: u64 = 100;
pub const WAIT_MAX_ENV: &str = "AF_CONTINUE_WAIT_MAX";
pub const WAIT_MAX_LIMIT_S: u64 = 86_400;
#[cfg(test)]
pub const WAIT_HEADROOM: Duration = Duration::from_secs(15);
pub const FIRST_LOCK_WINDOW: Duration = Duration::from_millis(50);
const POLL: Duration = Duration::from_millis(100);

pub fn parse_seconds(raw: &str) -> Option<u64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs = raw.parse::<u64>().ok()?;
    (secs <= WAIT_MAX_LIMIT_S).then_some(secs)
}

pub fn resolve_wait_max(flag: Option<u64>) -> Result<u64, Fail> {
    if let Some(secs) = flag {
        return Ok(secs);
    }
    match std::env::var(WAIT_MAX_ENV) {
        Ok(text) => parse_seconds(&text).ok_or_else(|| {
            (
                format!(
                    "{WAIT_MAX_ENV} must be whole seconds, 0..={WAIT_MAX_LIMIT_S} (got {text:?}) \
                     — nothing was written"
                ),
                2,
            )
        }),
        Err(_) => Ok(WAIT_MAX_DEFAULT_S),
    }
}

pub struct WaitBudget {
    started: Instant,
    deadline: Option<Instant>,
    first_lock_used: bool,
    launched: bool,
}

impl WaitBudget {
    pub fn new(wait_max_s: u64) -> Self {
        let started = Instant::now();
        let deadline = (wait_max_s > 0).then(|| started + Duration::from_secs(wait_max_s));
        Self {
            started,
            deadline,
            first_lock_used: false,
            launched: false,
        }
    }

    pub fn from_deadline(deadline: Option<Instant>) -> Self {
        Self {
            started: Instant::now(),
            deadline,
            first_lock_used: true,
            launched: false,
        }
    }

    pub fn elapsed_s(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    pub fn launched(&self) -> bool {
        self.launched
    }

    pub fn mark_launched(&mut self) {
        self.launched = true;
    }

    pub fn strict_deadline(&self) -> Option<Instant> {
        if self.launched { None } else { self.deadline }
    }

    pub fn bounded(&self) -> bool {
        self.strict_deadline().is_some()
    }

    pub fn next_lock_deadline(&mut self) -> Option<Instant> {
        let deadline = self.strict_deadline()?;
        if !self.first_lock_used {
            self.first_lock_used = true;
            return Some(deadline.max(Instant::now() + FIRST_LOCK_WINDOW));
        }
        Some(deadline)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Tail {
    Quiet,
    Appended(usize),
    Replaced,
}

pub struct LedgerTail<'a> {
    dir: &'a RunDir,
    stamp: Option<LedgerStamp>,
    offset: u64,
    line_start: u64,
    tail_line: Vec<u8>,
    tail_hash: String,
    bytes_read: u64,
}

impl<'a> LedgerTail<'a> {
    pub fn new(dir: &'a RunDir, stamp: Option<LedgerStamp>, bytes: &[u8]) -> io::Result<Self> {
        let end = bytes
            .iter()
            .rposition(|b| *b == b'\n')
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "ledger has no line"))?;
        let start = bytes[..end]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1);
        let tail_line = bytes[start..end].to_vec();
        let value: Value = serde_json::from_slice(&tail_line)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tail_hash = value
            .get("hash")
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "tail record has no hash"))?
            .to_owned();
        if !line_hash_matches(&tail_line, &tail_hash) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "tail record hash mismatch",
            ));
        }
        Ok(Self {
            dir,
            stamp,
            offset: end as u64 + 1,
            line_start: start as u64,
            tail_line,
            tail_hash,
            bytes_read: 0,
        })
    }

    #[cfg(test)]
    pub fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

    pub fn poll(&mut self) -> io::Result<Tail> {
        let now = self.dir.ledger_stamp()?;
        if now == self.stamp {
            return Ok(Tail::Quiet);
        }
        let Some(stamp) = now else {
            return Ok(Tail::Replaced);
        };
        if u64::try_from(stamp.2).unwrap_or(0) < self.offset {
            return Ok(Tail::Replaced);
        }
        let Some(read) = self.dir.read_ledger_from(self.line_start)? else {
            return Ok(Tail::Replaced);
        };
        let seen = usize::try_from(self.offset - self.line_start).unwrap_or(usize::MAX);
        if read.len() < seen {
            return Ok(Tail::Replaced);
        }
        let raw_prev = &read[..seen.saturating_sub(1)];
        if seen == 0
            || read[seen - 1] != b'\n'
            || raw_prev != self.tail_line.as_slice()
            || !line_hash_matches(raw_prev, &self.tail_hash)
        {
            return Ok(Tail::Replaced);
        }
        let chunk = &read[seen..];
        self.bytes_read += chunk.len() as u64;
        let Some(end) = chunk.iter().rposition(|b| *b == b'\n') else {
            if chunk.is_empty() {
                self.stamp = now;
            }
            return Ok(Tail::Quiet);
        };
        let mut hash = self.tail_hash.clone();
        let mut last_line: Option<&[u8]> = None;
        let mut count = 0usize;
        for line in chunk[..end].split(|b| *b == b'\n') {
            let Ok(value) = serde_json::from_slice::<Value>(line) else {
                return Ok(Tail::Replaced);
            };
            if value.get("prev_hash").and_then(Value::as_str) != Some(hash.as_str()) {
                return Ok(Tail::Replaced);
            }
            let Some(next) = value.get("hash").and_then(Value::as_str) else {
                return Ok(Tail::Replaced);
            };
            if !line_hash_matches(line, next) {
                return Ok(Tail::Replaced);
            }
            hash = next.to_owned();
            last_line = Some(line);
            count += 1;
        }
        let last_start = chunk[..end]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1);
        self.line_start = self.offset + last_start as u64;
        if let Some(raw) = last_line {
            self.tail_line = raw.to_vec();
        }
        self.tail_hash = hash;
        self.offset += end as u64 + 1;
        if end + 1 == chunk.len() {
            self.stamp = now;
        }
        Ok(Tail::Appended(count))
    }
}

fn line_hash_matches(line: &[u8], expected_hash: &str) -> bool {
    let Ok(Value::Object(mut object)) = serde_json::from_slice::<Value>(line) else {
        return false;
    };
    let carried = object.remove("hash");
    carried.as_ref().and_then(Value::as_str) == Some(expected_hash)
        && af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(object)))
            == expected_hash
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    Settled,
    OwnerGone,
    Deadline,
    Unreadable,
}

pub fn wait(
    dir: &RunDir,
    run: &str,
    deadline: Instant,
    alive: &mut dyn FnMut(&[Record]) -> bool,
    settled: &mut dyn FnMut(&[Record]) -> bool,
) -> Result<Waited, Fail> {
    let unreadable = |e: io::Error| (format!("run {run}: the ledger cannot be followed: {e}"), 1);
    let interrupted = || ("interrupted; waiting stopped".to_owned(), 130);
    if af_sandbox::interrupted() {
        return Err(interrupted());
    }
    if Instant::now() >= deadline {
        return Ok(Waited::Deadline);
    }
    let stamp = dir.ledger_stamp().map_err(unreadable)?;
    let bytes = dir.read_ledger_quiet().map_err(unreadable)?;
    let read = af_core::read(&bytes, run);
    if read.error.is_some() {
        return Ok(Waited::Unreadable);
    }
    if settled(&read.ledger.records) {
        return Ok(Waited::Settled);
    }
    let mut records = read.ledger.records;
    let mut tail = LedgerTail::new(dir, stamp, &bytes).map_err(unreadable)?;
    drop(bytes);
    loop {
        if af_sandbox::interrupted() {
            return Err(interrupted());
        }
        if Instant::now() >= deadline {
            return Ok(Waited::Deadline);
        }
        let owner_alive = alive(&records);
        if af_sandbox::interrupted() {
            return Err(interrupted());
        }
        if Instant::now() >= deadline {
            return Ok(Waited::Deadline);
        }
        match tail.poll().map_err(unreadable)? {
            Tail::Quiet => {}
            changed @ (Tail::Appended(_) | Tail::Replaced) => {
                if af_sandbox::interrupted() {
                    return Err(interrupted());
                }
                if Instant::now() >= deadline {
                    return Ok(Waited::Deadline);
                }
                let stamp = dir.ledger_stamp().map_err(unreadable)?;
                let bytes = dir.read_ledger_quiet().map_err(unreadable)?;
                let read = af_core::read(&bytes, run);
                if read.error.is_some() {
                    return Ok(Waited::Unreadable);
                }
                if settled(&read.ledger.records) {
                    return Ok(Waited::Settled);
                }
                records = read.ledger.records;
                if changed == Tail::Replaced {
                    tail = LedgerTail::new(dir, stamp, &bytes).map_err(unreadable)?;
                }
            }
        }
        if !owner_alive {
            return Ok(Waited::OwnerGone);
        }
        if af_sandbox::interrupted() {
            return Err(interrupted());
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(Waited::Deadline);
        }
        std::thread::sleep(POLL.min(deadline.saturating_duration_since(now)));
    }
}

pub fn any_running(owners: &[(u32, u64)]) -> bool {
    owners
        .iter()
        .any(|(pid, start)| af_sandbox::still_running(*pid, *start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const RUN: &str = "0192f3a4-5b6c-7000-8000-0000000000a1";

    fn chain(count: usize) -> Vec<String> {
        let mut prev = af_core::GENESIS.to_owned();
        let mut out = Vec::with_capacity(count);
        for n in 0..count {
            let mut object = serde_json::Map::new();
            object.insert("actor".into(), serde_json::json!({"kind": "controller"}));
            object.insert(
                "payload".into(),
                serde_json::json!({"state": "same", "digest": null, "pad": "x".repeat(120)}),
            );
            object.insert("prev_hash".into(), serde_json::json!(prev));
            object.insert("run".into(), serde_json::json!(RUN));
            object.insert("schema".into(), serde_json::json!(1));
            object.insert("seq".into(), serde_json::json!(n + 1));
            object.insert("ts".into(), serde_json::json!("2026-11-24T00:00:00Z"));
            object.insert("type".into(), serde_json::json!("bundle.observed"));
            let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(
                object.clone(),
            )));
            object.insert("hash".into(), serde_json::json!(hash));
            let mut line =
                String::from_utf8(af_core::ledger::canonical(&Value::Object(object))).unwrap();
            line.push('\n');
            out.push(line);
            prev = hash;
        }
        out
    }

    struct Fixture {
        root: PathBuf,
        path: PathBuf,
    }

    impl Fixture {
        fn new(name: &str, lines: &[String]) -> (Self, RunDir) {
            let root =
                std::env::temp_dir().join(format!("af-attach-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let dir_path = root.join("agent-flow/runs").join(RUN);
            std::fs::create_dir_all(&dir_path).unwrap();
            let fixture = Fixture {
                root: root.clone(),
                path: dir_path.join("ledger.jsonl"),
            };
            fixture.replace(&lines.concat());
            (fixture, RunDir::open(&root, RUN).unwrap())
        }

        fn replace(&self, text: &str) {
            let tmp = self.path.with_extension("tmp");
            std::fs::write(&tmp, text).unwrap();
            std::fs::rename(&tmp, &self.path).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn wait_max_parses_only_whole_seconds_within_limit() {
        assert_eq!(parse_seconds("0"), Some(0));
        assert_eq!(parse_seconds("100"), Some(100));
        assert_eq!(parse_seconds("86400"), Some(86_400));
        for bad in [
            "", "-1", "1.5", "1e2", "+3", " 3", "86401", "1000000", "abc",
        ] {
            assert_eq!(parse_seconds(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn wait_budget_opens_first_lock_window_once_and_clears_on_launch() {
        let mut budget = WaitBudget::new(10);
        assert!(budget.bounded());
        let first = budget.next_lock_deadline().unwrap();
        let strict = budget.strict_deadline().unwrap();
        assert!(first >= strict);
        let second = budget.next_lock_deadline().unwrap();
        assert_eq!(second, strict);

        let mut expired = WaitBudget {
            started: Instant::now() - Duration::from_secs(2),
            deadline: Some(Instant::now() - Duration::from_secs(1)),
            first_lock_used: false,
            launched: false,
        };
        let win = expired.next_lock_deadline().unwrap();
        assert!(win > Instant::now());
        let next = expired.next_lock_deadline().unwrap();
        assert!(next < Instant::now());

        budget.mark_launched();
        assert!(budget.launched());
        assert!(!budget.bounded());
        assert!(budget.next_lock_deadline().is_none());
        assert!(budget.strict_deadline().is_none());
    }

    #[test]
    fn ledger_tail_detects_raw_byte_reformatting_of_same_json() {
        let lines = chain(3);
        let (fx, dir) = Fixture::new("d7-raw-bytes", &lines);
        let stamp = dir.ledger_stamp().unwrap();
        let bytes = dir.read_ledger_quiet().unwrap();
        let mut tail = LedgerTail::new(&dir, stamp, &bytes).unwrap();
        assert_eq!(tail.poll().unwrap(), Tail::Quiet);

        let reformatted_last = lines[2].replace("\":", "\": ");
        assert_ne!(reformatted_last, lines[2]);
        let modified = format!("{}{}{}", lines[0], lines[1], reformatted_last);
        fx.replace(&modified);
        assert_eq!(tail.poll().unwrap(), Tail::Replaced);

        fx.replace(&lines.concat());
        let stamp2 = dir.ledger_stamp().unwrap();
        let bytes2 = dir.read_ledger_quiet().unwrap();
        let mut tail2 = LedgerTail::new(&dir, stamp2, &bytes2).unwrap();
        let mut corrupted_nl = bytes2.clone();
        let last = corrupted_nl.len() - 1;
        assert_eq!(corrupted_nl[last], b'\n');
        corrupted_nl[last] = b' ';
        corrupted_nl.push(b'\n');
        let tmp = fx.path.with_extension("tmp");
        std::fs::write(&tmp, &corrupted_nl).unwrap();
        std::fs::rename(&tmp, &fx.path).unwrap();
        assert_eq!(tail2.poll().unwrap(), Tail::Replaced);
    }

    #[test]
    fn ledger_tail_reads_only_appended_bytes_and_handles_partial_writes() {
        let all = chain(5);
        let (fx, dir) = Fixture::new("incremental", &all[..3]);
        let stamp = dir.ledger_stamp().unwrap();
        let bytes = dir.read_ledger_quiet().unwrap();
        let mut tail = LedgerTail::new(&dir, stamp, &bytes).unwrap();

        let partial = format!("{}{}{}", all[0], all[1], all[2]) + &all[3][..20];
        fx.replace(&partial);
        assert_eq!(tail.poll().unwrap(), Tail::Quiet);

        fx.replace(&all.concat());
        assert_eq!(tail.poll().unwrap(), Tail::Appended(2));
        assert!(tail.bytes_read() < (all[3].len() + all[4].len() + 64) as u64);
    }

    fn push_large_rec(
        bytes: &mut Vec<u8>,
        prev: &mut String,
        seq: u64,
        kind: &str,
        payload: Value,
    ) {
        let mut object = serde_json::Map::new();
        object.insert("actor".into(), serde_json::json!({"kind": "controller"}));
        object.insert("payload".into(), payload);
        object.insert("prev_hash".into(), serde_json::json!(prev.as_str()));
        object.insert("run".into(), serde_json::json!(RUN));
        object.insert("schema".into(), serde_json::json!(1));
        object.insert("seq".into(), serde_json::json!(seq));
        object.insert("ts".into(), serde_json::json!("2026-11-24T00:00:00Z"));
        object.insert("type".into(), serde_json::json!(kind));
        let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(
            object.clone(),
        )));
        object.insert("hash".into(), serde_json::json!(hash));
        bytes.extend(af_core::ledger::canonical(&Value::Object(object)));
        bytes.push(b'\n');
        *prev = hash;
    }

    fn valid_large_ledger(target_size: usize) -> (Vec<u8>, String, u64) {
        let mut bytes = Vec::with_capacity(target_size + 4096);
        let mut prev = af_core::GENESIS.to_owned();
        let pad = "a".repeat(1800);
        let mut seq = 1u64;
        push_large_rec(
            &mut bytes,
            &mut prev,
            seq,
            "run.created",
            serde_json::json!({
                "kit_version": "2.0.0-alpha.2",
                "render_format": "1",
                "pricing_digest": "p",
                "prompt_protocol_digest": "pp",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "0000000000000000000000000000000000000001",
                "cost": {"coverage": "none"},
            }),
        );
        seq += 1;
        while bytes.len() < target_size {
            push_large_rec(
                &mut bytes,
                &mut prev,
                seq,
                "bundle.observed",
                serde_json::json!({"state": "same", "digest": pad}),
            );
            seq += 1;
        }
        (bytes, prev, seq)
    }

    #[test]
    fn large_ledger_arrival_near_deadline_finishes_within_headroom_without_writing() {
        let (bytes, prev, seq) = valid_large_ledger(4_100_000);
        let root = std::env::temp_dir().join(format!("af-attach-4mb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir_path = root.join("agent-flow/runs").join(RUN);
        std::fs::create_dir_all(&dir_path).unwrap();
        let ledger_path = dir_path.join("ledger.jsonl");
        std::fs::write(&ledger_path, &bytes).unwrap();
        let dir = RunDir::open(&root, RUN).unwrap();

        let mut next_obj = serde_json::Map::new();
        next_obj.insert("actor".into(), serde_json::json!({"kind": "controller"}));
        next_obj.insert(
            "payload".into(),
            serde_json::json!({"state": "mismatch", "digest": "d1"}),
        );
        next_obj.insert("prev_hash".into(), serde_json::json!(prev));
        next_obj.insert("run".into(), serde_json::json!(RUN));
        next_obj.insert("schema".into(), serde_json::json!(1));
        next_obj.insert("seq".into(), serde_json::json!(seq));
        next_obj.insert("ts".into(), serde_json::json!("2026-11-24T00:00:01Z"));
        next_obj.insert("type".into(), serde_json::json!("bundle.observed"));
        let next_hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(
            next_obj.clone(),
        )));
        next_obj.insert("hash".into(), serde_json::json!(next_hash));
        let mut appended = bytes.clone();
        appended.extend(af_core::ledger::canonical(&Value::Object(next_obj)));
        appended.push(b'\n');

        let started = Instant::now();
        let deadline = started + Duration::from_secs(5);
        let writer_path = ledger_path.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(350));
            let tmp = writer_path.with_extension("tmp");
            std::fs::write(&tmp, &appended).unwrap();
            std::fs::rename(&tmp, &writer_path).unwrap();
        });
        let mut cached_len = 0usize;
        let outcome = wait(
            &dir,
            RUN,
            deadline,
            &mut |records| {
                cached_len = records.len();
                true
            },
            &mut |records| records.len() >= seq as usize,
        )
        .unwrap();
        handle.join().unwrap();
        let elapsed = started.elapsed();
        assert!(cached_len > 0);
        assert_eq!(outcome, Waited::Settled);
        assert!(
            elapsed < Duration::from_secs(5) + WAIT_HEADROOM,
            "4MB arrival exceeded wait_max + headroom: {elapsed:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_reports_unreadable_when_ledger_corrupts() {
        let lines = chain(2);
        let (fx, dir) = Fixture::new("unreadable", &lines);
        fx.replace("{corrupt\n");
        let outcome = wait(
            &dir,
            RUN,
            Instant::now() + Duration::from_secs(2),
            &mut |_| true,
            &mut |_| false,
        )
        .unwrap();
        assert_eq!(outcome, Waited::Unreadable);
    }

    #[test]
    fn d10_readonly_projection_headroom_stays_within_15s() {
        for target_size in [100_000usize, 1_000_000, 4_000_000] {
            let (bytes, _, _) = valid_large_ledger(target_size);
            let root =
                std::env::temp_dir().join(format!("af-h-{target_size}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let dir_path = root.join("agent-flow/runs").join(RUN);
            std::fs::create_dir_all(&dir_path).unwrap();
            std::fs::write(dir_path.join("ledger.jsonl"), &bytes).unwrap();
            let dir = RunDir::open(&root, RUN).unwrap();

            let t0 = Instant::now();
            let raw = dir.read_ledger_quiet().unwrap();
            let read = af_core::read(&raw, RUN);
            assert_eq!(read.error, None);
            assert!(!read.ledger.records.is_empty());
            let _ = af_core::next::fold(&read.ledger.records).decide();
            assert!(t0.elapsed() < WAIT_HEADROOM);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
